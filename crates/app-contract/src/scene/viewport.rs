//! View-owned chrome preferences; the compositor owns their geometry and input.
//! Units are logical, never framebuffer pixels. App nodes are content-local.
use crate::AppError;

pub const SYSTEM_HEADER_HEIGHT: u16 = 64;
pub const TITLEBAR_HEIGHT: u16 = 64;
pub const NAVIGATION_INSET: u16 = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewChrome {
    pub system_header: Visibility,
    /// Optional native app identity/close row, inside the application window.
    pub titlebar: Visibility,
    /// The view has a parent. Native back sends AppEvent::Back, never closes
    /// the app or synthesizes a node activation. Reset for each new scene.
    pub can_go_back: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Insets {
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
    pub left: u16,
}

/// Host-admitted content geometry. Pixels and privileged chrome never enter
/// app coordinates. A nonzero revision identifies one coalesced layout request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportMetrics {
    pub width: u16,
    pub height: u16,
    pub insets: Insets,
    pub scale_milli: u16,
    pub text_scale_milli: u16,
    pub revision: u32,
}
impl ViewportMetrics {
    pub const MAX_WIDTH: u16 = 1600;
    pub const MAX_HEIGHT: u16 = 1200;
    pub const fn legacy() -> Self {
        Self {
            width: 480,
            height: 640,
            insets: Insets {
                top: 0,
                right: 0,
                bottom: 0,
                left: 0,
            },
            scale_milli: 1000,
            text_scale_milli: 1000,
            revision: 0,
        }
    }
    pub fn validate(self) -> Result<(), AppError> {
        if self.revision == 0
            || self.width == 0
            || self.height == 0
            || self.width > Self::MAX_WIDTH
            || self.height > Self::MAX_HEIGHT
            || !(250..=8000).contains(&self.scale_milli)
            || !(500..=3000).contains(&self.text_scale_milli)
            || u32::from(self.insets.left) + u32::from(self.insets.right) >= u32::from(self.width)
            || u32::from(self.insets.top) + u32::from(self.insets.bottom) >= u32::from(self.height)
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
    pub fn same_geometry(self, other: Self) -> bool {
        Self {
            revision: other.revision,
            ..self
        } == other
    }
}
impl ViewChrome {
    pub const fn safe_insets(self) -> Insets {
        Insets {
            top: match self.system_header {
                Visibility::Visible => SYSTEM_HEADER_HEIGHT,
                Visibility::Hidden => 0,
            },
            bottom: NAVIGATION_INSET,
            left: 0,
            right: 0,
        }
    }
    pub const fn titlebar_height(self) -> u16 {
        match self.titlebar {
            Visibility::Visible => TITLEBAR_HEIGHT,
            Visibility::Hidden => 0,
        }
    }
    pub const fn content_top(self) -> u16 {
        self.safe_insets().top + self.titlebar_height()
    }
    pub(super) fn bits(self) -> u8 {
        u8::from(self.system_header == Visibility::Hidden)
            | (u8::from(self.titlebar == Visibility::Hidden) << 1)
            | (u8::from(self.can_go_back) << 2)
    }
    pub(super) fn from_bits(bits: u8) -> Result<Self, AppError> {
        if bits & !7 != 0 {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            can_go_back: bits & 4 != 0,
            system_header: if bits & 1 == 0 {
                Visibility::Visible
            } else {
                Visibility::Hidden
            },
            titlebar: if bits & 2 == 0 {
                Visibility::Visible
            } else {
                Visibility::Hidden
            },
        })
    }
}
