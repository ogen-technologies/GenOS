//! Bounded geometry-only cache. No source pixel, colour, application identity,
//! position or permission enters this storage; every draw samples its live source.
use super::{Glass, PROFILE_ONE, profile, reflection_alpha, rim};
use crate::raster::rounded::corner_inset;
use core::cell::{RefCell, RefMut};

/// Caller-owned words, included in the renderer's existing memory budget.
pub use gen_graphics::glass::cache_layout::WORDS;
use gen_graphics::glass::cache_layout::{
    CORNER_SAMPLES, MAX_EDGE as EDGE, MAX_RADIUS as RADIUS, RAY_WORDS, RAYS, SLOT_WORDS, SLOTS,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::raster) struct Key {
    radius: u8,
    strength: u8,
    concentration: u8,
}
impl Key {
    pub(super) fn new(radius: i32, strength: u8, concentration: u8) -> Option<Self> {
        (2..=RADIUS as i32).contains(&radius).then_some(Self {
            radius: radius as u8,
            strength,
            concentration: concentration.min(100),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub hits: u64,
    pub builds: u64,
}
struct Entries<'a> {
    words: &'a mut [u32],
    keys: [Option<Key>; SLOTS],
    // MRU first, deterministic bounded replacement without a wrapping clock.
    order: [usize; SLOTS],
    stats: Stats,
}
/// A cache belongs to one renderer. Optional borrowers cannot cause reentrant
/// panics: contention falls back to the exact uncached optical calculation.
pub struct OpticalCache<'a> {
    entries: RefCell<Entries<'a>>,
}
impl<'a> OpticalCache<'a> {
    pub fn new(words: &'a mut [u32]) -> Option<Self> {
        if words.len() < WORDS {
            return None;
        }
        words[..WORDS].fill(0);
        Some(Self {
            entries: RefCell::new(Entries {
                words: &mut words[..WORDS],
                keys: [None; SLOTS],
                order: [0, 1, 2, 3],
                stats: Stats::default(),
            }),
        })
    }
    pub fn stats(&self) -> Option<Stats> {
        self.entries.try_borrow().ok().map(|e| e.stats)
    }
}

// Erase the backing-store lifetime, not its bounds or borrow. Canvas can hold
// a short shared reference while the renderer owns the longer-lived memory.
pub(in crate::raster) trait Store {
    fn prepare(&self, key: Key, allow_build: bool) -> Option<Plan<'_>>;
}
impl Store for OpticalCache<'_> {
    fn prepare(&self, key: Key, allow_build: bool) -> Option<Plan<'_>> {
        let mut entries = self.entries.try_borrow_mut().ok()?;
        let index = if let Some(i) = entries.keys.iter().position(|k| *k == Some(key)) {
            entries.stats.hits = entries.stats.hits.saturating_add(1);
            i
        } else {
            if !allow_build {
                return None;
            }
            let i = entries.order[SLOTS - 1];
            // Publish the key only after a complete, bounded plan is built.
            entries.keys[i] = None;
            build(
                &mut entries.words[i * SLOT_WORDS..(i + 1) * SLOT_WORDS],
                key,
            )?;
            entries.keys[i] = Some(key);
            entries.stats.builds = entries.stats.builds.saturating_add(1);
            i
        };
        let rank = entries.order.iter().position(|&i| i == index)?;
        entries.order[..=rank].rotate_right(1);
        let optics = Glass::new(key.strength, 0, 0)
            .with_concentration(key.concentration)
            .geometry(i32::from(key.radius));
        Some(Plan {
            words: RefMut::map(entries, |e| {
                &mut e.words[index * SLOT_WORDS..(index + 1) * SLOT_WORDS]
            }),
            radius: usize::from(key.radius),
            edge: ((optics.edge_q8 + 127) / 256) as usize,
            reach_q8: optics.reflection_reach_q8(),
        })
    }
}

