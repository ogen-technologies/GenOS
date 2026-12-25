use gen_graphics::cpu::{
    Kernel, Portable, blend,
    sampling::{Plan, Sample, sample_span},
};

struct InvalidPrefix;
impl Kernel for InvalidPrefix {
    fn sample(&self, _: &mut [u32], _: &[u32], _: &Plan<'_>) -> usize {
        usize::MAX
    }
}

#[test]
fn validated_gathers_match_rgb_reference_for_all_weights_and_row_extents() {
    let source: Vec<_> = (0..4096u32).map(|p| p.wrapping_mul(0x9abcdef1)).collect();
    for kernel in [&Portable as &dyn Kernel, &InvalidPrefix] {
        for source_len in [1, 2, 37, 4096] {
            for count in [0, 1, 3, 31, 32, 33, 65, 257] {
                for weight in 0..=255u8 {
                    let indices: Vec<_> = (0..count)
                        .map(|i| (i * 71 % source_len, (i * 71 + 1).min(source_len - 1)))
                        .collect();
                    let samples: Vec<_> = indices
                        .iter()
                        .map(|&(a, b)| Sample::new(a as u16, b as u16, weight))
                        .collect();
                    let plan = Plan::new(&samples, source_len).unwrap();
                    let mut out = vec![0xbadc0ffe; count + 2];
                    sample_span(kernel, &mut out[1..count + 1], &source[..source_len], &plan);
                    for (i, &(a, b)) in indices.iter().enumerate() {
                        assert_eq!(out[i + 1], blend(source[a], source[b], weight) & 0xffffff);
                    }
                    assert_eq!(out[0], 0xbadc0ffe);
                    assert_eq!(out[count + 1], 0xbadc0ffe);
                }
            }
        }
    }
}

#[test]
fn invalid_plans_and_mismatched_buffers_cannot_reach_a_native_gather() {
    assert!(Plan::new(&[Sample::new(4, 0, 0)], 4).is_none());
    assert!(Plan::new(&[Sample::new(0, 4, 0)], 4).is_none());
    assert!(Plan::new(&[], 0).is_none());
    assert!(Plan::new(&[], usize::MAX).is_none());
    assert!(Plan::new(&[Sample::new(u16::MAX, 0, 1)], 65536).is_some());
    struct MustNotRun;
    impl Kernel for MustNotRun {
        fn sample(&self, _: &mut [u32], _: &[u32], _: &Plan<'_>) -> usize {
            panic!("invalid extents reached the kernel");
        }
    }
    let samples = [Sample::new(0, 3, 91); 4];
    let plan = Plan::new(&samples, 4).unwrap();
    let mut out = [0xbadc0ffe; 5];
    sample_span(&MustNotRun, &mut out[..4], &[0; 3], &plan);
    sample_span(&MustNotRun, &mut out, &[0; 4], &plan);
    assert_eq!(out, [0xbadc0ffe; 5]);
}
