//! Exact raw ABI fixture: only a 512-byte wire scratch is placed on EL0's stack.
use super::{call, exit};
use gen_abi::syscall::*;
fn begin(generation: u64, segments: u8, expected: i64) {
    let mut wire = [
        b'O', b'G', b'S', b'B', 1, segments, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    wire[8..].copy_from_slice(&generation.to_le_bytes());
    if call(SCENE_BEGIN, wire.as_ptr() as u64, 16, 0) != expected {
        exit(-201);
    }
}
fn scene(wire: &mut [u8; 512], index: u8) -> usize {
    wire.fill(0);
    wire[..7].copy_from_slice(b"OGSC\x01\x00\x20");
    let mut at = 7;
    for n in 0..32u16 {
        wire[at..at + 2].copy_from_slice(&(1 + u16::from(index) * 32 + n).to_le_bytes());
        wire[at + 7..at + 9].copy_from_slice(&1u16.to_le_bytes());
        wire[at + 9..at + 11].copy_from_slice(&1u16.to_le_bytes());
        at += 14;
    }
    at
}
fn segment(wire: &[u8], generation: u64, index: u8, expected: i64) {
    if call(
        SCENE_SEGMENT,
        wire.as_ptr() as u64,
        wire.len() as u64,
        (generation << 2) | u64::from(index),
    ) != expected
    {
        exit(-202);
    }
}
pub fn run(mode: u64) -> i64 {
    let mut wire = [0; 512];
    let n = scene(&mut wire, 0);
    if mode == 1 {
        begin(1, 4, EACCES);
        return call(SCENE_PUBLISH, wire.as_ptr() as u64, n as u64, 0);
    }
    begin(1, 4, 0);
    if call(SCENE_SEGMENT, 0x40200000, n as u64, 4) != EFAULT {
        return -203;
    }
    if call(SCENE_SEGMENT, wire.as_ptr() as u64, 4097, 4) != EINVAL {
        return -204;
    }
    segment(&wire[..n], 1, 0, 0);
    if mode == 2 {
        if call(SCENE_ABORT, 1, 0, 0) != 0 {
            return -205;
        }
        begin(1, 1, ESTALE);
        begin(2, 1, 0);
        segment(&wire[..n], 2, 0, 0);
        return call(SCENE_COMMIT, 2, 0, 0);
    }
    segment(&wire[..n], 1, 0, EINVAL);
    segment(&wire[..n], 2, 1, ESTALE);
    if call(SCENE_COMMIT, 1, 0, 0) != EBUSY {
        return -206;
    }
    for index in 1..4 {
        let n = scene(&mut wire, index);
        segment(&wire[..n], 1, index, 0);
    }
    if call(SCENE_COMMIT, 1, 0, 0) != 0 {
        return -207;
    }
    if call(SCENE_PUBLISH, wire.as_ptr() as u64, n as u64, 0) != EINVAL {
        return -208;
    }
    begin(2, 4, EBUSY);
    0
}
