//! Catalogue selection is advisory. The executable loader still validates the
//! signed package, CPU architecture, ABI and resource permissions on install.
use alloc::string::String;
use gen_app_contract::{AppError, AppId};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture {
    Aarch64,
    X86_64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Surface {
    Compact,
    Windowed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub architecture: Architecture,
    pub scene_abi: u16,
    pub surface: Surface,
    pub width: u16,
    pub height: u16,
    pub inputs: u8,
}
impl Default for Target {
    fn default() -> Self {
        Self {
            architecture: Architecture::Aarch64,
            scene_abi: gen_app_contract::ABI_VERSION,
            surface: Surface::Compact,
            width: 480,
            height: 640,
            inputs: 1,
        }
    }
}
impl Target {
    pub fn validate(self) -> Result<(), AppError> {
        if !gen_app_contract::supported_abi(self.scene_abi)
            || self.width == 0
            || self.width > 1600
            || self.height == 0
            || self.height > 1200
            || self.inputs & !7 != 0
        {
            return Err(AppError::Unsupported);
        }
        Ok(())
    }
    /// Explicit public query with bounded enum/digest inputs; no device IDs,
    /// account secrets, or raw publisher URL fragments enter the request.
    pub fn catalogue_path(self, after: Option<AppId>) -> Result<String, AppError> {
        use core::fmt::Write;
        self.validate()?;
        let mut path = String::with_capacity(224);
        let architecture = match self.architecture {
            Architecture::Aarch64 => "aarch64",
            Architecture::X86_64 => "x86_64",
        };
        let surface = match self.surface {
            Surface::Compact => "compact",
            Surface::Windowed => "windowed",
        };
        let _ = write!(
            path,
            "/catalog/v1?architecture={architecture}&sceneAbi={}&surface={surface}&width={}&height={}&inputs={}",
            self.scene_abi, self.width, self.height, self.inputs
        );
        if let Some(after) = after {
            if after.reserved() {
                return Err(AppError::Invalid);
            }
            path.push_str("&after=");
            path.push_str(&crate::hex(&after.0));
        }
        Ok(path)
    }
    pub(crate) fn accepts(self, item: &Value) -> Result<bool, AppError> {
        let Some(value) = item.get("compatibility") else {
            // GAPP catalogue v1 predates this projection. Its only admitted
            // executable format was AArch64; install never trusts this fallback.
            return Ok(self.architecture == Architecture::Aarch64);
        };
        if value.get("version").and_then(Value::as_u64) != Some(1)
            || value.get("binary").and_then(Value::as_str) != Some("ogen-elf64-v1")
        {
            return Err(AppError::Unsupported);
        }
        let architecture = value
            .get("architecture")
            .and_then(Value::as_str)
            .ok_or(AppError::Invalid)?;
        let abi = value
            .get("sceneAbi")
            .and_then(Value::as_u64)
            .ok_or(AppError::Invalid)?;
        if !matches!(abi, 2..=6) {
            return Err(AppError::Unsupported);
        }
        let surfaces = value
            .get("surfaces")
            .and_then(Value::as_array)
            .ok_or(AppError::Invalid)?;
        if surfaces.is_empty()
            || surfaces.len() > 2
            || surfaces
                .iter()
                .any(|s| !matches!(s.as_str(), Some("compact" | "windowed")))
            || (surfaces.len() == 2 && surfaces[0] == surfaces[1])
        {
            return Err(AppError::Invalid);
        }
        let architecture = match architecture {
            "aarch64" => Architecture::Aarch64,
            "x86_64" if abi >= 5 => Architecture::X86_64,
            _ => return Err(AppError::Unsupported),
        };
        let modern = abi >= 5;
        if value.get("adaptation").and_then(Value::as_str)
            != Some(if modern { "viewport-v1" } else { "host-scene" })
        {
            return Err(AppError::Unsupported);
        }
        let mut viewport_ok = true;
        if modern {
            let v = value.get("viewport").ok_or(AppError::Invalid)?;
            let dimension = |key| -> Result<u16, AppError> {
                u16::try_from(
                    v.get(key)
                        .and_then(Value::as_u64)
                        .ok_or(AppError::Invalid)?,
                )
                .map_err(|_| AppError::Invalid)
            };
            let viewport = gen_app_contract::ViewportConstraints {
                min_width: dimension("minWidth")?,
                min_height: dimension("minHeight")?,
                max_width: dimension("maxWidth")?,
                max_height: dimension("maxHeight")?,
            };
            viewport.validate()?;
            let inputs = value
                .get("requiredInputs")
                .and_then(Value::as_u64)
                .ok_or(AppError::Invalid)?;
            if inputs > 7 {
                return Err(AppError::Invalid);
            }
            viewport_ok = (match self.surface {
                Surface::Compact => viewport.contains(self.width, self.height),
                Surface::Windowed => viewport.fits_capacity(self.width, self.height),
            }) && inputs as u8 & !self.inputs == 0;
        }
        Ok(self.architecture == architecture
            && abi <= u64::from(self.scene_abi)
            && viewport_ok
            && surfaces.iter().any(|s| {
                s.as_str()
                    == Some(match self.surface {
                        Surface::Compact => "compact",
                        Surface::Windowed => "windowed",
                    })
            }))
    }
}
