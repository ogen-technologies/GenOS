//! Executed by QEMU in EL1 against the exact release-compiled row kernels.
use super::Kernel;
use alloc::vec;
use core::{arch::asm, fmt::Write};
use gen_hal::{
    PixelRect, Surface,
    scale::{Kernel as _, Portable},
};
fn control() -> (u64, u64) {
    let (a, b);
    unsafe {
        asm!("mrs {}, cpacr_el1",out(reg)a,options(nomem,nostack));
        asm!("mrs {}, daif",out(reg)b,options(nomem,nostack));
    }
    (a, b)
}
pub fn run() {
    let kernel = Kernel::detect();
    assert!(kernel.available);
    let before = control();
    assert_eq!(before.0 & (3 << 20), 0);
    let mut seed = 0x91d4a5b3u32;
    let mut pixels = 0;
    let mut cases = 0;
    for words in [2, 4, 6, 8, 10, 14, 16, 64, 512000] {
        let source: alloc::vec::Vec<u64> = (0..words + 2u64)
            .map(|v| v.wrapping_mul(0x1234567890abcdef))
            .collect();
        let mut target = vec![0xbadc0ffe12345678; words as usize + 2];
        unsafe {
            super::super::copy::opaque_copy(
                source.as_ptr().add(1),
                target.as_mut_ptr().add(1),
                words as usize,
            );
        }
        for (a, b) in target[1..words as usize + 1]
            .iter()
            .zip(&source[1..words as usize + 1])
        {
            assert_eq!(*a, *b | 0xff000000ff000000);
        }
        assert_eq!(target[0], 0xbadc0ffe12345678);
        assert_eq!(*target.last().unwrap(), 0xbadc0ffe12345678);
        cases += 1;
    }
    for (width, height, out_w, out_h) in [
        (480, 800, 800, 1280),
        (45, 29, 72, 53),
        (160, 101, 256, 174),
        (257, 5, 768, 17),
        (5, 2, 8, 4),
        (1, 3, 7, 19),
        (79, 121, 41, 65),
    ] {
        let mut source = vec![0; width * height];
        for p in &mut source {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *p = seed;
        }
        let stride = out_w + 3;
        let mut scalar = vec![0xbadc0ffe; stride * out_h + 8];
        let mut simd = scalar.clone();
        Surface::new(&mut scalar, out_w, out_h, stride)
            .unwrap()
            .blit_with_kernel(&source, width, height, &Portable)
            .unwrap();
        Surface::new(&mut simd, out_w, out_h, stride)
            .unwrap()
            .blit_with_kernel(&source, width, height, &kernel)
            .unwrap();
        assert_eq!(scalar, simd);
        cases += 1;
        pixels += out_w * out_h;
        for (x, y, w, h) in [
            (0, 0, 1, 1),
            (width - 1, height - 1, 1, 1),
            (
                width / 3,
                height / 3,
                (width / 3).max(1),
                (height / 3).max(1),
            ),
        ] {
            source[y * width + x] ^= 0x89abcdef;
            let area = PixelRect {
                x,
                y,
                width: w,
                height: h,
            };
            Surface::new(&mut scalar, out_w, out_h, stride)
                .unwrap()
                .blit_region_with_kernel(&source, width, height, area, &Portable)
                .unwrap();
            Surface::new(&mut simd, out_w, out_h, stride)
                .unwrap()
                .blit_region_with_kernel(&source, width, height, area, &kernel)
                .unwrap();
            assert_eq!(scalar, simd);
            cases += 1;
        }
    }
    // Every nontrivial vertical fraction, including arbitrary high-byte input,
    // is compared with the packed portable RGB formula. Output guards survive.
    let a = [0xff12ef80; 40];
    let b = [0x80400aff; 40];
    for f in 1..256u16 {
        let mut output = [0xbadc0ffe; 42];
        assert_eq!(kernel.vertical(&a, &b, &mut output[1..41], f), 40);
        let mix = |a: u32, b: u32| {
            let f = u32::from(f);
            let inv = 256 - f;
            ((((a & 0xff00ff) * inv + (b & 0xff00ff) * f + 0x800080) >> 8) & 0xff00ff)
                | ((((a & 0xff00) * inv + (b & 0xff00) * f + 0x8000) >> 8) & 0xff00)
        };
        assert!(output[1..41].iter().all(|&p| p == mix(a[0], b[0])));
        assert_eq!(output[0], 0xbadc0ffe);
        assert_eq!(output[41], 0xbadc0ffe);
        cases += 1;
    }
    let mut output = [0; 32];
    assert_eq!(kernel.vertical(&a, &b, &mut output, 256), 0);
    assert_eq!(kernel.horizontal(&a, &mut output, usize::MAX, 64), 0..0);
    cases += raster(&kernel);
    cases += sampling(&kernel);
    cases += optical_cache(&kernel);
    assert_eq!(control(), before);
    let _ = writeln!(
        crate::Console,
        "CPU_SCALER_PASS cases={cases} pixels={pixels} exact=true fp_trapped=true irq_restored=true"
    );
}

