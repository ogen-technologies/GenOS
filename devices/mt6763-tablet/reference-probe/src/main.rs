#![no_std]
#![no_main]
//! Linux syscalls only in the retained reference Recovery. Not an OS driver.
use core::{
    arch::{asm, global_asm},
    fmt::{self, Write},
};
use ogen_t40_reference_probe::{BLOCK_SIZE_IOCTL, Filter, READ_FLAGS, number};
use sha2::{Digest, Sha256};
#[cfg(feature = "charger-readback")]
mod charger;
#[cfg(feature = "charger-log")]
mod charger_log_native;
#[cfg(feature = "retained-ogen")]
mod retained_native;
#[cfg(all(feature = "charger-log", feature = "charger-readback"))]
compile_error!("Reference profiles must be selected independently");
#[cfg(all(
    feature = "retained-ogen",
    any(feature = "charger-log", feature = "charger-readback")
))]
compile_error!("Retained OGEN reads cannot grant charger access");

global_asm!(".section .text.boot\n.global _start\n_start:\nmov x0, sp\nbl entry\nbrk #0");
const SESSION: &str = env!("OGEN_REFERENCE_SESSION");
const BOOT_BYTES_TEXT: &str = env!("OGEN_REFERENCE_BOOT_BYTES");
const EXPECTED_BOOT: &str = env!("OGEN_REFERENCE_BOOT_SHA256");
const MISSING: i64 = i64::MIN;

