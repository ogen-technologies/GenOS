//! Bounded optical material, independent of a device, UI scene or app ABI.
//! Air/glass eta = 1/1.5; the rounded rim's normal reaches sin(theta)=0.98.
//! GPU evaluates Snell and Schlick; software interpolates this Q14 profile.
//! A convex crown opens its normal throughout the rim, with a smooth outer tip.
//! Reproduce its LUT with `python3 scripts/bake_glass_profile.py`.

pub const MAX_STRENGTH: u8 = 100;
pub const PROFILE_ONE: i32 = 16384;
/// The optical crown occupies half the corner radius, with a fixed work bound.
/// Keep its middle flat: this changes the refractive zone, never foregrounds.
pub const MAX_EDGE: i32 = 18;
pub const MIN_EDGE_Q8: i32 = 2 * 256;
pub const MAX_EDGE_Q8: i32 = MAX_EDGE * 256;
pub const MAX_THICKNESS_Q8: i32 = MAX_EDGE * 512;

/// Shared reservation contract for the optional CPU optical geometry cache.
/// UI storage and HAL display preflight must account for the same fixed budget.
pub mod cache_layout {
    pub const SLOTS: usize = 4;
    pub const MAX_RADIUS: usize = 64;
    pub const MAX_EDGE: usize = super::MAX_EDGE as usize;
    pub const CORNER_SAMPLES: usize = 1600;
    pub const RAY_WORDS: usize = 2;
    pub const RAYS: usize = MAX_RADIUS + MAX_EDGE * 2 * RAY_WORDS;
    pub const SLOT_WORDS: usize = RAYS + CORNER_SAMPLES * RAY_WORDS;
    pub const WORDS: usize = SLOTS * SLOT_WORDS;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Glass {
    strength: u8,
    concentration: u8,
    pub tint: u32,
    pub tint_alpha: u8,
    /// Fraction of the already filtered backdrop; independent of transmission.
    pub roughness: u8,
}
impl Glass {
    pub const fn new(strength: u8, tint: u32, tint_alpha: u8) -> Self {
        Self {
            strength: if strength > MAX_STRENGTH {
                MAX_STRENGTH
            } else {
                strength
            },
            concentration: 0,
            tint: tint & 0xffffff,
            tint_alpha,
            roughness: 0,
        }
    }
    pub const fn strength(self) -> u8 {
        self.strength
    }
    pub const fn concentration(self) -> u8 {
        self.concentration
    }
    pub const fn with_concentration(mut self, value: u8) -> Self {
        self.concentration = if value > 100 { 100 } else { value };
        self
    }
    pub const fn with_roughness(mut self, roughness: u8) -> Self {
        self.roughness = roughness;
        self
    }
    /// Fold the neutral air/glass F0 (up to 4%) into the existing tint draw.
    /// A dark neutral coating must not act as pure black absorption. This
    /// brightens transmission without another draw, texture read or pixel pass.
    /// Clear and flat endpoints keep their exact original representation.
    pub fn with_surface_reflection(mut self) -> Self {
        let reflected = u32::from(self.strength) * 10 / 100;
        if reflected == 0 || self.tint_alpha == 0 {
            return self;
        }
        let opacity = u32::from(self.tint_alpha) + 1;
        let base = (256 - opacity) * (256 - reflected) / 256;
        let tint = opacity * (256 - reflected) / 256;
        let total = 256 - base;
        let channel =
            |shift: u32| (((self.tint >> shift) & 255u32) * tint + 255 * reflected) / total;
        self.tint = (channel(16) << 16) | (channel(8) << 8) | channel(0);
        self.tint_alpha = (total - 1) as u8;
        self
    }
    pub fn geometry(self, radius: i32) -> Geometry {
        let original = (radius / 2).clamp(2, MAX_EDGE) * 256;
        let edge_q8 = original - (original - MIN_EDGE_Q8) * i32::from(self.concentration) / 100;
        Geometry {
            edge: (edge_q8 + 255) / 256,
            edge_q8,
            thickness_q8: edge_q8 * 2 * i32::from(self.strength) / 100,
        }
    }
}

/// Shared neutral angular reflection, gain 1.5, capped at 96/255. The base
/// profile is at most PROFILE_ONE; the bounded product fits in i32.
pub fn reflection_alpha(fresnel: i32, strength: u8) -> u8 {
    (fresnel.clamp(0, PROFILE_ONE) * i32::from(strength.min(MAX_STRENGTH)) * 255 * 3
        / (PROFILE_ONE * 200))
        .min(96) as u8
}

/// Draw parameter 5: filtered source in the high byte, roughness in the low
/// byte. Zero keeps the original single-source representation. Resource IDs
/// are stripped before encoding the unchanged 88-byte shader instance.
pub const fn sampling(filtered: crate::ImageId, roughness: u8) -> i32 {
    ((filtered.0 as i32) << 8) | roughness as i32
}

pub const fn filtered_source(draw: &crate::Draw) -> crate::ImageId {
    let id = draw.parameters[5] >> 8;
    if id == 0 {
        draw.image
    } else {
        crate::ImageId(id as u16)
    }
}

pub const fn valid_sampling(parameter: i32) -> bool {
    parameter == 0 || (parameter >= 0 && matches!(parameter >> 8, 1 | 2 | 3 | 6))
}

#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// Conservative whole-pixel work bound for contiguous interior spans.
    pub edge: i32,
    /// Physical optical width, independent of any drawn outline, in Q8.
    pub edge_q8: i32,
    pub thickness_q8: i32,
}
impl Geometry {
    pub fn fraction(self, depth_q8: i32) -> i32 {
        1024 - depth_q8.clamp(0, self.edge_q8) * 1024 / self.edge_q8
    }
    pub fn reflection_reach_q8(self) -> i32 {
        self.edge_q8 * 3 / 2
    }
}