fn optical_cache(kernel: &Kernel) -> usize {
    use gen_graphics::{
        cpu::{Portable, bilinear_rgb, blend},
        glass::Glass,
    };
    use gen_ui::{Canvas, OPTICAL_CACHE_WORDS, OpticalCache, Rect};
    let mut cases = 0;
    for x in 0..=255 {
        for y in [0, 1, 73, 127, 254, 255] {
            let [a, b, c, d] = [0x8a34ef12, 0x1243afce, 0xffffffff, 0xfff10007];
            assert_eq!(
                bilinear_rgb(a, b, c, d, x, y),
                blend(blend(a, b, x), blend(c, d, x), y) & 0xffffff
            );
            cases += 1;
        }
    }
    let source: alloc::vec::Vec<_> = (0..96 * 101u32)
        .map(|i| i.wrapping_mul(0x91a352e7))
        .collect();
    let mut words = vec![0; OPTICAL_CACHE_WORDS];
    let cache = OpticalCache::new(&mut words).unwrap();
    for radius in [2, 19, 31, 64, 65] {
        for strength in [1, 37, 100] {
            for opacity in [1, 91, 255] {
                let mut expected = vec![0x89ef1357; 96 * 101 + 7];
                let mut actual = expected.clone();
                for (pixels, cached) in [(&mut expected, false), (&mut actual, true)] {
                    let mut c = Canvas::new(pixels, 96, 101)
                        .unwrap()
                        .with_cpu_kernel(if cached { kernel } else { &Portable });
                    if cached {
                        c = c.with_optical_cache(&cache);
                    }
                    c.opacity = opacity;
                    c.offset_x = -9;
                    c.offset_y = 6;
                    c.set_clip(Rect::new(2, 3, 90, 95));
                    let rect = Rect::new(-7, 4, 2 * radius + 24, 2 * radius + 29);
                    c.optical_glass(
                        rect,
                        (&source[..]).into(),
                        Rect::new(-16, 10, rect.w, rect.h),
                        radius,
                        Glass::new(strength, 0x172539, 80),
                    );
                }
                assert_eq!(expected, actual);
                cases += 1;
            }
        }
    }
    assert!(cache.stats().unwrap().builds > 0);
    assert!(cache.stats().unwrap().hits > 0);
    cases
}

fn sampling(kernel: &Kernel) -> usize {
    use gen_graphics::cpu::{
        blend,
        sampling::{Plan, Sample, sample_span},
    };
    let source: alloc::vec::Vec<_> = (0..4096u32).map(|i| i.wrapping_mul(0x9abcdef1)).collect();
    let mut cases = 0;
    for source_len in [1, 2, 4096] {
        for count in [1, 31, 32, 33, 65, 257] {
            for weight in 0..=255u8 {
                let indices: alloc::vec::Vec<_> = (0..count)
                    .map(|i| (i * 71 % source_len, (i * 71 + 1).min(source_len - 1)))
                    .collect();
                let samples: alloc::vec::Vec<_> = indices
                    .iter()
                    .enumerate()
                    .map(|(i, &(a, b))| {
                        Sample::new(a as u16, b as u16, weight.wrapping_add(i as u8))
                    })
                    .collect();
                let plan = Plan::new(&samples, source_len).unwrap();
                let mut out = vec![0xbadc0ffe; count + 2];
                sample_span(kernel, &mut out[1..count + 1], &source[..source_len], &plan);
                for (i, &(a, b)) in indices.iter().enumerate() {
                    assert_eq!(
                        out[i + 1],
                        blend(source[a], source[b], weight.wrapping_add(i as u8)) & 0xffffff
                    );
                }
                assert_eq!(out[0], 0xbadc0ffe);
                assert_eq!(out[count + 1], 0xbadc0ffe);
                cases += 1;
            }
        }
    }
    cases
}

