//! Bounded local visual preferences. No pixels, hardware, permissions or I/O.

/// A validated RGB colour; alpha belongs to the system material, not a theme.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(u32);
impl Rgb {
    pub const fn new(rgb: u32) -> Self {
        Self(rgb & 0xffffff)
    }
    pub const fn channels(r: u8, g: u8, b: u8) -> Self {
        Self((r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
    pub const fn value(self) -> u32 {
        self.0
    }
    pub const fn channel(self, index: usize) -> u8 {
        match index {
            0 => (self.0 >> 16) as u8,
            1 => (self.0 >> 8) as u8,
            _ => self.0 as u8,
        }
    }
    pub fn with_channel(self, index: usize, value: u8) -> Self {
        let mut channels = [self.channel(0), self.channel(1), self.channel(2)];
        if let Some(channel) = channels.get_mut(index) {
            *channel = value;
        }
        Self::channels(channels[0], channels[1], channels[2])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ColorTarget {
    Top,
    Bottom,
    OrbOne,
    OrbTwo,
    OrbThree,
    Strands,
    Grain,
    Glass,
}
impl ColorTarget {
    pub const WALLPAPER: [Self; 7] = [
        Self::Top,
        Self::Bottom,
        Self::OrbOne,
        Self::OrbTwo,
        Self::OrbThree,
        Self::Strands,
        Self::Grain,
    ];
    pub const fn title(self) -> (&'static str, &'static str) {
        match self {
            Self::Top => ("Fond supérieur", "Upper background"),
            Self::Bottom => ("Fond inférieur", "Lower background"),
            Self::OrbOne => ("Orbe 1", "Orb 1"),
            Self::OrbTwo => ("Orbe 2", "Orb 2"),
            Self::OrbThree => ("Orbe 3", "Orb 3"),
            Self::Strands => ("Lignes de lumière", "Light strands"),
            Self::Grain => ("Grain lumineux", "Light grain"),
            Self::Glass => ("Teinte du verre", "Glass tint"),
        }
    }
}

/// The original seven procedural colours, including its subtle detail layers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette([Rgb; 7]);
impl Palette {
    pub const ORIGINAL: Self = Self([
        Rgb::new(0x080e1b),
        Rgb::new(0x101327),
        Rgb::new(0x237469),
        Rgb::new(0x594284),
        Rgb::new(0x263e7e),
        Rgb::new(0xa7c7ef),
        Rgb::new(0xb4c9eb),
    ]);
    pub const fn color(self, target: ColorTarget) -> Rgb {
        if matches!(target, ColorTarget::Glass) {
            Rgb::new(0x202226)
        } else {
            self.0[target as usize]
        }
    }
    pub fn with_color(mut self, target: ColorTarget, color: Rgb) -> Self {
        if !matches!(target, ColorTarget::Glass) {
            self.0[target as usize] = color;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GlassStyle {
    refraction: u8,
    transparency: u8,
    border: u8,
    concentration: u8,
    tint: Option<Rgb>,
}
impl GlassStyle {
    pub const DEFAULT: Self = Self {
        refraction: super::DEFAULT_REFRACTION,
        transparency: 100,
        border: 0,
        concentration: 75,
        tint: None,
    };
    pub const fn refraction(self) -> u8 {
        self.refraction
    }
    pub const fn transparency(self) -> u8 {
        self.transparency
    }
    pub const fn border(self) -> u8 {
        self.border
    }
    /// 0: the original convex bubble; 100: a narrow optical bevel.
    /// This changes the refractive crown, never the drawn outline.
    pub const fn concentration(self) -> u8 {
        self.concentration
    }
    pub fn with_concentration(mut self, value: u8) -> Self {
        self.concentration = value.min(100);
        self
    }
    /// Migration baseline for records written before native optical shaping.
    pub(crate) fn historical() -> Self {
        Self {
            transparency: 78,
            border: 1,
            concentration: 0,
            ..Self::DEFAULT
        }
    }
    pub const fn tint(self) -> Option<Rgb> {
        self.tint
    }
    pub fn with_refraction(mut self, value: u8) -> Self {
        self.refraction = value.min(100);
        self
    }
    pub fn with_transparency(mut self, value: u8) -> Self {
        self.transparency = value.min(100);
        self
    }
    pub fn with_border(mut self, value: u8) -> Self {
        self.border = value.min(4);
        self
    }
    pub const fn with_tint(mut self, value: Option<Rgb>) -> Self {
        self.tint = value;
        self
    }
    /// Calibrate each role against the historical transparency reference 78,
    /// independently of theme defaults. Endpoints are clear / opaque, in u16.
    pub fn opacity(self, original: u8) -> u8 {
        if self.transparency >= 78 {
            (u16::from(original) * u16::from(100 - self.transparency) / 22) as u8
        } else {
            (u16::from(original)
                + u16::from(255 - original) * u16::from(78 - self.transparency) / 78)
                as u8
        }
    }
    pub fn color(self, original: u32) -> u32 {
        self.tint.map_or(original, Rgb::value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Visual {
    pub glass: GlassStyle,
    pub wallpaper: Palette,
}
impl Visual {
    pub const DEFAULT: Self = Self {
        glass: GlassStyle::DEFAULT,
        wallpaper: Palette::ORIGINAL,
    };
    pub const ENCODED_BYTES: usize = 28;
    pub(crate) const LEGACY_BYTES: usize = 27;
    pub fn color(self, target: ColorTarget) -> Rgb {
        if target == ColorTarget::Glass {
            self.glass.tint.unwrap_or(Rgb::new(0x202226))
        } else {
            self.wallpaper.color(target)
        }
    }
    pub fn with_color(mut self, target: ColorTarget, color: Rgb) -> Self {
        if target == ColorTarget::Glass {
            self.glass = self.glass.with_tint(Some(color));
        } else {
            self.wallpaper = self.wallpaper.with_color(target, color);
        }
        self
    }
    /// Refraction keeps its historical byte in OGDP. This extension is canonical.
    pub(crate) fn encode(self) -> [u8; Self::ENCODED_BYTES] {
        let mut bytes = [0; Self::ENCODED_BYTES];
        bytes[0] = self.glass.transparency;
        bytes[1] = self.glass.border;
        bytes[2] = u8::from(self.glass.tint.is_some());
        for (i, color) in core::iter::once(self.glass.tint.unwrap_or(Rgb::new(0)))
            .chain(self.wallpaper.0)
            .enumerate()
        {
            bytes[3 + i * 3..6 + i * 3].copy_from_slice(&[
                color.channel(0),
                color.channel(1),
                color.channel(2),
            ]);
        }
        bytes[27] = self.glass.concentration;
        bytes
    }
    pub(crate) fn decode(refraction: u8, bytes: &[u8]) -> Option<Self> {
        if !matches!(bytes.len(), Self::LEGACY_BYTES | Self::ENCODED_BYTES)
            || refraction > 100
            || bytes[0] > 100
            || bytes[1] > 4
            || bytes[2] > 1
            || bytes.get(27).is_some_and(|v| *v > 100)
        {
            return None;
        }
        let rgb = |i| Rgb::channels(bytes[i], bytes[i + 1], bytes[i + 2]);
        if bytes[2] == 0 && rgb(3).value() != 0 {
            return None;
        }
        Some(Self {
            glass: GlassStyle {
                refraction,
                transparency: bytes[0],
                border: bytes[1],
                concentration: bytes.get(27).copied().unwrap_or(0),
                tint: (bytes[2] == 1).then(|| rgb(3)),
            },
            wallpaper: Palette(core::array::from_fn(|i| rgb(6 + i * 3))),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Theme {
    Ogen,
    Ocean,
    Dawn,
    Aurora,
}
impl Theme {
    pub const ALL: [Self; 4] = [Self::Ogen, Self::Ocean, Self::Dawn, Self::Aurora];
    pub const fn title(self) -> (&'static str, &'static str) {
        match self {
            Self::Ogen => ("OGEN", "OGEN"),
            Self::Ocean => ("Océan", "Ocean"),
            Self::Dawn => ("Aube", "Dawn"),
            Self::Aurora => ("Aurore", "Aurora"),
        }
    }
    pub fn apply(self, mut visual: Visual) -> Visual {
        let (colors, tint) = match self {
            Self::Ogen => (Palette::ORIGINAL, None),
            Self::Ocean => (
                Palette(
                    [
                        0x071421, 0x0a2033, 0x236b82, 0x294e88, 0x246f67, 0xa3dfef, 0xb7d7e7,
                    ]
                    .map(Rgb::new),
                ),
                Some(Rgb::new(0x83d0e3)),
            ),
            Self::Dawn => (
                Palette(
                    [
                        0x211323, 0x25162d, 0x9c645c, 0x725b99, 0x5b608f, 0xf3d8d2, 0xe9cbd9,
                    ]
                    .map(Rgb::new),
                ),
                Some(Rgb::new(0xe3b8bd)),
            ),
            Self::Aurora => (
                Palette(
                    [
                        0x091b20, 0x152139, 0x398773, 0x675593, 0x356e9c, 0xc5e7df, 0xc4d4ef,
                    ]
                    .map(Rgb::new),
                ),
                Some(Rgb::new(0xa3dbc8)),
            ),
        };
        visual.wallpaper = colors;
        visual.glass = visual.glass.with_tint(tint);
        visual
    }
    pub fn selected(self, visual: Visual) -> bool {
        let preset = self.apply(visual);
        preset == visual
    }
}