fn call(nr: usize, a: usize, b: usize, c: usize, d: usize) -> isize {
    let result: isize;
    // AArch64 Linux syscall ABI, not the OGEN exception or firmware ABI.
    unsafe {
        asm!("svc 0", in("x8") nr, inlateout("x0") a => result,
                  in("x1") b, in("x2") c, in("x3") d,
                  in("x4") 0usize, in("x5") 0usize, options(nostack));
    }
    result
}
fn exit(code: usize) -> ! {
    call(94, code, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    exit(90)
}

struct Text {
    bytes: [u8; 192],
    len: usize,
}
impl Text {
    fn new() -> Self {
        Self {
            bytes: [0; 192],
            len: 0,
        }
    }
}
impl Write for Text {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self.len.checked_add(value.len()).ok_or(fmt::Error)?;
        if end > self.bytes.len() {
            return Err(fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}
fn line(fd: usize, args: fmt::Arguments<'_>) {
    let mut text = Text::new();
    if writeln!(&mut text, "ui_print {args}").is_err() {
        exit(91);
    }
    let mut offset = 0;
    while offset < text.len {
        let n = call(
            64,
            fd,
            text.bytes[offset..].as_ptr() as usize,
            text.len - offset,
            0,
        );
        if n <= 0 || n as usize > text.len - offset {
            exit(92);
        }
        offset += n as usize;
    }
}
fn file(path: &[u8], buf: &mut [u8]) -> Option<usize> {
    let fd = call(
        56,
        (-100isize) as usize,
        path.as_ptr() as usize,
        READ_FLAGS as usize,
        0,
    );
    if fd < 0 {
        return None;
    }
    let n = call(63, fd as usize, buf.as_mut_ptr() as usize, buf.len(), 0);
    call(57, fd as usize, 0, 0, 0);
    if n <= 0 || n as usize >= buf.len() {
        None
    } else {
        Some(n as usize)
    }
}
fn value(path: &[u8]) -> i64 {
    let mut buf = [0; 64];
    file(path, &mut buf)
        .and_then(|n| number(&buf[..n]))
        .unwrap_or(MISSING)
}
fn charging() -> i64 {
    let mut buf = [0; 64];
    match file(b"/sys/class/power_supply/battery/status\0", &mut buf) {
        Some(n) => match buf[..n].trim_ascii() {
            b"Charging" => 1,
            b"Full" => 2,
            b"Discharging" => 3,
            b"Not charging" => 4,
            b"Unknown" => 0,
            _ => MISSING,
        },
        None => MISSING,
    }
}
fn health() -> i64 {
    let mut buf = [0; 64];
    match file(b"/sys/class/power_supply/battery/health\0", &mut buf) {
        Some(n) => match buf[..n].trim_ascii() {
            b"Good" => 1,
            b"Overheat" => 2,
            b"Dead" => 3,
            b"Over voltage" => 4,
            b"Unspecified failure" => 5,
            b"Cold" => 6,
            b"Unknown" => 0,
            _ => MISSING,
        },
        None => MISSING,
    }
}
fn sample() -> [i64; 6] {
    [
        value(b"/sys/class/power_supply/battery/voltage_now\0"),
        value(b"/sys/class/power_supply/battery/current_now\0"),
        value(b"/sys/class/power_supply/battery/temp\0"),
        charging(),
        value(b"/sys/class/power_supply/usb/online\0"),
        health(),
    ]
}
struct Value(i64);
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == MISSING {
            f.write_str("-")
        } else {
            write!(f, "{}", self.0)
        }
    }
}
#[cfg(feature = "charger-log")]
struct RegisterDump([i64; 12]);
#[cfg(feature = "charger-log")]
impl fmt::Display for RegisterDump {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &value in &self.0 {
            if value == MISSING {
                f.write_str("--")?;
            } else {
                write!(f, "{value:02x}")?;
            }
        }
        Ok(())
    }
}
fn boot_hash(length: usize) -> Option<[u8; 32]> {
    // Independently captured dual GPT: BOOT = p24, sectors 811008..876543.
    if !(512..=32 * 1024 * 1024).contains(&length)
        || !length.is_multiple_of(512)
        || value(b"/sys/class/block/mmcblk0p24/start\0") != 811008
        || value(b"/sys/class/block/mmcblk0p24/size\0") != 65536
    {
        return None;
    }
    let fd = call(
        56,
        (-100isize) as usize,
        c"/dev/block/mmcblk0p24".as_ptr() as usize,
        READ_FLAGS as usize,
        0,
    );
    if fd < 0 {
        return None;
    }
    let mut bytes = 0u64;
    if call(
        29,
        fd as usize,
        BLOCK_SIZE_IOCTL as usize,
        (&mut bytes as *mut u64) as usize,
        0,
    ) != 0
        || bytes != 32 * 1024 * 1024
    {
        call(57, fd as usize, 0, 0, 0);
        return None;
    }
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 4096];
    let mut remaining = length;
    while remaining > 0 {
        let chunk = remaining.min(buf.len());
        let n = call(63, fd as usize, buf.as_mut_ptr() as usize, chunk, 0);
        if n <= 0 || n as usize > chunk {
            call(57, fd as usize, 0, 0, 0);
            return None;
        }
        hasher.update(&buf[..n as usize]);
        remaining -= n as usize;
    }
    call(57, fd as usize, 0, 0, 0);
    Some(hasher.finalize().into())
}
fn guard(fd: usize) -> bool {
    // The write target must already be a pipe, never a block file or terminal.
    let mut stat = [0u8; 144];
    if call(80, fd, stat.as_mut_ptr() as usize, 0, 0) != 0
        || u32::from_ne_bytes(stat[16..20].try_into().unwrap()) & 0o170000 != 0o010000
    {
        return false;
    }
    for other in 0..1024 {
        if other != fd {
            call(57, other, 0, 0, 0);
        }
    }
    // Read-only charger-log collection can wait for three fresh driver dumps:
    // 20 s sampling + at most 40 s shared renewal + 15 s for I/O. A complete
    // first publication may arrive after 10 s; all samples retain their age
    // and spacing requirements under the unchanged total process deadline.
    // Other profiles retain their 45 s process limit. No hardware trial changes.
    let action = [0u64; 4];
    let mask = 1u64 << 13;
    let timer = [
        0i64,
        0,
        if cfg!(feature = "charger-log") {
            75
        } else {
            45
        },
        0,
    ];
    if call(134, 14, action.as_ptr() as usize, 0, 8) != 0
        || call(135, 1, (&mask as *const u64) as usize, 0, 8) != 0
        || call(103, 0, timer.as_ptr() as usize, 0, 0) != 0
    {
        return false;
    }
    #[cfg(not(any(feature = "charger-readback", feature = "charger-log")))]
    let filter = Filter::new(fd as u32);
    #[cfg(feature = "charger-readback")]
    let filter = charger::initial_filter(fd as u32);
    #[cfg(feature = "charger-log")]
    let filter = Filter::charger_log(fd as u32);
    let Some(filter) = filter else {
        return false;
    };
    call(167, 38, 1, 0, 0) == 0 && install_filter(&filter)
}

fn install_filter(filter: &Filter) -> bool {
    #[repr(C)]
    struct Program {
        len: u16,
        code: *const ogen_t40_reference_probe::Instruction,
    }
    let program = Program {
        len: filter.instructions().len() as u16,
        code: filter.instructions().as_ptr(),
    };
    call(277, 1, 0, (&program as *const Program) as usize, 0) == 0
}

