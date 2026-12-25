//! Production command coordination shared by kernel and deterministic host tests.
//! Drivers establish state; this layer binds UI requests to those operations
//! and completes a saved Wi-Fi join only after its credential commit.
use crate::{bluetooth, usb, wifi};
use gen_app_contract::connectivity::{
    Command, Failure, Operation, OperationEvent, Progress, Radio, Request, SecretInput, Stage,
};
use gen_hal::connectivity::{self as hal, BluetoothDevice, UsbDevice, WifiCredential, WifiDevice};

const OPERATIONS: usize = 8;
const EVENTS: usize = OPERATIONS * 3;
const TIMEOUT_US: u64 = 30_000_000;

pub trait Clock {
    fn now_us(&self) -> u64;
}
/// Snapshot permissions are separate from the revocation probe. Store methods
/// may yield; callers recheck the probe and use a fresh clock before I/O.
pub trait Authority {
    fn epoch(&self) -> u64;
    fn unlocked(&self) -> bool;
    fn allowed(&self, domain: Domain) -> bool;
    fn current(&self) -> bool;
}
pub trait Catalog {
    fn profiles(&self) -> [Option<hal::wifi::SavedProfile>; hal::wifi::MAX_PROFILES];
    fn next_id(&self) -> Result<hal::wifi::ProfileId, Failure>;
    fn profile(&self, id: hal::wifi::ProfileId) -> Result<hal::wifi::SavedProfile, Failure>;
    fn credential(&self, id: hal::wifi::ProfileId) -> Result<WifiCredential<'_>, Failure>;
}
pub trait ProfileStore {
    type Catalog: Catalog;
    fn load(&mut self) -> Result<Self::Catalog, Failure>;
    fn save(
        &mut self,
        profile: hal::wifi::SavedProfile,
        credential: WifiCredential<'_>,
    ) -> Result<(), Failure>;
    fn forget(&mut self, id: hal::wifi::ProfileId) -> Result<(), Failure>;
    fn auto_connect(&mut self, id: hal::wifi::ProfileId, value: bool) -> Result<(), Failure>;
    fn load_bonds(&mut self) -> Result<[Option<hal::BluetoothBond>; 16], Failure> {
        Err(Failure::Unsupported)
    }
    fn save_bond(&mut self, _: hal::BluetoothBond) -> Result<(), Failure> {
        Err(Failure::Unsupported)
    }
    fn forget_bond(&mut self, _: &[u8; 32]) -> Result<(), Failure> {
        Err(Failure::Unsupported)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Domain {
    Wifi,
    Bluetooth,
    Usb,
    Cellular,
    Local,
}
impl Domain {
    pub fn command(command: Command) -> Self {
        match command {
            Command::SetEnabled(Radio::Wifi, _)
            | Command::Scan(Radio::Wifi)
            | Command::JoinWifi { .. }
            | Command::JoinSavedWifi(_)
            | Command::DisconnectWifi
            | Command::ForgetWifi(_)
            | Command::WifiAutoConnect(..) => Self::Wifi,
            Command::SetUsbMode { .. } => Self::Usb,
            Command::SetCellularRadio { .. }
            | Command::UnlockSim { .. }
            | Command::SetCellularDefault { .. }
            | Command::RecoverCellular => Self::Cellular,
            Command::Refresh => Self::Local,
            _ => Self::Bluetooth,
        }
    }
}
#[derive(Clone, Copy)]
struct Active {
    request: Request,
    operation: Operation,
    domain: Domain,
    authority: u64,
    deadline: u64,
    progress: Option<Progress>,
}
pub struct Operations {
    active: [Option<Active>; OPERATIONS],
    events: [Option<OperationEvent>; EVENTS],
    len: usize,
}
impl Default for Operations {
    fn default() -> Self {
        Self::new()
    }
}
impl Operations {
    pub const fn new() -> Self {
        Self {
            active: [None; OPERATIONS],
            events: [None; EVENTS],
            len: 0,
        }
    }
    pub fn can_accept(&self, request: Request) -> Result<(), Failure> {
        if request.id == 0 || request.epoch == 0 {
            return Err(Failure::Invalid);
        }
        if self
            .active
            .iter()
            .flatten()
            .any(|a| a.request.id == request.id && a.request.epoch == request.epoch)
        {
            return Err(Failure::Stale);
        }
        // Every live operation reserves its terminal event, even if the UI is
        // slow. Progress is coalesced and cannot consume that reservation.
        if self.active.iter().all(Option::is_some)
            || self.len + self.active.iter().flatten().count() + 2 > EVENTS
        {
            return Err(Failure::Busy);
        }
        Ok(())
    }
    pub fn accepted(
        &mut self,
        request: Request,
        operation: Operation,
        authority: u64,
        deadline: u64,
    ) {
        let slot = self
            .active
            .iter_mut()
            .find(|a| a.is_none())
            .expect("reserved operation slot");
        *slot = Some(Active {
            request,
            operation,
            authority,
            deadline,
            domain: Domain::command(request.command),
            progress: None,
        });
        self.push(OperationEvent {
            request,
            operation,
            stage: Stage::Accepted,
        });
    }
    fn push(&mut self, event: OperationEvent) {
        assert!(self.len < EVENTS, "reserved completion capacity");
        self.events[self.len] = Some(event);
        self.len += 1;
    }
    pub fn complete(&mut self, request: Request, result: Result<(), Failure>) {
        if let Some(slot) = self
            .active
            .iter_mut()
            .find(|a| a.is_some_and(|a| a.request == request))
        {
            let active = slot.take().expect("active operation");
            self.push(OperationEvent {
                request,
                operation: active.operation,
                stage: Stage::Completed(result),
            });
        }
    }
    pub fn progress(&mut self, request: Request, progress: Progress) {
        let reserved = self.active.iter().flatten().count();
        let Some(active) = self
            .active
            .iter_mut()
            .flatten()
            .find(|a| a.request == request)
        else {
            return;
        };
        if active.progress == Some(progress) || self.len + reserved >= EVENTS {
            return;
        }
        active.progress = Some(progress);
        let event = OperationEvent {
            request,
            operation: active.operation,
            stage: Stage::Progress(progress),
        };
        if let Some(slot) = self.events[..self.len].iter_mut().find(|e| {
            e.is_some_and(|e| e.request == request && matches!(e.stage, Stage::Progress(_)))
        }) {
            *slot = Some(event);
        } else {
            self.push(event);
        }
    }
    pub fn observe(
        &mut self,
        domain: Domain,
        status: hal::Status,
        progress: Progress,
        holding: Option<Operation>,
        authority: &impl Authority,
        now: u64,
    ) {
        for active in self.active {
            let Some(active) = active.filter(|a| a.domain == domain) else {
                continue;
            };
            let failure = if !authority.current()
                || active.authority != authority.epoch()
                || !authority.unlocked()
            {
                Some(Failure::Cancelled)
            } else if !authority.allowed(domain) {
                Some(Failure::Denied)
            } else if now >= active.deadline {
                Some(Failure::Timeout)
            } else if status.generation != active.operation.generation {
                Some(Failure::Stale)
            } else {
                None
            };
            if let Some(error) = failure {
                self.complete(active.request, Err(error));
                continue;
            }
            if holding == Some(active.operation) {
                self.progress(active.request, Progress::Persisting);
                continue;
            }
            match status.pending {
                Some(pending) if pending.operation == active.operation => {
                    self.progress(active.request, progress)
                }
                Some(_) => self.complete(active.request, Err(Failure::Cancelled)),
                None => self.complete(active.request, status.last_error.map_or(Ok(()), Err)),
            }
        }
    }
    pub fn take_event(&mut self) -> Option<OperationEvent> {
        if self.len == 0 {
            return None;
        }
        let event = self.events[0].take();
        self.events[..self.len].rotate_left(1);
        self.len -= 1;
        event
    }
    pub fn clear(&mut self) {
        self.active.fill(None);
        self.events.fill(None);
        self.len = 0;
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.active.iter().flatten().map(|a| a.deadline).min()
    }
}

struct Joining {
    operation: Operation,
    profile: hal::wifi::SavedProfile,
    input: SecretInput,
    authority: u64,
}
pub struct Coordinator<W: WifiDevice, B: BluetoothDevice, U: UsbDevice> {
    wifi: Option<wifi::Owner<W>>,
    bluetooth: Option<bluetooth::Owner<B>>,
    usb: Option<usb::Owner<U>>,
    operations: Operations,
    joining: Option<Joining>,
    profiles_loaded: bool,
    bonds_loaded: bool,
    pairing: Option<(Operation, hal::PeerId, u64)>,
    auto_scan_pending: bool,
    reconnect_after: Option<u64>,
    reconnect_failures: u8,
}
impl<W: WifiDevice, B: BluetoothDevice, U: UsbDevice> Coordinator<W, B, U> {
    pub fn new(wifi: Option<W>, bluetooth: Option<B>, usb: Option<U>) -> Self {
        Self {
            wifi: wifi.map(wifi::Owner::new),
            bluetooth: bluetooth.map(bluetooth::Owner::new),
            usb: usb.map(usb::Owner::new),
            operations: Operations::new(),
            joining: None,
            profiles_loaded: false,
            bonds_loaded: false,
            pairing: None,
            auto_scan_pending: false,
            reconnect_after: None,
            reconnect_failures: 0,
        }
    }
    pub fn wifi(&self) -> Option<&hal::WifiSnapshot> {
        self.wifi.as_ref().map(wifi::Owner::snapshot)
    }
    pub fn bluetooth(&self) -> Option<&hal::BluetoothSnapshot> {
        self.bluetooth.as_ref().map(bluetooth::Owner::snapshot)
    }
    pub fn usb(&self) -> Option<&hal::UsbSnapshot> {
        self.usb.as_ref().map(usb::Owner::snapshot)
    }
    /// Called only after file selection or authenticated host ceremony by a
    /// trusted supervisor. Settings mode requests alone never grant data access.
    pub fn authorize_usb(
        &mut self,
        grant: hal::UsbAuthorization,
        auth: &impl Authority,
    ) -> Result<(), Failure> {
        Self::current(auth, auth.epoch())?;
        if !auth.allowed(Domain::Usb) {
            return Err(Failure::Denied);
        }
        self.usb
            .as_mut()
            .ok_or(Failure::Unavailable)?
            .authorize(grant)
    }
    pub fn operations(&mut self) -> &mut Operations {
        &mut self.operations
    }
    pub fn synchronize(&mut self, auth: &impl Authority) {
        if let Some(wifi) = &mut self.wifi {
            wifi.set_authorized(auth.allowed(Domain::Wifi));
        }
        if let Some(bt) = &mut self.bluetooth {
            bt.set_authorized(auth.allowed(Domain::Bluetooth));
        }
        if let Some(usb) = &mut self.usb {
            usb.set_security_epoch(auth.epoch());
            usb.set_authorized(auth.allowed(Domain::Usb));
            usb.set_unlocked(auth.unlocked());
        }
    }
    pub fn lock(&mut self, shutdown: bool) {
        self.operations.clear();
        self.joining = None;
        self.profiles_loaded = false;
        self.bonds_loaded = false;
        self.pairing = None;
        self.auto_scan_pending = false;
        self.reconnect_after = None;
        self.reconnect_failures = 0;
        if let Some(wifi) = &mut self.wifi {
            let _ = wifi.clear_private_profiles();
            let _ = wifi.cancel();
            if shutdown {
                wifi.revoke();
            }
        }
        if let Some(bt) = &mut self.bluetooth {
            bt.lock_interactive();
            if shutdown {
                bt.clear_private_peers();
            }
        }
        if let Some(usb) = &mut self.usb {
            usb.set_unlocked(false);
            if shutdown {
                usb.revoke();
            }
        }
    }
    fn current(auth: &impl Authority, epoch: u64) -> Result<(), Failure> {
        if !auth.unlocked() || !auth.current() || auth.epoch() != epoch {
            Err(Failure::Denied)
        } else {
            Ok(())
        }
    }
    pub fn request<S: ProfileStore>(
        &mut self,
        request: Request,
        input: SecretInput,
        store: &mut S,
        clock: &impl Clock,
        auth: &impl Authority,
    ) -> Result<(), Failure> {
        Self::current(auth, auth.epoch())?;
        self.operations.can_accept(request)?;
        let domain = Domain::command(request.command);
        if domain == Domain::Cellular {
            return Err(Failure::Unsupported);
        }
        if domain != Domain::Local && !auth.allowed(domain) {
            return Err(Failure::Denied);
        }
        let generation = match domain {
            Domain::Wifi => self.wifi().map(|s| s.status.generation),
            Domain::Bluetooth => self.bluetooth().map(|s| s.status.generation),
            Domain::Usb => self.usb().map(|s| s.status.generation),
            _ => Some(request.generation),
        }
        .ok_or(Failure::Unavailable)?;
        if generation != request.generation {
            return Err(Failure::Stale);
        }
        let epoch = auth.epoch();
        let mut now = clock.now_us();
        let mut deadline = now.checked_add(TIMEOUT_US).ok_or(Failure::Invalid)?;
        let mut asynchronous = true;
        let operation = match request.command {
            Command::Refresh => {
                if let Some(wifi) = &mut self.wifi {
                    let profiles = store.load()?;
                    Self::current(auth, epoch)?;
                    for profile in profiles.profiles().into_iter().flatten() {
                        wifi.save_profile(profile)?;
                    }
                    self.profiles_loaded = true;
                    self.auto_scan_pending = true;
                    self.reconnect_failures = 0;
                }
                asynchronous = false;
                Operation {
                    id: request.id,
                    generation,
                }
            }
            Command::SetEnabled(Radio::Wifi, value) => self
                .wifi
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .set_enabled(value, now, deadline)?,
            Command::SetEnabled(Radio::Bluetooth, value) => self
                .bluetooth
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .set_enabled(value, now, deadline)?,
            Command::Scan(Radio::Wifi) => self
                .wifi
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .scan(now, deadline)?,
            Command::Scan(Radio::Bluetooth) => self
                .bluetooth
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .discover(now, deadline)?,
            Command::JoinWifi { bssid, security } => {
                if self.joining.is_some() {
                    return Err(Failure::Busy);
                }
                let profiles = store.load()?;
                Self::current(auth, epoch)?;
                let ssid = hal::Ssid::new(input.name().as_bytes())?;
                let id = profiles
                    .profiles()
                    .into_iter()
                    .flatten()
                    .find(|p| p.ssid == ssid && p.security == security)
                    .map(|p| Ok(p.id))
                    .unwrap_or_else(|| profiles.next_id())?;
                let credential = if security == hal::WifiSecurity::Open {
                    WifiCredential::None
                } else {
                    WifiCredential::Passphrase(input.secret().as_bytes())
                };
                now = clock.now_us();
                deadline = now.checked_add(TIMEOUT_US).ok_or(Failure::Invalid)?;
                let operation = self
                    .wifi
                    .as_mut()
                    .ok_or(Failure::Unavailable)?
                    .connect(ssid, bssid, security, credential, now, deadline)?;
                self.joining = Some(Joining {
                    operation,
                    input,
                    authority: epoch,
                    profile: hal::wifi::SavedProfile {
                        id,
                        ssid,
                        security,
                        hidden: bssid.is_none(),
                        auto_connect: true,
                        priority: 0,
                        credential_id: (security != hal::WifiSecurity::Open).then_some(id.0),
                        ipv4: hal::wifi::Ipv4Config::Automatic,
                    },
                });
                operation
            }
            Command::JoinSavedWifi(id) => {
                let profiles = store.load()?;
                Self::current(auth, epoch)?;
                let profile = profiles.profile(id)?;
                now = clock.now_us();
                deadline = now.checked_add(TIMEOUT_US).ok_or(Failure::Invalid)?;
                self.wifi.as_mut().ok_or(Failure::Unavailable)?.connect(
                    profile.ssid,
                    None,
                    profile.security,
                    profiles.credential(id)?,
                    now,
                    deadline,
                )?
            }
            Command::ForgetWifi(id) => {
                let wifi = self.wifi.as_mut().ok_or(Failure::Unavailable)?;
                wifi.can_forget_profile(id)?;
                store.forget(id)?;
                Self::current(auth, epoch)?;
                wifi.forget_profile(id)?;
                asynchronous = false;
                Operation {
                    id: request.id,
                    generation,
                }
            }
            Command::WifiAutoConnect(id, value) => {
                store.auto_connect(id, value)?;
                Self::current(auth, epoch)?;
                let profiles = store.load()?;
                Self::current(auth, epoch)?;
                self.wifi
                    .as_mut()
                    .ok_or(Failure::Unavailable)?
                    .save_profile(profiles.profile(id)?)?;
                asynchronous = false;
                Operation {
                    id: request.id,
                    generation,
                }
            }
            Command::DisconnectWifi => {
                self.joining = None;
                self.wifi
                    .as_mut()
                    .ok_or(Failure::Unavailable)?
                    .disconnect(now, deadline)?
            }
            Command::ConnectBluetooth(peer) => self
                .bluetooth
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .connect(peer, now, deadline)?,
            Command::PairBluetooth(peer) => {
                let operation = self
                    .bluetooth
                    .as_mut()
                    .ok_or(Failure::Unavailable)?
                    .pair(peer, now, deadline)?;
                self.pairing = Some((operation, peer, epoch));
                operation
            }
            Command::DisconnectBluetooth(peer) => self
                .bluetooth
                .as_mut()
                .ok_or(Failure::Unavailable)?
                .disconnect(peer, now, deadline)?,
            Command::ForgetBluetooth(peer) => {
                let bt = self.bluetooth.as_mut().ok_or(Failure::Unavailable)?;
                match bt.export_bond(peer) {
                    Ok(bond) => {
                        match store.forget_bond(bond.identity()) {
                            Ok(()) | Err(Failure::Stale) => {}
                            Err(e) => return Err(e),
                        }
                        Self::current(auth, epoch)?;
                    }
                    Err(Failure::Unsupported) => {}
                    Err(e) => return Err(e),
                }
                bt.forget(peer, clock.now_us(), deadline)?
            }
            Command::BluetoothPasskey { peer, challenge } => {
                let digits = input.secret();
                if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Failure::Invalid);
                }
                let passkey = digits
                    .bytes()
                    .fold(0u32, |v, b| v * 10 + u32::from(b - b'0'));
                let bt = self.bluetooth.as_mut().ok_or(Failure::Unavailable)?;
                let operation = bt.snapshot().pairing.ok_or(Failure::Stale)?.operation;
                bt.confirm_pairing(peer, challenge, hal::PairingResponse::Passkey(passkey), now)?;
                operation
            }
            Command::ConfirmBluetooth {
                peer,
                challenge,
                response,
            } => {
                let bt = self.bluetooth.as_mut().ok_or(Failure::Unavailable)?;
                let operation = bt.snapshot().pairing.ok_or(Failure::Stale)?.operation;
                bt.confirm_pairing(peer, challenge, response, now)?;
                operation
            }
            Command::SetUsbMode { attachment, mode } => {
                let usb = self.usb.as_mut().ok_or(Failure::Unavailable)?;
                if usb
                    .snapshot()
                    .connection
                    .is_none_or(|c| c.attachment != attachment)
                {
                    return Err(Failure::Stale);
                }
                usb.set_mode(mode, now, deadline)?
            }
            _ => return Err(Failure::Unsupported),
        };
        self.operations
            .accepted(request, operation, epoch, deadline);
        if !asynchronous {
            self.operations.complete(request, Ok(()));
        }
        Ok(())
    }
    pub fn poll<S: ProfileStore>(
        &mut self,
        store: &mut S,
        clock: &impl Clock,
        auth: &impl Authority,
    ) {
        if !self.bonds_loaded
            && auth.unlocked()
            && auth.allowed(Domain::Bluetooth)
            && auth.current()
            && let Some(bt) = &mut self.bluetooth
            && bt.snapshot().capabilities.present
        {
            self.bonds_loaded = true;
            if let Ok(bonds) = store.load_bonds()
                && Self::current(auth, auth.epoch()).is_ok()
            {
                for bond in bonds.into_iter().flatten() {
                    if bt.import_bond(&bond).is_err() {
                        break;
                    }
                }
            }
        }
        if !auth.current() {
            self.lock(false);
            return;
        }
        let now = clock.now_us();
        if let Some(wifi) = &mut self.wifi {
            wifi.poll(now, 16);
        }
        if let Some(bt) = &mut self.bluetooth {
            bt.poll(now, 16);
        }
        if let Some(usb) = &mut self.usb {
            usb.poll(now, 16);
        }
        if let (Some(joining), Some(wifi)) = (&self.joining, &self.wifi) {
            let status = wifi.snapshot().status;
            if status
                .pending
                .is_none_or(|p| p.operation != joining.operation)
                || status.generation != joining.operation.generation
            {
                let joining = self.joining.take().expect("join owner");
                if Self::current(auth, joining.authority).is_ok()
                    && wifi.associated_by(joining.operation)
                {
                    let requests = self.operations.active.map(|a| {
                        a.filter(|a| a.domain == Domain::Wifi && a.operation == joining.operation)
                            .map(|a| a.request)
                    });
                    for request in requests.into_iter().flatten() {
                        self.operations.progress(request, Progress::Persisting);
                    }
                    let credential = if joining.profile.security == hal::WifiSecurity::Open {
                        WifiCredential::None
                    } else {
                        WifiCredential::Passphrase(joining.input.secret().as_bytes())
                    };
                    let result = store
                        .save(joining.profile, credential)
                        .and_then(|()| Self::current(auth, joining.authority));
                    if result.is_ok()
                        && let Some(wifi) = &mut self.wifi
                    {
                        let _ = wifi.save_profile(joining.profile);
                    }
                    for request in requests.into_iter().flatten() {
                        self.operations.complete(request, result);
                    }
                }
            }
        }
        if let Some(wifi) = &self.wifi {
            self.operations.observe(
                Domain::Wifi,
                wifi.snapshot().status,
                Progress::Working,
                None,
                auth,
                clock.now_us(),
            );
        }
        if let Some((operation, peer, epoch)) = self.pairing
            && let Some(bt) = &mut self.bluetooth
        {
            let status = bt.snapshot().status;
            if status.pending.is_none_or(|p| p.operation != operation)
                || status.generation != operation.generation
            {
                self.pairing = None;
                if status.generation == operation.generation
                    && status.last_error.is_none()
                    && Self::current(auth, epoch).is_ok()
                {
                    let result = bt
                        .export_bond(peer)
                        .and_then(|bond| store.save_bond(bond))
                        .and_then(|()| Self::current(auth, epoch));
                    let requests = self.operations.active.map(|a| {
                        a.filter(|a| a.domain == Domain::Bluetooth && a.operation == operation)
                            .map(|a| a.request)
                    });
                    for request in requests.into_iter().flatten() {
                        self.operations.complete(request, result);
                    }
                }
            }
        }
        if let Some(bt) = &self.bluetooth {
            self.operations.observe(
                Domain::Bluetooth,
                bt.snapshot().status,
                if bt.snapshot().pairing.is_some_and(|p| !p.answered) {
                    Progress::AwaitingConfirmation
                } else {
                    Progress::Working
                },
                None,
                auth,
                clock.now_us(),
            );
        }
        if let Some(usb) = &self.usb {
            self.operations.observe(
                Domain::Usb,
                usb.snapshot().status,
                Progress::Working,
                None,
                auth,
                clock.now_us(),
            );
        }
        self.reconnect(store, clock, auth);
    }
    fn reconnect<S: ProfileStore>(
        &mut self,
        store: &mut S,
        clock: &impl Clock,
        auth: &impl Authority,
    ) {
        if Self::current(auth, auth.epoch()).is_err() || !auth.allowed(Domain::Wifi) {
            return;
        }
        let Some(wifi) = &mut self.wifi else {
            return;
        };
        let epoch = auth.epoch();
        if !self.profiles_loaded {
            self.profiles_loaded = true;
            let Ok(profiles) = store.load() else {
                return;
            };
            if Self::current(auth, epoch).is_err() {
                return;
            }
            for profile in profiles.profiles().into_iter().flatten() {
                if wifi.save_profile(profile).is_err() {
                    return;
                }
            }
            self.auto_scan_pending = true;
        }
        let now = clock.now_us();
        if self.joining.is_some()
            || self.reconnect_failures >= 6
            || self.reconnect_after.is_some_and(|at| now < at)
            || !wifi.snapshot().status.enabled
            || wifi.snapshot().status.pending.is_some()
        {
            return;
        }
        self.reconnect_after = None;
        let deadline = now.saturating_add(TIMEOUT_US);
        if self.auto_scan_pending {
            self.auto_scan_pending = false;
            if wifi
                .snapshot()
                .profiles
                .iter()
                .flatten()
                .any(|p| p.auto_connect)
                && wifi.scan(now, deadline).is_ok()
            {
                return;
            }
        }
        let Some(candidate) = wifi.reconnect_candidate(now) else {
            return;
        };
        let result = store.load().and_then(|profiles| {
            Self::current(auth, epoch)?;
            if profiles.profile(candidate.profile.id)? != candidate.profile {
                return Err(Failure::Stale);
            }
            let now = clock.now_us();
            wifi.connect_profile(
                candidate,
                profiles.credential(candidate.profile.id)?,
                now,
                now.saturating_add(TIMEOUT_US),
            )
            .map(|_| ())
        });
        if result.is_err() {
            self.reconnect_failures += 1;
            if self.reconnect_failures < 6 {
                self.reconnect_after =
                    Some(now.saturating_add(1_000_000u64 << self.reconnect_failures));
            }
        } else {
            self.reconnect_failures = 0;
        }
    }
    pub fn next_deadline(&self, now: u64, unlocked: bool) -> Option<u64> {
        [
            self.operations.next_deadline(),
            self.wifi.as_ref().and_then(wifi::Owner::next_deadline_us),
            self.bluetooth
                .as_ref()
                .and_then(bluetooth::Owner::next_deadline_us),
            self.usb.as_ref().and_then(usb::Owner::next_deadline_us),
            self.reconnect_after.filter(|_| {
                unlocked
                    && self
                        .wifi()
                        .is_some_and(|w| w.status.enabled && w.status.pending.is_none())
            }),
            self.wifi
                .as_ref()
                .filter(|_| unlocked)
                .and_then(|w| w.next_reconnect_us(now)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}
