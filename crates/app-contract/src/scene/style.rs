//! Semantic Gen-UIX vocabulary. Applications cannot provide shaders, textures,
//! colours or system controls through these tokens.
use crate::AppError;

pub const BOTTOM: u16 = 0x8000;
pub const STRETCH: u16 = 0x4000;
pub const CONTENT: u16 = 0x3fff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Surface {
    /// Neutral translucent material, using the system's filtered backdrop.
    Glass,
    /// Recessed neutral glass; opacity remains controlled by the system.
    Inset,
    /// Glass with a restrained state accent, never a solid app-coloured panel.
    Accent,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum TextStyle {
    Title,
    Section,
    Body,
    Caption,
    Muted,
    Accent,
    Number,
    Status,
    CaptionCenter,
    BodyCenter,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Tone {
    Accent,
    Quiet,
    Danger,
}
/// Telephone field presentation, independent of any particular app.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum PhoneStyle {
    Field,
    Display,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Symbol {
    Phone = 1,
    Person,
    Message,
    Camera,
    Note,
    Compass,
    Plus,
    Back,
    Check,
    Trash,
    Send,
    Erase,
    Lock,
    Arrow,
    Locate,
    SwitchCamera,
    Search,
}
impl Symbol {
    pub fn from_raw(value: u16) -> Result<Self, AppError> {
        Ok(match value {
            1 => Self::Phone,
            2 => Self::Person,
            3 => Self::Message,
            4 => Self::Camera,
            5 => Self::Note,
            6 => Self::Compass,
            7 => Self::Plus,
            8 => Self::Back,
            9 => Self::Check,
            10 => Self::Trash,
            11 => Self::Send,
            12 => Self::Erase,
            13 => Self::Lock,
            14 => Self::Arrow,
            15 => Self::Locate,
            16 => Self::SwitchCamera,
            17 => Self::Search,
            _ => return Err(AppError::Invalid),
        })
    }
    pub const fn styled(self, tone: Tone) -> u16 {
        self as u16 | ((tone as u16) << 8)
    }
}
