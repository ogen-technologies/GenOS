//! Supervisor-selected execution capabilities. Signed package requirements and
//! catalogue filters never select the machine on which code is admitted.
use gen_app_contract::{
    AppError, AppManifest, ExecutableArchitecture, INPUT_KEYBOARD, INPUT_POINTER, INPUT_TOUCH,
    SURFACE_COMPACT, SURFACE_WINDOWED,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExecutionTarget {
    pub architecture: ExecutableArchitecture,
    pub surface: u8,
    pub width: u16,
    pub height: u16,
    pub inputs: u8,
}
impl ExecutionTarget {
    /// Backward-compatible profile for offline ARM tools. Native supervisors
    /// use mount_for/format_for with their admitted BSP capabilities instead.
    pub const LEGACY: Self = Self {
        architecture: ExecutableArchitecture::Aarch64,
        surface: SURFACE_COMPACT,
        width: 480,
        height: 640,
        inputs: INPUT_TOUCH,
    };

    pub fn validate(self) -> Result<Self, AppError> {
        if !matches!(self.surface, SURFACE_COMPACT | SURFACE_WINDOWED)
            || self.width == 0
            || self.height == 0
            || self.width > 1600
            || self.height > 1200
            || self.inputs & !(INPUT_TOUCH | INPUT_POINTER | INPUT_KEYBOARD) != 0
        {
            return Err(AppError::Invalid);
        }
        Ok(self)
    }

    /// Constant-space check also used when reusing a resident verification
    /// receipt: target compatibility is never cached as an authorization grant.
    pub fn accepts(self, manifest: &AppManifest) -> bool {
        let required = manifest.executable_target();
        required.architecture == self.architecture
            && required.surfaces & self.surface != 0
            && required.required_inputs & !self.inputs == 0
            && manifest.target.is_none_or(|target| {
                if self.surface == SURFACE_WINDOWED {
                    target.viewport.fits_capacity(self.width, self.height)
                } else {
                    target.viewport.contains(self.width, self.height)
                }
            })
    }
}