unsafe fn argument(ptr: *const usize, index: usize) -> Option<&'static [u8]> {
    let arg = unsafe { *(ptr.add(index + 1)) as *const u8 };
    if arg.is_null() {
        return None;
    }
    for n in 0..64 {
        if unsafe { *arg.add(n) } == 0 {
            return Some(unsafe { core::slice::from_raw_parts(arg, n) });
        }
    }
    None
}
#[unsafe(no_mangle)]
unsafe extern "C" fn entry(stack: *const usize) -> ! {
    if unsafe { *stack } != 4 || unsafe { argument(stack, 1) } != Some(&b"3"[..]) {
        exit(80);
    }
    let Some(fd) = (unsafe { argument(stack, 2) })
        .and_then(number)
        .filter(|n| (3..64).contains(n))
    else {
        exit(81);
    };
    let fd = fd as usize;
    if !guard(fd) {
        exit(82);
    }
    #[cfg(feature = "retained-ogen")]
    if cfg!(feature = "retained-ogen") {
        retained_native::run(fd);
    }
    #[cfg(feature = "charger-readback")]
    let mut charger = charger::Reader::open(fd as u32);
    #[cfg(feature = "charger-log")]
    let mut charger = charger_log_native::Reader::new();
    line(fd, format_args!("OGEN LAB REF v1 - lecture seule"));
    line(fd, format_args!("Session {SESSION}"));
    let count = number(BOOT_BYTES_TEXT.as_bytes())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0);
    #[cfg(any(feature = "charger-readback", feature = "charger-log"))]
    let c0 = charger.sample();
    #[cfg(feature = "charger-log")]
    let r0 = charger.registers();
    let first = sample();
    let hash = boot_hash(count);
    let delay = [10i64, 0];
    if call(101, delay.as_ptr() as usize, 0, 0, 0) != 0 {
        exit(83);
    }
    #[cfg(any(feature = "charger-readback", feature = "charger-log"))]
    let c1 = charger.sample();
    #[cfg(feature = "charger-log")]
    let r1 = charger.registers();
    let second = sample();
    if call(101, delay.as_ptr() as usize, 0, 0, 0) != 0 {
        exit(83);
    }
    #[cfg(any(feature = "charger-readback", feature = "charger-log"))]
    let c2 = charger.sample();
    #[cfg(feature = "charger-log")]
    let r2 = charger.registers();
    let third = sample();
    line(fd, format_args!("Sandbox: 1  BOOT bytes: {count}"));
    if let Some(hash) = hash {
        let mut encoded = [0u8; 64];
        ogen_t40_reference_probe::hex(&hash, &mut encoded);
        let text = core::str::from_utf8(&encoded).unwrap();
        line(
            fd,
            format_args!("BOOT match: {}", u8::from(text == EXPECTED_BOOT)),
        );
        line(fd, format_args!("SHA A: {}", &text[..32]));
        line(fd, format_args!("SHA B: {}", &text[32..]));
    } else {
        line(fd, format_args!("BOOT match: 0 - lecture indisponible"));
    }
    line(fd, format_args!("Brut: V / I / T / Etat / USB / Sante"));
    for (i, s) in [first, second, third].iter().enumerate() {
        #[cfg(not(any(feature = "charger-readback", feature = "charger-log")))]
        line(
            fd,
            format_args!(
                "S{i}: {} {} {} {} {} {}",
                Value(s[0]),
                Value(s[1]),
                Value(s[2]),
                Value(s[3]),
                Value(s[4]),
                Value(s[5])
            ),
        );
        #[cfg(feature = "charger-readback")]
        {
            let c = [c0, c1, c2][i];
            line(
                fd,
                format_args!(
                    "S{i}: {} {} {} {} {} {} | C: {} {} {} {} {} {} {} | E: {} {}",
                    Value(s[0]),
                    Value(s[1]),
                    Value(s[2]),
                    Value(s[3]),
                    Value(s[4]),
                    Value(s[5]),
                    Value(c[0]),
                    Value(c[1]),
                    Value(c[2]),
                    Value(c[3]),
                    Value(c[4]),
                    Value(c[5]),
                    Value(c[6]),
                    c[7],
                    c[8]
                ),
            );
        }
        #[cfg(feature = "charger-log")]
        {
            let c = [c0, c1, c2][i];
            line(
                fd,
                format_args!(
                    "S{i}: {} {} {} {} {} {} | H: {} {} | E: {} {}",
                    Value(s[0]),
                    Value(s[1]),
                    Value(s[2]),
                    Value(s[3]),
                    Value(s[4]),
                    Value(s[5]),
                    RegisterDump(match i {
                        0 => r0,
                        1 => r1,
                        _ => r2,
                    }),
                    Value(c[5]),
                    c[6],
                    c[7]
                ),
            );
        }
    }
    // The stock menu retains only a short log tail. Keep the complete result
    // in nine lines, with its nonce last, before Recovery adds its own footer.
    line(fd, format_args!("OGEN REF FINAL {SESSION}"));
    exit(0)
}
