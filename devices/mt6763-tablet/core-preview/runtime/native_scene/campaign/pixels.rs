//! Public direct/retained/cropped pixel comparisons through the real native
//! compositor. Cold lab path only: no input, account, credential or volume.
use super::{Compositor, Error, presented, ready};
use gen_graphics::{Command, GraphicsBackend, ImageId, Rect, SceneFrame};
use gen_ui::{Canvas, typography::Font};
use ogen_device_lab_agent::pixels::compare;
mod dynamic;

pub const CASES: u64 = 48;
const BACKGROUND: u32 = 0x102030;

/// Borrow the campaign's sole UI owners. A duplicate Shell/UiState in this
/// inlined boot path exceeds the guarded stack during Shell construction.
pub(super) struct PublicUi<'a> {
    pub shell: &'a gen_shell::Shell,
    pub ui: &'a mut gen_ui::UiState,
    pub renderer: &'a mut gen_ui::gpu_scene::SceneRenderer,
}
const COLORS: [u32; 8] = [
    0xe04020, 0x20d050, 0x3050e0, 0xd0c030, 0xc030c0, 0x30c0d0, 0xf0f0f0, 0x804020,
];

fn record(tag: u16, a: u64, b: u64) {
    super::super::super::trace::record(u32::from(tag), a, b);
}

fn sample(
    gpu: &mut Compositor,
    frame: &SceneFrame<'_>,
    points: &[[u32; 2]],
    out: &mut [u32],
    deadline: u64,
) -> Result<gen_graphics::FrameToken, Error> {
    let token = gpu.submit(frame)?;
    presented(gpu, token, deadline)?;
    gpu.device_mut().sample_public(token, points, out)?;
    Ok(token)
}

fn result(index: u16, expected: &[u32], actual: &[u32]) -> Result<(), Error> {
    let difference = compare(expected, actual, 1).ok_or(Error::Invalid)?;
    let first = difference.first_mismatch.map(usize::from);
    record(
        0x500 + index,
        (u64::from(difference.mismatches) << 32) | u64::from(difference.samples),
        (u64::from(difference.maximum_channel_error) << 56)
            | (first.map_or(0xffff, |i| i as u64) << 32)
            | u64::from(first.map_or(0, |i| actual[i] & 0xffffff)),
    );
    // A pixel failure is evidence, not a reason to skip the other independent
    // comparisons or to lose the normal cleanup/report of this one boot.
    Ok(())
}

fn layer(frame: &mut SceneFrame<'_>, translate: i32, crops: bool) {
    let mut canvas = Canvas::recording(frame, gen_ui::WIDTH, gen_ui::HEIGHT).unwrap();
    if crops {
        for row in 0..4 {
            for col in 0..4 {
                let source = Rect::new(col * 120, row * 200, 120, 200);
                canvas.layer_region(
                    Rect::new(source.x + translate, source.y, source.w, source.h),
                    ImageId(9),
                    source,
                );
            }
        }
    } else {
        canvas.layer_region(
            Rect::new(translate, 0, 480, 800),
            ImageId(9),
            Rect::new(0, 0, 480, 800),
        );
    }
}

