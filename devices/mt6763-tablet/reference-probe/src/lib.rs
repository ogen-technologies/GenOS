#![no_std]
//! Read-only reference-recovery collector contracts, separate from the OS.
//! No filesystem, USB, kernel driver or firmware register access in this crate.

pub const AUDIT_ARCH_AARCH64: u32 = 0xc00000b7;
pub const ALLOW: u32 = 0x7fff0000;
pub const KILL: u32 = 0; // Available in the retained 4.4 kernel; one thread only.
pub const READ_FLAGS: u32 = 0x80000; // O_RDONLY | O_CLOEXEC
pub const BLOCK_SIZE_IOCTL: u32 = 0x80081272; // BLKGETSIZE64, output only
pub const SELECTOR_FLAGS: u32 = READ_FLAGS | 0x20000 | 2; // RDWR, NOFOLLOW
pub const CHARGER_PATH: &[u8] = b"/sys/bus/platform/devices/eta696x/eta696x_access\0";
pub static SELECTORS: [u8; 5] = *b"b4815";
pub mod charger_log;
pub mod retained;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Instruction {
    pub code: u16,
    pub yes: u8,
    pub no: u8,
    pub value: u32,
}

pub struct Filter {
    words: [Instruction; 256],
    len: usize,
}

impl Filter {
    pub fn new(output: u32) -> Option<Self> {
        if !(3..64).contains(&output) {
            return None;
        }
        let mut f = Self {
            words: [Instruction::default(); 256],
            len: 0,
        };
        f.push(0x20, 0, 0, 4); // seccomp_data.arch
        f.push(0x15, 1, 0, AUDIT_ARCH_AARCH64);
        f.push(0x06, 0, 0, KILL);
        f.push(0x20, 0, 0, 0); // nr
        for call in [57, 63, 93, 94, 101, 113] {
            // close/read/exit/nanosleep/clock
            f.push(0x15, 0, 1, call);
            f.push(0x06, 0, 0, ALLOW);
        }
        f.argument(64, 0, output); // write only to the inherited output pipe
        f.argument(56, 2, READ_FLAGS); // openat: no create/truncate/write modes
        f.argument(29, 1, BLOCK_SIZE_IOCTL); // no mutable block/driver ioctl
        f.push(0x06, 0, 0, KILL);
        Some(f)
    }
    fn push(&mut self, code: u16, yes: u8, no: u8, value: u32) {
        self.words[self.len] = Instruction {
            code,
            yes,
            no,
            value,
        };
        self.len += 1;
    }
    fn argument(&mut self, call: u32, index: u32, value: u32) {
        self.push(0x15, 0, 7, call);
        self.push(0x20, 0, 0, 20 + 8 * index); // high half must be zero
        self.push(0x15, 1, 0, 0);
        self.push(0x06, 0, 0, KILL);
        self.push(0x20, 0, 0, 16 + 8 * index);
        self.push(0x15, 1, 0, value);
        self.push(0x06, 0, 0, KILL);
        self.push(0x06, 0, 0, ALLOW);
    }
    pub fn instructions(&self) -> &[Instruction] {
        &self.words[..self.len]
    }

    /// Kernel ring snapshot only: SYSLOG_ACTION_READ_ALL does not consume or
    /// clear it. No console control, writable open or register selector.
    pub fn charger_log(output: u32) -> Option<Self> {
        let mut f = Self::new(output)?;
        f.len -= 1; // replace terminal KILL with the one additional read rule
        f.rule(116, &[(0, 3), (2, charger_log::CAPACITY as u64)]);
        f.push(0x06, 0, 0, KILL);
        Some(f)
    }

    /// Separate optional collector authority, never part of the baseline.
    /// The first filter permits opening exactly one immutable sysfs pathname.
    /// After fstatfs, a second filter pins fd 0 and removes that open authority.
    /// Only one byte from immutable b/4/8/1/5 tokens can be written. The saved
    /// driver interprets these as reads; its >=4-byte configuration path cannot
    /// be reached. No other writable file, seek, ioctl, dup or mapping exists.
    pub fn charger(output: u32, path: u64, tokens: u64, opening: bool) -> Option<Self> {
        if !(3..64).contains(&output) || path == 0 || tokens == 0 || tokens > u64::MAX - 5 {
            return None;
        }
        let mut f = Self {
            words: [Instruction::default(); 256],
            len: 0,
        };
        f.push(0x20, 0, 0, 4);
        f.push(0x15, 1, 0, AUDIT_ARCH_AARCH64);
        f.push(0x06, 0, 0, KILL);
        for nr in [63, 93, 94, 101, 113] {
            f.rule(nr, &[]);
        }
        // Pin the inspected sysfs file at fd 0: it cannot be closed/reused after
        // the final filter. Closing other descriptors remains bounded by code.
        if opening {
            f.rule(57, &[]);
        } else {
            f.push(0x20, 0, 0, 0);
            f.push(0x15, 0, 6, 57);
            f.push(0x20, 0, 0, 20);
            f.push(0x15, 0, 3, 0);
            f.push(0x20, 0, 0, 16);
            f.push(0x15, 1, 0, 0);
            f.push(0x06, 0, 0, ALLOW);
            f.push(0x06, 0, 0, KILL);
        }
        f.rule(64, &[(0, u64::from(output))]);
        f.rule(56, &[(2, u64::from(READ_FLAGS))]);
        f.rule(29, &[(1, u64::from(BLOCK_SIZE_IOCTL))]);
        for index in 0..5 {
            f.rule(64, &[(0, 0), (1, tokens + index), (2, 1)]);
        }
        f.rule(62, &[(0, 0), (1, 0), (2, 0)]); // rewind only this sysfs file
        if opening {
            f.rule(
                56,
                &[
                    (0, (-100i64) as u64),
                    (1, path),
                    (2, u64::from(SELECTOR_FLAGS)),
                ],
            );
            f.rule(44, &[(0, 0)]); // fstatfs before any read-selector request
            f.rule(277, &[(0, 1), (1, 0)]); // install a further restrictive filter
        }
        f.push(0x06, 0, 0, KILL);
        Some(f)
    }

    fn rule(&mut self, nr: u32, args: &[(u32, u64)]) {
        let end = self.len + 3 + 4 * args.len();
        self.push(0x20, 0, 0, 0);
        self.push(0x15, 0, (end - self.len - 1) as u8, nr);
        for &(index, value) in args {
            for (half, part) in [(4, (value >> 32) as u32), (0, value as u32)] {
                self.push(0x20, 0, 0, 16 + 8 * index + half);
                self.push(0x15, 0, (end - self.len - 1) as u8, part);
            }
        }
        self.push(0x06, 0, 0, ALLOW);
        debug_assert_eq!(self.len, end);
    }
}

pub fn number(raw: &[u8]) -> Option<i64> {
    let raw = raw.trim_ascii();
    if raw.is_empty() || raw.len() > 16 {
        return None;
    }
    let negative = raw[0] == b'-';
    let digits = if negative { &raw[1..] } else { raw };
    if digits.is_empty() {
        return None;
    }
    let mut value = 0i64;
    for &b in digits {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
    }
    Some(if negative { -value } else { value })
}

pub fn hex<const N: usize>(value: &[u8; N], out: &mut [u8]) -> bool {
    if out.len() != N * 2 {
        return false;
    }
    const TABLE: &[u8; 16] = b"0123456789abcdef";
    for (i, &b) in value.iter().enumerate() {
        out[2 * i] = TABLE[usize::from(b >> 4)];
        out[2 * i + 1] = TABLE[usize::from(b & 15)];
    }
    true
}
