//! Bounded, nonblocking radio and USB control contracts.
//!
//! An adapter accepts commands; only its events establish hardware state. It
//! owns firmware, DMA and protocol transports. Methods run on the service
//! context, never on the rendering path. No method may wait for a completion.

pub use gen_app_contract::connectivity::{
    Failure, Operation, PairingResponse, PeerId, UsbMode, WifiSecurity,
};
use zeroize::Zeroize;

/// Private services assign nonzero identities; zero is reserved for unsolicited
/// events. Neither counter may wrap and reuse an earlier authority.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Event<T> {
    pub operation: Operation,
    pub value: T,
}

/// SSIDs are byte strings, not necessarily UTF-8. UI must escape invalid bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ssid {
    bytes: [u8; 32],
    len: u8,
}
impl Ssid {
    pub fn new(bytes: &[u8]) -> Result<Self, Failure> {
        if bytes.is_empty() || bytes.len() > 32 {
            return Err(Failure::Invalid);
        }
        let mut value = Self {
            bytes: [0; 32],
            len: bytes.len() as u8,
        };
        value.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(value)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
    fn clear_private(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WifiCapabilities {
    pub present: bool,
    pub wpa2_personal: bool,
    pub wpa3_personal: bool,
    pub enterprise_tls: bool,
    pub access_point: bool,
}
impl WifiCapabilities {
    pub const NONE: Self = Self {
        present: false,
        wpa2_personal: false,
        wpa3_personal: false,
        enterprise_tls: false,
        access_point: false,
    };
    pub const fn supports(self, security: WifiSecurity) -> bool {
        self.present
            && match security {
                WifiSecurity::Open => true,
                WifiSecurity::Wpa2Personal => self.wpa2_personal,
                WifiSecurity::Wpa3Personal => self.wpa3_personal,
                WifiSecurity::EnterpriseTls => self.enterprise_tls,
            }
    }
}

/// One BSS, uniquely identified by its address for this scan. Zero/multicast
/// addresses and nonsensical frequencies are rejected before publication.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WifiNetwork {
    pub bssid: [u8; 6],
    pub ssid: Option<Ssid>,
    pub security: WifiSecurity,
    pub signal_dbm: i16,
    pub frequency_mhz: u16,
}
impl WifiNetwork {
    pub fn clear_private(&mut self) {
        self.bssid.zeroize();
        if let Some(ssid) = &mut self.ssid {
            ssid.clear_private();
        }
        self.ssid = None;
    }
    pub fn validate(self) -> Result<Self, Failure> {
        if self.bssid == [0; 6]
            || self.bssid[0] & 1 != 0
            || !(-127..=0).contains(&self.signal_dbm)
            || !(2300..=7125).contains(&self.frequency_mhz)
        {
            return Err(Failure::Invalid);
        }
        Ok(self)
    }
}

/// Borrowed only during submission. Adapter must immediately consume or copy
/// into its owned, erasable handshake storage. Never retain the borrowed slice.
pub enum WifiCredential<'a> {
    None,
    Passphrase(&'a [u8]),
    Psk(&'a [u8; 32]),
    /// Internal credential-store identity, not a path or a private key export.
    EnterpriseIdentity(u64),
}
pub enum WifiCommand<'a> {
    SetEnabled(bool),
    Scan,
    Join {
        ssid: Ssid,
        bssid: Option<[u8; 6]>,
        security: WifiSecurity,
        credential: WifiCredential<'a>,
    },
    Disconnect,
    /// Success synchronously fences this operation's future effects. Teardown
    /// progresses asynchronously; returning Busy/error requires full revocation.
    Cancel(Operation),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WifiEvent {
    Enabled(bool),
    Network(WifiNetwork),
    ScanComplete {
        truncated: bool,
    },
    Associated {
        ssid: Ssid,
        bssid: [u8; 6],
        security: WifiSecurity,
    },
    Disconnected,
    Failed(Failure),
}
pub trait WifiDevice {
    fn capabilities(&self) -> WifiCapabilities;
    fn submit(&mut self, operation: Operation, command: WifiCommand<'_>) -> Result<(), Failure>;
    fn poll(&mut self) -> Result<Option<Event<WifiEvent>>, Failure>;
    /// Fence old requests and packet access before returning; initiate teardown
    /// without waiting. Subsequent unsolicited events use this generation.
    fn revoke(&mut self, generation: u64);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BluetoothCapabilities {
    pub present: bool,
    pub low_energy: bool,
    pub classic: bool,
    pub hid: bool,
    pub audio: bool,
}
impl BluetoothCapabilities {
    pub const NONE: Self = Self {
        present: false,
        low_energy: false,
        classic: false,
        hid: false,
        audio: false,
    };
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BluetoothPeer {
    /// Assigned by the adapter's identity resolver. Never use a changing LE
    /// advertising address as the identity of an existing bond.
    pub id: PeerId,
    pub name: [u8; 64],
    pub name_len: u8,
    pub signal_dbm: i16,
    pub bonded: bool,
}
impl BluetoothPeer {
    pub fn clear_private(&mut self) {
        self.id.0.zeroize();
        self.name.zeroize();
        self.name_len.zeroize();
        self.bonded.zeroize();
    }
    pub fn validate(self) -> Result<Self, Failure> {
        if self.id.0 == 0
            || usize::from(self.name_len) > self.name.len()
            || core::str::from_utf8(&self.name[..usize::from(self.name_len)]).is_err()
            || !(-127..=20).contains(&self.signal_dbm)
        {
            return Err(Failure::Invalid);
        }
        Ok(self)
    }
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len).min(self.name.len())])
            .unwrap_or("")
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairingMethod {
    NumericComparison(u32),
    PasskeyDisplay(u32),
    PasskeyEntry,
    Consent,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BluetoothCommand {
    SetEnabled(bool),
    Discover,
    Pair(PeerId),
    Confirm {
        peer: PeerId,
        challenge: u64,
        response: PairingResponse,
    },
    Connect(PeerId),
    Disconnect(PeerId),
    Forget(PeerId),
    /// Success fences this operation, preserving already established links.
    Cancel(Operation),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BluetoothEvent {
    Enabled(bool),
    Peer(BluetoothPeer),
    DiscoveryComplete {
        truncated: bool,
    },
    Pairing {
        peer: PeerId,
        challenge: u64,
        method: PairingMethod,
    },
    Bonded(PeerId),
    Connected(PeerId),
    Disconnected(PeerId),
    Forgotten(PeerId),
    Failed(Failure),
}
pub trait BluetoothDevice {
    fn capabilities(&self) -> BluetoothCapabilities;
    fn submit(&mut self, operation: Operation, command: BluetoothCommand) -> Result<(), Failure>;
    fn poll(&mut self) -> Result<Option<Event<BluetoothEvent>>, Failure>;
    fn revoke(&mut self, generation: u64);
    /// Export only a completed bond under a resolved stable identity. This
    /// privileged material must never enter a projection or application ABI.
    fn export_bond(&mut self, _: PeerId) -> Result<BluetoothBond, Failure> {
        Err(Failure::Unsupported)
    }
    /// Install a scoped bond into the controller without connecting. The
    /// adapter resolves a fresh PeerId; persisted IDs are never reused.
    fn import_bond(&mut self, _: &BluetoothBond) -> Result<BluetoothPeer, Failure> {
        Err(Failure::Unsupported)
    }
    /// Called after radio revocation on account exit. Adapters implementing
    /// import/export must erase all scoped key material before returning.
    fn clear_bond_scope(&mut self) {}
}

/// Bounded adapter-owned encoding, encrypted by the credential store. Keys are
/// deliberately neither Copy nor Clone nor Debug and are erased on destruction.
pub struct BluetoothBond {
    identity: [u8; 32],
    name: [u8; 64],
    name_len: u8,
    material: [u8; 128],
    material_len: u8,
}
impl BluetoothBond {
    pub fn new(identity: [u8; 32], name: &str, material: &[u8]) -> Result<Self, Failure> {
        if identity == [0; 32] || name.len() > 64 || material.is_empty() || material.len() > 128 {
            return Err(Failure::Invalid);
        }
        let mut bond = Self {
            identity,
            name: [0; 64],
            name_len: name.len() as u8,
            material: [0; 128],
            material_len: material.len() as u8,
        };
        bond.name[..name.len()].copy_from_slice(name.as_bytes());
        bond.material[..material.len()].copy_from_slice(material);
        Ok(bond)
    }
    pub fn identity(&self) -> &[u8; 32] {
        &self.identity
    }
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).unwrap_or("")
    }
    pub fn material(&self) -> &[u8] {
        &self.material[..usize::from(self.material_len)]
    }
}
impl Drop for BluetoothBond {
    fn drop(&mut self) {
        self.identity.zeroize();
        self.name.zeroize();
        self.name_len.zeroize();
        self.material.zeroize();
        self.material_len.zeroize();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbDataRole {
    Device,
    Host,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbPowerRole {
    Sink,
    Source,
    None,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UsbCapabilities {
    pub present: bool,
    pub selected_files: bool,
    pub tethering: bool,
    pub host: bool,
    pub authenticated_developer: bool,
}
impl UsbCapabilities {
    pub const NONE: Self = Self {
        present: false,
        selected_files: false,
        tethering: false,
        host: false,
        authenticated_developer: false,
    };
    pub const fn supports(self, mode: UsbMode) -> bool {
        self.present
            && match mode {
                UsbMode::ChargeOnly => true,
                UsbMode::SelectedFiles => self.selected_files,
                UsbMode::Tethering => self.tethering,
                UsbMode::Accessories => self.host,
                UsbMode::Developer => self.authenticated_developer,
            }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UsbConnection {
    /// Nonzero, monotonically increasing across every physical attach.
    pub attachment: u64,
    pub data_role: UsbDataRole,
    pub power_role: UsbPowerRole,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbCommand {
    SetMode { attachment: u64, mode: UsbMode },
    Cancel(Operation),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbEvent {
    Attached(UsbConnection),
    Detached { attachment: u64 },
    ModeChanged { attachment: u64, mode: UsbMode },
    Failed(Failure),
}
/// Issued only by the trusted unlocked selection/host-authentication owner.
/// A host USB packet or settings command cannot manufacture these authorities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsbAuthorization {
    SelectedFiles {
        attachment: u64,
        unlock_epoch: u64,
        selection: u64,
    },
    AuthenticatedHost {
        attachment: u64,
        unlock_epoch: u64,
        key_digest: [u8; 32],
    },
}
pub trait UsbDevice {
    fn capabilities(&self) -> UsbCapabilities;
    fn submit(&mut self, operation: Operation, command: UsbCommand) -> Result<(), Failure>;
    fn poll(&mut self) -> Result<Option<Event<UsbEvent>>, Failure>;
    /// Immediately fence endpoint access and discard data/debug authorizations.
    /// Every physical attach must already expose charge-only independently of
    /// the service poll cadence. A late completion cannot reactivate endpoints.
    fn revoke(&mut self, generation: u64);
    /// Install an exact attachment/epoch capability into the endpoint owner.
    /// Success only arms the capability, never exposes endpoints by itself.
    fn authorize(&mut self, _: UsbAuthorization) -> Result<(), Failure> {
        Err(Failure::Unsupported)
    }
}

/// A single admitted USB class owns both bulk endpoints. The adapter preserves
/// transfer boundaries, performs no allocation/wait, and validates DMA before
/// copying. It must never expose an endpoint before its attachment is admitted.
pub trait UsbBulkTransport {
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, Failure>;
    fn can_transmit(&mut self) -> Result<bool, Failure>;
    /// False means no bytes were accepted; true accepts the complete transfer.
    fn transmit(&mut self, input: &[u8]) -> Result<bool, Failure>;
    /// Fences both endpoints before returning, with deferred hardware teardown.
    fn stop(&mut self);
}

impl WifiDevice for super::services::Unavailable {
    fn capabilities(&self) -> WifiCapabilities {
        WifiCapabilities::NONE
    }
    fn submit(&mut self, _: Operation, _: WifiCommand<'_>) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
    fn poll(&mut self) -> Result<Option<Event<WifiEvent>>, Failure> {
        Ok(None)
    }
    fn revoke(&mut self, _: u64) {}
}
impl BluetoothDevice for super::services::Unavailable {
    fn capabilities(&self) -> BluetoothCapabilities {
        BluetoothCapabilities::NONE
    }
    fn submit(&mut self, _: Operation, _: BluetoothCommand) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
    fn poll(&mut self) -> Result<Option<Event<BluetoothEvent>>, Failure> {
        Ok(None)
    }
    fn revoke(&mut self, _: u64) {}
}
impl UsbDevice for super::services::Unavailable {
    fn capabilities(&self) -> UsbCapabilities {
        UsbCapabilities::NONE
    }
    fn submit(&mut self, _: Operation, _: UsbCommand) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
    fn poll(&mut self) -> Result<Option<Event<UsbEvent>>, Failure> {
        Ok(None)
    }
    fn revoke(&mut self, _: u64) {}
}

/// Read-only service projections shared with presentation; no driver authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Unavailable,
    Off,
    Idle,
    Starting,
    Stopping,
    Scanning,
    Connecting,
    Connected,
    Disconnecting,
    Pairing,
    AwaitingConfirmation,
    Revoking,
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pending {
    pub operation: Operation,
    pub deadline_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Status {
    pub revision: u64,
    pub generation: u64,
    pub authorized: bool,
    pub enabled: bool,
    pub phase: Phase,
    pub pending: Option<Pending>,
    pub last_error: Option<Failure>,
}
impl Status {
    pub const fn new(present: bool) -> Self {
        Self {
            revision: 0,
            generation: 1,
            authorized: false,
            enabled: false,
            phase: if present {
                Phase::Off
            } else {
                Phase::Unavailable
            },
            pending: None,
            last_error: None,
        }
    }
    pub fn changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
}

pub mod wifi {
    use super::{Failure, Ssid, Status, WifiCapabilities, WifiNetwork, WifiSecurity};
    use zeroize::Zeroize;
    pub const MAX_NETWORKS: usize = 64;
    pub const MAX_PROFILES: usize = 32;

    pub use gen_app_contract::connectivity::ProfileId;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Ipv4Config {
        Automatic,
        Static {
            address: [u8; 4],
            prefix: u8,
            gateway: Option<[u8; 4]>,
            dns: [[u8; 4]; 2],
        },
    }

    impl Ipv4Config {
        pub fn validate(self) -> Result<Self, Failure> {
            if let Self::Static {
                address,
                prefix,
                gateway,
                dns,
            } = self
            {
                if prefix == 0
                    || prefix > 32
                    || !unicast(address)
                    || gateway.is_some_and(|g| !unicast(g))
                    || dns.iter().any(|d| *d != [0; 4] && !unicast(*d))
                {
                    return Err(Failure::Invalid);
                }
                let mask = u32::MAX << (32 - u32::from(prefix));
                if gateway.is_some_and(|g| {
                    u32::from_be_bytes(g) & mask != u32::from_be_bytes(address) & mask
                }) {
                    return Err(Failure::Invalid);
                }
            }
            Ok(self)
        }
    }
    fn unicast(a: [u8; 4]) -> bool {
        a[0] != 0 && a[0] != 127 && a[0] < 224 && a != [255; 4]
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct SavedProfile {
        pub id: ProfileId,
        pub ssid: Ssid,
        pub security: WifiSecurity,
        pub hidden: bool,
        pub auto_connect: bool,
        pub priority: i8,
        /// Opaque vault object identity. Never a password, certificate, or path.
        pub credential_id: Option<u64>,
        pub ipv4: Ipv4Config,
    }
    impl SavedProfile {
        /// Wipes identifying metadata in this copy. A cleared record must be
        /// removed; it is deliberately no longer a valid saved profile.
        pub fn clear_private(&mut self) {
            self.id.0.zeroize();
            self.ssid.clear_private();
            self.credential_id.zeroize();
            if let Ipv4Config::Static {
                address,
                prefix,
                gateway,
                dns,
            } = &mut self.ipv4
            {
                address.zeroize();
                prefix.zeroize();
                gateway.zeroize();
                dns.zeroize();
            }
            self.ipv4 = Ipv4Config::Automatic;
            self.hidden.zeroize();
            self.auto_connect.zeroize();
            self.priority.zeroize();
        }
        pub fn validate(self) -> Result<Self, Failure> {
            if self.id.0 == 0
                || self.credential_id == Some(0)
                || (self.security == WifiSecurity::Open && self.credential_id.is_some())
                || (self.security != WifiSecurity::Open && self.credential_id.is_none())
            {
                return Err(Failure::Invalid);
            }
            self.ipv4.validate()?;
            Ok(self)
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Reachability {
        LinkOnly,
        LocalNetwork,
        Internet,
        CaptivePortal,
    }
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Association {
        pub ssid: Ssid,
        pub bssid: [u8; 6],
        pub security: WifiSecurity,
        pub reachability: Reachability,
    }
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Snapshot {
        pub status: Status,
        pub capabilities: WifiCapabilities,
        pub networks: [Option<WifiNetwork>; MAX_NETWORKS],
        pub profiles: [Option<SavedProfile>; MAX_PROFILES],
        pub connected: Option<Association>,
        pub truncated: bool,
    }
    impl Snapshot {
        /// Erases private payloads before projection withdrawal/drop. Status
        /// and capabilities are public; this does not control the hardware or
        /// pretend to revoke another copy owned by the resident service.
        pub fn clear_private(&mut self) {
            for network in self.networks.iter_mut().flatten() {
                network.clear_private();
            }
            self.networks.fill(None);
            for profile in self.profiles.iter_mut().flatten() {
                profile.clear_private();
            }
            self.profiles.fill(None);
            if let Some(association) = &mut self.connected {
                association.ssid.clear_private();
                association.bssid.zeroize();
            }
            self.connected = None;
            self.truncated = false;
        }
    }
}

pub mod bluetooth {
    use super::{BluetoothCapabilities, BluetoothPeer, Operation, PairingMethod, PeerId, Status};
    use zeroize::Zeroize;
    pub const MAX_PEERS: usize = 32;
    pub const MAX_LINKS: usize = 4;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct PairingChallenge {
        pub operation: Operation,
        pub peer: PeerId,
        pub challenge: u64,
        pub method: PairingMethod,
        pub expires_at_us: u64,
        pub answered: bool,
    }
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Snapshot {
        pub status: Status,
        pub capabilities: BluetoothCapabilities,
        pub peers: [Option<BluetoothPeer>; MAX_PEERS],
        pub connected: [Option<PeerId>; MAX_LINKS],
        pub pairing: Option<PairingChallenge>,
        pub truncated: bool,
    }
    impl Snapshot {
        /// Erases identifying metadata and confirmation digits in this copy.
        /// Resident authorized links are controlled by their service owner.
        pub fn clear_private(&mut self) {
            for peer in self.peers.iter_mut().flatten() {
                peer.clear_private();
            }
            self.peers.fill(None);
            for peer in self.connected.iter_mut().flatten() {
                peer.0.zeroize();
            }
            self.connected.fill(None);
            if let Some(pairing) = &mut self.pairing {
                pairing.peer.0.zeroize();
                pairing.challenge.zeroize();
                if let PairingMethod::NumericComparison(value)
                | PairingMethod::PasskeyDisplay(value) = &mut pairing.method
                {
                    value.zeroize();
                }
            }
            self.pairing = None;
            self.truncated = false;
        }
    }
}

pub mod usb {
    use super::{Status, UsbCapabilities, UsbConnection, UsbMode};
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Snapshot {
        pub status: Status,
        pub capabilities: UsbCapabilities,
        pub connection: Option<UsbConnection>,
        pub mode: UsbMode,
        pub unlocked: bool,
    }
}
pub use bluetooth::Snapshot as BluetoothSnapshot;
pub use usb::Snapshot as UsbSnapshot;
pub use wifi::Snapshot as WifiSnapshot;

impl WifiCredential<'_> {
    pub fn validate_for(&self, security: WifiSecurity) -> Result<(), Failure> {
        match (security, self) {
            (WifiSecurity::Open, WifiCredential::None) => Ok(()),
            (WifiSecurity::Wpa2Personal, WifiCredential::Psk(_)) => Ok(()),
            (WifiSecurity::Wpa2Personal, WifiCredential::Passphrase(bytes))
                if (8..=63).contains(&bytes.len())
                    && bytes.iter().all(|b| (32..=126).contains(b)) =>
            {
                Ok(())
            }
            (WifiSecurity::Wpa3Personal, WifiCredential::Passphrase(bytes))
                if (1..=63).contains(&bytes.len())
                    && core::str::from_utf8(bytes).is_ok()
                    && !bytes.contains(&0) =>
            {
                Ok(())
            }
            (WifiSecurity::EnterpriseTls, WifiCredential::EnterpriseIdentity(id)) if *id != 0 => {
                Ok(())
            }
            _ => Err(Failure::Invalid),
        }
    }
}