pub(super) fn run(
    gpu: &mut Compositor,
    commands: &mut [Command],
    deadline: u64,
    public: &mut PublicUi<'_>,
) -> Result<(), Error> {
    core::hint::black_box(b"OGEN_PUBLIC_SCENE_PIXEL_READBACK_V1");
    record(0x530, 6, CASES);
    let mut expected = [0u32; 512];
    let mut actual = [0u32; 512];
    let mut points = [[0u32; 2]; 512];
    let mut index = 0;
    // Probe the first and last instance, not just instance zero. Native extent
    // is 800x1280 with the shared 768x1280 viewport centered at x=16.
    for count in [1, 2, 17, 256] {
        for variant in 0..3 {
            ready(gpu, deadline)?;
            let translated = if variant == 2 { 20 } else { 0 };
            let mut frame = SceneFrame::new(commands, 1);
            if variant != 2 {
                frame.push(Command::Begin {
                    target: if variant == 0 {
                        ImageId::OUTPUT
                    } else {
                        ImageId(9)
                    },
                    clear: if variant == 0 {
                        0xff000000 | BACKGROUND
                    } else {
                        0
                    },
                });
                let mut canvas = Canvas::recording(&mut frame, 480, 800).unwrap();
                for n in 0..count {
                    canvas.rect(
                        20 + (n % 16) * 24,
                        100 + (n / 16) * 24,
                        16,
                        16,
                        COLORS[n as usize % COLORS.len()],
                    );
                }
            }
            if variant != 0 {
                frame.push(Command::Begin {
                    target: ImageId::OUTPUT,
                    clear: 0xff000000 | BACKGROUND,
                });
                layer(&mut frame, translated, variant == 2);
            }
            for n in 0..256 {
                let x = 28 + (n % 16) * 24 + translated as usize;
                let y = 108 + (n / 16) * 24;
                points[n] = [(16 + x * 8 / 5) as u32, (y * 8 / 5) as u32];
                expected[n] = if n < count as usize {
                    COLORS[n % COLORS.len()]
                } else {
                    BACKGROUND
                };
            }
            sample(gpu, &frame, &points[..256], &mut actual[..256], deadline)?;
            result(index, &expected[..256], &actual[..256])?;
            index += 1;
        }
    }
    // Dense public glyphs exercise the sparse atlas and transparent foreground,
    // including a source update at the same retained image address.
    for variant in 0..4 {
        ready(gpu, deadline)?;
        let mut frame = SceneFrame::new(commands, 1);
        if variant < 2 {
            frame.push(Command::Begin {
                target: if variant == 0 {
                    ImageId::OUTPUT
                } else {
                    ImageId(9)
                },
                clear: if variant == 0 {
                    0xff000000 | BACKGROUND
                } else {
                    0
                },
            });
            let mut canvas = Canvas::recording(&mut frame, 480, 800).unwrap();
            for row in 0..8 {
                canvas.text(
                    20,
                    40 + row * 48,
                    "OGEN ABCDE 0123456789",
                    Font::Title,
                    0xffffff,
                );
            }
        }
        let translate = if variant == 3 { 20 } else { 0 };
        if variant != 0 {
            frame.push(Command::Begin {
                target: ImageId::OUTPUT,
                clear: 0xff000000 | BACKGROUND,
            });
            layer(&mut frame, translate, variant >= 2);
        }
        for (n, point) in points.iter_mut().enumerate() {
            // Dense cross-section through eight separate text rows. A direct
            // reference with no foreground is refused below.
            *point = [
                48 + (n % 64) as u32 * 7 + translate as u32 * 8 / 5,
                82 + (n / 64) as u32 * 77,
            ];
        }
        sample(gpu, &frame, &points, &mut actual, deadline)?;
        if variant == 0 {
            let foreground = actual
                .iter()
                .filter(|p| (**p & 0xffffff) != BACKGROUND)
                .count();
            record(0x532, foreground as u64, 512);
            if foreground < 32 {
                return Err(Error::Invalid);
            }
            expected.copy_from_slice(&actual);
        }
        result(index, &expected, &actual)?;
        index += 1;
    }
    // Same retained text and identical full-screen geometry, now warm. This
    // separates interpolation/crop differences from a cold source dependency.
    for translate in [0, 20] {
        ready(gpu, deadline)?;
        let mut frame = SceneFrame::new(commands, 1);
        frame.push(Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0xff000000 | BACKGROUND,
        });
        layer(&mut frame, translate, false);
        for (n, point) in points.iter_mut().enumerate() {
            *point = [
                48 + (n % 64) as u32 * 7 + translate as u32 * 8 / 5,
                82 + (n / 64) as u32 * 77,
            ];
        }
        sample(gpu, &frame, &points, &mut actual, deadline)?;
        result(index, &expected, &actual)?;
        index += 1;
    }
    index = dynamic::run(
        gpu,
        commands,
        &mut expected,
        &mut actual,
        &mut points,
        deadline,
        public,
    )?;
    record(0x531, u64::from(index), 0);
    expected.fill(0);
    actual.fill(0);
    Ok(())
}
