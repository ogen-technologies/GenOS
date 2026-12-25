//! Reproducible host-only workload. No hardware, filesystem reads or allocations
//! inside the measured raster calls. Pixel fingerprints are computed afterwards.
use gen_vector::{
    compiler::compile,
    encode,
    raster::{self, Options, Scratch},
    resource::Resource,
};
use std::{hint::black_box, time::Instant};

const CASES: &[(&str, &str)] = &[
    (
        "solid",
        include_str!("../../ui/assets/icons/system/power.svg"),
    ),
    ("geometry", include_str!("../tests/fixtures/geometry.svg")),
    ("linear_clip", include_str!("../tests/fixtures/paint.svg")),
    ("radial", include_str!("../tests/fixtures/radial.svg")),
    (
        "motion",
        include_str!("../../../user/counter/icons/activity.svg"),
    ),
];

fn main() {
    let path = std::env::args().nth(1).expect("output JSON path");
    let mut records = Vec::new();
    for &(name, source) in CASES {
        let resource = Resource::load(&encode(&compile(source).unwrap()).unwrap()).unwrap();
        for size in [32, 64, 128] {
            for state in ["cold", "warm", "changing"] {
                let mut scratch = Scratch::default();
                let mut pixels = vec![0; size * size];
                let mut samples = Vec::new();
                let mut hashes = Vec::new();
                let mut edges = 0u64;
                let mut covered = 0u64;
                for frame in 0..24 {
                    if state == "cold" {
                        scratch.clear_pixels();
                    }
                    let options = Options {
                        time_ms: if state == "changing" { frame * 83 } else { 437 },
                        current_color: 0x8de7d6ff,
                        reduced_motion: false,
                    };
                    let start = Instant::now();
                    for row in (0..size).step_by(4) {
                        let s = raster::render_resource_rows(
                            &resource,
                            size,
                            size,
                            &mut pixels,
                            &mut scratch,
                            options,
                            row..(row + 4).min(size),
                        )
                        .unwrap();
                        edges += u64::from(s.edges);
                        covered += u64::from(s.covered_pixels);
                    }
                    samples.push(start.elapsed().as_nanos() as u64);
                    black_box(&pixels);
                    // Diagnostic fingerprint, not an authenticity claim.
                    let mut hash = 0xcbf29ce484222325u64;
                    for p in &pixels {
                        for byte in p.to_be_bytes() {
                            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                        }
                    }
                    hashes.push(format!("\"{hash:016x}\""));
                }
                samples.sort_unstable();
                records.push(format!("{{\"case\":\"{name}\",\"size\":{size},\"state\":\"{state}\",\"samples_ns\":{samples:?},\"edges_prepared\":{edges},\"covered_pixels\":{covered},\"pixels\":[{}]}}", hashes.join(",")));
            }
        }
    }
    std::fs::write(
        path,
        format!(
            "{{\"schema\":1,\"frame_count\":24,\"band_rows\":4,\"scratch_bytes\":{},\"records\":[{}]}}\n",
            raster::SCRATCH_BYTES,
            records.join(",")
        ),
    )
    .unwrap();
}
