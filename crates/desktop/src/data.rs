//! GDS/1: typed local publications. "Public" means explicitly shared with the
//! owner's widgets, never anonymously readable or automatically cloud-visible.
use gen_policy::App;
pub const TEXT_BYTES: usize = 80;
pub const MAX_TTL: u64 = 3600;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Text {
    bytes: [u8; TEXT_BYTES],
    len: u8,
}
impl Text {
    pub const EMPTY: Self = Self {
        bytes: [0; TEXT_BYTES],
        len: 0,
    };
    pub fn new(value: &str) -> Result<Self, DataError> {
        if value.len() > TEXT_BYTES
            || value.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(DataError::Invalid);
        }
        let mut text = Self::EMPTY;
        text.bytes[..value.len()].copy_from_slice(value.as_bytes());
        text.len = value.len() as u8;
        Ok(text)
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    Text(Text),
    Number(i64),
    Flag(bool),
}
impl Value {
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        match self {
            Self::Text(t) => {
                t.bytes.zeroize();
                t.len = 0;
            }
            Self::Number(n) => n.zeroize(),
            Self::Flag(b) => b.zeroize(),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Flag,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Field {
    Uptime = 0,
    Accesses = 1,
    Decisions = 2,
    NotePreview = 3,
    NoteCount = 4,
    AtlasStatus = 5,
    CaptureStatus = 6,
    Application(gen_app_contract::AppId, u8, Kind) = 7,
}
impl Field {
    pub const COUNT: usize = Self::ALL.len();
    pub const ALL: [Self; 7] = [
        Self::Uptime,
        Self::Accesses,
        Self::Decisions,
        Self::NotePreview,
        Self::NoteCount,
        Self::AtlasStatus,
        Self::CaptureStatus,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Uptime => "Temps de session",
            Self::Accesses => "Accès autorisés",
            Self::Decisions => "Décisions de sécurité",
            Self::NotePreview => "Aperçu de note",
            Self::NoteCount => "Notes enregistrées",
            Self::AtlasStatus => "État d’Atlas",
            Self::CaptureStatus => "État de Capture",
            Self::Application(..) => "Donnée d’application",
        }
    }
    pub const fn owner(self) -> Option<App> {
        match self {
            Self::NotePreview | Self::NoteCount => Some(App::Notes),
            Self::AtlasStatus => Some(App::Atlas),
            Self::CaptureStatus => Some(App::Capture),
            _ => None,
        }
    }
    pub const fn kind(self) -> Kind {
        if let Self::Application(_, _, kind) = self {
            return kind;
        }
        if matches!(
            self,
            Self::NotePreview | Self::AtlasStatus | Self::CaptureStatus
        ) {
            Kind::Text
        } else {
            Kind::Number
        }
    }
    pub const fn builtin_index(self) -> Option<usize> {
        match self {
            Self::Uptime => Some(0),
            Self::Accesses => Some(1),
            Self::Decisions => Some(2),
            Self::NotePreview => Some(3),
            Self::NoteCount => Some(4),
            Self::AtlasStatus => Some(5),
            Self::CaptureStatus => Some(6),
            Self::Application(..) => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataError {
    Invalid,
    WrongPublisher,
    NotShared,
    Locked,
    Expired,
    Missing,
    ClockRollback,
}
#[derive(Clone, Copy)]
struct Record {
    value: Value,
    expires: u64,
    published: u64,
}
#[derive(Clone)]
pub struct Broker {
    shared: [bool; Field::COUNT],
    records: [Option<Record>; Field::COUNT],
    revision: u64,
}
impl Default for Broker {
    fn default() -> Self {
        Self::new()
    }
}
impl Broker {
    pub const fn new() -> Self {
        let mut shared = [false; Field::COUNT];
        let mut index = 0;
        while index < Field::COUNT {
            shared[index] = Field::ALL[index].owner().is_none();
            index += 1;
        }
        Self {
            shared,
            records: [None; Field::COUNT],
            revision: 0,
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn shared(&self, field: Field) -> bool {
        field.builtin_index().is_some_and(|i| self.shared[i])
    }
    /// Administrative consent only; never exposed as an application syscall.
    pub fn grant(&mut self, field: Field, enabled: bool) {
        let Some(index) = field.builtin_index() else {
            return;
        };
        self.shared[index] = enabled;
        if let Some(record) = self.records[index].as_mut() {
            record.value.clear();
        }
        self.records[index] = None; // Revocation removes retained content.
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn revoke_private(&mut self) {
        for f in Field::ALL {
            if f.owner().is_some() {
                self.grant(f, false);
            }
        }
    }
    pub fn publish(
        &mut self,
        caller: App,
        field: Field,
        value: Value,
        now: u64,
        ttl: u64,
    ) -> Result<(), DataError> {
        if field.owner() != Some(caller) {
            return Err(DataError::WrongPublisher);
        }
        if !self.shared(field) {
            return Err(DataError::NotShared);
        }
        let kind = match value {
            Value::Text(_) => Kind::Text,
            Value::Number(_) => Kind::Number,
            Value::Flag(_) => Kind::Flag,
        };
        if kind != field.kind() || ttl == 0 || ttl > MAX_TTL {
            return Err(DataError::Invalid);
        }
        let expires = now.checked_add(ttl).ok_or(DataError::Invalid)?;
        self.records[field.builtin_index().ok_or(DataError::Invalid)?] = Some(Record {
            value,
            expires,
            published: now,
        });
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    pub fn read(&self, field: Field, now: u64, locked: bool) -> Result<Value, DataError> {
        if locked {
            return Err(DataError::Locked);
        }
        if !self.shared(field) {
            return Err(DataError::NotShared);
        }
        let record = self.records[field.builtin_index().ok_or(DataError::Invalid)?]
            .ok_or(DataError::Missing)?;
        if now < record.published {
            return Err(DataError::Invalid);
        }
        if now >= record.expires {
            return Err(DataError::Expired);
        }
        Ok(record.value)
    }
    /// Wire envelope: GDS1, field:u16 LE, kind:u8 (0 text,1 i64,2 bool),
    /// reserved:u8=0, TTL:u32 LE, payload. Identity is *not* in the envelope.
    pub fn publish_wire(&mut self, caller: App, bytes: &[u8], now: u64) -> Result<(), DataError> {
        if bytes.len() < 12
            || bytes.len() > 12 + TEXT_BYTES
            || &bytes[..4] != b"GDS1"
            || bytes[7] != 0
        {
            return Err(DataError::Invalid);
        }
        let id = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        let field = *Field::ALL.get(id).ok_or(DataError::Invalid)?;
        let ttl =
            u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| DataError::Invalid)?) as u64;
        let payload = &bytes[12..];
        let value = match bytes[6] {
            0 => Value::Text(Text::new(
                core::str::from_utf8(payload).map_err(|_| DataError::Invalid)?,
            )?),
            1 if payload.len() == 8 => Value::Number(i64::from_le_bytes(
                payload.try_into().map_err(|_| DataError::Invalid)?,
            )),
            2 if payload == [0] || payload == [1] => Value::Flag(payload[0] == 1),
            _ => return Err(DataError::Invalid),
        };
        self.publish(caller, field, value, now, ttl)
    }
}
