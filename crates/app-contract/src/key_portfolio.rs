//! Private metadata only. Key bytes, envelopes, session tokens and cryptography
//! never enter these UI projections. Commands express user intent, not access.
use crate::{AppError, Text};
pub const PAGE: usize = 8;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AuditPin {
    pub sequence: u64,
    pub revision: u64,
    pub hash: [u8; 32],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    MlKem768,
    MlDsa65,
    XgenK512,
}
impl Algorithm {
    pub const fn label(self) -> &'static str {
        match self {
            Self::MlKem768 => "ML-KEM-768",
            Self::MlDsa65 => "ML-DSA-65",
            Self::XgenK512 => "XGEN-K512",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Active,
    Revoked,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalKeyState {
    Unknown,
    Absent,
    Available,
}
#[derive(Clone, Eq, PartialEq)]
pub struct Key {
    pub id: [u8; 32],
    pub label: Text<64>,
    pub fingerprint: [u8; 32],
    pub algorithm: Algorithm,
    pub state: State,
    pub version: u16,
    pub material_version: u16,
    pub envelope_revision: u16,
    pub recipients: u8,
    pub not_before: u64,
    pub expires_at: u64,
    pub exportable: bool,
    pub local: LocalKeyState,
    /// Current authenticated server metadata permits this profile to request
    /// a portable envelope. This is a UI/preflight hint, never authority.
    pub importable: bool,
}
impl Drop for Key {
    fn drop(&mut self) {
        self.label.clear();
    }
}
pub struct Projection {
    pub available: bool,
    pub revision: u64,
    pub audit_head: [u8; 32],
    /// Exclusive retained page: histories/devices never accumulate alongside
    /// the key list. The fixed owner remains below the UI's 4 KiB allowance.
    pub page: Page,
    pub error: Option<AppError>,
    pub pending_mutation: bool,
    pub recovery: Option<RecoveryMetadata>,
}
pub enum Page {
    Keys(KeyPage),
    Devices(DevicePage),
    Receivers(ReceiverPage),
    History(AuditPage),
    Versions(VersionPage),
    Recovery(RecoveryPage),
    Enrollment(EnrollmentPage),
}
pub struct KeyPage {
    pub items: [Option<Key>; PAGE],
    pub next: Option<[u8; 32]>,
}
impl Default for KeyPage {
    fn default() -> Self {
        Self {
            items: core::array::from_fn(|_| None),
            next: None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuditEvent {
    Created,
    Rotated,
    Revoked,
    Rewrapped,
    Migrated,
    EnvelopeRead,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuditEntry {
    pub sequence: u64,
    pub revision: u64,
    pub at: u64,
    pub event: AuditEvent,
    pub key: Option<[u8; 32]>,
    pub actor: [u8; 32],
    pub hash: [u8; 32],
}
pub struct AuditPage {
    pub items: [Option<AuditEntry>; PAGE],
    pub next: Option<u64>,
    /// History was connected backwards to the locally retained audit pin.
    /// This does not claim an externally anchored, inviolable server log.
    pub verified_to: AuditPin,
}
pub struct VersionPage {
    pub key: [u8; 32],
    pub items: [Option<Key>; PAGE],
    pub next: Option<u16>,
}
pub struct ReceiverPage {
    pub key: [u8; 32],
    pub version: u16,
    pub devices: DevicePage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaAvailability {
    /// No admitted exchange medium is owned by this BSP/supervisor.
    Unavailable,
    Ready,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecoveryPage {
    pub local: Option<RecoveryMetadata>,
    pub server_epoch: u32,
    pub server_digest: [u8; 32],
    pub server_anchor: [u8; 32],
    pub server_active: bool,
    pub covered_keys: u32,
    pub active_keys: u32,
    pub required_keys: u32,
    pub pending_epoch: u32,
    pub pending_digest: [u8; 32],
    pub pending_covered_keys: u32,
    pub media: MediaAvailability,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentState {
    AwaitingApproval,
    Review,
    Approved,
    Complete,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentPage {
    pub code: Text<32>,
    pub label: Text<64>,
    pub address: Text<86>,
    pub device: [u8; 32],
    pub receiving_fingerprint: [u8; 32],
    pub expires_at: u64,
    pub state: EnrollmentState,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityStrength {
    DeviceKey,
    Preprovisioned,
}
#[derive(Clone, Eq, PartialEq)]
pub struct Device {
    pub id: [u8; 32],
    pub label: Text<64>,
    pub epoch: u64,
    pub active: bool,
    pub current: bool,
    pub strength: IdentityStrength,
    pub receiving_fingerprint: Option<[u8; 32]>,
}
impl Drop for Device {
    fn drop(&mut self) {
        self.label.clear();
    }
}
pub struct DevicePage {
    pub items: [Option<Device>; PAGE],
    pub next: Option<[u8; 32]>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecoveryMetadata {
    pub epoch: u32,
    pub kit_digest: [u8; 32],
    pub owner_anchor: [u8; 32],
    pub verified_local: bool,
}
impl Default for Projection {
    fn default() -> Self {
        Self {
            available: false,
            revision: 0,
            audit_head: [0; 32],
            page: Page::Keys(KeyPage::default()),
            error: None,
            pending_mutation: false,
            recovery: None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Refresh,
    Next([u8; 32]),
    Create(Algorithm),
    Rotate {
        id: [u8; 32],
        version: u16,
    },
    Revoke {
        id: [u8; 32],
        version: u16,
    },
    Cancel,
    RetryPending,
    Devices {
        after: Option<[u8; 32]>,
    },
    RevokeDevice {
        id: [u8; 32],
        epoch: u64,
    },
    History {
        after: u64,
    },
    Versions {
        id: [u8; 32],
        after: u16,
    },
    Receivers {
        id: [u8; 32],
        version: u16,
        after: Option<[u8; 32]>,
    },
    ShareKey {
        id: [u8; 32],
        version: u16,
        device: [u8; 32],
        device_epoch: u64,
        receiving_fingerprint: [u8; 32],
    },
    ImportKey {
        id: [u8; 32],
        version: u16,
    },
    RecoveryStatus,
    RevokeRecovery {
        epoch: u32,
        digest: [u8; 32],
    },
    ActivateRecovery {
        epoch: u32,
        digest: [u8; 32],
    },
    AbandonRecovery {
        digest: [u8; 32],
    },
    BeginEnrollment {
        label: Text<64>,
        address: Text<86>,
    },
    ReviewEnrollment {
        code: Text<32>,
    },
    ApproveEnrollment {
        code: Text<32>,
        device: [u8; 32],
    },
    PollEnrollment,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub epoch: u64,
    pub revision: u64,
    pub command: Command,
}
