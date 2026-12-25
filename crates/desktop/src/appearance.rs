//! Local presentation preferences, independent of permissions and hardware.
mod visual;
pub use visual::{ColorTarget, GlassStyle, Palette, Rgb, Theme, Visual};
pub const DEFAULT_REFRACTION: u8 = 90;
pub const REFRACTION_PRESETS: [(u8, &str); 3] = [(0, "Plat"), (45, "Doux"), (90, "Intense")];
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Handedness {
    #[default]
    Right = 0,
    Left = 1,
}
impl Handedness {
    pub const ALL: [Self; 2] = [Self::Right, Self::Left];
    pub const fn mirrored(self) -> bool {
        matches!(self, Self::Left)
    }
    pub const fn direction(self, physical: i32) -> i32 {
        if self.mirrored() {
            physical.saturating_neg()
        } else {
            physical
        }
    }
    pub const fn x(self, x: i32, width: i32, canvas_width: i32) -> i32 {
        if self.mirrored() {
            canvas_width.saturating_sub(x).saturating_sub(width)
        } else {
            x
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Right => "Droitier",
            Self::Left => "Gaucher",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum NavigationAnimation {
    #[default]
    Slide = 0,
    Fade = 1,
    None = 2,
}
impl NavigationAnimation {
    pub const ALL: [Self; 3] = [Self::Slide, Self::Fade, Self::None];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slide => "Glissement",
            Self::Fade => "Fondu",
            Self::None => "Aucune",
        }
    }
}