fn raster(kernel: &Kernel) -> usize {
    use gen_graphics::cpu::{
        Kernel as _, Portable, blend, blend_span, mix_span, mix_surface_span, surface_span,
        wallpaper_span,
    };
    use gen_ui::{Canvas, Rect};
    let source: alloc::vec::Vec<u32> = (0..64 * 80u32).map(|v| v.wrapping_mul(0x1234567)).collect();
    let mut cases = 0;
    for mix in 0..=255 {
        for alpha in [0, 1, 73, 127, 173, 254, 255] {
            let mut actual = [0x8912e430; 67];
            mix_surface_span(
                kernel,
                &mut actual[1..66],
                &source[..65],
                &source[65..130],
                mix,
                alpha,
            );
            for (i, p) in actual[1..66].iter().enumerate() {
                assert_eq!(
                    *p,
                    blend(0x8912e430, blend(source[i], source[i + 65], mix), alpha)
                );
            }
            assert_eq!(actual[0], 0x8912e430);
            assert_eq!(actual[66], 0x8912e430);
            cases += 1;
        }
    }
    for count in [0, 1, 3, 4, 7, 15, 31, 32, 33, 63, 64, 65, 257] {
        let mut actual = vec![0xbadc0ffe; count + 2];
        mix_surface_span(
            kernel,
            &mut actual[1..count + 1],
            &source,
            &source[512..],
            91,
            173,
        );
        for (i, p) in actual[1..count + 1].iter().enumerate() {
            assert_eq!(
                *p,
                blend(0xbadc0ffe, blend(source[i], source[i + 512], 91), 173)
            );
        }
        assert_eq!(actual[0], 0xbadc0ffe);
        assert_eq!(actual[count + 1], 0xbadc0ffe);
        cases += 1;
    }
    for alpha in 0..=255 {
        let mut expected = [0x8912e430; 67];
        let mut actual = expected;
        mix_span(
            &Portable,
            &mut expected[1..66],
            &source[..65],
            &source[65..130],
            alpha,
        );
        mix_span(
            kernel,
            &mut actual[1..66],
            &source[..65],
            &source[65..130],
            alpha,
        );
        assert_eq!(expected, actual);
        cases += 1;
    }
    for blur in 0..=255 {
        for dark in [0, 1, 89, 127, 217, 254, 255] {
            let mut expected = [0x8912e430; 67];
            let mut actual = expected;
            wallpaper_span(
                &Portable,
                &mut expected[1..66],
                &source[..65],
                &source[65..130],
                blur,
                dark,
            );
            wallpaper_span(
                kernel,
                &mut actual[1..66],
                &source[..65],
                &source[65..130],
                blur,
                dark,
            );
            assert_eq!(expected, actual);
            cases += 1;
        }
    }
    for alpha in 0..=255u8 {
        let mut scalar = [0x89ef3817; 67];
        let mut simd = scalar;
        blend_span(&Portable, &mut scalar[1..66], 0x8037a2df, alpha);
        blend_span(kernel, &mut simd[1..66], 0x8037a2df, alpha);
        assert_eq!(scalar, simd);
        cases += 1;
        for darkness in [0, 1, 73, 254, 255] {
            let mut expected = [0x8912e430; 67];
            let mut output = expected;
            let n = kernel.backdrop(&mut output[1..66], &source[..65], darkness, alpha);
            for (p, s) in output[1 + n..66].iter_mut().zip(&source[n..65]) {
                *p = blend(*p, blend(*s, 0, darkness), alpha);
            }
            for (p, s) in expected[1..66].iter_mut().zip(&source[..65]) {
                *p = blend(*p, blend(*s, 0, darkness), alpha);
            }
            assert_eq!(expected, output);
            cases += 1;
        }
        for tint_alpha in [0, 1, 73, 80, 132, 148, 254, 255] {
            let mut expected = [0x8912e430; 67];
            let mut output = expected;
            for (p, s) in expected[1..66].iter_mut().zip(&source[..65]) {
                *p = blend(*p, blend(*s, 0x804ead17, tint_alpha), alpha);
            }
            surface_span(
                kernel,
                &mut output[1..66],
                &source[..65],
                0x804ead17,
                tint_alpha,
                alpha,
            );
            assert_eq!(expected, output);
            cases += 1;
        }
    }
    // Whole canvas conformance: rounded AA edges, row gradients, clipping,
    // translated backdrops and combined opacity all run through native kernels.
    for opacity in [0, 1, 94, 254, 255] {
        let mut scalar = vec![0x896f1234; 64 * 80 + 8];
        let mut simd = scalar.clone();
        for (pixels, k) in [
            (
                &mut scalar as &mut [u32],
                &Portable as &dyn gen_graphics::cpu::Kernel,
            ),
            (&mut simd, kernel as &dyn gen_graphics::cpu::Kernel),
        ] {
            let mut c = Canvas::new(pixels, 64, 80).unwrap().with_cpu_kernel(k);
            c.opacity = opacity;
            c.rect(-3, 2, 66, 31, 0xff53a472);
            c.round_rect(Rect::new(-12, 17, 82, 47), 19, 0x19ba73, 173);
            c.gradient(Rect::new(4, 7, 76, 60), 27, 0xa41020, 0x05bef0, 205);
            c.offset_x = -7;
            c.offset_y = 9;
            c.backdrop(&*source, 89, 210);
            c.surface(
                Rect::new(-11, 3, 79, 63),
                gen_ui::Backdrop::Pixels(&source),
                Rect::new(2, 7, 59, 65),
                21,
            );
            c.optical_glass(
                Rect::new(-3, 10, 71, 57),
                gen_ui::Backdrop::Pixels(&source),
                Rect::new(-10, 19, 71, 57),
                19,
                gen_graphics::glass::Glass::new(0, 0x4ead17, 148),
            );
            // A wide straight interior actually dispatches a native row; the
            // original refraction and AA remain at both clipped rim edges.
            c.optical_glass(
                Rect::new(-3, 1, 71, 69),
                gen_ui::Backdrop::Pixels(&source),
                Rect::new(-10, 10, 71, 69),
                19,
                gen_graphics::glass::Glass::new(75, 0x4ead17, 148),
            );
            c.shadow(Rect::new(4, 10, 61, 58), 12, 7, 100);
            c.with_graphics_mode(gen_system::graphics::Mode::Balanced)
                .optical_glass(
                    Rect::new(1, 2, 63, 61),
                    gen_ui::Backdrop::Pixels(&source),
                    Rect::new(-6, 11, 63, 61),
                    20,
                    gen_graphics::glass::Glass::new(80, 0x4ead17, 148),
                );
        }
        assert_eq!(scalar, simd);
        cases += 1;
    }
    // The optimized blur now shares the exact row kernel, with unchanged
    // sampling and narrowing at every expansion step.
    // Exact scanline vector geometry and clipped glyphs, including the new
    // constant halo interior that dispatches native alpha-compositing rows.
    for opacity in [0, 1, 91, 254, 255] {
        for origin in [(-21, 7), (0, 0), (28, -17)] {
            let mut expected = vec![0x89124567; 96 * 101 + 7];
            let mut actual = expected.clone();
            for (output, k) in [
                (
                    &mut expected as &mut [u32],
                    &Portable as &dyn gen_graphics::cpu::Kernel,
                ),
                (&mut actual, kernel as &dyn gen_graphics::cpu::Kernel),
            ] {
                let mut c = Canvas::new(output, 96, 101).unwrap().with_cpu_kernel(k);
                c.opacity = opacity;
                c.offset_x = origin.0;
                c.offset_y = origin.1;
                c.set_clip(Rect::new(2, 3, 90, 95));
                c.stroke_circle(
                    43 * 256 + 81,
                    49 * 256 + 93,
                    31 * 256 + 7,
                    510,
                    0xff14379b,
                    217,
                );
                c.stroke_line(
                    (-10 * 256 + 5, 3 * 256 + 43),
                    (100 * 256 - 91, 97 * 256 + 13),
                    781,
                    0x8124abcf,
                    129,
                );
                c.halo((37, 41), 29, 13, 0x671245ab, 139);
                c.text(-3, 51, "OGEN ÉÀ — 18:59 🦀", gen_ui::Font::Body, 0x894a5319);
            }
            assert_eq!(actual, expected);
            cases += 1;
        }
    }
    let source: alloc::vec::Vec<_> = (0..gen_ui::PIXELS as u32)
        .map(|v| v.wrapping_mul(0x1234567))
        .collect();
    let mut scalar = vec![0x8912e430; gen_ui::PIXELS + 7];
    let mut simd = scalar.clone();
    let mut small = vec![0; gen_ui::effects::SMALL_PIXELS];
    let mut scratch = small.clone();
    for filter in [
        gen_ui::effects::blur_with_kernel,
        gen_ui::effects::soft_blur_with_kernel,
        gen_ui::effects::balanced_blur_with_kernel,
    ] {
        filter(&source, &mut scalar, &mut small, &mut scratch, &Portable);
        filter(&source, &mut simd, &mut small, &mut scratch, kernel);
        assert_eq!(scalar, simd);
        cases += 1;
    }
    cases
}
