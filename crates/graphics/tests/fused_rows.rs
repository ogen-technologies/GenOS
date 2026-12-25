use gen_graphics::cpu::{Kernel, Portable, blend, material_span, mix_surface_span};

struct Prefix(usize);
impl Kernel for Prefix {
    fn mix_surface(&self, pixels: &mut [u32], a: &[u32], b: &[u32], mix: u8, alpha: u8) -> usize {
        if self.0 > pixels.len() {
            return self.0;
        }
        for ((p, a), b) in pixels[..self.0].iter_mut().zip(a).zip(b) {
            *p = blend(*p, blend(*a, *b, mix), alpha);
        }
        self.0
    }
}

#[test]
fn fused_rows_match_both_rounding_stages_for_every_weight_and_opacity() {
    let a: Vec<_> = (0..65u32).map(|p| p.wrapping_mul(0x9abcdef1)).collect();
    let b: Vec<_> = a.iter().copied().rev().collect();
    for kernel in [&Portable as &dyn Kernel, &Prefix(3), &Prefix(usize::MAX)] {
        for mix in 0..=255 {
            for alpha in 0..=255 {
                let mut out = [0xbadc0ffe; 67];
                mix_surface_span(kernel, &mut out[1..66], &a, &b, mix, alpha);
                for (i, (&a, &b)) in a.iter().zip(&b).enumerate() {
                    assert_eq!(
                        out[i + 1],
                        blend(0xbadc0ffe, blend(a, b, mix), alpha),
                        "mix={mix}, alpha={alpha}, i={i}"
                    );
                }
                assert_eq!(out[0], 0xbadc0ffe);
                assert_eq!(out[66], 0xbadc0ffe);
            }
        }
    }
}

#[test]
fn incomplete_sources_are_rejected_before_endpoint_or_kernel_dispatch() {
    let source = [0x12345678; 65];
    for (a, b) in [(&source[..64], &source[..]), (&source[..], &source[..64])] {
        for mix in [0, 1, 91, 254, 255] {
            for alpha in [0, 1, 91, 254, 255] {
                let mut out = [0xbadc0ffe; 65];
                mix_surface_span(&Prefix(3), &mut out, a, b, mix, alpha);
                assert_eq!(out, [0xbadc0ffe; 65]);
            }
        }
    }
    mix_surface_span(&Portable, &mut [], &[], &[], 37, 117);
}

#[test]
fn optical_transmission_rows_preserve_each_rounding_stage_and_guard() {
    let sharp: Vec<_> = (0..33u32).map(|i| i.wrapping_mul(0xa123f43d)).collect();
    let filtered: Vec<_> = sharp.iter().copied().rev().collect();
    for roughness in [0, 1, 24, 96, 160, 254, 255] {
        for tint_alpha in [0, 1, 32, 56, 80, 254, 255] {
            for alpha in [0, 1, 117, 254, 255] {
                let mut pixels = [0x89abcdef; 35];
                material_span(
                    &Portable,
                    &mut pixels[1..34],
                    &sharp,
                    &filtered,
                    roughness,
                    0x24313a,
                    tint_alpha,
                    alpha,
                );
                for (i, (&a, &b)) in sharp.iter().zip(&filtered).enumerate() {
                    assert_eq!(
                        pixels[i + 1],
                        blend(
                            0x89abcdef,
                            blend(blend(a, b, roughness), 0x24313a, tint_alpha),
                            alpha
                        )
                    );
                }
                assert_eq!(pixels[0], 0x89abcdef);
                assert_eq!(pixels[34], 0x89abcdef);
            }
        }
    }
    for (a, b) in [(&sharp[..32], &filtered[..]), (&sharp[..], &filtered[..32])] {
        let mut pixels = [0x89abcdef; 33];
        material_span(&Portable, &mut pixels, a, b, 0, 0, 255, 255);
        assert_eq!(pixels, [0x89abcdef; 33]);
    }
}
