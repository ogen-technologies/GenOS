use crate::APP_CAPACITY;

/// Persistent identity. Package verification derives it from publisher and bundle.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct AppId(pub [u8; 32]);
#[allow(non_upper_case_globals)]
impl AppId {
    const fn builtin(n: u8) -> Self {
        let mut bytes = [0; 32];
        bytes[31] = n;
        Self(bytes)
    }
    pub const Atlas: Self = Self::builtin(1);
    pub const Camera: Self = Self::builtin(2);
    pub const Notes: Self = Self::builtin(3);
    pub const Settings: Self = Self::builtin(4);
    pub const Phone: Self = Self::builtin(5);
    pub const Contacts: Self = Self::builtin(6);
    pub const Messages: Self = Self::builtin(7);
    /// Optional native authoring tool. Its principal is registered dynamically
    /// after restoring the registry; persisted legacy slots remain unchanged.
    pub const Studio: Self = Self::builtin(8);
    /// Optional service principal; no application window or launcher entry.
    pub const Assistant: Self = Self::builtin(9);
    /// Host system tool, independent of persistent registry indexes and EL0 subjects.
    pub const Terminal: Self = Self::builtin(10);
    pub const fn hosted(self) -> bool {
        matches!(self, Self::Settings | Self::Terminal)
    }
    pub const ALL: [Self; 7] = [
        Self::Settings,
        Self::Atlas,
        Self::Camera,
        Self::Notes,
        Self::Phone,
        Self::Contacts,
        Self::Messages,
    ];
    pub const DOCK: [Self; 4] = [Self::Phone, Self::Contacts, Self::Camera, Self::Messages];
    /// Built-in brand metadata shared by the registry and the system renderer.
    /// External applications supply their own accent through the manifest.
    pub const fn builtin_icon_color(self) -> Option<u32> {
        match self {
            Self::Settings => Some(0xc6daef),
            Self::Terminal => Some(0x82e6c6),
            Self::Atlas => Some(0x86caff),
            Self::Camera => Some(0xb9a2ff),
            Self::Notes => Some(0xffd18e),
            Self::Phone => Some(0x88edc0),
            Self::Contacts => Some(0xffafa5),
            Self::Messages => Some(0x88e2ec),
            Self::Studio => Some(0xa9caff),
            Self::Assistant => Some(0xb6dacb),
            _ => None,
        }
    }
    pub const fn subject(self) -> Option<Subject> {
        match self {
            Self::Atlas => Some(Subject::Atlas),
            Self::Camera => Some(Subject::Capture),
            Self::Notes => Some(Subject::Notes),
            Self::Phone => Some(Subject::Phone),
            Self::Contacts => Some(Subject::Contacts),
            Self::Messages => Some(Subject::Messages),
            _ => None,
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Settings => "Paramètres",
            Self::Terminal => "Terminal",
            Self::Atlas => "Atlas",
            Self::Camera => "Appareil photo",
            Self::Notes => "Notes",
            Self::Phone => "Téléphone",
            Self::Contacts => "Contacts",
            Self::Messages => "Messagerie",
            Self::Studio => "Studio",
            Self::Assistant => "Assistant",
            _ => "Application",
        }
    }
    pub const fn description(self) -> &'static str {
        match self {
            Self::Settings => "Réglages système",
            Self::Terminal => "Console et commandes OGEN",
            Self::Atlas => "Espace personnel",
            Self::Notes => "Notes privées",
            Self::Camera => "Pilote caméra à raccorder",
            Self::Phone => "Service téléphonique à raccorder",
            Self::Contacts => "Carnet de contacts privé",
            Self::Messages => "Service de messages à raccorder",
            Self::Studio => "Créer des applications natives",
            Self::Assistant => "Assistant local optionnel",
            _ => "Application installée",
        }
    }
    pub const fn ready(self) -> bool {
        matches!(
            self,
            Self::Settings
                | Self::Atlas
                | Self::Camera
                | Self::Notes
                | Self::Phone
                | Self::Contacts
                | Self::Messages
                | Self::Studio
                | Self::Terminal
        )
    }
    pub fn reserved(self) -> bool {
        self.0[..31].iter().all(|b| *b == 0)
    }
}

