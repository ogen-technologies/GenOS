//! Exact CPU materials, isolated from models and I/O. Host costs, never FPS.
use gen_graphics::glass::Glass;
use gen_ui::{Backdrop, Canvas, Font, HEIGHT, PIXELS, Rect, WIDTH, effects};
use std::{env, fs, hint::black_box, time::Instant};

fn main() {
    let output = env::args().nth(1).expect("material_cost OUTPUT.json");
    let source: Vec<_> = (0..PIXELS as u32)
        .map(|i| i.wrapping_mul(0x1234567) & 0xffffff)
        .collect();
    let mut pixels = vec![0; PIXELS];
    let mut small = vec![0; effects::SMALL_PIXELS];
    let mut scratch = small.clone();
    let mut geometry = vec![0; gen_ui::OPTICAL_CACHE_WORDS];
    let optical = gen_ui::OpticalCache::new(&mut geometry).unwrap();
    let mut results = Vec::new();
    for scenario in [
        "blur",
        "soft_blur",
        "balanced_blur",
        "glass",
        "glass_dynamic",
        "shadow",
        "surface",
        "surface_fade",
        "cards",
        "text",
        "rings",
        "strokes",
        "halos",
        "continuity-controls-cluster-v1",
    ] {
        let mut times = Vec::new();
        for iteration in 0..220 {
            pixels.copy_from_slice(&source);
            let start = Instant::now();
            match scenario {
                "blur" => effects::blur(&source, &mut pixels, &mut small, &mut scratch),
                "soft_blur" => effects::soft_blur(&source, &mut pixels, &mut small, &mut scratch),
                "balanced_blur" => {
                    effects::balanced_blur(&source, &mut pixels, &mut small, &mut scratch)
                }
                _ => {
                    let mut c = Canvas::new(&mut pixels, WIDTH, HEIGHT)
                        .unwrap()
                        .with_optical_cache(&optical);
                    match scenario {
                        "glass" | "glass_dynamic" => {
                            for y in 0..8 {
                                for x in 0..5 {
                                    let r = Rect::new(8 + x * 94, 8 + y * 94, 80, 80);
                                    c.optical_glass(
                                        r,
                                        Backdrop::Pixels(&source),
                                        r,
                                        40,
                                        Glass::new(
                                            if scenario == "glass_dynamic" {
                                                (35 + x + y * 5) as u8
                                            } else {
                                                75
                                            },
                                            0x152337,
                                            60,
                                        ),
                                    );
                                }
                            }
                        }
                        "shadow" => {
                            for x in [-130, 80, 360] {
                                c.shadow(Rect::new(x, 180, 304, 506), 28, 14, 48);
                            }
                        }
                        "surface" | "surface_fade" => {
                            if scenario == "surface_fade" {
                                c.opacity = 173;
                            }
                            for x in [-180, 80, 390] {
                                c.surface(
                                    Rect::new(x, 180, 305, 508),
                                    Backdrop::Pixels(&source),
                                    Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
                                    28,
                                );
                            }
                        }
                        "cards" => {
                            for x in [-180, 80, 390] {
                                c.surface(
                                    Rect::new(x, 180, 297, 495),
                                    Backdrop::Pixels(&source),
                                    Rect::new(0, 0, 304, 506),
                                    28,
                                );
                            }
                        }
                        "continuity-controls-cluster-v1" => {
                            // Fixed micro-workload for the new 4 × 3 grid.
                            // Primitive identity remains separate from full UI cost.
                            for row in 0..3 {
                                for column in 0..4 {
                                    let r = Rect::new(40 + column * 110, 240 + row * 108, 68, 68);
                                    c.optical_glass(
                                        r,
                                        Backdrop::Pixels(&source),
                                        r,
                                        34,
                                        Glass::new(75, 0x152337, 60),
                                    );
                                }
                            }
                            let battery = Rect::new(156, 190, 168, 18);
                            c.optical_glass(
                                battery,
                                Backdrop::Pixels(&source),
                                battery,
                                9,
                                Glass::new(75, 0x152337, 60),
                            );
                        }
                        "text" => {
                            for y in (24..HEIGHT as i32 - 24).step_by(36) {
                                c.text(
                                    18,
                                    y,
                                    "OGEN — Paramètres, confidentialité",
                                    Font::Body,
                                    0xffffff,
                                );
                            }
                        }
                        "rings" | "strokes" | "halos" => {
                            for y in 0..8 {
                                for x in 0..5 {
                                    let (cx, cy) = (48 + x * 94, 48 + y * 94);
                                    match scenario {
                                        "rings" => c.stroke_circle(
                                            cx * 256 + 43,
                                            cy * 256 + 79,
                                            32 * 256 + 29,
                                            510,
                                            0xabcdef,
                                            229,
                                        ),
                                        "strokes" => {
                                            c.stroke_line(
                                                ((cx - 33) * 256 + 43, (cy - 29) * 256 + 79),
                                                ((cx + 32) * 256 + 11, (cy + 31) * 256 + 53),
                                                510,
                                                0xabcdef,
                                                229,
                                            );
                                            c.stroke_line(
                                                ((cx + 31) * 256, (cy - 27) * 256),
                                                ((cx - 30) * 256, (cy + 32) * 256),
                                                711,
                                                0xffffff,
                                                119,
                                            );
                                        }
                                        "halos" => c.halo((cx, cy), 30, 12, 0x459baf, 58),
                                        _ => unreachable!(),
                                    }
                                }
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
            let elapsed = start.elapsed().as_nanos() as u64;
            black_box(&pixels);
            if iteration >= 20 {
                times.push(elapsed);
            }
        }
        let checksum = pixels.iter().fold(0xcbf29ce484222325u64, |hash, p| {
            (hash ^ u64::from(*p)).wrapping_mul(0x100000001b3)
        });
        times.sort_unstable();
        let trace = if scenario.starts_with("continuity-") {
            "continuity-v1"
        } else {
            "material-primitives-v1"
        };
        results.push(format!("{{\"scenario\":\"{scenario}\",\"trace_contract\":\"{trace}\",\"mean_ns\":{},\"p50_ns\":{},\"p95_ns\":{},\"p99_ns\":{},\"max_ns\":{},\"pixel_checksum\":{checksum}}}", times.iter().sum::<u64>() / times.len() as u64, times[times.len()/2],times[times.len()*95/100],times[times.len()*99/100],times[times.len()-1]));
    }
    fs::write(output, format!("{{\"schema\":1,\"kind\":\"host-cpu-material-cost\",\"hardware_measured\":false,\"warmup\":20,\"samples\":200,\"results\":[{}]}}\n", results.join(","))).unwrap();
}
