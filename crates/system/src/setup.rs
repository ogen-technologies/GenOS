use crate::{
    Error,
    credential::Method,
    locale::{KeyboardLayout, Language},
    time::TimeZone,
};

pub const SETTINGS_BYTES: usize = 64;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub language: Language,
    pub keyboard: KeyboardLayout,
    pub timezone: TimeZone,
    pub hour_24: bool,
    pub reduced_motion: bool,
    pub high_contrast: bool,
    pub auto_lock: crate::power::AutoLock,
    pub graphics: crate::graphics::Mode,
    pub energy_saver: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self::DEFAULT
    }
}
impl Settings {
    pub const DEFAULT: Self = Self {
        language: Language::French,
        keyboard: KeyboardLayout::Azerty,
        timezone: TimeZone::PARIS,
        hour_24: true,
        reduced_motion: false,
        high_contrast: false,
        auto_lock: crate::power::AutoLock::TwoMinutes,
        graphics: crate::graphics::Mode::Maximum,
        energy_saver: false,
    };
    pub fn encode(self) -> [u8; SETTINGS_BYTES] {
        let mut out = [0; SETTINGS_BYTES];
        out[..5].copy_from_slice(b"OGSC\x02");
        // Maximum keeps the v2 representation for existing configurations.
        // Only the new preferences need v3; the encrypted envelope is unchanged.
        if self.graphics != crate::graphics::Mode::Maximum {
            out[4] = 3;
            out[62] = self.graphics as u8;
        }
        if self.energy_saver {
            out[4] = 4;
            out[62] = self.graphics as u8;
        }
        out[5] = self.language as u8;
        out[6] = self.keyboard as u8;
        out[7] = u8::from(self.hour_24)
            | u8::from(self.reduced_motion) << 1
            | u8::from(self.high_contrast) << 2
            | u8::from(self.energy_saver) << 3;
        let name = self.timezone.name().as_bytes();
        out[8] = name.len() as u8;
        out[9..9 + name.len()].copy_from_slice(name);
        out[63] = self.auto_lock as u8;
        out
    }
    /// Compatibility base for storage alongside the separately authenticated
    /// graphics record. This intentionally omits graphics; ordinary transports
    /// should use encode() so the complete settings value round-trips.
    pub fn encode_legacy(self) -> [u8; SETTINGS_BYTES] {
        Self {
            graphics: crate::graphics::Mode::Maximum,
            energy_saver: false,
            ..self
        }
        .encode()
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != SETTINGS_BYTES
            || &bytes[..4] != b"OGSC"
            || !matches!(bytes[4], 1..=4)
            || bytes[7] & !(if bytes[4] >= 4 { 15 } else { 7 }) != 0
            || bytes[8] > if bytes[4] >= 3 { 53 } else { 54 }
        {
            return Err(Error::Invalid);
        }
        let end = 9 + usize::from(bytes[8]);
        let tail = match bytes[4] {
            1 => 64,
            2 => 63,
            _ => 62,
        };
        if bytes[end..tail].iter().any(|b| *b != 0) {
            return Err(Error::Invalid);
        }
        let name = core::str::from_utf8(&bytes[9..end]).map_err(|_| Error::Invalid)?;
        Ok(Self {
            language: Language::decode(bytes[5])?,
            keyboard: KeyboardLayout::decode(bytes[6])?,
            timezone: TimeZone::find(name).ok_or(Error::Invalid)?,
            hour_24: bytes[7] & 1 != 0,
            reduced_motion: bytes[7] & 2 != 0,
            high_contrast: bytes[7] & 4 != 0,
            auto_lock: if bytes[4] == 1 {
                crate::power::AutoLock::TwoMinutes
            } else {
                crate::power::AutoLock::decode(bytes[63]).ok_or(Error::Invalid)?
            },
            graphics: if bytes[4] >= 3 {
                crate::graphics::Mode::decode(bytes[62]).ok_or(Error::Invalid)?
            } else {
                crate::graphics::Mode::Maximum
            },
            energy_saver: bytes[4] >= 4 && bytes[7] & 8 != 0,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Welcome,
    Language,
    Keyboard,
    TimeZone,
    Method,
    Authenticate,
    RecoveryInput,
    Credential,
    Confirm,
    Creating,
    Recovery,
    RecoveryConfirm,
    Account,
    EndSession,
    Finishing,
}
impl Stage {
    pub fn previous(self) -> Self {
        match self {
            Self::Welcome | Self::Language => Self::Welcome,
            Self::Keyboard => Self::Language,
            Self::TimeZone => Self::Keyboard,
            Self::Method => Self::TimeZone,
            Self::Credential => Self::Method,
            Self::Confirm => Self::Credential,
            Self::RecoveryConfirm => Self::Recovery,
            _ => self,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootPhase {
    Loading,
    FirstRun,
    Locked,
    Resume,
    Ready,
    StorageError,
    EntropyError,
    Temporary,
    IncompatibleStorage,
}

/// Contains no credential, recovery key, token or application data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Projection {
    /// Presentation capability only; the supervisor still authorizes requests.
    pub cloud_available: bool,
    pub retry_after_seconds: u8,
    pub phase: BootPhase,
    pub settings: Settings,
    pub method: Method,
    pub session: crate::account::Session,
}
impl Projection {
    pub const LOADING: Self = Self {
        cloud_available: false,
        retry_after_seconds: 0,
        phase: BootPhase::Loading,
        settings: Settings::DEFAULT,
        method: Method::Pattern,
        session: crate::account::Session::Guest,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Account(crate::account::Intent),
    Provision(Method, Settings),
    Complete,
    Save(Settings),
    Change(Method),
    Recover(Method),
    SignOut,
    EndGuestSession,
}
