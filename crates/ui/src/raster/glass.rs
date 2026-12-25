//! Software optical material and recording adapter. Only the rim evaluates
//! normals; Snell/Fresnel use an immutable LUT, and all sampling is clamped.
use super::rounded::Rows;
use super::*;
use gen_graphics::glass::{Glass, PROFILE_ONE, profile, reflection_alpha};
pub(super) mod cache;

fn sample(pixels: &[u32], width: usize, height: usize, x: i64, y: i64) -> u32 {
    let x = x.clamp(0, (width as i64 - 1) * 256) as usize;
    let y = y.clamp(0, (height as i64 - 1) * 256) as usize;
    let (x0, y0) = (x / 256, y / 256);
    if (x | y) & 255 == 0 {
        return pixels[y0 * width + x0];
    }
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
    gen_graphics::cpu::bilinear_rgb(
        pixels[y0 * width + x0],
        pixels[y0 * width + x1],
        pixels[y1 * width + x0],
        pixels[y1 * width + x1],
        (x % 256) as u8,
        (y % 256) as u8,
    )
}

/// Rounded-rectangle distance and outward normal, with an inner-region fast path.
fn rim(x: i32, y: i32, w: i32, h: i32, radius: i32, edge_q8: i32) -> Option<(i32, i32, i32)> {
    let (px, py) = (x - w * 128, y - h * 128);
    let r = radius * 256;
    let (qx, qy) = (px.abs() - (w * 128 - r), py.abs() - (h * 128 - r));
    let (nx, ny, depth) = if qx <= 0 || qy <= 0 {
        if qx > qy {
            (1024, 0, r - qx)
        } else {
            (0, 1024, r - qy)
        }
    } else {
        let squared = i64::from(qx) * i64::from(qx) + i64::from(qy) * i64::from(qy);
        let inner = (r - edge_q8).max(0);
        if squared <= i64::from(inner) * i64::from(inner) {
            return None;
        }
        let length = sqrt(squared as u64).max(1) as i32;
        (qx * 1024 / length, qy * 1024 / length, r - length)
    };
    if depth >= edge_q8 {
        return None;
    }
    Some((nx * px.signum(), ny * py.signum(), depth.max(0)))
}

