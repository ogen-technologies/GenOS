//! One isolated native CPU capsule. The legacy application owner, identity and
//! return stack remain independent. No GPU/audio/OS-action authority is exposed.
#[cfg(feature = "inference-selftest")]
mod selftest;
mod syscalls;
use crate::{
    arch::cpu::{fp, memory, timer},
    console::Console,
    task::Frame,
};
use core::{
    arch::asm,
    cell::UnsafeCell,
    fmt::Write,
    sync::atomic::{AtomicBool, AtomicPtr, Ordering},
};
use gen_inference::{
    IMAGE_BYTES, STACK_BYTES,
    capsule::{self, Image},
};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;
#[cfg(feature = "inference-small")]
const MODEL_BYTES: u64 = gen_inference::model::SMALL_BYTES;
#[cfg(not(feature = "inference-small"))]
const MODEL_BYTES: u64 = gen_inference::model::QWEN_BYTES;
#[cfg(feature = "inference-small")]
const MODEL_SHA256: &str = gen_inference::model::SMALL_SHA256;
#[cfg(not(feature = "inference-small"))]
const MODEL_SHA256: &str = gen_inference::model::QWEN_SHA256;
static ELF: &[u8] = include_bytes!(env!("GEN_OS_INFERENCE_ELF"));
static CLAIMED: AtomicBool = AtomicBool::new(false);
static HAS_HANDLE: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicPtr<State> = AtomicPtr::new(core::ptr::null_mut());
#[unsafe(no_mangle)]
static mut INFERENCE_RETURN_SP: usize = 0;
#[unsafe(no_mangle)]
static mut INFERENCE_KERNEL_SP: usize = 0;
#[unsafe(no_mangle)]
static mut INFERENCE_USER_SP: usize = 0;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Suspended,
    Exited(i64),
    Revoked,
    Fault { vector: u64, pc: u64, address: u64 },
}
#[derive(Clone, Copy, Default)]
struct Span {
    start: u64,
    bytes: u64,
}
struct State {
    image: Option<Image>,
    reservation: Option<gen_boot::uefi::inference::Reservations>,
    frame: Frame,
    fp: fp::State,
    fs: u64,
    epoch: u64,
    deadline: u64,
    outcome: Outcome,
    input: [u8; gen_inference::request::WIRE_BYTES],
    input_len: usize,
    input_at: usize,
    output: [u8; 16432],
    output_len: usize,
    model_offset: u64,
    model_open: bool,
    model_mapped: bool,
    brk: u64,
    mapped: [Span; 64],
    next_mmap: u64,
    pages: [u64; 4096],
    image_permissions: [u8; 8192],
    steps: u64,
    used_us: u64,
    max_step_us: u64,
    unknown: u8,
    started: bool,
    retiring: bool,
    retired: bool,
    retire_page: u64,
}
impl State {
    const fn empty() -> Self {
        Self {
            image: None,
            reservation: None,
            frame: Frame {
                registers: [0; 32],
                pc: 0,
                status: 0x23,
                flags: 0x202,
                sp: 0,
                ss: 0x1b,
            },
            fp: fp::State::empty(),
            fs: 0,
            epoch: 0,
            deadline: 0,
            outcome: Outcome::Suspended,
            input: [0; gen_inference::request::WIRE_BYTES],
            input_len: 0,
            input_at: 0,
            output: [0; 16432],
            output_len: 0,
            model_offset: 0,
            model_open: false,
            model_mapped: false,
            brk: capsule::PRIVATE,
            mapped: [Span { start: 0, bytes: 0 }; 64],
            next_mmap: capsule::PRIVATE + 256 * 1024 * 1024,
            pages: [0; 4096],
            image_permissions: [0; 8192],
            steps: 0,
            used_us: 0,
            max_step_us: 0,
            unknown: 0,
            started: false,
            retiring: false,
            retired: false,
            retire_page: 0,
        }
    }
}
struct Cell(UnsafeCell<State>);
// CPU0 and CLAIMED give one owner; IRQ only uses ACTIVE at the exception gates.
unsafe impl Sync for Cell {}
static STATE: Cell = Cell(UnsafeCell::new(State::empty()));
pub struct Runner {
    pointer: *mut State,
    _not_send: core::marker::PhantomData<*mut ()>,
}
unsafe extern "C" {
    fn enter_inference(frame: *const Frame);
    fn inference_syscall();
}
pub fn active() -> bool {
    !ACTIVE.load(Ordering::Acquire).is_null()
}
fn state() -> Option<&'static mut State> {
    let pointer = ACTIVE.load(Ordering::Acquire);
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { &mut *pointer })
    }
}
impl Runner {
    pub fn load() -> Result<Self, &'static str> {
        // Reclaim an abandoned handle only through bounded erasure; never make
        // a dirty arena reusable because its former Rust owner was dropped.
        if !HAS_HANDLE.load(Ordering::Acquire) {
            let _ = poll_abandoned_retirement();
        }
        if CLAIMED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("inference owner busy");
        }
        let result = Self::load_inner();
        if result.is_err() {
            let _guard = crate::scheduler::InterruptGuard::new();
            unsafe {
                memory::inference_access(false, false);
            }
            CLAIMED.store(false, Ordering::Release);
        } else {
            HAS_HANDLE.store(true, Ordering::Release);
        }
        result
    }
    fn load_inner() -> Result<Self, &'static str> {
        let reservation = crate::platform::Active::inference()?;
        if reservation.private_bytes != gen_inference::PRIVATE_BYTES
            || reservation.image_bytes < IMAGE_BYTES + STACK_BYTES + 8192
            || reservation.model_bytes < MODEL_BYTES.div_ceil(4096) * 4096
            || [
                (reservation.private_start, reservation.private_bytes),
                (reservation.image_start, reservation.image_bytes),
                (reservation.model_start, reservation.model_bytes),
            ]
            .iter()
            .any(|&(start, bytes)| capsule::overlaps_virtual(start, bytes))
        {
            return Err("inference physical/virtual reservation conflict");
        }
        let image = Image::parse(ELF).map_err(|_| "static inference ELF")?;
        if !fp::supported() {
            return Err("inference CPU/FP profile unavailable");
        }
        unsafe {
            memory::inference_prepare(reservation, MODEL_BYTES.div_ceil(4096) * 4096)?;
            memory::inference_map(
                reservation.model_start as usize,
                reservation.model_start as usize,
                MODEL_BYTES.div_ceil(4096) as usize * 4096,
                false,
                false,
                false,
            )?;
        }
        let mut digest = Sha256::new();
        let mut at = 0u64;
        while at < MODEL_BYTES {
            let bytes = (MODEL_BYTES - at).min(65536) as usize;
            let source = unsafe {
                core::slice::from_raw_parts((reservation.model_start + at) as *const u8, bytes)
            };
            digest.update(source);
            at += bytes as u64;
        }
        let hash = digest.finalize();
        let mut expected = [0u8; 32];
        let text = MODEL_SHA256.as_bytes();
        for (i, pair) in text.chunks_exact(2).enumerate() {
            let hex = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
            expected[i] = hex(pair[0]) * 16 + hex(pair[1]);
        }
        if hash[..] != expected {
            return Err("inference model SHA256 mismatch");
        }
        // The last file page is readable by the capsule. Its padding must not
        // reveal former firmware bytes which were outside the verified file.
        let last = (reservation.model_start + MODEL_BYTES) & !4095;
        let padding = MODEL_BYTES.div_ceil(4096) * 4096 - MODEL_BYTES;
        if padding != 0 {
            unsafe {
                memory::inference_map(last as usize, last as usize, 4096, false, true, false)?;
                core::ptr::write_bytes(
                    (reservation.model_start + MODEL_BYTES) as *mut u8,
                    0,
                    padding as usize,
                );
                memory::inference_map(last as usize, last as usize, 4096, false, false, false)?;
            }
        }
        let _ = writeln!(
            Console,
            "INFERENCE: exact Qwen model verified / high physical RO"
        );
        let pointer = STATE.0.get();
        let s = unsafe { &mut *pointer };
        s.image = Some(image);
        s.reservation = Some(reservation);
        s.output.zeroize();
        s.output_len = 0;
        s.input.zeroize();
        s.input_len = 0;
        s.input_at = 0;
        s.fs = 0;
        s.model_offset = 0;
        s.model_open = false;
        s.model_mapped = false;
        s.brk = capsule::PRIVATE;
        s.next_mmap = capsule::PRIVATE + 256 * 1024 * 1024;
        s.mapped.fill(Span::default());
        s.pages.fill(0);
        s.image_permissions.fill(0);
        s.steps = 0;
        s.used_us = 0;
        s.max_step_us = 0;
        s.unknown = 0;
        s.started = false;
        s.retiring = false;
        s.retired = false;
        s.retire_page = 0;
        unsafe {
            memory::inference_map(
                reservation.image_start as usize,
                reservation.image_start as usize,
                IMAGE_BYTES as usize,
                false,
                true,
                false,
            )?;
            core::ptr::write_bytes(reservation.image_start as *mut u8, 0, IMAGE_BYTES as usize);
        }
        let image = s.image.as_ref().unwrap();
        for segment in &image.segments[..image.count] {
            unsafe {
                let physical = reservation.image_start + segment.address - capsule::BASE;
                core::ptr::copy_nonoverlapping(
                    ELF.as_ptr().add(segment.offset as usize),
                    physical as *mut u8,
                    segment.file_bytes as usize,
                );
                let start = segment.address & !4095;
                let end = (segment.address + segment.memory_bytes + 4095) & !4095;
                for page in (start..end).step_by(4096) {
                    s.image_permissions[((page - capsule::BASE) / 4096) as usize] = segment.flags;
                }
                let backing = reservation.image_start + start - capsule::BASE;
                memory::inference_map(
                    backing as usize,
                    backing as usize,
                    (end - start) as usize,
                    false,
                    segment.flags & 2 != 0,
                    false,
                )?;
                memory::inference_map(
                    start as usize,
                    backing as usize,
                    (end - start) as usize,
                    true,
                    segment.flags & 2 != 0,
                    segment.flags & 1 != 0,
                )?;
            }
        }
        let stack_physical = reservation.image_start + IMAGE_BYTES + 4096;
        unsafe {
            memory::inference_map(
                stack_physical as usize,
                stack_physical as usize,
                STACK_BYTES as usize,
                false,
                true,
                false,
            )?;
            core::ptr::write_bytes(stack_physical as *mut u8, 0, STACK_BYTES as usize);
            memory::inference_map(
                capsule::STACK as usize,
                stack_physical as usize,
                STACK_BYTES as usize,
                true,
                true,
                false,
            )?;
            let _fp_guard = crate::scheduler::InterruptGuard::new();
            s.fp.initialize();
            let low: u32;
            let high: u32;
            asm!("rdmsr",in("ecx")0xc0000080u32,out("eax")low,out("edx")high,options(nostack));
            asm!("wrmsr",in("ecx")0xc0000080u32,in("eax")low|1,in("edx")high,options(nostack));
            let entry = inference_syscall as *const () as usize as u64;
            asm!("wrmsr",in("ecx")0xc0000082u32,in("eax")entry as u32,in("edx")(entry>>32)as u32,options(nostack));
            asm!("wrmsr",in("ecx")0xc0000081u32,in("eax")0u32,in("edx")8u32,options(nostack));
            asm!("wrmsr",in("ecx")0xc0000084u32,in("eax")((1<<9)|(1<<10)|(1<<8)|(1<<18))as u32,in("edx")0u32,options(nostack));
        }
        {
            let _guard = crate::scheduler::InterruptGuard::new();
            unsafe {
                memory::inference_access(false, false);
            }
        }
        Ok(Self {
            pointer,
            _not_send: core::marker::PhantomData,
        })
    }
    pub fn begin(&mut self, input: &[u8], schema: &[u8], epoch: u64) -> Result<(), &'static str> {
        if active() || epoch != crate::service::epoch() {
            return Err("inference input/epoch");
        }
        let s = unsafe { &mut *self.pointer };
        if s.started || s.retiring || s.retired {
            return Err("inference context is already used");
        }
        s.input_len = gen_inference::request::encode(&mut s.input, input, schema)
            .map_err(|_| "inference prompt/schema bounds")?;
        s.input_at = 0;
        s.epoch = epoch;
        s.outcome = Outcome::Suspended;
        let image = s.image.as_ref().unwrap();
        s.frame.pc = image.entry;
        s.frame.status = 0x23;
        s.frame.ss = 0x1b;
        s.frame.flags = 0x202;
        s.frame.registers.fill(0);
        let stack_physical = s.reservation.unwrap().image_start + IMAGE_BYTES + 4096;
        let top = capsule::STACK + STACK_BYTES;
        let text = top - 4096;
        let text_ptr = (stack_physical + STACK_BYTES - 4096) as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(c"ogen-inference".as_ptr().cast::<u8>(), text_ptr, 15);
            core::ptr::copy_nonoverlapping(
                c"/ogen/model.gguf".as_ptr().cast::<u8>(),
                text_ptr.add(32),
                17,
            );
            #[cfg(feature = "inference-selftest")]
            core::ptr::copy_nonoverlapping(
                c"--isolation-fixture".as_ptr().cast::<u8>(),
                text_ptr.add(96),
                20,
            );
        }
        let random = text + 64;
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).map_err(|_| "inference entropy unavailable")?;
        unsafe {
            core::ptr::copy_nonoverlapping(entropy.as_ptr(), text_ptr.add(64), 16);
        }
        entropy.zeroize();
        let aux = [
            3,
            image.phdr,
            4,
            56,
            5,
            u64::from(image.phnum),
            6,
            4096,
            9,
            image.entry,
            11,
            1000,
            12,
            1000,
            13,
            1000,
            14,
            1000,
            23,
            1,
            25,
            random,
            31,
            text,
            0,
            0,
        ];
        let mut words = [0u64; 40];
        words[0] = if cfg!(feature = "inference-selftest") {
            3
        } else {
            2
        };
        words[1] = text;
        words[2] = text + 32;
        let mut at = 3;
        if cfg!(feature = "inference-selftest") {
            words[at] = text + 96;
            at += 1;
        }
        at += 2; // argv and environment terminators, already zero.
        words[at..at + aux.len()].copy_from_slice(&aux);
        let word_count = at + aux.len();
        s.frame.sp = (text - word_count as u64 * 8) & !15;
        let offset = s.frame.sp - capsule::STACK;
        unsafe {
            core::ptr::copy_nonoverlapping(
                words.as_ptr(),
                (stack_physical + offset) as *mut u64,
                word_count,
            );
        }
        s.started = true;
        Ok(())
    }
    pub fn run_step(&mut self, epoch: u64, budget_us: u64) -> Result<Outcome, &'static str> {
        if budget_us == 0 || budget_us > 5000 || active() {
            return Err("inference step admission");
        }
        let _guard = crate::scheduler::InterruptGuard::new();
        let started = timer::microseconds();
        #[cfg(feature = "inference-selftest")]
        let tables = memory::inference_table_count();
        let cpu_started = crate::scheduler::execution_ticks();
        let s = unsafe { &mut *self.pointer };
        if !s.started || s.retiring || s.retired || !matches!(s.outcome, Outcome::Suspended) {
            return Err("inference continuation is not runnable");
        }
        if epoch != s.epoch || epoch != crate::service::epoch() {
            self.cancel();
            return Ok(Outcome::Revoked);
        }
        s.deadline = started.checked_add(budget_us).ok_or("inference deadline")?;
        s.outcome = Outcome::Suspended;
        ACTIVE.store(self.pointer, Ordering::Release);
        unsafe {
            memory::deactivate_user();
            memory::inference_access(true, s.model_mapped);
        }
        timer::schedule_inference(Some(s.deadline));
        unsafe {
            fp::set_fs(s.fs);
            s.fp.restore();
        }
        // No Rust reference into State survives the hardware continuation.
        // The exception gate becomes its sole mutable owner until return.
        unsafe {
            enter_inference(core::ptr::addr_of!((*self.pointer).frame));
        }
        unsafe {
            memory::inference_access(false, false);
        }
        ACTIVE.store(core::ptr::null_mut(), Ordering::Release);
        #[cfg(feature = "inference-selftest")]
        assert_eq!(
            memory::inference_table_count(),
            tables,
            "capsule quantum must not allocate a page table"
        );
        timer::schedule_inference(None);
        let elapsed = timer::microseconds().saturating_sub(started);
        let cpu_ticks = crate::scheduler::execution_ticks().saturating_sub(cpu_started);
        let frequency = timer::frequency().max(1);
        let cpu_us = (u128::from(cpu_ticks) * 1_000_000 / u128::from(frequency)) as u64;
        let s = unsafe { &mut *self.pointer };
        s.steps += 1;
        s.used_us = s.used_us.saturating_add(cpu_us);
        s.max_step_us = s.max_step_us.max(elapsed);
        let result = s.outcome;
        if matches!(result, Outcome::Revoked | Outcome::Fault { .. })
            || matches!(result,Outcome::Exited(code)if code!=0)
        {
            self.cancel();
        }
        Ok(result)
    }
    pub fn output(&self) -> &[u8] {
        let s = unsafe { &*self.pointer };
        if s.retiring
            || s.retired
            || s.epoch != crate::service::epoch()
            || s.outcome != Outcome::Exited(0)
        {
            &[]
        } else {
            &s.output[..s.output_len]
        }
    }
    pub fn stats(&self) -> (u64, u64, u64) {
        let s = unsafe { &*self.pointer };
        (s.steps, s.used_us, s.max_step_us)
    }
    /// Revoke output and all EL0 access now; erasure completes over bounded polls.
    pub fn cancel(&mut self) {
        assert!(!active());
        let _guard = crate::scheduler::InterruptGuard::new();
        let s = unsafe { &mut *self.pointer };
        if s.retired {
            return;
        }
        unsafe {
            memory::inference_access(false, false);
            fp::set_fs(0);
            fp::disable();
        }
        s.outcome = Outcome::Revoked;
        s.retiring = true;
        s.output.zeroize();
        s.output_len = 0;
        s.input.zeroize();
        s.input_len = 0;
        s.fp.erase();
        s.fs = 0;
    }
    /// At most sixteen private pages are erased per call. False is not quiescence.
    pub fn poll_cancel(&mut self) -> bool {
        assert!(!active());
        retire_step(unsafe { &mut *self.pointer })
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        self.cancel();
        // An abandoned owner is quarantined, never silently reported erased.
        // Background can finish it through poll_abandoned_retirement().
        HAS_HANDLE.store(false, Ordering::Release);
        if unsafe { (*self.pointer).retired } {
            CLAIMED.store(false, Ordering::Release);
        }
    }
}
fn retire_step(s: &mut State) -> bool {
    if s.retired {
        return true;
    }
    if !s.retiring {
        return false;
    }
    let Some(reservation) = s.reservation else {
        return false;
    };
    let image_pages = IMAGE_BYTES / 4096;
    let stack_pages = STACK_BYTES / 4096;
    let total = image_pages + stack_pages + gen_inference::PRIVATE_BYTES / 4096;
    let mut erased = 0;
    let mut scanned = 0;
    while s.retire_page < total && erased < 16 && scanned < 4096 {
        let page = s.retire_page;
        scanned += 1;
        let (virtual_address, physical) = if page < image_pages {
            (
                capsule::BASE + page * 4096,
                reservation.image_start + page * 4096,
            )
        } else if page < image_pages + stack_pages {
            let offset = (page - image_pages) * 4096;
            (
                capsule::STACK + offset,
                reservation.image_start + IMAGE_BYTES + 4096 + offset,
            )
        } else {
            let index = (page - image_pages - stack_pages) as usize;
            if s.pages[index / 64] & (1u64 << (index % 64)) == 0 {
                s.retire_page += 1;
                continue;
            }
            (
                capsule::PRIVATE + index as u64 * 4096,
                reservation.private_start + index as u64 * 4096,
            )
        };
        unsafe {
            if memory::inference_map(
                physical as usize,
                physical as usize,
                4096,
                false,
                true,
                false,
            )
            .is_err()
            {
                return false;
            }
            // Volatile erasure survives LLVM's dead-store elimination.
            for word in 0..512 {
                ((physical as usize + word * 8) as *mut u64).write_volatile(0);
            }
            memory::inference_unmap(virtual_address as usize, 4096);
        }
        if page >= image_pages + stack_pages {
            let index = (page - image_pages - stack_pages) as usize;
            s.pages[index / 64] &= !(1u64 << (index % 64));
        }
        s.retire_page += 1;
        erased += 1;
    }
    if s.retire_page != total {
        return false;
    }
    s.image_permissions.fill(0);
    s.mapped.fill(Span::default());
    s.model_mapped = false;
    s.model_open = false;
    s.frame.registers.fill(0);
    s.frame.pc = 0;
    s.frame.sp = 0;
    s.retired = true;
    s.retiring = false;
    if !HAS_HANDLE.load(Ordering::Acquire) {
        CLAIMED.store(false, Ordering::Release);
    }
    true
}
/// Background-only fallback for a dropped owner. A live handle is never touched.
pub fn poll_abandoned_retirement() -> bool {
    if HAS_HANDLE.load(Ordering::Acquire) {
        return false;
    }
    if !CLAIMED.load(Ordering::Acquire) {
        return true;
    }
    assert!(!active());
    retire_step(unsafe { &mut *STATE.0.get() })
}
pub fn on_entry(frame: &Frame) {
    if frame.status & 3 != 3 {
        return;
    }
    if let Some(s) = state() {
        unsafe {
            s.fp.save();
            s.fs = fp::fs();
            fp::set_fs(0);
            fp::disable();
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn x86_inference_restore(frame: *const Frame) {
    let frame = unsafe { &*frame };
    if frame.status & 3 != 3 {
        return;
    }
    if let Some(s) = state() {
        unsafe {
            fp::set_fs(s.fs);
            s.fp.restore();
        }
    }
}
pub fn interrupt(frame: &mut Frame) -> bool {
    if frame.status & 3 != 3 {
        return false;
    }
    let Some(s) = state() else {
        return false;
    };
    if s.epoch != crate::service::epoch() {
        s.outcome = Outcome::Revoked;
        return true;
    }
    if timer::microseconds() >= s.deadline {
        unsafe {
            core::ptr::copy_nonoverlapping(frame, &mut s.frame, 1);
        }
        s.outcome = Outcome::Suspended;
        return true;
    }
    false
}
pub fn fault(frame: &mut Frame) -> usize {
    if interrupt(frame) {
        return 0;
    }
    if syscalls::page_fault(frame) {
        return frame as *mut _ as usize;
    }
    let address;
    unsafe {
        asm!("mov {},cr2",out(reg)address,options(nomem,nostack,preserves_flags));
    }
    if let Some(s) = state() {
        s.outcome = Outcome::Fault {
            vector: frame.registers[30],
            pc: frame.pc,
            address,
        };
    }
    0
}
pub fn syscall(frame: &mut Frame) -> usize {
    let Some(s) = state() else {
        return 0;
    };
    if s.epoch != crate::service::epoch() {
        s.outcome = Outcome::Revoked;
        return 0;
    }
    if timer::microseconds() >= s.deadline {
        // SYSCALL has already advanced RIP by two bytes. A continuation saved
        // at that address would silently drop this operation and return its
        // syscall number as a result. Replay the instruction in the next
        // quantum, before any side effect has occurred.
        let Some(instruction) = frame.pc.checked_sub(2) else {
            s.outcome = Outcome::Fault {
                vector: 130,
                pc: frame.pc,
                address: 0,
            };
            return 0;
        };
        frame.pc = instruction;
        unsafe {
            core::ptr::copy_nonoverlapping(frame, &mut s.frame, 1);
        }
        s.outcome = Outcome::Suspended;
        return 0;
    }
    if matches!(frame.registers[0], 60 | 231) {
        s.outcome = Outcome::Exited(frame.registers[1] as i64);
        return 0;
    }
    crate::arch::enable_interrupts();
    let value = syscalls::dispatch(s, frame);
    let _ = crate::arch::disable_interrupts();
    frame.registers[0] = value as u64;
    // The result is part of the continuation before checking the deadline.
    // A completed read/write must never be replayed after it changed an offset.
    if interrupt(frame) {
        0
    } else {
        frame as *mut _ as usize
    }
}
#[cfg(feature = "inference-selftest")]
pub fn test(tasks: &mut crate::task::Tasks, shell: &mut gen_shell::Shell) {
    selftest::run(tasks, shell);
}
