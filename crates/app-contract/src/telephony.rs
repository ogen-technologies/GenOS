//! Public cellular projections. No secrets, subscriber identity or message body.
pub const MAX_SUBSCRIPTIONS: usize = 4;
pub const MAX_CALLS: usize = 4;
pub const MAX_MESSAGES: usize = 16;
pub const MAX_OPERATIONS: usize = 16;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
        pub struct $name(u64);
        impl $name {
            pub const fn from_raw(value: u64) -> Option<Self> {
                if value == 0 { None } else { Some(Self(value)) }
            }
            pub const fn raw(self) -> u64 {
                self.0
            }
        }
    };
}
identifier!(SubscriptionId);
identifier!(CallId);
identifier!(MessageId);
identifier!(OperationId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimKind {
    Physical { slot: u8 },
    Esim { slot: u8, port: u8 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimState {
    Unknown,
    PinRequired,
    PukRequired,
    Ready,
    PermanentlyBlocked,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Registration {
    Unknown,
    Offline,
    Searching,
    Denied,
    Home,
    Roaming,
    EmergencyOnly,
}
impl Registration {
    pub const fn ordinary_service(self) -> bool {
        matches!(self, Self::Home | Self::Roaming)
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub voice: bool,
    pub sms: bool,
    pub hold: bool,
    pub ims: bool,
    pub emergency: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Subscription {
    pub id: SubscriptionId,
    pub kind: SimKind,
    pub sim: SimState,
    /// Only populated from a real card response; never decremented speculatively.
    pub pin_remaining: Option<u8>,
    pub puk_remaining: Option<u8>,
    pub registration: Registration,
    pub radio_enabled: bool,
    pub capabilities: Capabilities,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallState {
    Dialling,
    Alerting,
    Incoming,
    Active,
    Held,
    Releasing,
    Ended,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Call {
    pub id: CallId,
    pub subscription: SubscriptionId,
    pub network_id: Option<u32>,
    pub state: CallState,
    pub emergency: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageState {
    Submitting,
    Submitted,
    Delivered,
    Failed,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message {
    pub id: MessageId,
    pub subscription: SubscriptionId,
    pub state: MessageState,
    pub network_reference: Option<u8>,
    /// Submission is complete only after every segment has been accepted.
    pub parts_total: u8,
    pub parts_submitted: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub operation: OperationId,
    pub subscription: SubscriptionId,
    pub modem_epoch: u64,
}

/// Public-only projection. Phone numbers, IMS identities, PINs and message text
/// are deliberately absent, even while unlocked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub revision: u64,
    pub modem_epoch: u64,
    pub first_unlock_done: bool,
    pub locked: bool,
    pub allowed: bool,
    pub subscriptions: [Option<Subscription>; MAX_SUBSCRIPTIONS],
    pub calls: [Option<Call>; MAX_CALLS],
    pub messages: [Option<Message>; MAX_MESSAGES],
    pub default_voice: Option<SubscriptionId>,
    pub default_sms: Option<SubscriptionId>,
    pub default_data: Option<SubscriptionId>,
    /// Re-query and/or physically disable at the backend before claiming idle.
    pub reconciliation_required: bool,
}
impl Snapshot {
    pub const EMPTY: Self = Self {
        revision: 1,
        modem_epoch: 1,
        first_unlock_done: false,
        locked: true,
        allowed: false,
        subscriptions: [None; MAX_SUBSCRIPTIONS],
        calls: [None; MAX_CALLS],
        messages: [None; MAX_MESSAGES],
        default_voice: None,
        default_sms: None,
        default_data: None,
        reconciliation_required: false,
    };
}
impl Default for Snapshot {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Public call controls, independent of UI and transport implementations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallAction {
    Answer,
    Hangup,
    Hold,
    Resume,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicCall {
    pub call: Call,
    pub hold_supported: bool,
    pub pending: bool,
}
/// Safe on the lock screen: contains no subscriber/caller identity or number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicCalls {
    pub revision: u64,
    pub modem_epoch: u64,
    pub allowed: bool,
    pub reconciliation_required: bool,
    pub calls: [Option<PublicCall>; MAX_CALLS],
}
impl PublicCalls {
    pub const EMPTY: Self = Self {
        revision: 0,
        modem_epoch: 0,
        allowed: false,
        reconciliation_required: false,
        calls: [None; MAX_CALLS],
    };
}
