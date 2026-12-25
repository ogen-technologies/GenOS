//! Hostile wire probes. No SDK calls: every case crosses the actual SVC ABI.
use super::{call, exit};
use gen_abi::{IMAGE_BASE, STACK_BASE, STACK_TOP, syscall::*};

static mut TOKEN: [u8; 16] = [0; 16];
static READ_ONLY: [u8; 48] = [1; 48];

fn token() -> [u8; 16] {
    // SAFETY: one EL0 thread; each resident has a private image.
    unsafe { core::ptr::read_volatile(&raw const TOKEN) }
}
fn set_token(value: [u8; 16]) {
    // SAFETY: no reference to TOKEN survives this private copy.
    unsafe { core::ptr::write_volatile(&raw mut TOKEN, value) }
}
fn require(result: i64, expected: i64, code: i64) {
    if result != expected {
        exit(code);
    }
}
fn wire(changed: bool) -> [u8; 28] {
    let mut bytes = [0; 28];
    bytes[..4].copy_from_slice(b"OGT\x02");
    bytes[4..20].copy_from_slice(&token());
    bytes[20..].copy_from_slice(if changed {
        b"\x01\x05\x0055502"
    } else {
        b"\x01\x05\x0055501"
    });
    bytes
}
pub(super) fn run(mode: u64, argument: u64) -> i64 {
    match mode {
        100 => {
            let id = [1; 16];
            let mut status = [0; 48];
            for pointer in [
                0x4020_0000,
                u64::MAX - 3,
                (STACK_BASE - 8) as u64,
                (STACK_TOP - 8) as u64,
            ] {
                require(call(TELEPHONY_INTENT, pointer, 16, 0), EFAULT, 201);
                require(call(TELEPHONY_SUBMIT_INTENT, pointer, 28, 0), EFAULT, 202);
                require(
                    call(
                        TELEPHONY_INTENT_STATUS,
                        pointer,
                        status.as_mut_ptr() as u64,
                        48,
                    ),
                    EFAULT,
                    203,
                );
                require(call(TELEPHONY_CANCEL_INTENT, pointer, 16, 0), EFAULT, 204);
            }
            // Read-only ELF data and executable pages must never be outputs.
            for pointer in [READ_ONLY.as_ptr() as u64, IMAGE_BASE as u64] {
                require(call(TELEPHONY_INTENT, pointer, 16, 0), EFAULT, 205);
                require(
                    call(TELEPHONY_INTENT_STATUS, id.as_ptr() as u64, pointer, 48),
                    EFAULT,
                    206,
                );
            }
            require(
                call(TELEPHONY_INTENT, status.as_mut_ptr() as u64, 15, 0),
                EFAULT,
                207,
            );
            require(
                call(
                    TELEPHONY_INTENT_STATUS,
                    id.as_ptr() as u64,
                    status.as_mut_ptr() as u64,
                    47,
                ),
                EFAULT,
                208,
            );
            require(
                call(TELEPHONY_SUBMIT_INTENT, status.as_ptr() as u64, 257, 0),
                EFAULT,
                209,
            );
            require(
                call(TELEPHONY_CANCEL_INTENT, id.as_ptr() as u64, 17, 0),
                EFAULT,
                210,
            );
            0
        }
        101 => {
            set_token([0x72; 16]);
            let mut bytes = wire(false);
            require(
                call(TELEPHONY_SUBMIT_INTENT, bytes.as_ptr() as u64, 20, 0),
                EINVAL,
                211,
            );
            bytes[0] = b'X';
            require(
                call(TELEPHONY_SUBMIT_INTENT, bytes.as_ptr() as u64, 28, 0),
                EINVAL,
                212,
            );
            let zero = [0; 16];
            let mut status = [0; 48];
            require(
                call(
                    TELEPHONY_INTENT_STATUS,
                    zero.as_ptr() as u64,
                    status.as_mut_ptr() as u64,
                    48,
                ),
                EINVAL,
                213,
            );
            require(
                call(TELEPHONY_CANCEL_INTENT, zero.as_ptr() as u64, 16, 0),
                EINVAL,
                214,
            );
            0
        }
        102 => {
            let mut id = [0; 16];
            let result = call(TELEPHONY_INTENT, id.as_mut_ptr() as u64, 16, argument);
            if result == 16 {
                set_token(id);
            }
            result
        }
        103 => {
            let id = token();
            call(TELEPHONY_CANCEL_INTENT, id.as_ptr() as u64, 16, argument)
        }
        104 | 112 | 113 => {
            let id = token();
            let mut status = [0xa5; 48];
            let result = call(
                TELEPHONY_INTENT_STATUS,
                id.as_ptr() as u64,
                status.as_mut_ptr() as u64,
                48,
            );
            if mode == 112 {
                require(result, 48, 217);
                if status[..8] != *b"OGI\x01\x09\x01\0\0"
                    || status[8..40].iter().all(|b| *b == 0)
                    || status[40..].iter().all(|b| *b == 0)
                {
                    exit(218);
                }
                0
            } else if mode == 113 {
                require(result, 48, 215);
                if status[..8] != *b"OGI\x01\0\0\0\0" || status[8..].iter().any(|b| *b != 0) {
                    exit(216);
                }
                0
            } else {
                result
            }
        }
        105 | 106 => {
            let bytes = wire(mode == 106);
            call(
                TELEPHONY_SUBMIT_INTENT,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                argument,
            )
        }
        107 | 108 => {
            let id = token();
            let index = if mode == 107 { 0 } else { 8 };
            let mut bytes = [0; 8];
            bytes.copy_from_slice(&id[index..index + 8]);
            u64::from_le_bytes(bytes) as i64
        }
        109 | 110 => {
            let mut id = token();
            let index = if mode == 109 { 0 } else { 8 };
            id[index..index + 8].copy_from_slice(&argument.to_le_bytes());
            set_token(id);
            0
        }
        111 => {
            // Input/output overlap is legitimate: EL1 must copy the id first.
            let mut bytes = [0; 48];
            bytes[..16].copy_from_slice(&token());
            call(
                TELEPHONY_INTENT_STATUS,
                bytes.as_ptr() as u64,
                bytes.as_mut_ptr() as u64,
                48,
            )
        }
        114 => {
            // Unminted, nonzero token is well-formed, but never authority.
            set_token([0xf3; 16]);
            let bytes = wire(false);
            call(
                TELEPHONY_SUBMIT_INTENT,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                0,
            )
        }
        115 => {
            let mut bytes = [0; 32];
            bytes[..4].copy_from_slice(b"OGT\x02");
            bytes[4..20].copy_from_slice(&token());
            bytes[20..].copy_from_slice(b"\x02\x05\x0455501test");
            call(
                TELEPHONY_SUBMIT_INTENT,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                argument,
            )
        }
        116 => {
            for pointer in [0x4020_0000, u64::MAX - 3, (STACK_TOP - 4) as u64] {
                require(call(NOTIFICATION_COMMAND, pointer, 9, 0), EFAULT, 240);
            }
            let mut bytes = *b"OGNP\x01\x01\x01\x00\x01";
            require(
                call(NOTIFICATION_COMMAND, bytes.as_ptr() as u64, 8, 0),
                EFAULT,
                241,
            );
            bytes[0] = b'X';
            require(
                call(NOTIFICATION_COMMAND, bytes.as_ptr() as u64, 9, 0),
                EINVAL,
                242,
            );
            0
        }
        117 => {
            let bytes = *b"OGNP\x01\x01\x01\x00\x01";
            call(
                NOTIFICATION_COMMAND,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                argument,
            )
        }
        118 => {
            let mut bytes = [0; 27];
            bytes[..8].copy_from_slice(b"OGNP\x01\x02\x01\x00");
            bytes[8..16].copy_from_slice(&1u64.to_le_bytes());
            bytes[16] = 4;
            bytes[17] = 5;
            bytes[18..].copy_from_slice(b"Testhello");
            call(
                NOTIFICATION_COMMAND,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                argument,
            )
        }
        _ => EINVAL,
    }
}
