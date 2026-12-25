//! Private presentation values for an observed eUICC, including an empty card.
//! Identifiers select supervisor-owned authority; none grants access by itself.
use super::Failure;
use crate::Text;

pub const CARDS: usize = 2;
pub const PROFILES: usize = 8;
pub const ROUTES: usize = 4;
pub const ACTIVATION_BYTES: usize = 516;
pub const CONFIRMATION_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkRoute {
    pub id: u64,
    pub generation: u64,
    pub revision: u64,
}
impl NetworkRoute {
    pub fn valid(self) -> bool {
        self.id != 0 && self.generation != 0 && self.revision != 0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Management {
    Enable,
    Disable,
    Delete,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Start {
        euicc: u64,
        route: NetworkRoute,
    },
    Consent {
        operation: u64,
        revision: u64,
        accepted: bool,
    },
    Cancel {
        operation: u64,
        revision: u64,
    },
    Recover {
        operation: u64,
        revision: u64,
        route: NetworkRoute,
    },
    Manage {
        euicc: u64,
        profile: u64,
        action: Management,
        route: NetworkRoute,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    ReadingCard,
    Authenticating,
    AwaitConsent,
    Downloading,
    Installing,
    Notifying,
    Cancelling,
    Reconciling,
    Complete,
    Unknown,
    Rejected,
}
impl Phase {
    pub const fn terminal(self) -> bool {
        matches!(self, Self::Complete | Self::Unknown | Self::Rejected)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pending {
    pub operation: u64,
    pub revision: u64,
    pub euicc: u64,
    pub phase: Phase,
    pub can_cancel: bool,
    pub can_recover: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Card {
    pub id: u64,
    pub slot: u8,
    pub port: u8,
    pub can_install: bool,
    pub can_manage: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileState {
    Enabled,
    Disabled,
    Unknown,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    pub id: u64,
    pub euicc: u64,
    pub name: Text<64>,
    pub state: ProfileState,
}
impl Drop for Profile {
    fn drop(&mut self) {
        self.name.clear();
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route {
    pub identity: NetworkRoute,
    pub label: Text<48>,
}
impl Drop for Route {
    fn drop(&mut self) {
        self.label.clear();
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    pub operator: Text<32>,
    pub profile: Text<64>,
    pub confirmation_required: bool,
}
impl Drop for Offer {
    fn drop(&mut self) {
        self.operator.clear();
        self.profile.clear();
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub generation: u64,
    pub revision: u64,
    pub allowed: bool,
    pub cards: [Option<Card>; CARDS],
    pub profiles: [Option<Profile>; PROFILES],
    pub routes: [Option<Route>; ROUTES],
    pub pending: Option<Pending>,
    pub offer: Option<Offer>,
    pub error: Option<Failure>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            generation: 0,
            revision: 0,
            allowed: false,
            cards: [None; CARDS],
            profiles: [const { None }; PROFILES],
            routes: [const { None }; ROUTES],
            pending: None,
            offer: None,
            error: None,
        }
    }
}
impl Snapshot {
    /// Revocation retains only public slot/capability facts; owned texts erase
    /// themselves before their entries are removed.
    pub fn clear_private(&mut self) {
        self.profiles.fill(None);
        self.routes.fill(None);
        self.offer = None;
        self.pending = None;
    }
    pub fn valid(&self) -> bool {
        if self.generation == 0 || self.revision == 0 {
            return false;
        }
        for (i, card) in self
            .cards
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.as_ref().map(|c| (i, c)))
        {
            if card.id == 0 || self.cards[..i].iter().flatten().any(|c| c.id == card.id) {
                return false;
            }
        }
        for (i, p) in self
            .profiles
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
        {
            if p.id == 0
                || !self.cards.iter().flatten().any(|c| c.id == p.euicc)
                || self.profiles[..i].iter().flatten().any(|v| v.id == p.id)
            {
                return false;
            }
        }
        for (i, r) in self
            .routes
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.as_ref().map(|r| (i, r)))
        {
            if !r.identity.valid()
                || self.routes[..i]
                    .iter()
                    .flatten()
                    .any(|v| v.identity.id == r.identity.id)
            {
                return false;
            }
        }
        if self.pending.is_some_and(|p| {
            p.operation == 0
                || p.revision == 0
                || !self.cards.iter().flatten().any(|c| c.id == p.euicc)
        }) {
            return false;
        }
        self.offer.is_some() == self.pending.is_some_and(|p| p.phase == Phase::AwaitConsent)
    }
}