impl Canvas<'_> {
    /// A single optical draw on GPU, a bounded integer path on software.
    /// Foreground marks/text are composed afterwards and are never distorted.
    pub fn optical_glass(
        &mut self,
        bounds: Rect,
        source: Backdrop<'_>,
        mut crop: Rect,
        radius: i32,
        glass: Glass,
    ) {
        let pair = self.material_backdrop.map_or_else(
            || MaterialBackdrop::single(source),
            |pair| pair.resolve(source),
        );
        let shift = self.sampling_offset(pair.sharp);
        crop.x = crop.x.saturating_add(shift.x);
        crop.y = crop.y.saturating_add(shift.y);
        self.optical_impl(bounds, pair, crop, radius, glass, true);
    }
    #[allow(clippy::too_many_arguments)] // Reference path is retained for bit-exact tests.
    fn optical_impl(
        &mut self,
        bounds: Rect,
        source: MaterialBackdrop<'_>,
        crop: Rect,
        radius: i32,
        glass: Glass,
        spans: bool,
    ) {
        if self.opacity == 0
            || bounds.w <= 0
            || bounds.h <= 0
            || bounds.w > 4096
            || bounds.h > 4096
            || crop.w <= 0
            || crop.h <= 0
            || crop.w > 4096
            || crop.h > 4096
        {
            return;
        }
        let radius = radius.clamp(0, bounds.w.min(bounds.h) / 2);
        let strength =
            if self.graphics_mode().optics() && radius >= 2 && bounds.w.min(bounds.h) >= 24 {
                glass.strength()
            } else {
                0
            };
        // Low's compositor has already replaced both endpoints with its public
        // fallback. A directly supplied composed pair must still never transmit
        // sharp text, including zero-strength and single-source fast paths.
        let roughness = if source.class() == BackdropClass::ComposedContent {
            255
        } else if source.sharp.same_source(source.filtered) || self.graphics_mode().minimal_motion()
        {
            0
        } else if self.graphics_mode().optics() {
            glass.roughness
        } else {
            255
        };
        let glass = Glass::new(strength, glass.tint, glass.tint_alpha)
            .with_concentration(glass.concentration())
            .with_roughness(roughness);
        if strength == 0
            && matches!(roughness, 0 | 255)
            && crop.x >= 0
            && crop.y >= 0
            && i64::from(crop.x) + i64::from(crop.w) <= self.width as i64
            && i64::from(crop.y) + i64::from(crop.h) <= self.height as i64
        {
            let source = if roughness == 0 {
                source.sharp
            } else {
                source.filtered
            };
            if !self.graphics_mode().optics()
                && crop
                    == Rect::new(
                        bounds.x.saturating_add(self.offset_x),
                        bounds.y.saturating_add(self.offset_y),
                        bounds.w,
                        bounds.h,
                    )
            {
                self.frosted_surface(bounds, radius, source, glass.tint, glass.tint_alpha);
            } else {
                self.surface(bounds, source, crop, radius);
                self.round_rect(bounds, radius, glass.tint, glass.tint_alpha);
            }
            return;
        }
        let optics = glass.geometry(radius);
        let edge = if strength == 0 { 0 } else { optics.edge };
        if let (Backdrop::Texture(image), Backdrop::Texture(filtered)) =
            (source.sharp, source.filtered)
        {
            self.record(Draw {
                primitive: Primitive::Glass,
                bounds,
                image,
                source: crop,
                top: glass.tint,
                bottom: 0xffffff,
                alpha: 255,
                parameters: [
                    radius,
                    optics.thickness_q8,
                    optics.edge_q8,
                    i32::from(glass.strength()),
                    i32::from(glass.tint_alpha),
                    gen_graphics::glass::sampling(filtered, roughness),
                ],
                ..Draw::default()
            });
            return;
        }
        let (Backdrop::Pixels(pixels), Backdrop::Pixels(filtered)) =
            (source.sharp, source.filtered)
        else {
            return;
        };
        let (width, height) = (self.width, self.height);
        if pixels.len() < width * height || filtered.len() < width * height {
            return;
        }
        let (left, top) = (
            i64::from(bounds.x) + i64::from(self.offset_x),
            i64::from(bounds.y) + i64::from(self.offset_y),
        );
        let (clip_left, clip_top, clip_right, clip_bottom) = self.clip_edges();
        if left >= clip_right
            || left + i64::from(bounds.w) <= clip_left
            || top >= clip_bottom
            || top + i64::from(bounds.h) <= clip_top
        {
            return;
        }
        let geometry = self.optical.and_then(|store| {
            let visible_w = (left + i64::from(bounds.w)).min(clip_right) - left.max(clip_left);
            let visible_h = (top + i64::from(bounds.h)).min(clip_bottom) - top.max(clip_top);
            // A sliver can reuse an existing plan but should not pay to build
            // an entire corner for a handful of visible pixels.
            (strength > 0)
                .then(|| cache::Key::new(radius, strength, glass.concentration()))
                .flatten()
                .and_then(|key| {
                    store.prepare(
                        key,
                        !self.transient_geometry && visible_w * visible_h >= 512,
                    )
                })
        });
        let scale_x = |value: i64| {
            if crop.w == bounds.w {
                value
            } else {
                value * i64::from(crop.w) / i64::from(bounds.w)
            }
        };
        let scale_y = |value: i64| {
            if crop.h == bounds.h {
                value
            } else {
                value * i64::from(crop.h) / i64::from(bounds.h)
            }
        };
        let transmission = |x, y| match roughness {
            0 => sample(pixels, width, height, x, y),
            255 => sample(filtered, width, height, x, y),
            _ => blend(
                sample(pixels, width, height, x, y),
                sample(filtered, width, height, x, y),
                roughness,
            ),
        };
        let sample = |x: usize, y: usize| {
            let (lx, ly) = ((x as i64 - left) * 256 + 128, (y as i64 - top) * 256 + 128);
            let sx = i64::from(crop.x) * 256 + scale_x(lx) - 128;
            let sy = i64::from(crop.y) * 256 + scale_y(ly) - 128;
            if strength == 0 {
                return (
                    blend(transmission(sx, sy), glass.tint, glass.tint_alpha),
                    255,
                );
            }
            if let Some(plan) = &geometry {
                match plan.lookup(
                    (lx / 256) as usize,
                    (ly / 256) as usize,
                    bounds.w as usize,
                    bounds.h as usize,
                ) {
                    cache::Lookup::Ray(ray) => {
                        let base = blend(
                            transmission(
                                sx - scale_x(i64::from(ray.displacement[0])),
                                sy - scale_y(i64::from(ray.displacement[1])),
                            ),
                            glass.tint,
                            glass.tint_alpha,
                        );
                        if ray.alpha == 0 {
                            return (base, 255);
                        }
                        let env = sample(
                            pixels,
                            width,
                            height,
                            sx + scale_x(i64::from(ray.reflection[0])),
                            sy + scale_y(i64::from(ray.reflection[1])),
                        );
                        return (blend(base, blend(env, 0xffffff, ray.white), ray.alpha), 255);
                    }
                    cache::Lookup::Interior => {
                        return (
                            blend(transmission(sx, sy), glass.tint, glass.tint_alpha),
                            255,
                        );
                    }
                    cache::Lookup::Miss => {}
                }
            }
            let Some((nx, ny, depth)) = rim(
                lx as i32,
                ly as i32,
                bounds.w,
                bounds.h,
                radius,
                optics.edge_q8,
            ) else {
                return (
                    blend(transmission(sx, sy), glass.tint, glass.tint_alpha),
                    255,
                );
            };
            let fraction = optics.fraction(depth);
            let (shift, fresnel) = profile(fraction);
            let shift = i64::from(shift) * i64::from(optics.thickness_q8) / i64::from(PROFILE_ONE);
            let dx = scale_x(i64::from(nx) * shift / 1024);
            let dy = scale_y(i64::from(ny) * shift / 1024);
            let base = blend(transmission(sx - dx, sy - dy), glass.tint, glass.tint_alpha);
            let alpha = reflection_alpha(fresnel, glass.strength());
            if alpha == 0 {
                return (base, 255);
            }
            let light = ((-nx * 614 - ny * 819) / 1024).clamp(0, 1024);
            let light = light * light / 1024;
            let whiten = 64 + 191 * (light * light / 1024) / 1024;
            let reach = i64::from(optics.reflection_reach_q8());
            let env = sample(
                pixels,
                width,
                height,
                sx + scale_x(i64::from(nx) * reach / 1024),
                sy + scale_y(i64::from(ny) * reach / 1024),
            );
            let reflection = blend(env, 0xffffff, whiten as u8);
            (blend(base, reflection, alpha), 255)
        };
        // Only undistorted, one-to-one interior pixels have a contiguous
        // source row. Keep exact optical sampling at the rim and for crops
        // that scale or extend beyond the readable backdrop.
        let interior = bounds.x.checked_add(edge).zip(bounds.y.checked_add(edge));
        if !spans || crop.w != bounds.w || crop.h != bounds.h || interior.is_none() {
            self.rounded(bounds, radius, sample);
            return;
        }
        let (ix, iy) = interior.unwrap();
        let mut inner = Rows::new(
            Rect::new(ix, iy, bounds.w - edge * 2, bounds.h - edge * 2),
            radius - edge,
            (self.offset_x, self.offset_y),
            self.clip,
        )
        .peekable();
        for row in Rows::new(bounds, radius, (self.offset_x, self.offset_y), self.clip) {
            let inner = if inner.peek().is_some_and(|r| r.y == row.y) {
                inner.next()
            } else {
                None
            };
            let whole = row.whole();
            let mut center = inner.map(|r| r.whole()).unwrap_or(whole.start..whole.start);
            center.start = center.start.clamp(whole.start, whole.end);
            center.end = center.end.clamp(center.start, whole.end);
            let source_y = i64::from(crop.y) + row.y as i64 - top;
            let source_x = i64::from(crop.x) + center.start as i64 - left;
            // Keep a translated interior contiguous even when its first/last
            // pixels clamp. Only the out-of-source edge needs scalar sampling.
            center.start += (-source_x).max(0).min(center.len() as i64) as usize;
            let source_x = i64::from(crop.x) + center.start as i64 - left;
            center.end = center
                .end
                .min((center.start as i64 + (width as i64 - source_x).max(0)) as usize);
            if source_y < 0
                || source_y >= height as i64
                || source_x < 0
                || source_x + (center.end - center.start) as i64 > width as i64
            {
                center.end = center.start;
            }
            let output = &mut self.pixels[row.y * width..(row.y + 1) * width];
            if !center.is_empty() {
                let start = source_y as usize * width + source_x as usize;
                gen_graphics::cpu::material_span(
                    self.kernel,
                    &mut output[center.clone()],
                    &pixels[start..start + center.len()],
                    &filtered[start..start + center.len()],
                    roughness,
                    glass.tint,
                    glass.tint_alpha,
                    self.opacity,
                );
            }
            for range in [row.x0..center.start, center.end..row.x1] {
                for x in range {
                    let alpha = (row.coverage(x) * u32::from(self.opacity) / 256) as u8;
                    if alpha == 0 {
                        continue;
                    }
                    let (color, _) = sample(x, row.y);
                    output[x] = blend(output[x], color, alpha);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_warm_geometry_cache_never_retains_source_pixels_tints_or_positions() {
        let mut words = vec![0; cache::WORDS];
        let optical = cache::OpticalCache::new(&mut words).unwrap();
        for iteration in 0..12u32 {
            let source: alloc::vec::Vec<_> = (0..96 * 101u32)
                .map(|i| i.wrapping_mul(0x91abcdef).wrapping_add(iteration * 0x12347))
                .collect();
            let mut actual = vec![0x89ff124e; 96 * 101 + 7];
            let mut expected = actual.clone();
            for (out, cached) in [(&mut actual, true), (&mut expected, false)] {
                let mut c = Canvas::new(out, 96, 101).unwrap();
                if cached {
                    c = c.with_optical_cache(&optical);
                }
                c.opacity = (81 + iteration * 13) as u8;
                c.offset_x = iteration as i32 - 6;
                c.offset_y = 5 - iteration as i32;
                c.optical_glass(
                    Rect::new(3, 4, 75, 79),
                    (&source[..]).into(),
                    Rect::new(iteration as i32 - 12, 4, 75, 79),
                    31,
                    Glass::new(75, iteration * 0x12343, (iteration * 21) as u8),
                );
            }
            assert_eq!(actual, expected);
        }
        assert_eq!(
            optical.stats(),
            Some(cache::Stats {
                builds: 1,
                hits: 11
            })
        );
        // Invisible and barely visible misses cannot warm the geometry store.
        for rect in [Rect::new(96, 0, 80, 80), Rect::new(95, 0, 80, 80)] {
            let mut pixels = vec![0; 96 * 101];
            let source = vec![0x123456; 96 * 101];
            Canvas::new(&mut pixels, 96, 101)
                .unwrap()
                .with_optical_cache(&optical)
                .optical_glass(rect, (&source[..]).into(), rect, 40, Glass::new(75, 0, 0));
        }
        assert_eq!(
            optical.stats(),
            Some(cache::Stats {
                builds: 1,
                hits: 11
            })
        );
    }

    #[test]
    fn interior_spans_preserve_the_original_optical_sampler_at_every_pixel() {
        let source: alloc::vec::Vec<_> = (0..96 * 101u32)
            .map(|i| i.wrapping_mul(0x1234567))
            .collect();
        let mut words = vec![0; cache::WORDS];
        let optical = cache::OpticalCache::new(&mut words).unwrap();
        for (r, crop, offset, radius) in [
            (Rect::new(8, 7, 75, 75), Rect::new(8, 7, 75, 75), (0, 0), 37),
            (
                Rect::new(-18, -11, 110, 85),
                Rect::new(-18, -11, 110, 85),
                (0, 0),
                19,
            ),
            (Rect::new(1, 4, 91, 86), Rect::new(4, 8, 91, 86), (9, -7), 3),
            (
                Rect::new(0, 0, 96, 101),
                Rect::new(3, 9, 43, 50),
                (0, 0),
                29,
            ),
            (
                Rect::new(i32::MAX, 0, 80, 75),
                Rect::new(0, 0, 80, 75),
                (i32::MIN, 0),
                25,
            ),
            (
                Rect::new(-8, 6, 83, 49),
                Rect::new(-60, 30, 83, 49),
                (7, 9),
                14,
            ),
        ] {
            for opacity in [0, 1, 91, 254, 255] {
                for strength in [1, 45, 100] {
                    for tint in [0, 89, 255] {
                        let mut expected = vec![0x89517234; 96 * 101 + 7];
                        let mut actual = expected.clone();
                        for (p, spans) in [(&mut actual, true), (&mut expected, false)] {
                            let mut c = Canvas::new(p, 96, 101).unwrap();
                            if spans {
                                c = c.with_optical_cache(&optical);
                            }
                            c.offset_x = offset.0;
                            c.offset_y = offset.1;
                            c.opacity = opacity;
                            c.set_clip(Rect::new(2, 3, 89, 93));
                            c.optical_impl(
                                r,
                                MaterialBackdrop::single(Backdrop::Pixels(&source)),
                                crop,
                                radius,
                                Glass::new(strength, 0x1b374e, tint),
                                spans,
                            );
                        }
                        assert_eq!(
                            actual, expected,
                            "{r:?} crop={crop:?} opacity={opacity} strength={strength} tint={tint}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn paired_transmission_matches_direct_sampling_without_cache_churn_during_morphing() {
        let mut words = vec![0; cache::WORDS];
        let optical = cache::OpticalCache::new(&mut words).unwrap();
        let mut sharp = vec![0; 96 * 101];
        let mut filtered = sharp.clone();
        let mut actual = vec![0; 96 * 101 + 7];
        let mut expected = actual.clone();
        let rect = Rect::new(-5, 7, 87, 83);
        for iteration in 0..12 {
            for (i, p) in sharp.iter_mut().enumerate() {
                *p = (i as u32)
                    .wrapping_mul(0x91abcdef)
                    .wrapping_add(iteration * 0x12347);
                filtered[i] = (*p >> 3) ^ 0xa0f030;
            }
            let radius = if iteration == 0 {
                31
            } else {
                24 + iteration as i32
            };
            for (roughness, composed) in [
                (0, false),
                (24, false),
                (96, false),
                (160, false),
                (255, false),
                (0, true),
                (96, true),
                (255, true),
            ] {
                for opacity in [117, 255] {
                    actual.fill(0x89617234);
                    expected.copy_from_slice(&actual);
                    for (out, spans) in [(&mut actual, true), (&mut expected, false)] {
                        let mut c = Canvas::new(out, 96, 101).unwrap();
                        if spans {
                            c = c.with_optical_cache(&optical);
                        }
                        c.set_material_options(85, iteration != 0);
                        c.opacity = opacity;
                        c.set_clip(Rect::new(2, 3, 89, 93));
                        let pair = if composed {
                            MaterialBackdrop::composed(
                                Backdrop::Pixels(&sharp),
                                Backdrop::Pixels(&filtered),
                            )
                        } else {
                            MaterialBackdrop::new(
                                Backdrop::Pixels(&sharp),
                                Backdrop::Pixels(&filtered),
                            )
                        };
                        c.optical_impl(
                            rect,
                            pair,
                            rect,
                            radius,
                            Glass::new(85, 0x24313a, 56).with_roughness(roughness),
                            spans,
                        );
                    }
                    assert_eq!(
                        actual, expected,
                        "radius={radius} roughness={roughness} composed={composed} opacity={opacity}"
                    );
                }
            }
        }
        assert_eq!(optical.stats().unwrap().builds, 1);
        assert!(optical.stats().unwrap().hits > 0);
        const { assert!(cache::WORDS * 4 <= 65536) };
    }

    #[test]
    fn material_context_never_substitutes_an_unrelated_explicit_source() {
        let sharp = vec![0xff0000; 64 * 64];
        let filtered = vec![0x00ff00; 64 * 64];
        let unrelated = vec![0x0000ff; 64 * 64];
        let mut actual = vec![0; 64 * 64];
        let mut expected = actual.clone();
        let r = Rect::new(4, 4, 56, 56);
        for (out, context) in [(&mut actual, true), (&mut expected, false)] {
            let mut c = Canvas::new(out, 64, 64).unwrap();
            if context {
                c = c.with_material_backdrop(MaterialBackdrop::new(
                    Backdrop::Pixels(&sharp),
                    Backdrop::Pixels(&filtered),
                ));
            }
            c.optical_glass(
                r,
                Backdrop::Pixels(&unrelated),
                r,
                28,
                Glass::new(85, 0, 0).with_roughness(96),
            );
        }
        assert_eq!(actual, expected);
    }
}