pub(in crate::raster) struct Plan<'a> {
    words: RefMut<'a, [u32]>,
    radius: usize,
    edge: usize,
    reach_q8: i32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Ray {
    pub displacement: [i32; 2],
    pub reflection: [i32; 2],
    pub alpha: u8,
    pub white: u8,
}
pub(super) enum Lookup {
    Ray(Ray),
    Interior,
    Miss,
}
impl Plan<'_> {
    pub(super) fn lookup(&self, x: usize, y: usize, width: usize, height: usize) -> Lookup {
        if x >= width || y >= height {
            return Lookup::Miss;
        }
        let (dx, dy) = (x.min(width - 1 - x), y.min(height - 1 - y));
        let at = if dx < self.radius && dy < self.radius {
            let row = self.words[dy];
            let start = ((row >> 16) & 255) as usize;
            let end = start + (row >> 24) as usize;
            if dx < start {
                // Outside the rounded coverage. Keep the general reference
                // path for callers probing such a coordinate.
                return Lookup::Miss;
            }
            if dx >= end {
                return Lookup::Interior;
            }
            RAYS + ((row & 0xffff) as usize + dx - start) * RAY_WORDS
        } else if dx < dy && dx < self.edge {
            RADIUS + dx * RAY_WORDS
        } else if dy <= dx && dy < self.edge {
            RADIUS + (EDGE + dy) * RAY_WORDS
        } else {
            return Lookup::Interior;
        };
        let (a, b) = (self.words[at], self.words[at + 1]);
        let (right, bottom) = (x * 2 + 1 > width, y * 2 + 1 > height);
        let (sx, sy) = (if right { 1 } else { -1 }, if bottom { 1 } else { -1 });
        let quadrant = usize::from(right) + usize::from(bottom) * 2;
        let (nx, ny) = (sx * (b & 2047) as i32, sy * ((b >> 11) & 2047) as i32);
        let reach = self.reach_q8;
        Lookup::Ray(Ray {
            displacement: [sx * (a & 8191) as i32, sy * ((a >> 13) & 8191) as i32],
            reflection: [nx * reach / 1024, ny * reach / 1024],
            alpha: ((a >> 26) | ((b >> 22) & 1) << 6) as u8,
            white: match quadrant {
                0 => (b >> 24) as u8,
                3 => 64,
                _ => white(nx, ny),
            },
        })
    }
}

fn build(words: &mut [u32], key: Key) -> Option<()> {
    let radius = i32::from(key.radius);
    let glass = Glass::new(key.strength, 0, 0).with_concentration(key.concentration);
    let optics = glass.geometry(radius);
    let edge = (optics.edge_q8 + 127) / 256;
    let mut count = 0;
    for y in 0..radius {
        let start = (corner_inset(i64::from(radius), i64::from(y)) / 256) as i32;
        let first = count;
        for x in start..radius {
            let Some((nx, ny, depth)) = rim(
                x * 256 + 128,
                y * 256 + 128,
                radius * 2,
                radius * 2,
                radius,
                optics.edge_q8,
            ) else {
                break;
            };
            if count == CORNER_SAMPLES {
                return None;
            }
            let at = RAYS + count * RAY_WORDS;
            words[at..at + RAY_WORDS].copy_from_slice(&pack(
                nx.abs(),
                ny.abs(),
                depth,
                radius,
                glass,
            ));
            count += 1;
        }
        words[y as usize] = first as u32 | (start as u32) << 16 | ((count - first) as u32) << 24;
    }
    for i in 0..edge as usize {
        for (axis, nx, ny) in [(0, 1024, 0), (1, 0, 1024)] {
            let at = RADIUS + (axis * EDGE + i) * RAY_WORDS;
            words[at..at + RAY_WORDS].copy_from_slice(&pack(
                nx,
                ny,
                i as i32 * 256 + 128,
                radius,
                glass,
            ));
        }
    }
    Some(())
}

fn white(nx: i32, ny: i32) -> u8 {
    let light = ((-nx * 614 - ny * 819) / 1024).clamp(0, 1024);
    let light = light * light / 1024;
    (64 + 191 * (light * light / 1024) / 1024) as u8
}

