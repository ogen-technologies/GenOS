//! QEMU-only protocol exercise. The exact disposable marker and build feature
//! are mandatory; this entry point is never a physical-device admission.
use super::{Block, VolumePolicy, with_controller};
use core::fmt::Write;
use gen_hal::{
    InputEvent, TouchPhase,
    services::{BlockDevice, DeviceError},
};
pub fn run(policy: VolumePolicy) -> Result<(), &'static str> {
    if policy.identity != [0x55; 16]
        || policy.sectors != 131072
        || policy.root_port != 1
        || policy.route != 0
        || policy.vendor != 0x46f4
        || policy.product != 1
    {
        return Err("USB fixture policy is not disposable");
    }
    let mut wrong = policy;
    wrong.identity = [0x44; 16];
    if Block::init(wrong).is_ok() {
        return Err("USB fixture identity bypass");
    }
    let mut block = Block::init(policy).map_err(|_| "USB fixture dedicated volume admission")?;
    if block.sector_count() != policy.sectors - 1 {
        return Err("USB fixture volume offset");
    }
    let mut out = [0u8; 512];
    let mut input = [0u8; 512];
    if block.write_sector(block.sector_count(), &out) != Err(DeviceError::Bounds) {
        return Err("USB fixture last-sector write bounds");
    }
    if block.read_sector(u64::MAX, &mut out) != Err(DeviceError::Bounds) {
        return Err("USB fixture overflowing read bounds");
    }
    let start = crate::timer::microseconds();
    // Both bulk producer rings and the consumer event ring cross their cycle
    // boundaries. These are deliberately repeated IOs, not a throughput claim.
    for round in 0..130u16 {
        for (i, b) in input.iter_mut().enumerate() {
            *b = (i as u8)
                .wrapping_add(round as u8)
                .rotate_left((round % 8) as u32)
        }
        block
            .write_sector(0, &input)
            .map_err(|_| "USB fixture WRITE10")?;
        block
            .read_sector(0, &mut out)
            .map_err(|_| "USB fixture READ10")?;
        if input != out {
            return Err("USB fixture round-trip data mismatch");
        }
    }
    block
        .flush()
        .map_err(|_| "USB fixture SYNCHRONIZE_CACHE10")?;
    let mut batch = [0u8; 16384];
    for (i, b) in batch.iter_mut().enumerate() {
        *b = (i % 251) as u8
    }
    block
        .write_sectors(1, &batch)
        .map_err(|_| "USB fixture batched WRITE10")?;
    block.flush().map_err(|_| "USB fixture batched flush")?;
    batch.fill(0);
    block
        .read_sectors(1, &mut batch)
        .map_err(|_| "USB fixture batched READ10")?;
    if batch.iter().enumerate().any(|(i, &b)| b != (i % 251) as u8) {
        return Err("USB fixture batch mismatch");
    }
    let last = block.sector_count() - 1;
    input.fill(0xa7);
    block
        .write_sector(last, &input)
        .map_err(|_| "USB fixture last WRITE10")?;
    block.flush().map_err(|_| "USB fixture last flush")?;
    block
        .read_sector(last, &mut out)
        .map_err(|_| "USB fixture last READ10")?;
    if out != input {
        return Err("USB fixture last-sector mismatch");
    }
    let elapsed = crate::timer::microseconds().saturating_sub(start);
    let _ = writeln!(
        crate::console::Console,
        "USB SELFTEST: BOT read/write/flush/bounds/identity/ringwrap PASS io_us={elapsed}"
    );
    input.fill(0);
    out.fill(0);
    batch.fill(0);
    drop(block);
    exercise_hid_and_detach(policy)?;
    let _ = writeln!(crate::console::Console, "USB SELFTEST: complete PASS");
    Ok(())
}

fn exercise_hid_and_detach(policy: VolumePolicy) -> Result<(), &'static str> {
    let mut block =
        Block::init(policy).map_err(|_| "USB fixture healthy block owner could not reopen")?;
    let _ = writeln!(
        crate::console::Console,
        "USB SELFTEST: waiting-HID keyboard-and-held-mouse"
    );
    let start = crate::timer::microseconds();
    let mut key = false;
    let mut down = false;
    while !key || !down {
        if let Some(sample) = with_controller(|c| c.take_input()).flatten() {
            match sample.event {
                InputEvent::KeyPress(_) => key = true,
                InputEvent::Touch {
                    phase: TouchPhase::Down,
                    ..
                } => down = true,
                _ => {}
            }
        }
        if crate::timer::microseconds().saturating_sub(start) > 30_000_000 {
            return Err("USB fixture HID input deadline");
        }
        core::hint::spin_loop();
    }
    let _ = writeln!(
        crate::console::Console,
        "USB SELFTEST: boot-HID keyboard/mouse/hub PASS"
    );
    let _ = writeln!(crate::console::Console, "USB SELFTEST: waiting-disconnect");
    let start = crate::timer::microseconds();
    let mut cancelled = false;
    loop {
        let (online, event) = with_controller(|c| {
            let input = c.take_input();
            (c.online, input)
        })
        .ok_or("USB fixture owner missing")?;
        if event.is_some_and(|e| {
            matches!(
                e.event,
                InputEvent::Touch {
                    phase: TouchPhase::Cancel,
                    ..
                }
            )
        }) {
            cancelled = true
        }
        if !online && cancelled {
            break;
        }
        if crate::timer::microseconds().saturating_sub(start) > 30_000_000 {
            return Err("USB fixture disconnect/cancellation deadline");
        }
        core::hint::spin_loop();
    }
    let mut bytes = [0u8; 512];
    if block.read_sector(0, &mut bytes).is_ok()
        || block.write_sector(0, &bytes).is_ok()
        || block.flush().is_ok()
    {
        return Err("USB fixture IO survived a disconnect");
    }
    if !super::retire() || !with_controller(|c| c.quarantined).unwrap_or(false) {
        return Err("USB fixture DMA halt was not observed");
    }
    let _ = writeln!(
        crate::console::Console,
        "USB SELFTEST: disconnect/cancel/DMA-retirement PASS"
    );
    Ok(())
}
