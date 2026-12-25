//! Bounded boot qualification of changing GPU frames, one persistent AS and
//! the existing exclusive display IRQ lease. No application/private pixels.
use super::display_update::Bus;
use core::sync::atomic::{AtomicBool, Ordering};
use gen_boot::Region;
use gen_graphics::submission::{FrameEvent, FrameQueue, ScanoutEvent};
use ogen_t40_port::{
    gpu::{
        arena::Memory,
        dma_image,
        live::Session,
        memory,
        power::Counter,
        stream_image::{self, Arena, Tables},
    },
    scanout::{
        stream::{Completion, Stream},
        update::{Error, ORIGINAL, Register, Registers, Topology},
    },
};

pub const ENABLED: bool = match option_env!("OGEN_T40_DISPLAY_STREAM") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V2"
} else {
    b"OGEN_NATIVE_DISPLAY_STREAM_DISABLED_V1"
};
const _: () = assert!(!ENABLED || (super::gpu_scanout::ENABLED && super::usb_diag::ENABLED));
const TARGET: u64 = 60;
static STARTED: AtomicBool = AtomicBool::new(false);
static SAFE: AtomicBool = AtomicBool::new(true);
static mut CLAIM: Option<Arena> = None;
pub fn status_safe() -> bool {
    !ENABLED || SAFE.load(Ordering::Acquire)
}
pub fn reserve(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
    framebuffer: Region,
) -> Result<(), &'static str> {
    if ENABLED {
        let claim = Arena::claim(owner, occupied, framebuffer)
            .map_err(|_| "GPU stream tables/framebuffer ownership")?;
        unsafe {
            CLAIM = Some(claim);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Stats {
    completed: u64,
    outputs: u64,
    flags: u64,
    minimum: u64,
    maximum: u64,
    jobs: u64,
    pixels: u64,
    render_minimum: u64,
    render_maximum: u64,
    roots: u64,
}
impl Stats {
    fn record(&self, error: u8, cleanup: u8, failed: (u32, u32)) {
        let passed = error == 0
            && cleanup == 0
            && self.flags == 31
            && self.completed == TARGET
            && self.outputs == 7
            && self.jobs == 180
            && self.pixels == 6_144_648
            && self.roots == 1;
        let code =
            (u32::from(error) << 24) | (u32::from(cleanup) << 16) | if passed { 3 } else { 0 };
        // Seven records: still within the existing 160-entry grouped report.
        super::trace::record(0x360, 2, u64::from(code));
        super::trace::record(0x361, self.completed, self.outputs | (self.flags << 32));
        super::trace::record(0x362, self.minimum, self.maximum);
        super::trace::record(0x363, u64::from(failed.0), u64::from(failed.1));
        super::trace::record(0x364, self.jobs, self.pixels);
        super::trace::record(0x365, self.render_minimum, self.render_maximum);
        super::trace::record(0x366, stream_image::BYTES as u64, self.roots);
    }
}
fn gpu_error(error: memory::Error) -> u8 {
    0x80 | error as u8
}
fn advance(
    stream: &mut Stream,
    bus: &mut Bus,
    frame: &mut dyn FnMut() -> Result<(u32, u64), u8>,
) -> Result<Completion, Error> {
    // Only this diagnostic waits. Both reusable owners advance a bounded step
    // per call and expose deadlines. No wait occurs with interrupts masked.
    for _ in 0..1_000_000 {
        if let Some(event) = stream.poll(bus, super::super::ticks())? {
            return Ok(event);
        }
        if stream.awaiting_frames() {
            let (raw, tick) = frame().map_err(|_| Error::Frame)?;
            if let Some(event) = stream.frame(bus, raw, tick)? {
                return Ok(event);
            }
        }
        super::feed();
        core::hint::spin_loop();
    }
    Err(Error::Timeout)
}

pub fn run(
    bus: &mut impl memory::Registers,
    clock: &mut impl Counter,
    image: &mut dma_image::Image<'_, impl Memory>,
    hz: u64,
) {
    core::hint::black_box(MODE);
    if !ENABLED {
        return;
    }
    let mut stats = Stats {
        minimum: u64::MAX,
        render_minimum: u64::MAX,
        ..Stats::default()
    };
    if STARTED.swap(true, Ordering::AcqRel) || !super::gpu_scanout::ready() {
        stats.record(Error::Ownership as u8, 0, (0, 0));
        return;
    }
    let claim = {
        let _guard = crate::scheduler::InterruptGuard::new();
        unsafe { core::ptr::replace(&raw mut CLAIM, None) }
    };
    let mut table_memory =
        super::gpu_memory::Ram::<{ stream_image::BASE }, { stream_image::WORDS }>;
    let mut pixels =
        super::gpu_memory::Ram::<{ stream_image::PIXEL_BASE }, { stream_image::PIXEL_WORDS }>;
    let Some(mut tables) = claim.and_then(|claim| Tables::prepare(claim, &mut table_memory).ok())
    else {
        stats.record(gpu_error(memory::Error::Memory), 0, (0, 0));
        return;
    };
    let mut gpu = Session::new(bus, clock, image, 1);
    SAFE.store(false, Ordering::Release);
    if let Err(error) = gpu.open(hz) {
        let failed = gpu.last_io();
        let cleanup = gpu.close().err().map_or(0, gpu_error);
        SAFE.store(gpu.safe_to_close(), Ordering::Release);
        stats.record(gpu_error(error), cleanup, failed);
        return;
    }
    stats.roots = 1;
    let ovl = super::scanout_observation::record();
    let path = super::display_path::record();
    let mut attempted = false;
    super::display_irq::run_with_stream(ovl, path, |ovl, path, frame| {
        attempted = true;
        let mut bus = Bus::default();
        let mut stream = None;
        let error = (|| {
            let topology = Topology::validate(
                ovl.ok_or(Error::Configuration as u8)?,
                path.ok_or(Error::Configuration as u8)?,
            )
            .map_err(|e| e as u8)?;
            let owner = stream.insert(Stream::new(topology, hz / 10, 1).map_err(|e| e as u8)?);
            owner
                .prime(&mut bus, super::super::ticks())
                .map_err(|e| e as u8)?;
            if !matches!(
                advance(owner, &mut bus, frame).map_err(|e| e as u8)?,
                Completion::Primed(_)
            ) {
                return Err(Error::Ownership as u8);
            }
            stats.flags |= 1;
            let mut queue = FrameQueue::new(1);
            for index in 0..TARGET {
                let writable = owner.writable_mask();
                let lease = queue
                    .reserve_in(owner.epoch(), writable & (1 << (index % 3)))
                    .map_err(|_| Error::Ownership as u8)?;
                let start = gpu.now();
                gpu.begin(lease, writable).map_err(gpu_error)?;
                queue.publish(lease).map_err(|_| Error::Ownership as u8)?;
                let mut rendered = false;
                for _ in 0..1_000_000 {
                    let now = gpu.now();
                    if gpu.poll_public(now).map_err(gpu_error)? {
                        rendered = true;
                        break;
                    }
                    super::feed();
                    core::hint::spin_loop();
                }
                if !rendered {
                    return Err(gpu_error(memory::Error::Timeout));
                }
                let elapsed = gpu
                    .now()
                    .checked_sub(start)
                    .ok_or(gpu_error(memory::Error::Clock))?;
                stats.render_minimum = stats.render_minimum.min(elapsed);
                stats.render_maximum = stats.render_maximum.max(elapsed);
                let published = gpu
                    .take_published()
                    .ok_or(gpu_error(memory::Error::Precondition))?;
                gpu.verify_commands().map_err(gpu_error)?;
                let full = !(3..TARGET - 3).contains(&index);
                if stream_image::inspect_pixels(
                    &mut pixels,
                    lease.output,
                    lease.token.sequence,
                    full,
                )
                .map_err(|_| gpu_error(memory::Error::Memory))?
                .is_some()
                    || tables
                        .inspect()
                        .map_err(|_| gpu_error(memory::Error::Memory))?
                        .is_some()
                {
                    return Err(gpu_error(memory::Error::Readback));
                }
                stats.jobs += 3;
                stats.pixels += if full { 1_024_000 } else { 12 };
                queue
                    .event(FrameEvent {
                        token: lease.token,
                        rendered: true,
                        scanout: ScanoutEvent::None,
                    })
                    .map_err(|_| Error::Ownership as u8)?;
                if queue.completed().is_some() {
                    return Err(Error::Ownership as u8);
                }
                owner
                    .submit_rendered(&mut bus, published, super::super::ticks())
                    .map_err(|e| e as u8)?;
                let Completion::Accepted {
                    lease: accepted,
                    receipt,
                } = advance(owner, &mut bus, frame).map_err(|e| e as u8)?
                else {
                    return Err(Error::Ownership as u8);
                };
                if accepted != lease || receipt.frames != 2 || receipt.idle_samples != 2 {
                    return Err(Error::Ownership as u8);
                }
                queue
                    .event(FrameEvent {
                        token: lease.token,
                        rendered: false,
                        scanout: ScanoutEvent::Accepted,
                    })
                    .map_err(|_| Error::Ownership as u8)?;
                if queue.completed() != Some(lease.token) {
                    return Err(Error::Ownership as u8);
                }
                stats.minimum = stats.minimum.min(receipt.elapsed_ticks);
                stats.maximum = stats.maximum.max(receipt.elapsed_ticks);
                stats.completed += 1;
                stats.outputs |= 1 << accepted.output;
                if index == TARGET / 2 - 1 {
                    queue.invalidate(1).map_err(|_| Error::Ownership as u8)?;
                    gpu.invalidate(1).map_err(gpu_error)?;
                    owner
                        .invalidate(&mut bus, 1, super::super::ticks())
                        .map_err(|e| e as u8)?;
                    if advance(owner, &mut bus, frame).map_err(|e| e as u8)? != Completion::Stopped
                    {
                        return Err(Error::Ownership as u8);
                    }
                    stats.flags |= 2;
                }
            }
            stats.flags |= 4;
            owner
                .stop(&mut bus, super::super::ticks())
                .map_err(|e| e as u8)?;
            if advance(owner, &mut bus, frame).map_err(|e| e as u8)? != Completion::Stopped {
                return Err(Error::Ownership as u8);
            }
            stats.flags |= 8;
            Ok::<(), u8>(())
        })()
        .err()
        .unwrap_or(0);
        let mut failed = if error & 0x80 != 0 {
            gpu.last_io()
        } else {
            (bus.last_register as u32, bus.last_value)
        };
        // Stop GPU writes BEFORE reusing either original display surface.
        // An uncertain job retains all memory/rails until the armed reset.
        let cleanup = gpu
            .close()
            .map_err(gpu_error)
            .and_then(|()| {
                if !gpu.safe_to_close() {
                    return Err(gpu_error(memory::Error::Precondition));
                }
                if let Some(owner) = &mut stream {
                    owner
                        .restore_original(&mut bus, super::super::ticks())
                        .map_err(|e| e as u8)?;
                    if !matches!(
                        advance(owner, &mut bus, frame).map_err(|e| e as u8)?,
                        Completion::Restored(_)
                    ) {
                        return Err(Error::Ownership as u8);
                    }
                }
                if [
                    bus.read(Register::Layer0).map_err(|e| e as u8)?,
                    bus.read(Register::Layer3).map_err(|e| e as u8)?,
                ] != ORIGINAL
                    || bus.read(Register::DisplayEnable).map_err(|e| e as u8)? != 1
                {
                    return Err(Error::Readback as u8);
                }
                Ok(())
            })
            .err()
            .unwrap_or(0);
        if cleanup == 0 {
            stats.flags |= 16;
            SAFE.store(true, Ordering::Release);
        } else {
            failed = if cleanup & 0x80 != 0 {
                gpu.last_io()
            } else {
                (bus.last_register as u32, bus.last_value)
            };
            // Best effort display stop never authorizes memory reuse.
            if let Some(owner) = &mut stream
                && owner.stop(&mut bus, super::super::ticks()).is_ok()
            {
                let _ = advance(owner, &mut bus, frame);
            }
        }
        stats.record(error, cleanup, failed);
    });
    if !attempted {
        let failed = gpu.last_io();
        let cleanup = gpu.close().err().map_or(0, gpu_error);
        SAFE.store(gpu.safe_to_close(), Ordering::Release);
        stats.record(Error::Ownership as u8, cleanup, failed);
    }
}
