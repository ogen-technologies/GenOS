//! Signed executable and viewport requirements. A declaration is a compatibility
//! contract, never evidence that a device or renderer has been qualified.
use crate::AppError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum ExecutableArchitecture {
    Aarch64 = 183,
    X86_64 = 62,
}
impl ExecutableArchitecture {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Aarch64 => "aarch64",
            Self::X86_64 => "x86_64",
        }
    }
}
pub const SURFACE_COMPACT: u8 = 1;
pub const SURFACE_WINDOWED: u8 = 2;
pub const INPUT_TOUCH: u8 = 1;
pub const INPUT_POINTER: u8 = 2;
pub const INPUT_KEYBOARD: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportConstraints {
    pub min_width: u16,
    pub min_height: u16,
    pub max_width: u16,
    pub max_height: u16,
}
impl ViewportConstraints {
    pub fn validate(self) -> Result<(), AppError> {
        if self.min_width == 0
            || self.min_height == 0
            || self.min_width > self.max_width
            || self.min_height > self.max_height
            || self.max_width > 1600
            || self.max_height > 1200
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
    pub const fn contains(self, width: u16, height: u16) -> bool {
        width >= self.min_width
            && width <= self.max_width
            && height >= self.min_height
            && height <= self.max_height
    }
    /// A window can use less than the available work area while preserving its
    /// signed maximum. Compact/fullscreen surfaces instead require `contains`.
    pub const fn fits_capacity(self, width: u16, height: u16) -> bool {
        width >= self.min_width && height >= self.min_height
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExecutableTarget {
    pub architecture: ExecutableArchitecture,
    /// Bit 0 compact, bit 1 windowed. No implicit wildcard.
    pub surfaces: u8,
    pub viewport: ViewportConstraints,
    /// Required input capabilities, not capabilities granted to the application.
    pub required_inputs: u8,
}
impl ExecutableTarget {
    pub const LEGACY: Self = Self {
        architecture: ExecutableArchitecture::Aarch64,
        surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
        viewport: ViewportConstraints {
            min_width: 480,
            min_height: 640,
            max_width: 480,
            max_height: 640,
        },
        required_inputs: 0,
    };
    pub fn validate(self) -> Result<(), AppError> {
        self.viewport.validate()?;
        if self.surfaces == 0 || self.surfaces & !3 != 0 || self.required_inputs & !7 != 0 {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
}
