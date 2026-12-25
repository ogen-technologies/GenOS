#![cfg(target_arch = "x86_64")]
#[path = "../../../kernel/src/arch/x86_64/framebuffer.rs"]
mod framebuffer;
#[path = "../../../kernel/src/arch/x86_64/scaler.rs"]
mod scaler;
use gen_hal::{Surface, scale::Kernel};

fn mix(a: u32, b: u32, fraction: u16) -> u32 {
    [0, 8, 16].into_iter().fold(0, |out, shift| {
        out | (((((a >> shift) & 255) * (256 - u32::from(fraction))
            + ((b >> shift) & 255) * u32::from(fraction)
            + 128)
            >> 8)
            << shift)
    })
}

#[test]
fn packed_pairs_match_all_fractions_and_preserve_guards_and_odd_tails() {
    let kernel = scaler::Kernel::detect();
    let top: Vec<_> = (0..257u32).map(|v| v.wrapping_mul(0xa3ff017f)).collect();
    let bottom: Vec<_> = (0..257u32).map(|v| !v.wrapping_mul(0xf17f0389)).collect();
    for length in 0..=257 {
        for fraction in 0..=255 {
            let mut out = [0xabcdef98; 259];
            let done = kernel.vertical(
                &top[..length],
                &bottom[..length],
                &mut out[1..length + 1],
                fraction,
            );
            assert_eq!(done, length / 2 * 2);
            for i in 0..done {
                assert_eq!(out[i + 1], mix(top[i], bottom[i], fraction));
            }
            assert!(out[done + 1..].iter().all(|v| *v == 0xabcdef98));
            assert_eq!(out[0], 0xabcdef98);
        }
    }
    let mut out = [0x87654321; 9];
    assert_eq!(kernel.vertical(&top, &bottom, &mut out, 256), 0);
    assert_eq!(out, [0x87654321; 9]);
    assert_eq!(kernel.vertical(&top[..2], &bottom[..1], &mut out, 128), 0);
}

