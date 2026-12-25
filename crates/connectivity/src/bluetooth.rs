//! Bluetooth discovery, identity-preserving bonds and explicit pairing consent.
use crate::{Control, Failure, MAX_POLL_EVENTS, Operation, Phase};
pub use gen_hal::connectivity::bluetooth::{MAX_LINKS, MAX_PEERS, PairingChallenge, Snapshot};
use gen_hal::connectivity::{
    BluetoothCommand, BluetoothDevice, BluetoothEvent, PairingMethod, PairingResponse, PeerId,
};

const PAIRING_CONFIRM_US: u64 = 30_000_000;
#[derive(Clone, Copy)]
enum Request {
    Power(bool),
    Discover,
    Pair(PeerId),
    Connect(PeerId),
    Disconnect(PeerId),
    Forget(PeerId),
}
pub struct Owner<B: BluetoothDevice> {
    backend: B,
    control: Control,
    snapshot: Snapshot,
    request: Option<Request>,
}
impl<B: BluetoothDevice> Owner<B> {
    pub fn new(mut backend: B) -> Self {
        let capabilities = backend.capabilities();
        let control = Control::new(capabilities.present);
        backend.revoke(control.status.generation);
        Self {
            backend,
            snapshot: Snapshot {
                status: control.status,
                capabilities,
                peers: [None; MAX_PEERS],
                connected: [None; MAX_LINKS],
                pairing: None,
                truncated: false,
            },
            control,
            request: None,
        }
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn export_bond(
        &mut self,
        peer: PeerId,
    ) -> Result<gen_hal::connectivity::BluetoothBond, Failure> {
        if !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        if !self
            .snapshot
            .peers
            .iter()
            .flatten()
            .any(|p| p.id == peer && p.bonded)
        {
            return Err(Failure::Stale);
        }
        self.backend.export_bond(peer)
    }
    pub fn import_bond(
        &mut self,
        bond: &gen_hal::connectivity::BluetoothBond,
    ) -> Result<(), Failure> {
        if !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        let peer = self.backend.import_bond(bond)?;
        self.restore_bond(peer)
    }
    /// Restore public bond metadata after the trusted credential owner has
    /// installed the matching bond in the adapter. Does not import/export keys
    /// or establish a radio link. Discovery advertisements cannot call this.
    pub fn restore_bond(
        &mut self,
        peer: gen_hal::connectivity::BluetoothPeer,
    ) -> Result<(), Failure> {
        if !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        let peer = peer.validate()?;
        if !peer.bonded {
            return Err(Failure::Invalid);
        }
        let index = self
            .snapshot
            .peers
            .iter()
            .position(|p| p.is_some_and(|p| p.id == peer.id))
            .or_else(|| self.snapshot.peers.iter().position(Option::is_none))
            .ok_or(Failure::Capacity)?;
        self.snapshot.peers[index] = Some(peer);
        self.control.status.changed();
        self.publish();
        Ok(())
    }
    fn publish(&mut self) {
        self.snapshot.status = self.control.status;
    }
    fn resting(&self) -> Phase {
        if self.snapshot.connected.iter().any(Option::is_some) {
            Phase::Connected
        } else if self.control.status.enabled {
            Phase::Idle
        } else {
            Phase::Off
        }
    }
    pub fn next_deadline_us(&self) -> Option<u64> {
        let pending = self.control.status.pending.map(|p| p.deadline_us);
        let pairing = self
            .snapshot
            .pairing
            .filter(|p| !p.answered)
            .map(|p| p.expires_at_us);
        match (pending, pairing) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
    pub fn set_authorized(&mut self, value: bool) {
        if !value && self.control.status.authorized {
            self.revoke();
        }
        self.control.set_authorized(value);
        self.publish();
    }
    pub fn revoke(&mut self) {
        let generation = self.control.revoke();
        self.backend.revoke(generation);
        self.control.set_authorized(false);
        self.snapshot.connected.fill(None);
        self.snapshot.pairing = None;
        for peer in &mut self.snapshot.peers {
            if peer.is_some_and(|p| !p.bonded) {
                *peer = None;
            }
        }
        self.request = None;
        self.publish();
    }
    /// Account exit, unlike a transient radio reset, removes all remembered
    /// identities before any later grant. The credential owner must also remove
    /// its adapter bond-key scope; no keys live in this projection.
    pub fn clear_private_peers(&mut self) {
        self.revoke();
        self.backend.clear_bond_scope();
        self.snapshot.clear_private();
        self.publish();
    }
    pub fn reset(&mut self) {
        self.revoke();
        self.snapshot.capabilities = self.backend.capabilities();
        self.control.status.enabled = false;
        self.control.status.phase = if self.snapshot.capabilities.present {
            Phase::Off
        } else {
            Phase::Unavailable
        };
        self.control.status.changed();
        self.publish();
    }
    pub fn set_enabled(
        &mut self,
        enabled: bool,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        self.submit(
            Request::Power(enabled),
            BluetoothCommand::SetEnabled(enabled),
            if enabled {
                Phase::Starting
            } else {
                Phase::Stopping
            },
            now_us,
            deadline_us,
        )
    }
    fn enabled(&self) -> Result<(), Failure> {
        if !self.snapshot.capabilities.present {
            Err(Failure::Unavailable)
        } else if !self.control.status.enabled || !self.control.status.authorized {
            Err(Failure::Denied)
        } else {
            Ok(())
        }
    }
    fn submit(
        &mut self,
        request: Request,
        command: BluetoothCommand,
        phase: Phase,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend.submit(pending.operation, command)?;
        self.request = Some(request);
        self.control.accepted(pending, phase);
        self.publish();
        Ok(pending.operation)
    }
    pub fn discover(&mut self, now_us: u64, deadline_us: u64) -> Result<Operation, Failure> {
        self.enabled()?;
        let operation = self.submit(
            Request::Discover,
            BluetoothCommand::Discover,
            Phase::Scanning,
            now_us,
            deadline_us,
        )?;
        for peer in &mut self.snapshot.peers {
            if peer.is_some_and(|p| !p.bonded) {
                *peer = None;
            }
        }
        self.snapshot.truncated = false;
        Ok(operation)
    }
    pub fn pair(
        &mut self,
        peer: PeerId,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        self.enabled()?;
        let known = self
            .snapshot
            .peers
            .iter()
            .flatten()
            .find(|p| p.id == peer)
            .ok_or(Failure::Invalid)?;
        if known.bonded {
            return Err(Failure::Invalid);
        }
        self.submit(
            Request::Pair(peer),
            BluetoothCommand::Pair(peer),
            Phase::Pairing,
            now_us,
            deadline_us,
        )
    }
    pub fn confirm_pairing(
        &mut self,
        peer: PeerId,
        challenge: u64,
        response: PairingResponse,
        now_us: u64,
    ) -> Result<(), Failure> {
        self.enabled()?;
        let pairing = self.snapshot.pairing.ok_or(Failure::Stale)?;
        if pairing.peer != peer
            || pairing.challenge != challenge
            || pairing.answered
            || now_us >= pairing.expires_at_us
            || !self.control.accepts(pairing.operation, now_us)
        {
            return Err(Failure::Stale);
        }
        let valid = match (pairing.method, response) {
            (_, PairingResponse::Reject) => true,
            (PairingMethod::PasskeyEntry, PairingResponse::Passkey(value)) => value <= 999_999,
            (
                PairingMethod::NumericComparison(_)
                | PairingMethod::Consent
                | PairingMethod::PasskeyDisplay(_),
                PairingResponse::Accept,
            ) => true,
            _ => false,
        };
        if !valid {
            return Err(Failure::Invalid);
        }
        self.backend.submit(
            pairing.operation,
            BluetoothCommand::Confirm {
                peer,
                challenge,
                response,
            },
        )?;
        if response == PairingResponse::Reject {
            self.snapshot.pairing = None;
            self.request = None;
            self.control.status.last_error = Some(Failure::Cancelled);
            self.control.complete(self.resting());
        } else {
            self.snapshot.pairing = Some(PairingChallenge {
                answered: true,
                ..pairing
            });
            self.control.status.phase = Phase::Pairing;
            self.control.status.changed();
        }
        self.publish();
        Ok(())
    }
    pub fn connect(
        &mut self,
        peer: PeerId,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        self.enabled()?;
        if !self
            .snapshot
            .peers
            .iter()
            .flatten()
            .any(|p| p.id == peer && p.bonded)
        {
            return Err(Failure::Denied);
        }
        if self.snapshot.connected.contains(&Some(peer)) {
            return Err(Failure::Invalid);
        }
        if self.snapshot.connected.iter().all(Option::is_some) {
            return Err(Failure::Capacity);
        }
        self.submit(
            Request::Connect(peer),
            BluetoothCommand::Connect(peer),
            Phase::Connecting,
            now_us,
            deadline_us,
        )
    }
    pub fn disconnect(
        &mut self,
        peer: PeerId,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        self.enabled()?;
        if !self.snapshot.connected.contains(&Some(peer)) {
            return Err(Failure::Invalid);
        }
        self.submit(
            Request::Disconnect(peer),
            BluetoothCommand::Disconnect(peer),
            Phase::Disconnecting,
            now_us,
            deadline_us,
        )
    }
    pub fn forget(
        &mut self,
        peer: PeerId,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        self.enabled()?;
        if !self
            .snapshot
            .peers
            .iter()
            .flatten()
            .any(|p| p.id == peer && p.bonded)
        {
            return Err(Failure::Invalid);
        }
        self.submit(
            Request::Forget(peer),
            BluetoothCommand::Forget(peer),
            Phase::Disconnecting,
            now_us,
            deadline_us,
        )
    }
    pub fn cancel(&mut self) -> Result<(), Failure> {
        let Some(pending) = self.control.status.pending else {
            return Ok(());
        };
        if let Err(error) = self.backend.submit(
            pending.operation,
            BluetoothCommand::Cancel(pending.operation),
        ) {
            self.revoke();
            self.control.fail(error);
            self.publish();
            return Err(error);
        }
        self.snapshot.pairing = None;
        self.request = None;
        self.control.status.last_error = Some(Failure::Cancelled);
        self.control.complete(self.resting());
        self.publish();
        Ok(())
    }
    /// Screen locking cancels new discovery/pairing but preserves previously
    /// admitted links. Full radio-policy revocation uses revoke instead.
    pub fn lock_interactive(&mut self) {
        if matches!(self.request, Some(Request::Pair(_) | Request::Discover)) {
            let _ = self.cancel();
        }
    }
    pub fn poll(&mut self, now_us: u64, budget: usize) -> usize {
        if self
            .next_deadline_us()
            .is_some_and(|deadline| now_us >= deadline)
        {
            let _ = self.cancel();
            self.control.fail(Failure::Timeout);
            self.publish();
        }
        let mut count = 0;
        for _ in 0..budget.min(MAX_POLL_EVENTS) {
            let event = match self.backend.poll() {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(error) => {
                    self.revoke();
                    self.control.fail(error);
                    self.publish();
                    break;
                }
            };
            count += 1;
            let pending = self.control.accepts(event.operation, now_us);
            let unsolicited = self.control.unsolicited(event.operation);
            if !pending && !unsolicited {
                continue;
            }
            match event.value {
                BluetoothEvent::Enabled(enabled)
                    if matches!(self.request, Some(Request::Power(target)) if pending && target == enabled)
                        || unsolicited && !enabled =>
                {
                    self.control.status.enabled = enabled;
                    if !enabled {
                        self.snapshot.connected.fill(None);
                        self.snapshot.pairing = None;
                    }
                    self.request = None;
                    self.control.complete(self.resting());
                }
                BluetoothEvent::Peer(peer)
                    if pending && matches!(self.request, Some(Request::Discover)) =>
                {
                    if peer.validate().is_err() {
                        continue;
                    }
                    let index = self
                        .snapshot
                        .peers
                        .iter()
                        .position(|p| p.is_some_and(|p| p.id == peer.id))
                        .or_else(|| self.snapshot.peers.iter().position(Option::is_none));
                    if let Some(index) = index {
                        // Advertisements cannot promote an unbonded device to a
                        // trusted bond or erase a bond already held by the owner.
                        let bonded = self.snapshot.peers[index].is_some_and(|p| p.bonded);
                        self.snapshot.peers[index] =
                            Some(gen_hal::connectivity::BluetoothPeer { bonded, ..peer });
                    } else {
                        self.snapshot.truncated = true;
                    }
                    self.control.status.changed();
                }
                BluetoothEvent::DiscoveryComplete { truncated }
                    if pending && matches!(self.request, Some(Request::Discover)) =>
                {
                    self.snapshot.truncated |= truncated;
                    self.request = None;
                    self.control.complete(self.resting());
                }
                BluetoothEvent::Pairing {
                    peer,
                    challenge,
                    method,
                } if pending
                    && matches!(self.request, Some(Request::Pair(target)) if peer == target) =>
                {
                    if challenge == 0
                        || matches!(method, PairingMethod::NumericComparison(v) | PairingMethod::PasskeyDisplay(v) if v > 999_999)
                    {
                        continue;
                    }
                    if self.snapshot.pairing.is_some() {
                        continue;
                    }
                    let Some(operation) = self.control.status.pending else {
                        continue;
                    };
                    self.snapshot.pairing = Some(PairingChallenge {
                        operation: event.operation,
                        peer,
                        challenge,
                        method,
                        expires_at_us: now_us
                            .saturating_add(PAIRING_CONFIRM_US)
                            .min(operation.deadline_us),
                        answered: false,
                    });
                    self.control.status.phase = Phase::AwaitingConfirmation;
                    self.control.status.changed();
                }
                BluetoothEvent::Bonded(peer)
                    if pending
                        && matches!(self.request, Some(Request::Pair(target)) if peer == target)
                        && self
                            .snapshot
                            .pairing
                            .is_some_and(|p| p.peer == peer && p.answered) =>
                {
                    if let Some(record) = self
                        .snapshot
                        .peers
                        .iter_mut()
                        .flatten()
                        .find(|p| p.id == peer)
                    {
                        record.bonded = true;
                    }
                    self.snapshot.pairing = None;
                    self.request = None;
                    self.control.complete(self.resting());
                }
                BluetoothEvent::Connected(peer)
                    if (pending
                        && matches!(self.request, Some(Request::Connect(target)) if target == peer)
                        || unsolicited
                            && self.control.status.authorized
                            && self.control.status.enabled)
                        && self
                            .snapshot
                            .peers
                            .iter()
                            .flatten()
                            .any(|p| p.id == peer && p.bonded) =>
                {
                    if !self.snapshot.connected.contains(&Some(peer)) {
                        if let Some(slot) = self.snapshot.connected.iter_mut().find(|p| p.is_none())
                        {
                            *slot = Some(peer);
                        } else {
                            self.revoke();
                            self.control.fail(Failure::Capacity);
                            self.publish();
                            continue;
                        }
                    }
                    if pending {
                        self.request = None;
                        self.control.complete(self.resting());
                    } else if self.request.is_none() {
                        self.control.complete(self.resting());
                    } else {
                        self.control.status.changed();
                    }
                }
                BluetoothEvent::Disconnected(peer)
                    if unsolicited
                        || pending
                            && matches!(self.request, Some(Request::Disconnect(target)) if target == peer) =>
                {
                    for slot in &mut self.snapshot.connected {
                        if *slot == Some(peer) {
                            *slot = None;
                        }
                    }
                    if pending {
                        self.request = None;
                        self.control.complete(self.resting());
                    } else if self.request.is_none() {
                        self.control.complete(self.resting());
                    } else {
                        self.control.status.changed();
                    }
                }
                BluetoothEvent::Forgotten(peer)
                    if pending
                        && matches!(self.request, Some(Request::Forget(target)) if target == peer) =>
                {
                    for record in self.snapshot.peers.iter_mut().flatten() {
                        if record.id == peer {
                            record.bonded = false;
                        }
                    }
                    for slot in &mut self.snapshot.connected {
                        if *slot == Some(peer) {
                            *slot = None;
                        }
                    }
                    self.request = None;
                    self.control.complete(self.resting());
                }
                BluetoothEvent::Failed(error) if pending => {
                    self.request = None;
                    self.snapshot.pairing = None;
                    self.control.fail(error);
                }
                _ => {}
            }
            self.publish();
        }
        count
    }
}