fn pack(nx: i32, ny: i32, depth: i32, radius: i32, glass: Glass) -> [u32; RAY_WORDS] {
    let optics = glass.geometry(radius);
    let (shift, fresnel) = profile(optics.fraction(depth));
    let shift = i64::from(shift) * i64::from(optics.thickness_q8) / i64::from(PROFILE_ONE);
    let dx = i64::from(nx) * shift / 1024;
    let dy = i64::from(ny) * shift / 1024;
    let alpha = reflection_alpha(fresnel, glass.strength());
    // The wider crown needs at most 1,576 exact corner samples at r64.
    // Keep four plans below 64 KiB by storing two 13-bit Q8 displacements,
    // two 11-bit integer normals, a 7-bit Fresnel alpha and the bright quadrant.
    // Normals reconstruct reflection/light with the original integer rounding;
    // no quantization, source pixels or private data enter this representation.
    debug_assert!((0..8192).contains(&dx) && (0..8192).contains(&dy));
    debug_assert!((0..=1024).contains(&nx) && (0..=1024).contains(&ny));
    [
        dx as u32 | (dy as u32) << 13 | (u32::from(alpha) & 63) << 26,
        nx as u32
            | (ny as u32) << 11
            | u32::from(alpha >> 6) << 22
            | u32::from(white(-nx, -ny)) << 24,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rect, raster::rounded::Rows};
    use alloc::vec;

    fn reference(x: i32, y: i32, w: i32, h: i32, radius: i32, glass: Glass) -> Option<Ray> {
        let optics = glass.geometry(radius);
        let (nx, ny, depth) = rim(x * 256 + 128, y * 256 + 128, w, h, radius, optics.edge_q8)?;
        let (shift, fresnel) = profile(optics.fraction(depth));
        let shift = i64::from(shift) * i64::from(optics.thickness_q8) / i64::from(PROFILE_ONE);
        let reach = i64::from(optics.reflection_reach_q8());
        let light = ((-nx * 614 - ny * 819) / 1024).clamp(0, 1024);
        let light = light * light / 1024;
        Some(Ray {
            displacement: [
                (i64::from(nx) * shift / 1024) as i32,
                (i64::from(ny) * shift / 1024) as i32,
            ],
            reflection: [
                (i64::from(nx) * reach / 1024) as i32,
                (i64::from(ny) * reach / 1024) as i32,
            ],
            alpha: reflection_alpha(fresnel, glass.strength()),
            white: (64 + 191 * (light * light / 1024) / 1024) as u8,
        })
    }

    #[test]
    fn every_supported_radius_fits_and_mirrors_exact_rays_for_even_odd_and_rectangular_shapes() {
        let mut words = vec![0; WORDS];
        let cache = OpticalCache::new(&mut words).unwrap();
        for radius in 2..=RADIUS as i32 {
            for strength in [1, 37, 100] {
                for concentration in [0, 1, 37, 67, 99, 100] {
                    let plan = cache
                        .prepare(Key::new(radius, strength, concentration).unwrap(), true)
                        .unwrap();
                    for (w, h) in [
                        (radius * 2, radius * 2),
                        (radius * 2 + 13, radius * 2 + 8),
                        (radius * 2 + 14, radius * 2 + 9),
                    ] {
                        let rect = Rect::new(0, 0, w, h);
                        for row in Rows::new(rect, radius, (0, 0), rect) {
                            for x in row.x0..row.x1 {
                                let expected = reference(
                                    x as i32,
                                    row.y as i32,
                                    w,
                                    h,
                                    radius,
                                    Glass::new(strength, 0, 0).with_concentration(concentration),
                                );
                                match plan.lookup(x, row.y, w as usize, h as usize) {
                                    Lookup::Ray(ray) => assert_eq!(
                                        Some(ray),
                                        expected,
                                        "r={radius}, strength={strength}, x={x}, y={}",
                                        row.y
                                    ),
                                    Lookup::Interior => assert_eq!(expected, None),
                                    Lookup::Miss => panic!(
                                        "visible corner was not cached: r={radius}, x={x}, y={}",
                                        row.y
                                    ),
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn replacement_admission_and_reentrant_fallback_keep_the_cache_bounded() {
        let mut memory = vec![0xdeadbeef; WORDS + 2];
        let cache = OpticalCache::new(&mut memory[1..WORDS + 1]).unwrap();
        for radius in [12, 23, 34, 45] {
            drop(
                cache
                    .prepare(Key::new(radius, 50, 0).unwrap(), true)
                    .unwrap(),
            );
        }
        assert_eq!(cache.stats(), Some(Stats { builds: 4, hits: 0 }));
        assert!(cache.prepare(Key::new(56, 50, 0).unwrap(), false).is_none());
        drop(cache.prepare(Key::new(12, 50, 0).unwrap(), false).unwrap());
        drop(cache.prepare(Key::new(56, 50, 0).unwrap(), true).unwrap());
        assert!(cache.prepare(Key::new(23, 50, 0).unwrap(), false).is_none());
        let held = cache.prepare(Key::new(12, 50, 0).unwrap(), false).unwrap();
        assert!(cache.prepare(Key::new(12, 50, 0).unwrap(), true).is_none());
        assert!(cache.stats().is_none());
        drop(held);
        assert_eq!(cache.stats(), Some(Stats { builds: 5, hits: 2 }));
        assert!(Key::new(65, 50, 0).is_none());
        assert!(Key::new(-1, 50, 0).is_none());
        assert_eq!(memory[0], 0xdeadbeef);
        assert_eq!(memory[WORDS + 1], 0xdeadbeef);
        assert!(OpticalCache::new(&mut memory[..WORDS - 1]).is_none());
    }
}
