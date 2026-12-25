//! Owned notification projections. Private text is erased when a projection is
//! replaced or discarded; routes carry identities rather than private content.
use crate::{AppId, Text};

pub const CAPACITY: usize = 32;

/// Origins are owned by the supervisor, never selected by a publishing app.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    System,
    Application,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Conversation {
        subscription: u64,
        conversation: u64,
    },
    Call {
        subscription: u64,
        call: u64,
    },
    /// A durable history identity is never a live modem call capability.
    CallHistory {
        subscription: u64,
        entry: u64,
    },
    System {
        code: u16,
    },
    /// Only the supervisor supplies the application identity.
    Application {
        application: AppId,
        channel: u16,
    },
    /// Projection-only public metadata: no route, subscription, journal or call
    /// identity remains. This is never an activation or persistence target.
    Summary {
        origin: Origin,
    },
}
impl Target {
    pub const fn valid(self) -> bool {
        match self {
            Self::Conversation {
                subscription,
                conversation,
            } => subscription != 0 && conversation != 0,
            Self::Call { subscription, call } => subscription != 0 && call != 0,
            Self::CallHistory {
                subscription,
                entry,
            } => subscription != 0 && entry != 0,
            Self::System { code } => code != 0,
            Self::Application { channel, .. } => channel != 0,
            Self::Summary { .. } => false,
        }
    }
    pub const fn public_title(self) -> &'static str {
        match self {
            Self::Conversation { .. } => "Nouveau message",
            Self::Call { .. } => "Appel",
            Self::CallHistory { .. } => "Historique des appels",
            Self::System { .. } => "Notification système",
            Self::Application { .. } => "Notification d’application",
            Self::Summary {
                origin: Origin::System,
            } => "Notification système",
            Self::Summary {
                origin: Origin::Application,
            } => "Notification d’application",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    pub id: u64,
    pub revision: u64,
    pub security_epoch: u64,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Entry {
    pub token: Token,
    pub source: AppId,
    pub target: Target,
    pub count: u16,
    pub at: u64,
    pub pinned: bool,
    pub private: bool,
    pub title: Text<64>,
    pub body: Text<160>,
}
impl Drop for Entry {
    fn drop(&mut self) {
        self.title.clear();
        self.body.clear();
    }
}

pub struct Projection {
    pub revision: u64,
    pub entries: [Option<Entry>; CAPACITY],
    pub alert: Option<Alert>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Alert {
    pub token: Token,
    pub banner: bool,
    pub sound: bool,
    pub vibration: bool,
}
impl Default for Projection {
    fn default() -> Self {
        Self {
            revision: 0,
            entries: core::array::from_fn(|_| None),
            alert: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activation {
    Open(Target),
    Authenticate(Target),
    PublicCall { subscription: u64, call: u64 },
}

impl Entry {
    pub const fn origin(&self) -> Origin {
        match self.target {
            Target::Application { .. } => Origin::Application,
            Target::Summary { origin } => origin,
            // Communications are published from committed system journals,
            // independently of the app publication permission and wire.
            _ => Origin::System,
        }
    }
    pub fn redact(&mut self) {
        self.target = Target::Summary {
            origin: self.origin(),
        };
        self.title.clear();
        self.body.clear();
        self.title = Text::literal(self.target.public_title());
        self.private = false;
    }
}

/// Caller-local channel registration and publication. IDs and delivery sequence
/// are stable app-owned counters; they are not capabilities or OS identities.
pub mod application;
pub mod management;
