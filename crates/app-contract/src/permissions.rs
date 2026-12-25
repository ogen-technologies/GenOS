/// Existing discriminants are persistent: append new resources, never reorder.
pub const LEGACY_RESOURCE_COUNT: usize = 17;
pub const RESOURCE_COUNT: usize = 22;
const _: () = assert!(RESOURCE_COUNT < u32::BITS as usize);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    LocationApproximate,
    LocationPrecise,
    CameraFront,
    CameraRear,
    Microphone,
    Wifi,
    Cellular,
    Bluetooth,
    Contacts,
    FilesRead,
    FilesWrite,
    ClipboardRead,
    ClipboardWrite,
    DataShare,
    Motion,
    Usb,
    Internet,
    Calls,
    CallHistory,
    MessagesRead,
    MessagesSend,
    Notifications,
}

impl Resource {
    pub const ALL: [Self; RESOURCE_COUNT] = [
        Self::LocationApproximate,
        Self::LocationPrecise,
        Self::CameraFront,
        Self::CameraRear,
        Self::Microphone,
        Self::Wifi,
        Self::Cellular,
        Self::Bluetooth,
        Self::Contacts,
        Self::FilesRead,
        Self::FilesWrite,
        Self::ClipboardRead,
        Self::ClipboardWrite,
        Self::DataShare,
        Self::Motion,
        Self::Usb,
        Self::Internet,
        Self::Calls,
        Self::CallHistory,
        Self::MessagesRead,
        Self::MessagesSend,
        Self::Notifications,
    ];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn key(self) -> &'static str {
        match self {
            Self::LocationApproximate => "gps-approx",
            Self::LocationPrecise => "gps",
            Self::CameraFront => "camera-front",
            Self::CameraRear => "camera",
            Self::Microphone => "micro",
            Self::Wifi => "wifi",
            Self::Cellular => "cellular",
            Self::Bluetooth => "bluetooth",
            Self::Contacts => "contacts",
            Self::FilesRead => "files-read",
            Self::FilesWrite => "files-write",
            Self::ClipboardRead => "clipboard-read",
            Self::ClipboardWrite => "clipboard-write",
            Self::DataShare => "share",
            Self::Motion => "motion",
            Self::Usb => "usb",
            Self::Internet => "internet",
            Self::Calls => "calls",
            Self::CallHistory => "call-history",
            Self::MessagesRead => "messages-read",
            Self::MessagesSend => "messages-send",
            Self::Notifications => "notifications",
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::LocationApproximate => "GPS APPROXIMATIF",
            Self::LocationPrecise => "GPS PRECIS",
            Self::CameraFront => "CAMERA AVANT",
            Self::CameraRear => "CAMERA ARRIERE",
            Self::Microphone => "MICROPHONE",
            Self::Wifi => "WI-FI",
            Self::Cellular => "RESEAU MOBILE",
            Self::Bluetooth => "BLUETOOTH",
            Self::Contacts => "CONTACTS",
            Self::FilesRead => "FICHIERS / LIRE",
            Self::FilesWrite => "FICHIERS / ECRIRE",
            Self::ClipboardRead => "PRESSE-PAPIER / LIRE",
            Self::ClipboardWrite => "PRESSE-PAPIER / ECRIRE",
            Self::DataShare => "PARTAGE DE DONNEES",
            Self::Motion => "MOUVEMENT",
            Self::Usb => "USB / DONNEES",
            Self::Internet => "INTERNET",
            Self::Calls => "APPELS / PASSER",
            Self::CallHistory => "HISTORIQUE DES APPELS",
            Self::MessagesRead => "MESSAGES / LIRE",
            Self::MessagesSend => "MESSAGES / ENVOYER",
            Self::Notifications => "NOTIFICATIONS",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|resource| resource.key() == value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Deny,
    Once,
    Foreground,
    Always,
}

impl Mode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Deny => "REFUSE",
            Self::Once => "UNE FOIS",
            Self::Foreground => "AU PREMIER PLAN",
            Self::Always => "AUTORISE",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rule {
    pub mode: Mode,
    pub expires_at: Option<u64>,
}

impl Rule {
    pub const DENY: Self = Self {
        mode: Mode::Deny,
        expires_at: None,
    };
    pub const fn new(mode: Mode, expires_at: Option<u64>) -> Self {
        Self { mode, expires_at }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub struct Permissions(u32);
impl Permissions {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self((1 << RESOURCE_COUNT) - 1);
    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }
    pub const fn bits(self) -> u32 {
        self.0
    }
    pub const fn contains(self, resource: Resource) -> bool {
        self.0 & (1 << resource.index()) != 0
    }
    pub const fn with(self, resource: Resource) -> Self {
        Self(self.0 | (1 << resource.index()))
    }
}
