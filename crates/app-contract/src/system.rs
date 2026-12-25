//! Read-only projection. Identity, credentials and authority never cross EL0.
use crate::{AppError, Text};
pub use gen_system::locale::{KeyboardLayout, Language};
pub const CONTEXT_BYTES: usize = 64;
/// Explicit account navigation link for built-in scenes. It opens trusted UI;
/// it cannot authenticate, change identity or grant a feature.
pub const ACCOUNT_ACTION: u16 = 0xfffe;
pub use gen_system::account::Feature;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemContext {
    pub language: Language,
    pub keyboard: KeyboardLayout,
    pub account: bool,
    /// Local authenticated persistence is independent of cloud identity.
    pub persistent_data: bool,
    pub hour_24: bool,
    pub utc_offset: i32,
    pub timezone: Text<48>,
}
impl Default for SystemContext {
    fn default() -> Self {
        Self {
            language: Language::French,
            keyboard: KeyboardLayout::Azerty,
            account: false,
            persistent_data: false,
            hour_24: true,
            utc_offset: 0,
            timezone: Text::literal("Etc/UTC"),
        }
    }
}
impl SystemContext {
    pub fn allows(self, feature: Feature) -> bool {
        match feature {
            Feature::TemporaryData => true,
            Feature::PersistentData | Feature::SaveContact => self.persistent_data || self.account,
            Feature::Cloud => false,
        }
    }
    pub fn encode(self) -> [u8; CONTEXT_BYTES] {
        self.encode_version(1)
    }
    /// Additive protocol selected by SYSTEM_CONTEXT_V2. Legacy applications
    /// still receive exactly OGCX v1 from their original syscall.
    pub fn encode_v2(self) -> [u8; CONTEXT_BYTES] {
        self.encode_version(2)
    }
    fn encode_version(self, version: u8) -> [u8; CONTEXT_BYTES] {
        let mut out = [0; CONTEXT_BYTES];
        out[..4].copy_from_slice(b"OGCX");
        out[4] = version;
        out[5] = self.language as u8;
        out[6] = self.keyboard as u8;
        out[7] = u8::from(self.account) | u8::from(self.hour_24) << 1;
        if version == 2 {
            out[7] |= u8::from(self.persistent_data) << 2;
        }
        out[8..12].copy_from_slice(&self.utc_offset.to_le_bytes());
        let name = self.timezone.as_str().as_bytes();
        out[12] = name.len() as u8;
        out[13..13 + name.len()].copy_from_slice(name);
        out
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != CONTEXT_BYTES
            || &bytes[..4] != b"OGCX"
            || !matches!(bytes[4], 1 | 2)
            || bytes[7] & !(if bytes[4] == 1 { 3 } else { 7 }) != 0
            || bytes[12] > 48
        {
            return Err(AppError::Invalid);
        }
        let end = 13 + usize::from(bytes[12]);
        if bytes[end..].iter().any(|b| *b != 0) {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            language: Language::decode(bytes[5]).map_err(|_| AppError::Invalid)?,
            keyboard: KeyboardLayout::decode(bytes[6]).map_err(|_| AppError::Invalid)?,
            account: bytes[7] & 1 != 0,
            persistent_data: if bytes[4] == 1 {
                bytes[7] & 1 != 0
            } else {
                bytes[7] & 4 != 0
            },
            hour_24: bytes[7] & 2 != 0,
            utc_offset: i32::from_le_bytes(bytes[8..12].try_into().map_err(|_| AppError::Invalid)?),
            timezone: Text::new(
                core::str::from_utf8(&bytes[13..end]).map_err(|_| AppError::Invalid)?,
            )?,
        })
    }
}