#[test]
fn actual_scaled_surfaces_keep_portable_rounding_padding_and_clipping() {
    for (width, height, w, h) in [
        (13, 19, 23, 31),
        (128, 72, 192, 108),
        (5, 7, 3, 4),
        (1, 1, 25, 33),
        (253, 169, 379, 254),
    ] {
        let source: Vec<_> = (0..width * height)
            .map(|v| (v as u32).wrapping_mul(0x7193fcf5))
            .collect();
        let mut expected = vec![0xabcddcba; (w + 7) * h + 3];
        let mut actual = expected.clone();
        Surface::new(&mut expected, w, h, w + 7)
            .unwrap()
            .blit(&source, width, height)
            .unwrap();
        Surface::new(&mut actual, w, h, w + 7)
            .unwrap()
            .blit_with_kernel(&source, width, height, &scaler::Kernel::detect())
            .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn three_to_two_partial_present_matches_padded_scalar_surface() {
    let (width, height) = (400, 40);
    let source: Vec<_> = (0..width * height)
        .map(|v| (v as u32).wrapping_mul(0x7193fcf5))
        .collect();
    let kernel = scaler::Kernel::detect();
    for x in [0, 1, 7, 11, 12, 127, 251] {
        for w in [1, 9, 121, width - x] {
            let rect = gen_hal::PixelRect {
                x,
                y: 3,
                width: w,
                height: 19,
            };
            let mut reference = vec![0x1badb002; 613 * 60];
            let mut actual = reference.clone();
            Surface::new(&mut reference, 600, 60, 613)
                .unwrap()
                .blit_region(&source, width, height, rect)
                .unwrap();
            Surface::new(&mut actual, 600, 60, 613)
                .unwrap()
                .blit_region_with_kernel(&source, width, height, rect, &kernel)
                .unwrap();
            assert_eq!(actual, reference);
        }
    }
}

#[test]
fn opaque_scanline_copy_touches_exactly_its_owned_region() {
    let source: Vec<_> = (0..530u32).map(|v| v.wrapping_mul(0xdeadbeef)).collect();
    for count in 0..=512 {
        let mut actual = vec![0x1289abcd; 530];
        let mut expected = actual.clone();
        expected[7..7 + count].copy_from_slice(&source[5..5 + count]);
        unsafe {
            framebuffer::copy_scanline(source.as_ptr().add(5), actual.as_mut_ptr().add(7), count);
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn exact_readback_skips_unchanged_blocks_and_rewrites_every_changed_block() {
    let mut source: Vec<_> = (0..264u32).map(|v| v.wrapping_mul(0x817ff912)).collect();
    for count in 0..=256 {
        let mut target = vec![0xabcdef12; 264];
        unsafe {
            framebuffer::update_scanline(source.as_ptr().add(3), target.as_mut_ptr().add(5), count);
        }
        assert_eq!(target[5..5 + count], source[3..3 + count]);
        assert!(
            target[..5]
                .iter()
                .chain(&target[5 + count..])
                .all(|v| *v == 0xabcdef12)
        );
        assert_eq!(
            unsafe {
                framebuffer::update_scanline(
                    source.as_ptr().add(3),
                    target.as_mut_ptr().add(5),
                    count,
                )
            },
            0
        );
        if count > 0 {
            for offset in [0, count / 2, count - 1] {
                source[3 + offset] ^= 0x00123456;
                assert!(
                    unsafe {
                        framebuffer::update_scanline(
                            source.as_ptr().add(3),
                            target.as_mut_ptr().add(5),
                            count,
                        )
                    } > 0
                );
                assert_eq!(target[5..5 + count], source[3..3 + count]);
            }
        }
    }
}

#[test]
fn wallpaper_rows_preserve_both_roundings_and_unaligned_tails() {
    use gen_graphics::cpu::{Portable, wallpaper_span};
    let k = scaler::Kernel::detect();
    let a: Vec<_> = (0..259u32).map(|p| p.wrapping_mul(0xda7485b9)).collect();
    let b: Vec<_> = (0..259u32).map(|p| !p.wrapping_mul(0x7193fcf5)).collect();
    for length in [0, 1, 31, 32, 63, 64, 65, 257] {
        for mix in [0, 1, 127, 128, 254, 255] {
            for dark in [0, 1, 127, 128, 254, 255] {
                let mut want = [0x1badb002; 259];
                let mut got = want;
                wallpaper_span(
                    &Portable,
                    &mut want[1..1 + length],
                    &a[2..],
                    &b[1..],
                    mix,
                    dark,
                );
                wallpaper_span(&k, &mut got[1..1 + length], &a[2..], &b[1..], mix, dark);
                assert_eq!(got, want);
            }
        }
    }
}

#[test]
fn tinted_rows_match_portable_with_arbitrary_x_bytes() {
    use gen_graphics::cpu::{Portable, blend_span, surface_span};
    let k = scaler::Kernel::detect();
    let src: Vec<_> = (0..259u32).map(|p| p.wrapping_mul(0xda7485b9)).collect();
    for length in [0, 29, 32, 33, 257] {
        for tint in [0, 1, 128, 254, 255] {
            for alpha in [0, 1, 128, 254, 255] {
                let mut want = src.clone();
                let mut got = want.clone();
                surface_span(
                    &Portable,
                    &mut want[1..length + 1],
                    &src[2..],
                    0xab3579df,
                    tint,
                    alpha,
                );
                surface_span(
                    &k,
                    &mut got[1..length + 1],
                    &src[2..],
                    0xab3579df,
                    tint,
                    alpha,
                );
                assert_eq!(got, want);
                blend_span(&Portable, &mut want[1..length + 1], 0xaa4499cc, alpha);
                blend_span(&k, &mut got[1..length + 1], 0xaa4499cc, alpha);
                assert_eq!(got, want);
            }
        }
    }
}

#[cfg(target_os = "linux")]
// All operations belong to one assembly call: SysV permits Rust to reuse
// any XMM register between two ordinary calls.
core::arch::global_asm!(
    ".global ogen_test_xmm_bank",
    "ogen_test_xmm_bank:",
    "push rbx",
    "push r12",
    "sub rsp, 8",
    "mov rbx, rsi",
    "mov r12, rdx",
    "call ogen_x86_restore_pixels",
    "mov rdi, rbx",
    "call ogen_x86_save_pixels",
    "mov rdi, r12",
    "call ogen_x86_save_pixels",
    "add rsp, 8",
    "pop r12",
    "pop rbx",
    "ret",
);

#[cfg(target_os = "linux")]
#[test]
fn interrupted_sse2_bank_round_trips_and_scrubs_both_owners() {
    unsafe extern "C" {
        fn ogen_test_xmm_bank(seed: *mut u128, saved: *mut u128, cleared: *mut u128);
    }
    #[repr(align(16))]
    struct Bank([u128; 16]);
    let expected = core::array::from_fn(|i| u128::MAX / 17 * (i as u128 + 1));
    let mut seed = Bank(expected);
    let mut saved = Bank([0; 16]);
    let mut cleared = Bank([u128::MAX; 16]);
    unsafe {
        ogen_test_xmm_bank(
            seed.0.as_mut_ptr(),
            saved.0.as_mut_ptr(),
            cleared.0.as_mut_ptr(),
        )
    };
    assert_eq!(saved.0, expected);
    assert_eq!(seed.0, [0; 16]);
    assert_eq!(cleared.0, [0; 16]);
}
