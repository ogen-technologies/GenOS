//! Wi-Fi lifecycle and bounded profile/scan projections. Credentials remain in
//! the vault/handshake owner and never enter a snapshot or saved profile.
use crate::{Control, Failure, MAX_POLL_EVENTS, Operation, Phase};
use gen_hal::connectivity::{
    Ssid, WifiCommand, WifiCredential, WifiDevice, WifiEvent, WifiSecurity,
};

pub use gen_hal::connectivity::wifi::{
    Association, Ipv4Config, MAX_NETWORKS, MAX_PROFILES, ProfileId, Reachability, SavedProfile,
    Snapshot,
};

#[derive(Clone, Copy)]
enum Request {
    Power(bool),
    Scan,
    Join {
        ssid: Ssid,
        bssid: Option<[u8; 6]>,
        security: WifiSecurity,
        profile: Option<ProfileId>,
    },
    Disconnect,
}

pub struct Owner<B: WifiDevice> {
    backend: B,
    control: Control,
    snapshot: Snapshot,
    request: Option<Request>,
    retries: [Retry; MAX_PROFILES],
    profile_scope: u64,
    association_operation: Option<Operation>,
}
#[derive(Clone, Copy, Default)]
struct Retry {
    attempts: u8,
    next_us: u64,
    blocked: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReconnectCandidate {
    pub profile: SavedProfile,
    pub bssid: Option<[u8; 6]>,
    pub generation: u64,
    pub profile_scope: u64,
}
impl<B: WifiDevice> Owner<B> {
    pub fn new(mut backend: B) -> Self {
        let capabilities = backend.capabilities();
        let control = Control::new(capabilities.present);
        backend.revoke(control.status.generation);
        Self {
            backend,
            snapshot: Snapshot {
                status: control.status,
                capabilities,
                networks: [None; MAX_NETWORKS],
                profiles: [None; MAX_PROFILES],
                connected: None,
                truncated: false,
            },
            control,
            request: None,
            retries: [Retry::default(); MAX_PROFILES],
            profile_scope: 1,
            association_operation: None,
        }
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    /// Proof that the current association completed this exact command. A
    /// prior link with the same SSID is insufficient to persist new credentials.
    pub fn associated_by(&self, operation: Operation) -> bool {
        self.snapshot.connected.is_some() && self.association_operation == Some(operation)
    }
    pub fn next_deadline_us(&self) -> Option<u64> {
        self.control.status.pending.map(|p| p.deadline_us)
    }
    fn publish(&mut self) {
        self.snapshot.status = self.control.status;
    }
    fn resting(&self) -> Phase {
        if self.snapshot.connected.is_some() {
            Phase::Connected
        } else if self.control.status.enabled {
            Phase::Idle
        } else {
            Phase::Off
        }
    }
    pub fn set_authorized(&mut self, value: bool) {
        if !value && self.control.status.authorized {
            self.revoke();
        }
        self.control.set_authorized(value);
        self.publish();
    }
    /// Ends authority, without claiming that the hardware is already off.
    pub fn revoke(&mut self) {
        let generation = self.control.revoke();
        self.backend.revoke(generation);
        self.control.set_authorized(false);
        self.snapshot.connected = None;
        self.association_operation = None;
        self.snapshot.networks.fill(None);
        self.request = None;
        self.publish();
    }
    /// Device reset destroys outstanding authority; a fresh explicit grant is
    /// required. Saved profile metadata survives a transient hardware reset.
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
    pub fn save_profile(&mut self, profile: SavedProfile) -> Result<(), Failure> {
        if !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        if self.profile_scope == 0 {
            return Err(Failure::Capacity);
        }
        let profile = profile.validate()?;
        let index = self
            .snapshot
            .profiles
            .iter()
            .position(|p| p.is_some_and(|p| p.id == profile.id))
            .or_else(|| self.snapshot.profiles.iter().position(Option::is_none))
            .ok_or(Failure::Capacity)?;
        if self.snapshot.profiles[index] == Some(profile) {
            return Ok(());
        }
        self.snapshot.profiles[index] = Some(profile);
        self.retries[index] = Retry::default();
        self.control.status.changed();
        self.publish();
        Ok(())
    }
    /// Clear account-private profile metadata and auto-connect work on lock or
    /// scope change. An established, authorized association remains usable.
    /// A pending join is fenced before its credential reference is forgotten.
    /// Even a failed cancellation clears metadata; that failure also revokes
    /// the hardware through `cancel` rather than preserving uncertain authority.
    pub fn clear_private_profiles(&mut self) -> Result<(), Failure> {
        let cancelled = if matches!(self.request, Some(Request::Join { .. })) {
            self.cancel()
        } else {
            Ok(())
        };
        if self.snapshot.profiles.iter().any(Option::is_some) {
            for profile in self.snapshot.profiles.iter_mut().flatten() {
                profile.clear_private();
            }
            self.snapshot.profiles.fill(None);
            self.retries.fill(Retry::default());
            // Zero means exhausted. Never recycle a candidate from an older
            // account scope, even if profile identifiers and names are reused.
            self.profile_scope = self.profile_scope.checked_add(1).unwrap_or(0);
            self.control.status.changed();
            self.publish();
        }
        cancelled
    }
    /// Preflight for the single service owner before it commits credential
    /// deletion. No polling or other commands may intervene before forgetting.
    pub fn can_forget_profile(&self, id: ProfileId) -> Result<(), Failure> {
        if !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        let profile = self
            .snapshot
            .profiles
            .iter()
            .flatten()
            .find(|p| p.id == id)
            .ok_or(Failure::Invalid)?;
        if self
            .snapshot
            .connected
            .is_some_and(|a| a.ssid == profile.ssid && a.security == profile.security)
            || matches!(self.request, Some(Request::Join { ssid, security, .. }) if ssid == profile.ssid && security == profile.security)
        {
            return Err(Failure::Busy);
        }
        Ok(())
    }
    /// The caller removes the associated vault credential transactionally.
    /// An active connection must be disconnected before forgetting its profile.
    pub fn forget_profile(&mut self, id: ProfileId) -> Result<Option<u64>, Failure> {
        self.can_forget_profile(id)?;
        let index = self
            .snapshot
            .profiles
            .iter()
            .position(|p| p.is_some_and(|p| p.id == id))
            .ok_or(Failure::Invalid)?;
        let profile = self.snapshot.profiles[index].ok_or(Failure::Invalid)?;
        if let Some(value) = &mut self.snapshot.profiles[index] {
            value.clear_private();
        }
        self.snapshot.profiles[index] = None;
        self.retries[index] = Retry::default();
        self.control.status.changed();
        self.publish();
        Ok(profile.credential_id)
    }
    pub fn set_enabled(
        &mut self,
        enabled: bool,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend
            .submit(pending.operation, WifiCommand::SetEnabled(enabled))?;
        self.request = Some(Request::Power(enabled));
        self.control.accepted(
            pending,
            if enabled {
                Phase::Starting
            } else {
                Phase::Stopping
            },
        );
        self.publish();
        Ok(pending.operation)
    }
    pub fn scan(&mut self, now_us: u64, deadline_us: u64) -> Result<Operation, Failure> {
        if !self.control.status.enabled {
            return Err(if self.snapshot.capabilities.present {
                Failure::Denied
            } else {
                Failure::Unavailable
            });
        }
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend.submit(pending.operation, WifiCommand::Scan)?;
        self.snapshot.networks.fill(None);
        self.snapshot.truncated = false;
        self.request = Some(Request::Scan);
        self.control.accepted(pending, Phase::Scanning);
        self.publish();
        Ok(pending.operation)
    }
    pub fn connect(
        &mut self,
        ssid: Ssid,
        bssid: Option<[u8; 6]>,
        security: WifiSecurity,
        credential: WifiCredential<'_>,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        if !self.snapshot.capabilities.supports(security) {
            return Err(if self.snapshot.capabilities.present {
                Failure::Unsupported
            } else {
                Failure::Unavailable
            });
        }
        if !self.control.status.enabled {
            return Err(Failure::Denied);
        }
        if bssid.is_some_and(|b| b == [0; 6] || b[0] & 1 != 0) {
            return Err(Failure::Invalid);
        }
        credential.validate_for(security)?;
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend.submit(
            pending.operation,
            WifiCommand::Join {
                ssid,
                bssid,
                security,
                credential,
            },
        )?;
        self.request = Some(Request::Join {
            ssid,
            bssid,
            security,
            profile: None,
        });
        self.control.accepted(pending, Phase::Connecting);
        self.publish();
        Ok(pending.operation)
    }
    /// Select an eligible saved profile without reading the credential store.
    /// The service resolves the opaque credential and calls connect_profile;
    /// this query neither transmits nor wakes a sleeping owner on its own.
    pub fn reconnect_candidate(&self, now_us: u64) -> Option<ReconnectCandidate> {
        if !self.control.status.authorized
            || self.profile_scope == 0
            || !self.control.status.enabled
            || self.control.status.pending.is_some()
            || self.snapshot.connected.is_some()
        {
            return None;
        }
        let mut best: Option<(SavedProfile, Option<[u8; 6]>, i16)> = None;
        for (index, profile) in self.snapshot.profiles.iter().enumerate() {
            let Some(profile) = *profile else {
                continue;
            };
            let retry = self.retries[index];
            if !profile.auto_connect
                || retry.blocked
                || now_us < retry.next_us
                || !self.snapshot.capabilities.supports(profile.security)
            {
                continue;
            }
            let network = self
                .snapshot
                .networks
                .iter()
                .flatten()
                .filter(|n| n.ssid == Some(profile.ssid) && n.security == profile.security)
                .max_by(|a, b| {
                    a.signal_dbm
                        .cmp(&b.signal_dbm)
                        .then_with(|| b.bssid.cmp(&a.bssid))
                });
            if network.is_none() && !profile.hidden {
                continue;
            }
            let signal = network.map_or(-128, |n| n.signal_dbm);
            let replace = best.is_none_or(|(old, _, old_signal)| {
                profile.priority > old.priority
                    || profile.priority == old.priority
                        && (signal > old_signal || signal == old_signal && profile.id.0 < old.id.0)
            });
            if replace {
                best = Some((profile, network.map(|n| n.bssid), signal));
            }
        }
        best.map(|(profile, bssid, _)| ReconnectCandidate {
            profile,
            bssid,
            generation: self.control.status.generation,
            profile_scope: self.profile_scope,
        })
    }
    /// A stale candidate cannot connect after authority or profile replacement.
    pub fn connect_profile(
        &mut self,
        candidate: ReconnectCandidate,
        credential: WifiCredential<'_>,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        if self.reconnect_candidate(now_us) != Some(candidate) {
            return Err(Failure::Stale);
        }
        let operation = self.connect(
            candidate.profile.ssid,
            candidate.bssid,
            candidate.profile.security,
            credential,
            now_us,
            deadline_us,
        )?;
        if let Some(Request::Join { profile, .. }) = &mut self.request {
            *profile = Some(candidate.profile.id);
        }
        Ok(operation)
    }
    /// Used only after the service has opted into auto-connect. Ready candidates
    /// do not leave an expired timer while their asynchronous secret lookup runs.
    pub fn next_reconnect_us(&self, now_us: u64) -> Option<u64> {
        if !self.control.status.authorized
            || !self.control.status.enabled
            || self.snapshot.connected.is_some()
        {
            return None;
        }
        self.snapshot
            .profiles
            .iter()
            .zip(&self.retries)
            .filter_map(|(profile, retry)| {
                profile
                    .filter(|p| p.auto_connect && !retry.blocked && retry.next_us > now_us)
                    .map(|_| retry.next_us)
            })
            .min()
    }
    fn connection_failed(&mut self, error: Failure, now_us: u64) {
        let Some(Request::Join {
            profile: Some(id), ..
        }) = self.request
        else {
            return;
        };
        let Some(index) = self
            .snapshot
            .profiles
            .iter()
            .position(|p| p.is_some_and(|p| p.id == id))
        else {
            return;
        };
        let retry = &mut self.retries[index];
        retry.attempts = retry.attempts.saturating_add(1);
        retry.blocked = retry.attempts >= 6
            || matches!(
                error,
                Failure::Authentication | Failure::Denied | Failure::Invalid | Failure::Unsupported
            );
        retry.next_us = now_us.saturating_add((1u64 << retry.attempts.min(6)) * 1_000_000);
    }
    pub fn disconnect(&mut self, now_us: u64, deadline_us: u64) -> Result<Operation, Failure> {
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend
            .submit(pending.operation, WifiCommand::Disconnect)?;
        self.request = Some(Request::Disconnect);
        self.control.accepted(pending, Phase::Disconnecting);
        self.publish();
        Ok(pending.operation)
    }
    pub fn cancel(&mut self) -> Result<(), Failure> {
        let Some(pending) = self.control.status.pending else {
            return Ok(());
        };
        if let Err(error) = self
            .backend
            .submit(pending.operation, WifiCommand::Cancel(pending.operation))
        {
            self.revoke();
            self.control.fail(error);
            self.publish();
            return Err(error);
        }
        self.request = None;
        self.control.status.last_error = Some(Failure::Cancelled);
        self.control.complete(self.resting());
        self.publish();
        Ok(())
    }
    /// Reachability comes from the network owner, never association alone.
    pub fn set_reachability(
        &mut self,
        generation: u64,
        bssid: [u8; 6],
        value: Reachability,
    ) -> Result<(), Failure> {
        if generation != self.control.status.generation || !self.control.status.authorized {
            return Err(Failure::Stale);
        }
        let association = self
            .snapshot
            .connected
            .as_mut()
            .filter(|a| a.bssid == bssid)
            .ok_or(Failure::Stale)?;
        if association.reachability != value {
            association.reachability = value;
            self.control.status.changed();
            self.publish();
        }
        Ok(())
    }
    /// A maximum of 32 events is consumed, even when a caller passes usize::MAX.
    pub fn poll(&mut self, now_us: u64, budget: usize) -> usize {
        if self.control.expired(now_us) {
            self.connection_failed(Failure::Timeout, now_us);
            let _ = self.cancel();
            self.control.fail(Failure::Timeout);
            self.publish();
        }
        let mut count = 0;
        for _ in 0..budget.min(MAX_POLL_EVENTS) {
            let event = match self.backend.poll() {
                Ok(Some(event)) => event,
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
                WifiEvent::Enabled(enabled)
                    if matches!(self.request, Some(Request::Power(target)) if pending && target == enabled)
                        || (unsolicited && !enabled) =>
                {
                    self.control.status.enabled = enabled;
                    if !enabled {
                        self.snapshot.connected = None;
                        self.association_operation = None;
                        self.snapshot.networks.fill(None);
                    }
                    self.request = None;
                    self.control.complete(self.resting());
                }
                WifiEvent::Network(network)
                    if pending && matches!(self.request, Some(Request::Scan)) =>
                {
                    if network.validate().is_err() {
                        continue;
                    }
                    let index = self
                        .snapshot
                        .networks
                        .iter()
                        .position(|n| n.is_some_and(|n| n.bssid == network.bssid))
                        .or_else(|| self.snapshot.networks.iter().position(Option::is_none));
                    if let Some(index) = index {
                        self.snapshot.networks[index] = Some(network);
                    } else {
                        self.snapshot.truncated = true;
                    }
                    self.control.status.changed();
                }
                WifiEvent::ScanComplete { truncated }
                    if pending && matches!(self.request, Some(Request::Scan)) =>
                {
                    self.snapshot.truncated |= truncated;
                    self.request = None;
                    self.control.complete(self.resting());
                }
                WifiEvent::Associated {
                    ssid,
                    bssid,
                    security,
                } if pending
                    && matches!(self.request, Some(Request::Join { ssid: target, bssid: target_bssid, security: target_security, .. })
                        if target == ssid && target_security == security && target_bssid.is_none_or(|b| b == bssid))
                    && bssid != [0; 6]
                    && bssid[0] & 1 == 0 =>
                {
                    self.snapshot.connected = Some(Association {
                        ssid,
                        bssid,
                        security,
                        reachability: Reachability::LinkOnly,
                    });
                    self.association_operation = Some(event.operation);
                    if let Some(Request::Join {
                        profile: Some(id), ..
                    }) = self.request
                        && let Some(index) = self
                            .snapshot
                            .profiles
                            .iter()
                            .position(|p| p.is_some_and(|p| p.id == id))
                    {
                        self.retries[index] = Retry::default();
                    }
                    self.request = None;
                    self.control.complete(Phase::Connected);
                }
                WifiEvent::Disconnected
                    if unsolicited
                        || pending && matches!(self.request, Some(Request::Disconnect)) =>
                {
                    self.snapshot.connected = None;
                    self.association_operation = None;
                    if pending {
                        self.request = None;
                        self.control.complete(self.resting());
                    } else if self.request.is_none() {
                        self.control.complete(self.resting());
                    } else {
                        self.control.status.changed();
                    }
                }
                WifiEvent::Failed(error) if pending => {
                    self.connection_failed(error, now_us);
                    self.request = None;
                    self.control.fail(error);
                }
                _ => {}
            }
            self.publish();
        }
        count
    }
}
