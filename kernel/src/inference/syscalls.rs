//! Capsule-local static-runtime compatibility, not an application/POSIX ABI.
//! Every pointer and capability is checked; no path discovery, socket, thread,
//! executable creation or arbitrary mapping can reach an OS service.
use super::*;
const PAGE: u64 = 4096;
fn rounded(bytes: u64) -> Option<u64> {
    bytes.checked_add(4095).map(|v| v & !4095)
}
impl State {
    fn permitted(&self, address: u64, bytes: u64, write: bool) -> bool {
        if bytes == 0 {
            return true;
        }
        let Some(end) = address.checked_add(bytes) else {
            return false;
        };
        if address >= capsule::STACK && end <= capsule::STACK + STACK_BYTES {
            return true;
        }
        if address >= capsule::BASE && end <= capsule::BASE + IMAGE_BYTES {
            return ((address - capsule::BASE) / PAGE..=(end - 1 - capsule::BASE) / PAGE).all(
                |n| {
                    let flags = self.image_permissions[n as usize];
                    flags & 4 != 0 && (!write || flags & 2 != 0)
                },
            );
        }
        if address >= capsule::PRIVATE && end <= self.brk {
            return true;
        }
        if self
            .mapped
            .iter()
            .any(|s| s.bytes != 0 && address >= s.start && end <= s.start + s.bytes)
        {
            return true;
        }
        !write
            && self.model_mapped
            && address >= capsule::MODEL
            && end <= capsule::MODEL + MODEL_BYTES
    }
    fn map_private_page(&mut self, address: u64) -> bool {
        let page = (address - capsule::PRIVATE) / PAGE;
        let word = page as usize / 64;
        let bit = page as usize % 64;
        let physical = self.reservation.unwrap().private_start + page * PAGE;
        if self.pages[word] & (1u64 << bit) == 0 {
            unsafe {
                if memory::inference_map(
                    physical as usize,
                    physical as usize,
                    PAGE as usize,
                    false,
                    true,
                    false,
                )
                .is_err()
                {
                    return false;
                }
                core::ptr::write_bytes(physical as *mut u8, 0, PAGE as usize);
            }
            self.pages[word] |= 1u64 << bit;
        }
        unsafe {
            memory::inference_map(
                (address & !4095) as usize,
                physical as usize,
                PAGE as usize,
                true,
                true,
                false,
            )
            .is_ok()
        }
    }
    fn prepare(&mut self, address: u64, bytes: u64, write: bool) -> bool {
        if !self.permitted(address, bytes, write) {
            return false;
        }
        if bytes != 0
            && (capsule::PRIVATE..capsule::PRIVATE + gen_inference::PRIVATE_BYTES)
                .contains(&address)
        {
            for p in ((address & !4095)..address + bytes).step_by(4096) {
                if !self.map_private_page(p) {
                    return false;
                }
            }
        }
        true
    }
    fn path(&mut self, address: u64) -> Option<[u8; 32]> {
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            if !self.prepare(address + i as u64, 1, false) {
                return None;
            }
            *byte = unsafe { ((address + i as u64) as *const u8).read() };
            if *byte == 0 {
                return Some(out);
            }
        }
        None
    }
    fn copy_out(&mut self, address: u64, bytes: &[u8]) -> bool {
        if !self.prepare(address, bytes.len() as u64, true) {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
        }
        true
    }
}
pub(super) fn page_fault(frame: &Frame) -> bool {
    if frame.registers[30] != 14
        || frame.registers[29] & 1 != 0
        || frame.registers[29] & (1 << 4) != 0
    {
        return false;
    }
    let address;
    unsafe {
        asm!("mov {},cr2",out(reg)address,options(nomem,nostack,preserves_flags));
    }
    let Some(s) = state() else {
        return false;
    };
    let write = frame.registers[29] & 2 != 0;
    if !s.permitted(address, 1, write) {
        return false;
    }
    if (capsule::PRIVATE..capsule::PRIVATE + gen_inference::PRIVATE_BYTES).contains(&address) {
        return s.map_private_page(address);
    }
    if !write && s.model_mapped && (capsule::MODEL..capsule::MODEL + MODEL_BYTES).contains(&address)
    {
        let begin = (address - capsule::MODEL) & !0xffff;
        let bytes = (MODEL_BYTES.div_ceil(4096) * 4096 - begin).min(65536);
        unsafe {
            return memory::inference_map(
                (capsule::MODEL + begin) as usize,
                (s.reservation.unwrap().model_start + begin) as usize,
                bytes as usize,
                true,
                false,
                false,
            )
            .is_ok();
        }
    }
    false
}
pub(super) fn dispatch(s: &mut State, f: &Frame) -> i64 {
    let n = f.registers[0];
    let a = f.registers[1];
    let b = f.registers[2];
    let c = f.registers[3];
    let d = f.registers[9];
    let e = f.registers[8];
    let g = f.registers[5];
    match n {
        0 => {
            let bytes = c.min(65536) as usize;
            if bytes == 0 {
                return if a == 0 || a == 3 && s.model_open {
                    0
                } else {
                    -9
                };
            }
            if !s.prepare(b, bytes as u64, true) {
                return -14;
            }
            if a == 0 {
                let len = bytes.min(s.input_len.saturating_sub(s.input_at));
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        s.input.as_ptr().add(s.input_at),
                        b as *mut u8,
                        len,
                    );
                }
                s.input_at += len;
                len as i64
            } else if a == 3 && s.model_open {
                let len = (bytes as u64).min(MODEL_BYTES.saturating_sub(s.model_offset)) as usize;
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        (s.reservation.unwrap().model_start + s.model_offset) as *const u8,
                        b as *mut u8,
                        len,
                    );
                }
                s.model_offset += len as u64;
                len as i64
            } else {
                -9
            }
        }
        1 => {
            if c == 0 {
                return if matches!(a, 1 | 2) { 0 } else { -9 };
            }
            if c > 65536 || !s.prepare(b, c, false) {
                return -14;
            }
            if a == 2 {
                return c as i64;
            }
            if a != 1 {
                return -9;
            }
            let Some(end) = s.output_len.checked_add(c as usize) else {
                return -27;
            };
            if end > s.output.len() {
                return -27;
            }
            unsafe {
                core::ptr::copy_nonoverlapping(
                    b as *const u8,
                    s.output.as_mut_ptr().add(s.output_len),
                    c as usize,
                );
            }
            s.output_len = end;
            c as i64
        }
        3 => {
            if a == 3 && s.model_open {
                s.model_open = false;
                0
            } else {
                -9
            }
        }
        5 => {
            if a != 3 || !s.model_open {
                return -9;
            }
            let mut data = [0u8; 144];
            data[24..28].copy_from_slice(&0o100444u32.to_le_bytes());
            data[48..56].copy_from_slice(&MODEL_BYTES.to_le_bytes());
            data[56..64].copy_from_slice(&4096u64.to_le_bytes());
            data[64..72].copy_from_slice(&MODEL_BYTES.div_ceil(512).to_le_bytes());
            if s.copy_out(b, &data) { 0 } else { -14 }
        }
        8 => {
            if a != 3 || !s.model_open {
                return -9;
            }
            let offset = b as i64;
            let origin = match c {
                0 => 0,
                1 => s.model_offset,
                2 => MODEL_BYTES,
                _ => return -22,
            };
            let Some(position) = origin.checked_add_signed(offset) else {
                return -22;
            };
            if position > MODEL_BYTES {
                return -22;
            }
            s.model_offset = position;
            position as i64
        }
        9 => {
            let Some(bytes) = rounded(b) else {
                return -12;
            };
            if bytes == 0 || a != 0 || c & !3 != 0 || c & 1 == 0 {
                return -22;
            }
            if e == 3
                && s.model_open
                && c == 1
                && g.is_multiple_of(PAGE)
                && d & !0x8003 == 0
                && d & 3 != 0
                && g.checked_add(b).is_some_and(|end| end <= MODEL_BYTES)
            {
                s.model_mapped = true;
                unsafe {
                    memory::inference_model_access(true);
                }
                return (capsule::MODEL + g) as i64;
            }
            // The static C runtime's int fd is commonly zero-extended by the
            // x86-64 call convention. Accept either canonical encoding of -1,
            // while retaining this capsule's anonymous-only RW/NX contract.
            if (e != u64::MAX && e != u64::from(u32::MAX)) || g != 0 || d != 0x22 || c != 3 {
                return -13;
            }
            let Some(end) = s.next_mmap.checked_add(bytes) else {
                return -12;
            };
            if end > capsule::PRIVATE + gen_inference::PRIVATE_BYTES {
                return -12;
            }
            let Some(slot) = s.mapped.iter_mut().find(|slot| slot.bytes == 0) else {
                return -12;
            };
            let start = s.next_mmap;
            *slot = Span { start, bytes };
            s.next_mmap = end;
            start as i64
        }
        10 => {
            let Some(bytes) = rounded(b) else {
                return -22;
            };
            if !a.is_multiple_of(PAGE) || bytes == 0 || c != 1 || !s.permitted(a, bytes, false) {
                return -13;
            }
            if a >= capsule::BASE && a + bytes <= capsule::BASE + IMAGE_BYTES {
                let start = (a - capsule::BASE) / PAGE;
                let end = (a + bytes - capsule::BASE) / PAGE;
                for page in start..end {
                    s.image_permissions[page as usize] &= !2;
                }
                let physical = s.reservation.unwrap().image_start + a - capsule::BASE;
                unsafe {
                    if memory::inference_map(
                        a as usize,
                        physical as usize,
                        bytes as usize,
                        true,
                        false,
                        false,
                    )
                    .is_err()
                    {
                        return -12;
                    }
                }
                0
            } else {
                -13
            }
        }
        11 => {
            let Some(bytes) = rounded(b) else {
                return -22;
            };
            if !a.is_multiple_of(PAGE) || bytes == 0 {
                return -22;
            }
            if a == capsule::MODEL && bytes == MODEL_BYTES.div_ceil(4096) * 4096 {
                unsafe {
                    memory::inference_model_access(false);
                }
                s.model_mapped = false;
                return 0;
            }
            if let Some(slot) = s
                .mapped
                .iter_mut()
                .find(|slot| slot.start == a && slot.bytes == bytes)
            {
                unsafe {
                    memory::inference_unmap(a as usize, bytes as usize);
                }
                *slot = Span::default();
                0
            } else {
                -22
            }
        }
        12 => {
            if a == 0 {
                return s.brk as i64;
            }
            if !(capsule::PRIVATE..=capsule::PRIVATE + 256 * 1024 * 1024).contains(&a) {
                return s.brk as i64;
            }
            s.brk = a;
            a as i64
        }
        16 => -25,
        28 => {
            if matches!(c, 1..=3) && s.permitted(a, b, false) {
                0
            } else {
                -22
            }
        }
        39 | 186 => 1,
        63 => {
            let mut data = [0u8; 390];
            data[..5].copy_from_slice(b"OGEN\0");
            data[65..75].copy_from_slice(b"capsule-1\0");
            data[130..136].copy_from_slice(b"6.0.0\0");
            data[260..267].copy_from_slice(b"x86_64\0");
            if s.copy_out(a, &data) { 0 } else { -14 }
        }
        72 => {
            if b == 3 && ((a == 3 && s.model_open) || a <= 2) {
                if a == 1 || a == 2 { 1 } else { 0 }
            } else {
                -22
            }
        }
        102 | 104 | 107 | 108 => 1000,
        158 => {
            if a != 0x1002
                || !s.permitted(b, 16, true)
                || !(capsule::PRIVATE..capsule::PRIVATE + gen_inference::PRIVATE_BYTES).contains(&b)
            {
                return -13;
            }
            s.fs = b;
            0
        }
        202 => {
            if b == 129 && s.permitted(a, 4, true) {
                0
            } else {
                -11
            }
        }
        204 => {
            if a != 0 || !(8..=128).contains(&b) {
                return -22;
            }
            let mask = 1u64.to_le_bytes();
            if s.copy_out(c, &mask) { 8 } else { -14 }
        }
        218 => {
            if s.permitted(a, 4, true) {
                1
            } else {
                -14
            }
        }
        228 => {
            if !matches!(a, 0 | 1 | 4) {
                return -22;
            }
            let us = timer::microseconds();
            let mut data = [0u8; 16];
            data[..8].copy_from_slice(&(us / 1_000_000).to_le_bytes());
            data[8..].copy_from_slice(&((us % 1_000_000) * 1000).to_le_bytes());
            if s.copy_out(b, &data) { 0 } else { -14 }
        }
        257 => {
            if a != (-100i64) as u64 || c & !0x80000 != 0 {
                return -13;
            }
            let Some(path) = s.path(b) else {
                return -14;
            };
            if &path[..17] != b"/ogen/model.gguf\0" {
                return -2;
            }
            s.model_open = true;
            s.model_offset = 0;
            3
        }
        267 => -2,
        273 | 334 => -38,
        302 => {
            if a != 0 || b != 3 || c != 0 {
                return -13;
            }
            if d == 0 {
                return 0;
            }
            let mut data = [0u8; 16];
            data[..8].copy_from_slice(&STACK_BYTES.to_le_bytes());
            data[8..].copy_from_slice(&STACK_BYTES.to_le_bytes());
            if s.copy_out(d, &data) { 0 } else { -14 }
        }
        318 => {
            if b > 256 || c & !1 != 0 || !s.prepare(a, b, true) {
                return -14;
            }
            if b == 0 {
                return 0;
            }
            let output = unsafe { core::slice::from_raw_parts_mut(a as *mut u8, b as usize) };
            if getrandom::fill(output).is_ok() {
                b as i64
            } else {
                -11
            }
        }
        41 | 42 | 43 | 49 | 50 | 53 | 56 | 57 | 58 | 59 | 322 | 435 => -1,
        _ => {
            if s.unknown < 16 {
                let _ = writeln!(Console, "INFERENCE: unsupported syscall {}", n);
                s.unknown += 1;
            }
            -38
        }
    }
}
