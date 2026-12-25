use gen_hal::{Surface, scale::Kernel};
struct InvalidClaim;

#[test]
fn rational_groups_match_independent_q8_at_all_clip_phases() {
    // Two identical rows isolate the horizontal filter, including at the edges.
    for (input, output) in [(400, 600), (240, 540)] {
        let line: Vec<u32> = (0..input as u32)
            .map(|i| i.wrapping_mul(0x9e3779b9))
            .collect();
        let height = 4;
        let out_height = height * output / input;
        let source = line.repeat(height);
        let mut pixels = vec![0xace0feed; output * out_height];
        let mut surface = Surface::new(&mut pixels, output, out_height, output).unwrap();
        for left in 0..15 {
            surface.pixels().fill(0xace0feed);
            let area = gen_hal::PixelRect {
                x: left,
                y: 0,
                width: input - left,
                height,
            };
            surface.blit_region(&source, input, height, area).unwrap();
            let native = surface.damage_region(input, height, area).unwrap();
            for (x, &actual) in surface.pixels()[..output].iter().enumerate() {
                if x < native.x {
                    assert_eq!(actual, 0xace0feed);
                    continue;
                }
                let q = ((2 * x + 1) * input * 128 / output).saturating_sub(128);
                let a = line[(q / 256).min(input - 1)];
                let b = line[(q / 256 + 1).min(input - 1)];
                let f = (q % 256) as u32;
                let expected = [0, 8, 16].into_iter().fold(0, |p, shift| {
                    p | (((((a >> shift) & 255) * (256 - f) + ((b >> shift) & 255) * f + 128) >> 8)
                        << shift)
                });
                assert_eq!(
                    actual, expected,
                    "x={x}, left={left}, ratio={output}/{input}"
                );
            }
        }
    }
}
impl Kernel for InvalidClaim {
    fn horizontal(
        &self,
        _: &[u32],
        target: &mut [u32],
        _: usize,
        _: usize,
    ) -> core::ops::Range<usize> {
        target.fill(0xffbadbad);
        0..usize::MAX
    }
    fn vertical(&self, _: &[u32], _: &[u32], target: &mut [u32], _: u16) -> usize {
        target.fill(0xffbadbad);
        usize::MAX
    }
}
#[test]
fn invalid_claims_fall_back_without_touching_padding_or_trailing_memory() {
    let source: Vec<_> = (0..80 * 100u32)
        .map(|v| v.wrapping_mul(0x8912ef45))
        .collect();
    let mut expected = vec![0xbadc0ffe; 131 * 160 + 8];
    let mut output = expected.clone();
    Surface::new(&mut expected, 128, 160, 131)
        .unwrap()
        .blit(&source, 80, 100)
        .unwrap();
    Surface::new(&mut output, 128, 160, 131)
        .unwrap()
        .blit_with_kernel(&source, 80, 100, &InvalidClaim)
        .unwrap();
    assert_eq!(output, expected);
}