/// Runtime principal. A slot alone never proves identity; generations never wrap.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Subject {
    slot: u8,
    generation: u64,
}
#[allow(non_upper_case_globals)]
impl Subject {
    pub const Atlas: Self = Self {
        slot: 0,
        generation: 1,
    };
    pub const Capture: Self = Self {
        slot: 1,
        generation: 1,
    };
    pub const Notes: Self = Self {
        slot: 2,
        generation: 1,
    };
    /// Legacy development fixtures, not the installed application catalogue.
    pub const ALL: [Self; 3] = [Self::Atlas, Self::Capture, Self::Notes];
    pub const Phone: Self = Self {
        slot: 3,
        generation: 1,
    };
    pub const Contacts: Self = Self {
        slot: 4,
        generation: 1,
    };
    pub const Messages: Self = Self {
        slot: 5,
        generation: 1,
    };
    /// Immutable OS application principals; distinct from development fixtures.
    pub const BUILTIN: [Self; 6] = [
        Self::Atlas,
        Self::Capture,
        Self::Notes,
        Self::Phone,
        Self::Contacts,
        Self::Messages,
    ];
    pub const fn builtin_permissions(self) -> crate::Permissions {
        use crate::{Permissions, Resource};
        match self {
            // Preserve the declared contract of the original development fixtures.
            Self::Atlas | Self::Capture | Self::Notes => Permissions::ALL,
            Self::Phone => Permissions::NONE
                .with(Resource::Cellular)
                .with(Resource::Microphone)
                .with(Resource::Calls)
                .with(Resource::CallHistory),
            Self::Messages => Permissions::NONE
                .with(Resource::Cellular)
                .with(Resource::MessagesRead)
                .with(Resource::MessagesSend),
            // Its own private address book requires no cross-application access.
            _ => Permissions::NONE,
        }
    }
    pub const fn new(slot: usize, generation: u64) -> Option<Self> {
        if slot < APP_CAPACITY && generation > 0 {
            Some(Self {
                slot: slot as u8,
                generation,
            })
        } else {
            None
        }
    }
    pub const fn index(self) -> usize {
        self.slot as usize
    }
    pub const fn generation(self) -> u64 {
        self.generation
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Atlas => "ATLAS",
            Self::Capture => "CAPTURE",
            Self::Notes => "NOTES",
            Self::Phone => "PHONE",
            Self::Contacts => "CONTACTS",
            Self::Messages => "MESSAGES",
            _ => "APP",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(value))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppInstanceId {
    pub subject: Subject,
    pub generation: u64,
}

impl core::fmt::Debug for AppId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let name = match *self {
            Self::Settings => "Settings",
            Self::Terminal => "Terminal",
            Self::Atlas => "Atlas",
            Self::Camera => "Camera",
            Self::Notes => "Notes",
            Self::Phone => "Phone",
            Self::Contacts => "Contacts",
            Self::Messages => "Messages",
            Self::Studio => "Studio",
            Self::Assistant => "Assistant",
            _ => "",
        };
        if !name.is_empty() {
            return f.write_str(name);
        }
        f.write_str("AppId(")?;
        for byte in self.0 {
            core::write!(f, "{byte:02x}")?;
        }
        f.write_str(")")
    }
}
impl core::fmt::Debug for Subject {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match *self {
            Self::Atlas => f.write_str("Atlas"),
            Self::Capture => f.write_str("Capture"),
            Self::Notes => f.write_str("Notes"),
            _ => f
                .debug_struct("Subject")
                .field("slot", &self.slot)
                .field("generation", &self.generation)
                .finish(),
        }
    }
}
