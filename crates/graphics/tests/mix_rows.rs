use gen_graphics::cpu::{Kernel, Portable, blend, mix_span};

#[test]
fn rgb_bilinear_preserves_both_roundings_for_every_pair_of_fractions() {
    let mut seed = 0x91abcdefu32;
    for _ in 0..12 {
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let [a, b, c, d] = [next(), next(), next(), next()];
        for x in 0..=255 {
            for y in 0..=255 {
                assert_eq!(
                    gen_graphics::cpu::bilinear_rgb(a, b, c, d, x, y),
                    blend(blend(a, b, x), blend(c, d, x), y) & 0xffffff,
                    "x={x} y={y}"
                );
            }
        }
    }
}

struct InvalidPrefix;
impl Kernel for InvalidPrefix {
    fn wallpaper(&self, _: &mut [u32], _: &[u32], _: &[u32], _: u8, _: u8) -> usize {
        usize::MAX
    }
}
#[test]
fn row_interpolation_preserves_endpoints_arbitrary_high_bytes_and_guards() {
    let a: Vec<_> = (0..69u32).map(|p| p.wrapping_mul(0x9abcdef1)).collect();
    let b: Vec<_> = a.iter().copied().rev().collect();
    for kernel in [&Portable as &dyn Kernel, &InvalidPrefix] {
        for alpha in 0..=255 {
            let mut out = [0xbadc0ffe; 71];
            mix_span(kernel, &mut out[1..70], &a, &b, alpha);
            for (i, (&a, &b)) in a.iter().zip(&b).enumerate() {
                assert_eq!(out[i + 1], blend(a, b, alpha), "alpha={alpha}, i={i}");
            }
            assert_eq!(out[0], 0xbadc0ffe);
            assert_eq!(out[70], 0xbadc0ffe);
        }
    }
    for (a, b) in [(&a[..20], &b[..]), (&a[..], &b[..20])] {
        let mut out = [0x123456; 69];
        mix_span(&Portable, &mut out, a, b, 92);
        assert_eq!(out, [0x123456; 69]);
    }
}
