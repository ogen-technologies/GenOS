//! Equivalent mixed batches and cold/warm real UI gestures, public fixtures
//! only. Reuses the pixel probe's scratch; no per-frame pixel allocation.
use super::*;

#[path = "cases.rs"]
mod cases;

pub(super) fn run(
    gpu: &mut Compositor,
    commands: &mut [Command],
    expected: &mut [u32; 512],
    actual: &mut [u32; 512],
    points: &mut [[u32; 2]; 512],
    deadline: u64,
    public: &mut PublicUi<'_>,
) -> Result<u16, Error> {
    let mut index = 18;
    record(0x538, 1, 8);
    let mut geometry_count = 0;
    for variant in 0..8 {
        ready(gpu, deadline)?;
        let mut frame = SceneFrame::new(commands, 1);
        let retained = (2..=5).contains(&variant);
        let translate = if variant == 5 { 20 } else { 0 };
        if !matches!(variant, 3..=5) {
            frame.push(Command::Begin {
                target: if retained {
                    ImageId(9)
                } else {
                    ImageId::OUTPUT
                },
                clear: if retained { 0 } else { 0xff000000 | BACKGROUND },
            });
            cases::mixed(&mut frame, !matches!(variant, 0 | 6), variant >= 6);
        }
        if retained {
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0xff000000 | BACKGROUND,
            });
            layer(&mut frame, translate, variant >= 4);
        }
        cases::points(points, translate);
        let token = sample(gpu, &frame, points, actual, deadline)?;
        if variant <= 1 {
            let batches: &[usize] = if variant == 0 {
                &[0, 1]
            } else {
                &[0, 1, 2, 3, 254, 255]
            };
            for &batch in batches {
                let values = gpu.device_mut().sample_public_geometry(token, batch)?;
                let tag = 0x540 + geometry_count * 5;
                let packed = |a: u32, b: u32| u64::from(a) | u64::from(b) << 32;
                record(
                    tag,
                    (u64::from(index) << 32) | batch as u64,
                    packed(values[0], values[1]),
                );
                for n in 0..3 {
                    let at = 2 + n * 4;
                    record(
                        tag + 1 + n as u16,
                        packed(values[at], values[at + 1]),
                        packed(values[at + 2], values[at + 3]),
                    );
                }
                record(tag + 4, packed(values[14], values[15]), 0);
                geometry_count += 1;
            }
        }
        if variant == 1 {
            for (n, pixels) in actual[..16].chunks_exact(4).enumerate() {
                record(
                    0x570 + n as u16,
                    u64::from(pixels[0]) | u64::from(pixels[1]) << 32,
                    u64::from(pixels[2]) | u64::from(pixels[3]) << 32,
                );
            }
        }
        if matches!(variant, 0 | 6) {
            let mut foreground = 0;
            for n in 0..128 {
                let color = cases::color(n, variant >= 6);
                // An independent known-color point in every cell rejects a
                // partial grouped reference before the equivalence comparison.
                if actual[n * 4] & 0xffffff != color {
                    return Err(Error::Invalid);
                }
                foreground += actual[n * 4 + 1..n * 4 + 4]
                    .iter()
                    .filter(|p| (**p & 0xffffff) != color)
                    .count();
            }
            record(0x533 + u16::from(variant == 6), foreground as u64, 384);
            if foreground < 32 {
                return Err(Error::Invalid);
            }
            expected.copy_from_slice(actual);
        }
        result(index, expected, actual)?;
        index += 1;
    }

    record(0x539, u64::from(geometry_count), 0);

    public.ui.session_opened(0);
    // Dense points across the public foreground, not just background corners.
    for (n, point) in points.iter_mut().enumerate() {
        *point = [32 + (n % 32) as u32 * 23, 100 + (n / 32) as u32 * 68];
    }
    for gesture in 0..4 {
        let at = cases::gesture(public.ui, public.shell, gesture);
        for warm in [false, true] {
            ready(gpu, deadline)?;
            if !warm {
                public.renderer.invalidate();
            }
            let mut frame = SceneFrame::new(commands, 1);
            public
                .renderer
                .render(&mut frame, public.ui, public.shell, at, 4);
            sample(gpu, &frame, points, actual, deadline)?;
            if !warm {
                expected.copy_from_slice(actual);
            }
            result(index, expected, actual)?;
            index += 1;
        }
    }
    // Keep the same vertices, batch counts and links, but remove all fragment
    // input/texture/coverage dependencies. Independent magenta and untouched
    // gap samples distinguish missing primitives from fragment processing.
    ready(gpu, deadline)?;
    gpu.device_mut().set_public_flat_fragment(true)?;
    record(0x5b0, 1, 2);
    for interleaved in [false, true] {
        ready(gpu, deadline)?;
        let mut frame = SceneFrame::new(commands, 1);
        frame.push(Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0xff000000 | BACKGROUND,
        });
        cases::mixed(&mut frame, interleaved, false);
        cases::flat_points(points, expected);
        sample(gpu, &frame, points, actual, deadline)?;
        result(index, expected, actual)?;
        index += 1;
    }
    record(0x5b1, 2, 0);

    // A matched 2x2 comparison: baseline above, tiler cache invalidation,
    // late fragment tests without forward-pixel kill, and both. Preserve the
    // exact scene, primitive counts, painter order and independent RGB oracle.
    use ogen_t40_port::gpu::scene::packets::PublicChain;
    record(0x620, 1, 3);
    for (mode_index, mode) in [
        PublicChain::InvalidateTiler,
        PublicChain::LateFragments,
        PublicChain::InvalidateLateFragments,
    ]
    .into_iter()
    .enumerate()
    {
        ready(gpu, deadline)?;
        gpu.device_mut().set_public_chain(mode)?;
        record(
            0x622 + mode_index as u16,
            mode_index as u64 + 1,
            u64::from(index),
        );
        for flat in [true, false] {
            ready(gpu, deadline)?;
            gpu.device_mut().set_public_flat_fragment(flat)?;
            for interleaved in [false, true] {
                ready(gpu, deadline)?;
                let mut frame = SceneFrame::new(commands, 1);
                frame.push(Command::Begin {
                    target: ImageId::OUTPUT,
                    clear: 0xff000000 | BACKGROUND,
                });
                cases::mixed(&mut frame, interleaved, false);
                if flat {
                    cases::flat_points(points, expected);
                } else {
                    cases::points(points, 0);
                }
                sample(gpu, &frame, points, actual, deadline)?;
                if !flat && !interleaved {
                    let mut foreground = 0;
                    for n in 0..128 {
                        let color = cases::color(n, false);
                        if actual[n * 4] & 0xffffff != color {
                            return Err(Error::Invalid);
                        }
                        foreground += actual[n * 4 + 1..n * 4 + 4]
                            .iter()
                            .filter(|p| (**p & 0xffffff) != color)
                            .count();
                    }
                    record(0x625 + mode_index as u16, foreground as u64, 384);
                    if foreground < 32 {
                        return Err(Error::Invalid);
                    }
                    expected.copy_from_slice(actual);
                }
                result(index, expected, actual)?;
                index += 1;
            }
        }
    }
    record(0x621, 3, 0);
    gpu.device_mut().set_public_chain(PublicChain::Baseline)?;
    gpu.device_mut().set_public_flat_fragment(false)?;
    Ok(index)
}
