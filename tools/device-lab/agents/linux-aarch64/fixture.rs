//! Host-lab helper for the installed Linux system, never linked into OGEN.
//! Its only writable objects are fresh nonce-named files in a private cache dir.
#![no_std]
#![no_main]

use core::arch::{asm, global_asm};

global_asm!(
    ".global _start",
    "_start:",
    "mov x0, sp",
    "bl entry",
    "mov x8, #93",
    "svc #0",
    "brk #0",
);

#[cfg(not(ogen_volume))]
const BYTES: usize = 16384;
#[cfg(ogen_volume)]
const BYTES: usize = 1024 * 1024 + 8192;
// Linux arm64 UAPI overrides asm-generic's directory/nofollow flag values.
const NOFOLLOW: usize = 0o100000;
const DIRECTORY: usize = 0o40000 | NOFOLLOW | 0o2000000;
const GET_FLAGS: usize = 0x80086601;
const SET_FLAGS: usize = 0x40086602;
const IMMUTABLE: u64 = 0x10;

fn syscall(n: usize, args: [usize; 6]) -> isize {
    let result: isize;
    // Linux AArch64 syscall ABI. Memory may be accessed by the kernel.
    unsafe {
        asm!("svc #0", in("x8") n, inlateout("x0") args[0] => result,
             in("x1") args[1], in("x2") args[2], in("x3") args[3],
             in("x4") args[4], in("x5") args[5], options(nostack));
    }
    result
}
type Result<T> = core::result::Result<T, (u64, isize)>;
fn call(stage: u64, n: usize, args: [usize; 6]) -> Result<usize> {
    let value = syscall(n, args);
    if value < 0 {
        Err((stage, value))
    } else {
        Ok(value as usize)
    }
}
fn require(ok: bool, stage: u64) -> Result<()> {
    if ok { Ok(()) } else { Err((stage, 0)) }
}
fn ioctl(fd: usize, request: usize, data: &mut [u8], stage: u64) -> Result<()> {
    call(
        stage,
        29,
        [fd, request, data.as_mut_ptr() as usize, 0, 0, 0],
    )
    .map(|_| ())
}
fn flags(fd: usize) -> Result<u64> {
    let mut bytes = [0; 8];
    ioctl(fd, GET_FLAGS, &mut bytes, 20)?;
    Ok(u64::from_le_bytes(bytes))
}
fn set_flags(fd: usize, value: u64) -> Result<()> {
    ioctl(fd, SET_FLAGS, &mut value.to_le_bytes(), 21)
}
fn sync(fd: usize) -> Result<()> {
    call(22, 82, [fd, 0, 0, 0, 0, 0])?;
    call(23, 267, [fd, 0, 0, 0, 0, 0])?;
    Ok(())
}
fn word(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}
fn small(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn stat(fd: usize) -> Result<[u8; 128]> {
    let mut data = [0; 128];
    call(12, 80, [fd, data.as_mut_ptr() as usize, 0, 0, 0, 0])?;
    Ok(data)
}
struct Fd(usize);
impl Drop for Fd {
    fn drop(&mut self) {
        syscall(57, [self.0, 0, 0, 0, 0, 0]);
    }
}
fn open(parent: usize, path: &[u8], mode: usize, permissions: usize) -> Result<Fd> {
    call(
        10,
        56,
        [parent, path.as_ptr() as usize, mode, permissions, 0, 0],
    )
    .map(Fd)
}
struct Created<'a> {
    fd: &'a Fd,
    parent: &'a Fd,
    name: &'a [u8],
    retain: bool,
}
impl Drop for Created<'_> {
    fn drop(&mut self) {
        if !self.retain {
            if let Ok(value) = flags(self.fd.0) {
                let _ = set_flags(self.fd.0, value & !IMMUTABLE);
            }
            syscall(35, [self.parent.0, self.name.as_ptr() as usize, 0, 0, 0, 0]);
            let _ = sync(self.parent.0);
        }
    }
}
fn run(action: u8, token: [u8; 16], name: &[u8; 37]) -> Result<[u8; 128]> {
    require(syscall(174, [0; 6]) == 0, 1)?;
    let cache = open((-100isize) as usize, b"/cache\0", DIRECTORY, 0)?;
    let mut fs = [0; 128];
    call(13, 44, [cache.0, fs.as_mut_ptr() as usize, 0, 0, 0, 0])?;
    require(
        word(&fs, 0) == 0xef53 && word(&fs, 8) == 4096 && word(&fs, 80) & 1 == 0,
        14,
    )?;
    if action == b'c' {
        let value = syscall(
            34,
            [
                cache.0,
                b"ogen-device-lab\0".as_ptr() as usize,
                0o700,
                0,
                0,
                0,
            ],
        );
        require(value == 0 || value == -17, 15)?;
    }
    let directory = open(cache.0, b"ogen-device-lab\0", DIRECTORY, 0)?;
    let dir = stat(directory.0)?;
    require(
        small(&dir, 16) & 0xffff == 0x4000 | 0o700 && small(&dir, 24) == 0,
        16,
    )?;
    require(word(&dir, 0) == word(&stat(cache.0)?, 0), 17)?;
    let mode = NOFOLLOW | 0o2000000 | if action == b'c' { 2 | 0x40 | 0x80 } else { 0 };
    let file = open(directory.0, name, mode, 0o600)?;
    let mut created = Created {
        fd: &file,
        parent: &directory,
        name,
        retain: action != b'c',
    };
    if action == b'c' {
        // Bounded stack even for a factory volume. The volume helper accepts
        // bytes only for this just-created O_EXCL nonce file, never a raw path.
        let mut data = [0u8; 4096];
        for offset in (0..BYTES).step_by(data.len()) {
            #[cfg(not(ogen_volume))]
            for (index, byte) in data.iter_mut().enumerate() {
                let at = offset + index;
                *byte = token[at % 16] ^ (at as u8) ^ ((at >> 5) as u8) ^ 0x5a;
            }
            #[cfg(ogen_volume)]
            {
                let mut received = 0;
                while received < data.len() {
                    let n = call(18, 63, [0, data[received..].as_mut_ptr() as usize, data.len()-received, 0, 0, 0])?;
                    require(n>0 && n<=data.len()-received,18)?;
                    received+=n;
                }
                // Keep the same filename protocol; its guards are verified by
                // both the host and native plan before any volume write.
                let _ = offset;
            }
            let mut sent=0;
            while sent<data.len() {
                let n=call(19,64,[file.0,data[sent..].as_ptr() as usize,data.len()-sent,0,0,0])?;
                require(n>0 && n<=data.len()-sent,19)?;
                sent+=n;
            }
        }
        sync(file.0)?;
        set_flags(file.0, flags(file.0)? | IMMUTABLE)?;
        sync(directory.0)?;
    }
    let info = stat(file.0)?;
    let attributes = flags(file.0)?;
    require(word(&info, 0) == word(&dir, 0) && small(&info, 20) == 1, 24)?;
    require(
        small(&info, 16) & 0xffff == 0x8000 | 0o600 && small(&info, 24) == 0,
        25,
    )?;
    // st_blocks also counts filesystem metadata (e.g. external SELinux xattrs).
    // FIEMAP below, rather than st_blocks, establishes the writable data extent.
    require(
        word(&info, 48) == BYTES as u64 && word(&info, 64) >= (BYTES / 512) as u64,
        26,
    )?;
    require(
        attributes & IMMUTABLE != 0 && attributes & (0x4 | 0x20 | 0x800 | 0x100000) == 0,
        27,
    )?;
    let mut map = [0u8; 256]; // Header32 + four ABI extents56.
    map[8..16].copy_from_slice(&(BYTES as u64).to_le_bytes());
    map[16..20].copy_from_slice(&1u32.to_le_bytes()); // FIEMAP_FLAG_SYNC.
    map[24..28].copy_from_slice(&4u32.to_le_bytes());
    ioctl(file.0, 0xc020660b, &mut map, 28)?;
    require(
        small(&map, 16) == 1 && small(&map, 20) == 1 && small(&map, 28) == 0,
        29,
    )?;
    require(
        word(&map, 32) == 0 && word(&map, 40).is_multiple_of(4096) && word(&map, 40) >= 4096,
        30,
    )?;
    require(word(&map, 48) == BYTES as u64 && small(&map, 72) == 1, 31)?;
    require(
        map[56..72]
            .iter()
            .chain(map[76..88].iter())
            .all(|b| *b == 0),
        32,
    )?;
    let mut output = [0u8; 128];
    output[..8].copy_from_slice(if cfg!(ogen_volume) { b"OVLFIX01" } else { b"OGFIXT01" });
    for (offset, value) in [
        (8, BYTES as u64),
        (16, word(&info, 0)),
        (24, word(&info, 8)),
        (40, attributes),
        (48, word(&fs, 0)),
        (56, word(&fs, 8)),
        (72, word(&map, 32)),
        (80, word(&map, 40)),
        (88, word(&map, 48)),
    ] {
        output[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (32, small(&info, 16)),
        (36, small(&info, 24)),
        (64, small(&map, 16)),
        (68, small(&map, 20)),
        (96, small(&map, 72)),
    ] {
        output[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    output[104..120].copy_from_slice(&token);
    output[100..104].copy_from_slice(&(word(&info, 64) as u32).to_le_bytes());
    if action == b'r' {
        set_flags(file.0, attributes & !IMMUTABLE)?;
        call(33, 35, [directory.0, name.as_ptr() as usize, 0, 0, 0, 0])?;
        sync(directory.0)?;
        output[..8].copy_from_slice(if cfg!(ogen_volume) { b"OVLDONE1" } else { b"OGFXDONE" });
    }
    created.retain = true;
    Ok(output)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn entry(stack: *const usize) -> usize {
    let result = (|| {
        require(unsafe { *stack } == 3, 2)?;
        let action = unsafe { *stack.add(2) as *const u8 };
        let token = unsafe { *stack.add(3) as *const u8 };
        require(
            matches!(unsafe { *action }, b'c' | b'i' | b'r') && unsafe { *action.add(1) } == 0,
            3,
        )?;
        let mut name = [0u8; 37];
        let mut nonce = [0u8; 16];
        for index in 0..32 {
            let byte = unsafe { *token.add(index) };
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                _ => return Err((4, 0)),
            };
            name[index] = byte;
            nonce[index / 2] |= digit << (if index % 2 == 0 { 4 } else { 0 });
        }
        require(unsafe { *token.add(32) } == 0, 5)?;
        name[32..36].copy_from_slice(b".bin");
        run(unsafe { *action }, nonce, &name)
    })();
    let mut output = [0u8; 128];
    let code = match result {
        Ok(data) => {
            output = data;
            0
        }
        Err((stage, error)) => {
            output[..8].copy_from_slice(b"OGFIXERR");
            output[8..16].copy_from_slice(&stage.to_le_bytes());
            output[16..24].copy_from_slice(&(error as i64).to_le_bytes());
            1
        }
    };
    if syscall(64, [1, output.as_ptr() as usize, output.len(), 0, 0, 0]) != 128 {
        198
    } else {
        code
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    syscall(93, [199, 0, 0, 0, 0, 0]);
    loop {
        core::hint::spin_loop();
    }
}

// Freestanding compiler intrinsics, with volatile loops to avoid recursion.
#[unsafe(no_mangle)]
unsafe extern "C" fn memset(out: *mut u8, byte: i32, length: usize) -> *mut u8 {
    for i in 0..length {
        unsafe {
            out.add(i).write_volatile(byte as u8);
        }
    }
    out
}
#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(out: *mut u8, src: *const u8, length: usize) -> *mut u8 {
    for i in 0..length {
        unsafe {
            out.add(i).write_volatile(src.add(i).read_volatile());
        }
    }
    out
}