/// Old trusted producers used whole logical units. Normalize both forms at
/// the instance boundary; the current shader consumes one canonical Q8 width.
pub fn canonical_edge_q8(wire: i32) -> Option<i32> {
    if (2..=MAX_EDGE).contains(&wire) {
        Some(wire * 256)
    } else if (MIN_EDGE_Q8..=MAX_EDGE_Q8).contains(&wire) {
        Some(wire)
    } else {
        None
    }
}

/// (lateral displacement / thickness, angular Fresnel contribution), Q14.
/// F0=0.04 is represented by the neutral base material, not an opaque rim.
const PROFILE: [(u16, u16); 129] = [
    (0, 0),
    (83, 0),
    (166, 0),
    (248, 0),
    (330, 0),
    (411, 0),
    (492, 0),
    (572, 0),
    (652, 0),
    (731, 0),
    (810, 0),
    (889, 0),
    (968, 0),
    (1047, 0),
    (1125, 0),
    (1203, 0),
    (1281, 0),
    (1359, 0),
    (1437, 0),
    (1514, 0),
    (1592, 0),
    (1670, 0),
    (1748, 0),
    (1825, 0),
    (1903, 0),
    (1981, 0),
    (2059, 0),
    (2137, 0),
    (2215, 0),
    (2294, 0),
    (2372, 0),
    (2451, 0),
    (2530, 0),
    (2610, 0),
    (2689, 0),
    (2769, 0),
    (2850, 0),
    (2930, 0),
    (3011, 1),
    (3092, 1),
    (3174, 1),
    (3256, 1),
    (3339, 1),
    (3422, 2),
    (3506, 2),
    (3590, 3),
    (3674, 3),
    (3759, 4),
    (3845, 5),
    (3931, 6),
    (4018, 7),
    (4106, 8),
    (4194, 9),
    (4283, 11),
    (4373, 13),
    (4463, 15),
    (4554, 18),
    (4646, 21),
    (4739, 24),
    (4832, 28),
    (4927, 32),
    (5022, 37),
    (5118, 42),
    (5215, 48),
    (5313, 54),
    (5412, 62),
    (5512, 70),
    (5613, 79),
    (5715, 89),
    (5818, 101),
    (5922, 113),
    (6027, 127),
    (6133, 142),
    (6241, 159),
    (6349, 177),
    (6459, 197),
    (6570, 218),
    (6683, 242),
    (6796, 268),
    (6911, 296),
    (7027, 327),
    (7145, 360),
    (7264, 396),
    (7384, 434),
    (7505, 476),
    (7628, 521),
    (7753, 570),
    (7879, 621),
    (8006, 677),
    (8134, 737),
    (8264, 800),
    (8395, 868),
    (8528, 940),
    (8662, 1017),
    (8797, 1099),
    (8934, 1185),
    (9072, 1277),
    (9211, 1373),
    (9351, 1475),
    (9492, 1582),
    (9634, 1694),
    (9777, 1812),
    (9921, 1935),
    (10065, 2063),
    (10209, 2196),
    (10354, 2334),
    (10498, 2477),
    (10642, 2625),
    (10786, 2776),
    (10929, 2931),
    (11070, 3089),
    (11209, 3249),
    (11346, 3411),
    (11480, 3573),
    (11611, 3735),
    (11738, 3896),
    (11860, 4054),
    (11977, 4208),
    (12087, 4356),
    (12191, 4497),
    (12287, 4629),
    (12373, 4751),
    (12451, 4861),
    (12518, 4957),
    (12574, 5037),
    (12618, 5102),
    (12650, 5148),
    (12669, 5177),
    (12676, 5186),
];

/// The fraction is the normalized distance through the rim, 0..1024.
pub fn profile(fraction: i32) -> (i32, i32) {
    let t = fraction.clamp(0, 1024) as usize;
    let i = t / 8;
    let (a, b) = PROFILE[i];
    if i == 128 {
        return (i32::from(a), i32::from(b));
    }
    let (c, d) = PROFILE[i + 1];
    let lerp = |a: u16, b: u16| i32::from(a) + (i32::from(b) - i32::from(a)) * (t % 8) as i32 / 8;
    (lerp(a, c), lerp(b, d))
}
