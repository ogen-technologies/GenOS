//! Single-owner subscription, call and outgoing-message state.
use crate::{Error, Text, sms::SubmitPdu};
use zeroize::Zeroize;

pub use gen_app_contract::telephony::*;

#[derive(Clone, Eq, PartialEq)]
pub struct DialNumber(Text<64>);
impl DialNumber {
    pub fn new(value: &str) -> Result<Self, Error> {
        if value.is_empty()
            || value.len() > 64
            || value.bytes().enumerate().any(|(i, b)| {
                !(b.is_ascii_digit() || b == b'*' || b == b'#' || (i == 0 && b == b'+'))
            })
            || value == "+"
        {
            return Err(Error::Invalid);
        }
        Ok(Self(Text::new(value)?))
    }
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}
impl core::fmt::Debug for DialNumber {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("DialNumber([redacted])")
    }
}

/// PIN/PUK has one owner and is wiped when consumed/dropped. It is never Copy.
pub struct SecretDigits {
    bytes: [u8; 8],
    len: u8,
}
impl SecretDigits {
    pub fn pin(value: &str) -> Result<Self, Error> {
        Self::new(value, 4, 8)
    }
    pub fn puk(value: &str) -> Result<Self, Error> {
        Self::new(value, 8, 8)
    }
    fn new(value: &str, min: usize, max: usize) -> Result<Self, Error> {
        if !(min..=max).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Invalid);
        }
        let mut result = Self {
            bytes: [0; 8],
            len: value.len() as u8,
        };
        result.bytes[..value.len()].copy_from_slice(value.as_bytes());
        Ok(result)
    }
    pub fn expose(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}
impl core::fmt::Debug for SecretDigits {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SecretDigits([redacted])")
    }
}
impl Drop for SecretDigits {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}

#[derive(Debug)]
pub enum CommandKind {
    SetRadio(bool),
    UnlockPin(SecretDigits),
    UnblockPin {
        puk: SecretDigits,
        new_pin: SecretDigits,
    },
    Dial {
        call: CallId,
        number: DialNumber,
        emergency: bool,
    },
    Answer(CallId),
    Hangup(CallId),
    Hold(CallId),
    Resume(CallId),
    SendSms {
        message: MessageId,
        tpdu: SubmitPdu,
    },
    Query,
}
#[derive(Debug)]
pub struct Command {
    pub ticket: Ticket,
    pub kind: CommandKind,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// Card state must come from a query or card response, not PIN submission.
    Sim {
        subscription: SubscriptionId,
        modem_epoch: u64,
        state: SimState,
        pin_remaining: Option<u8>,
        puk_remaining: Option<u8>,
    },
    Registration {
        subscription: SubscriptionId,
        modem_epoch: u64,
        state: Registration,
    },
    Radio {
        subscription: SubscriptionId,
        modem_epoch: u64,
        enabled: bool,
    },
    Completed {
        ticket: Ticket,
        result: Result<(), Error>,
    },
    CallChanged {
        subscription: SubscriptionId,
        modem_epoch: u64,
        call: CallId,
        state: CallState,
        network_id: Option<u32>,
    },
    IncomingCall {
        subscription: SubscriptionId,
        modem_epoch: u64,
        network_id: u32,
    },
    SmsAccepted {
        ticket: Ticket,
        reference: u8,
    },
    Delivery {
        subscription: SubscriptionId,
        modem_epoch: u64,
        message: MessageId,
        delivered: bool,
    },
}
/// Nonblocking driver/IMS boundary. `submit(Err)` guarantees no command was sent.
/// Once accepted, ambiguous transport failures are reported as OutcomeUnknown.
pub trait Backend {
    fn submit(&mut self, command: Command) -> Result<(), Error>;
    fn poll(&mut self) -> Option<Event>;
    /// Immediately reject queued ordinary operations for this epoch and request
    /// radio/session shutdown. Success means revocation was accepted, not that
    /// a physical radio is already off; the driver must report observations.
    fn revoke(&mut self, modem_epoch: u64) -> Result<(), Error>;
    /// An isolated implementation must retire queued voice work and stop its
    /// media route without waiting behind normal AT transactions. Otherwise
    /// the safe default revokes the entire modem transport.
    fn revoke_voice(&mut self, modem_epoch: u64) -> Result<VoiceRevocation, Error> {
        self.revoke(modem_epoch)?;
        Ok(VoiceRevocation::FullModem)
    }
    /// Explicit BSP-supported recovery. Must quiesce all previous work before
    /// starting initialization; Unsupported is a normal unavailable capability.
    fn begin_reinitialize(&mut self, _modem_epoch: u64) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    /// True only after transport initialization and fresh physical discovery.
    fn poll_reinitialize(&mut self) -> Result<bool, Error> {
        Err(Error::Unsupported)
    }
    fn requires_reinitialize(&self) -> bool {
        false
    }
    /// Bind an unsolicited network call to the owner's stable identity.
    fn bind_call(&mut self, _call: CallId, _network_id: u32) {}
    /// Optional monotone clock for transport-owned internal transactions. The
    /// kernel supplies microseconds. No waiting is allowed in this callback.
    fn set_time(&mut self, _now: u64) {}
    /// Suspend private SMS receipt while the session cannot persist it.
    fn set_private_reception(&mut self, _allowed: bool) {}
    /// Binary WAP has no sealed locked-session sink. It requires the unlocked
    /// private owner independently from the ordinary SMS sealed spool.
    fn set_wap_reception(&mut self, _allowed: bool) {}
    fn subscription_identity(&self, _id: SubscriptionId) -> Option<SubscriptionIdentity> {
        None
    }
    fn next_deadline(&self) -> Option<u64> {
        None
    }
    fn poll_received(&mut self) -> Option<crate::inbox::ReceivedSms> {
        None
    }
    fn poll_delivery_report(&mut self) -> Option<crate::inbox::ReceivedReport> {
        None
    }
    fn poll_wap_push(&mut self) -> Option<crate::inbox::ReceivedWap> {
        None
    }
    /// Queue deletion only after the caller durably commits this receipt.
    /// Ok means accepted by this actor, not physically deleted by the modem.
    fn acknowledge_received(&mut self, _token: crate::inbox::ReceiptToken) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    /// Queue overflow or modem reset can require enumeration of stored SMS.
    fn inbox_rescan_required(&self) -> bool {
        false
    }
    /// Only physically observed cards/ports appear here; absent support is not
    /// an empty successful discovery and never manufactures a subscription.
    fn discover_subscriptions(
        &mut self,
    ) -> Result<[Option<SubscriptionDescriptor>; MAX_SUBSCRIPTIONS], Error> {
        Err(Error::Unsupported)
    }
    fn bind_subscription(
        &mut self,
        _kind: SimKind,
        _id: SubscriptionId,
        _epoch: u64,
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VoiceRevocation {
    Isolated,
    FullModem,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SubscriptionDescriptor {
    pub kind: SimKind,
    pub capabilities: Capabilities,
}
/// Trusted UICC/BSP-derived durable identities; never an epoch or slot index.
/// They are private storage keys, not UI projection or diagnostic fields.
#[derive(Clone)]
pub struct SubscriptionIdentity {
    pub stable_sim: [u8; 32],
    pub modem_identity: [u8; 32],
}
impl Drop for SubscriptionIdentity {
    fn drop(&mut self) {
        self.stable_sim.zeroize();
        self.modem_identity.zeroize();
    }
}
impl core::fmt::Debug for SubscriptionIdentity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SubscriptionIdentity([redacted])")
    }
}
/// BSP-owned factory; shared HAL stays independent from cellular services.
pub trait Platform {
    type Modem: Backend;
    fn init_modem() -> Result<Self::Modem, Error>;
}
pub struct Unavailable;
impl Backend for Unavailable {
    fn submit(&mut self, _: Command) -> Result<(), Error> {
        Err(Error::Unavailable)
    }
    fn poll(&mut self) -> Option<Event> {
        None
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OperationKind {
    Radio,
    Pin,
    Call(CallId),
    Sms(MessageId),
    Query,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pending {
    ticket: Ticket,
    deadline: u64,
    kind: OperationKind,
    expected_call: Option<CallState>,
}

/// Network acceptance of one segment, retained until its durable mapping is
/// committed. A network MR is only eight bits and is never a unique message ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SegmentAccepted {
    pub ticket: Ticket,
    pub message: MessageId,
    pub part: u8,
    pub total: u8,
    pub reference: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct OperationOutcome {
    ticket: Ticket,
    result: Result<(), Error>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecoveryTicket {
    operation: OperationId,
    modem_epoch: u64,
    deadline: u64,
}
impl RecoveryTicket {
    pub fn modem_epoch(self) -> u64 {
        self.modem_epoch
    }
    pub fn deadline(self) -> u64 {
        self.deadline
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryStatus {
    Pending,
    Ready,
}

pub struct Telephony {
    state: Snapshot,
    modem_reinit_required: bool,
    incoming: [Option<IncomingCallFacts>; MAX_CALLS],
    call_epochs: [u64; MAX_CALLS],
    pending: [Option<Pending>; MAX_OPERATIONS],
    accepted_segments: [Option<SegmentAccepted>; MAX_OPERATIONS],
    outcomes: [Option<OperationOutcome>; MAX_OPERATIONS],
    recovery: Option<RecoveryTicket>,
    next_id: u64,
    last_now: u64,
}
/// Public lifecycle facts retained until the trusted journal commits the
/// terminal outcome. A poll may observe Incoming/Active/Ended in one turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IncomingCallFacts {
    pub call: CallId,
    pub answered: bool,
    pub modem_epoch: u64,
}
impl Default for Telephony {
    fn default() -> Self {
        Self::new()
    }
}
impl Telephony {
    pub const fn new() -> Self {
        Self {
            state: Snapshot {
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
            },
            modem_reinit_required: false,
            pending: [None; MAX_OPERATIONS],
            accepted_segments: [None; MAX_OPERATIONS],
            outcomes: [None; MAX_OPERATIONS],
            recovery: None,
            incoming: [None; MAX_CALLS],
            call_epochs: [0; MAX_CALLS],
            next_id: 1,
            last_now: 0,
        }
    }
    pub fn public_calls(&self) -> PublicCalls {
        PublicCalls {
            revision: self.state.revision,
            modem_epoch: self.state.modem_epoch,
            allowed: self.state.allowed && self.state.first_unlock_done,
            reconciliation_required: self.state.reconciliation_required,
            calls: self.state.calls.map(|call| {
                call.map(|mut call| {
                    call.network_id = None;
                    PublicCall {
                        hold_supported: self
                            .state
                            .subscriptions
                            .iter()
                            .flatten()
                            .any(|s| s.id == call.subscription && s.capabilities.hold),
                        pending: self
                            .pending
                            .iter()
                            .flatten()
                            .any(|p| p.kind == OperationKind::Call(call.id)),
                        call,
                    }
                })
            }),
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state
    }
    pub fn segment_acceptance(&self) -> Option<SegmentAccepted> {
        self.accepted_segments
            .iter()
            .flatten()
            .min_by_key(|s| s.ticket.operation)
            .copied()
    }
    /// Call only after persisting the segment-to-journal mapping. This frees
    /// an execution slot; the durable journal owns subsequent delivery reports.
    pub fn acknowledge_segment_acceptance(
        &mut self,
        accepted: SegmentAccepted,
    ) -> Result<(), Error> {
        let slot = self
            .accepted_segments
            .iter_mut()
            .find(|s| **s == Some(accepted))
            .ok_or(Error::Stale)?;
        *slot = None;
        Ok(())
    }
    pub fn operation_outcome(&self, ticket: Ticket) -> Option<Result<(), Error>> {
        self.outcomes
            .iter()
            .flatten()
            .find(|o| o.ticket == ticket)
            .map(|o| o.result)
    }
    pub fn acknowledge_operation_outcome(&mut self, ticket: Ticket) -> Result<(), Error> {
        let slot = self
            .outcomes
            .iter_mut()
            .find(|o| o.is_some_and(|o| o.ticket == ticket))
            .ok_or(Error::Stale)?;
        *slot = None;
        Ok(())
    }
    fn retain_outcome(&mut self, slot: usize, operation: Pending, result: Result<(), Error>) {
        if matches!(
            operation.kind,
            OperationKind::Radio | OperationKind::Pin | OperationKind::Query
        ) {
            self.outcomes[slot] = Some(OperationOutcome {
                ticket: operation.ticket,
                result,
            });
        }
    }
    /// Transport admission is distinct from policy permission. A complete
    /// revocation cannot be undone by reapplying policy or unlocking the UI.
    /// Only an explicit, supported, successful recovery may readmit a modem.
    pub fn modem_reinit_required(&self) -> bool {
        self.modem_reinit_required
    }
    pub fn begin_recovery<B: Backend>(
        &mut self,
        backend: &mut B,
        now: u64,
        timeout: u64,
    ) -> Result<RecoveryTicket, Error> {
        self.require_unlocked()?;
        self.now(now)?;
        if self.recovery.is_some() {
            return Err(Error::Busy);
        }
        if timeout == 0 {
            return Err(Error::Invalid);
        }
        let deadline = now.checked_add(timeout).ok_or(Error::Bounds)?;
        if !self.modem_reinit_required {
            self.revoke_backend(backend)?;
        }
        self.modem_reset()?;
        let ticket = RecoveryTicket {
            operation: OperationId::from_raw(self.id()?).expect("nonzero"),
            modem_epoch: self.state.modem_epoch,
            deadline,
        };
        backend.set_private_reception(false);
        backend.begin_reinitialize(ticket.modem_epoch)?;
        self.recovery = Some(ticket);
        Ok(ticket)
    }
    pub fn cancel_recovery<B: Backend>(
        &mut self,
        backend: &mut B,
        ticket: RecoveryTicket,
    ) -> Result<(), Error> {
        if self.recovery != Some(ticket) {
            return Err(Error::Stale);
        }
        self.recovery = None;
        backend.set_private_reception(false);
        backend.revoke(ticket.modem_epoch)
    }
    pub fn poll_recovery<B: Backend>(
        &mut self,
        backend: &mut B,
        ticket: RecoveryTicket,
        now: u64,
    ) -> Result<RecoveryStatus, Error> {
        if self.recovery != Some(ticket) || self.state.modem_epoch != ticket.modem_epoch {
            return Err(Error::Stale);
        }
        let admission = self.require_unlocked().and_then(|()| self.now(now)).and({
            if now >= ticket.deadline {
                Err(Error::Timeout)
            } else {
                Ok(())
            }
        });
        if let Err(error) = admission {
            let _ = self.cancel_recovery(backend, ticket);
            return Err(error);
        }
        match backend.poll_reinitialize() {
            Ok(false) => Ok(RecoveryStatus::Pending),
            Ok(true) => {
                if let Err(error) = self.bind_discovered(backend) {
                    let _ = self.cancel_recovery(backend, ticket);
                    return Err(error);
                }
                self.recovery = None;
                self.modem_reinit_required = false;
                self.state.allowed = true;
                self.bump();
                Ok(RecoveryStatus::Ready)
            }
            Err(error) => {
                let _ = self.cancel_recovery(backend, ticket);
                Err(error)
            }
        }
    }
    pub fn incoming_calls(&self) -> [Option<IncomingCallFacts>; MAX_CALLS] {
        self.incoming
    }
    /// Called only after durable terminal journaling/reconciliation. Retention
    /// prevents an ended call slot from being reused before its history exists.
    pub fn retire_incoming_call(&mut self, id: CallId) -> Result<(), Error> {
        let slot = self
            .state
            .calls
            .iter()
            .position(|c| c.is_some_and(|c| c.id == id))
            .ok_or(Error::Stale)?;
        let call = self.state.calls[slot].expect("present call");
        if !matches!(call.state, CallState::Ended | CallState::Unknown) {
            return Err(Error::Busy);
        }
        if self.incoming[slot].is_none_or(|facts| facts.call != id) {
            return Err(Error::Stale);
        }
        self.incoming[slot] = None;
        Ok(())
    }
    /// The trusted journal calls this after durably retaining a terminal or
    /// unknown result. It never turns Unknown into a successful hangup.
    pub fn release_call(&mut self, id: CallId) -> Result<(), Error> {
        let slot = self
            .state
            .calls
            .iter()
            .position(|c| c.is_some_and(|c| c.id == id))
            .ok_or(Error::Stale)?;
        if self.incoming[slot].is_some()
            || self.state.calls[slot]
                .is_some_and(|c| !matches!(c.state, CallState::Ended | CallState::Unknown))
        {
            return Err(Error::Busy);
        }
        self.state.calls[slot] = None;
        self.call_epochs[slot] = 0;
        self.bump();
        Ok(())
    }
    /// Bind a bounded, trusted discovery result without handing this owner to
    /// the device driver. The BSP must report removals before reusing a slot.
    pub fn discover_backend<B: Backend>(&mut self, backend: &mut B) -> Result<usize, Error> {
        if self.modem_reinit_required {
            return Err(Error::Unavailable);
        }
        self.bind_discovered(backend)
    }
    fn bind_discovered<B: Backend>(&mut self, backend: &mut B) -> Result<usize, Error> {
        let discovered = backend.discover_subscriptions()?;
        for (index, descriptor) in discovered.iter().enumerate() {
            if let Some(descriptor) = descriptor
                && discovered[..index]
                    .iter()
                    .flatten()
                    .any(|d| d.kind == descriptor.kind)
            {
                return Err(Error::Invalid);
            }
        }
        for old in self.state.subscriptions.into_iter().flatten() {
            if !discovered.iter().flatten().any(|d| d.kind == old.kind) {
                self.remove_subscription(old.id)?;
            }
        }
        let mut count = 0;
        for descriptor in discovered.into_iter().flatten() {
            if let Some(existing) = self
                .state
                .subscriptions
                .iter()
                .flatten()
                .find(|s| s.kind == descriptor.kind)
            {
                if existing.capabilities != descriptor.capabilities {
                    return Err(Error::Stale);
                }
                backend.bind_subscription(descriptor.kind, existing.id, self.state.modem_epoch)?;
            } else {
                let id = self.insert_subscription(descriptor.kind, descriptor.capabilities)?;
                if let Err(error) =
                    backend.bind_subscription(descriptor.kind, id, self.state.modem_epoch)
                {
                    self.remove_subscription(id)?;
                    return Err(error);
                }
                count += 1;
            }
        }
        Ok(count)
    }
    fn bump(&mut self) {
        self.state.revision = self.state.revision.saturating_add(1);
    }
    fn id(&mut self) -> Result<u64, Error> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(id)
    }
    fn now(&mut self, now: u64) -> Result<(), Error> {
        if now < self.last_now {
            self.revoke();
            return Err(Error::Invalid);
        }
        self.last_now = now;
        Ok(())
    }
    pub fn unlock(&mut self) {
        self.state.first_unlock_done = true;
        self.state.locked = false;
        self.bump();
    }
    pub fn lock(&mut self) {
        self.state.locked = true;
        self.bump();
    }
    pub fn set_allowed(&mut self, allowed: bool) {
        if !allowed {
            self.revoke();
        } else if !self.modem_reinit_required && !self.state.allowed {
            self.state.allowed = true;
            self.bump();
        }
    }
    pub fn revoke(&mut self) {
        self.recovery = None;
        if !self.modem_reinit_required {
            // Even epoch exhaustion remains closed: apply/submit also check
            // modem_reinit_required, so the final epoch cannot be reused.
            let _ = self.modem_reset();
        }
    }
    pub fn revoke_backend<B: Backend>(&mut self, backend: &mut B) -> Result<(), Error> {
        let revoked_epoch = self.state.modem_epoch;
        self.revoke();
        backend.revoke(revoked_epoch)
    }
    pub fn revoke_voice<B: Backend>(&mut self, backend: &mut B) -> Result<(), Error> {
        let revoked_epoch = self.state.modem_epoch;
        for slot in &mut self.pending {
            if slot.is_some_and(|p| matches!(p.kind, OperationKind::Call(_))) {
                *slot = None;
            }
        }
        for call in self.state.calls.iter_mut().flatten() {
            if call.state != CallState::Ended {
                call.state = CallState::Unknown;
            }
        }
        self.state.reconciliation_required = true;
        self.bump();
        match backend.revoke_voice(revoked_epoch) {
            Ok(VoiceRevocation::Isolated) => Ok(()),
            Ok(VoiceRevocation::FullModem) => {
                self.revoke();
                Ok(())
            }
            Err(error) => {
                self.revoke();
                let _ = backend.revoke(revoked_epoch);
                Err(error)
            }
        }
    }
    fn invalidate_operations(&mut self) {
        for slot in 0..self.pending.len() {
            if let Some(operation) = self.pending[slot].take() {
                self.uncertain(operation.kind);
                self.retain_outcome(slot, operation, Err(Error::OutcomeUnknown));
            }
        }
    }
    fn uncertain(&mut self, kind: OperationKind) {
        match kind {
            OperationKind::Sms(id) => {
                if let Some(m) = self
                    .state
                    .messages
                    .iter_mut()
                    .flatten()
                    .find(|m| m.id == id)
                {
                    m.state = MessageState::Unknown;
                }
            }
            OperationKind::Call(id) => {
                if let Some(c) = self.state.calls.iter_mut().flatten().find(|c| c.id == id)
                    && c.state != CallState::Ended
                {
                    c.state = CallState::Unknown;
                }
            }
            _ => self.state.reconciliation_required = true,
        }
    }
    /// Driver reset invalidates every observation from the previous modem run.
    /// It does not readmit the transport or confirm that the physical radio is
    /// off. A fresh service/modem initialization is required before new I/O.
    pub fn modem_reset(&mut self) -> Result<(), Error> {
        let epoch = self.state.modem_epoch.checked_add(1);
        self.modem_reinit_required = true;
        self.recovery = None;
        self.state.allowed = false;
        if let Some(epoch) = epoch {
            self.state.modem_epoch = epoch;
        }
        self.invalidate_operations();
        for subscription in self.state.subscriptions.iter_mut().flatten() {
            subscription.sim = SimState::Unknown;
            subscription.pin_remaining = None;
            subscription.puk_remaining = None;
            subscription.registration = Registration::Unknown;
            // No longer an observed active radio. Reconciliation_required
            // distinguishes this invalidated fact from a confirmed shutdown.
            subscription.radio_enabled = false;
        }
        for call in self.state.calls.iter_mut().flatten() {
            call.network_id = None;
            if call.state != CallState::Ended {
                call.state = CallState::Unknown;
            }
        }
        self.state.reconciliation_required = true;
        self.bump();
        epoch.map(|_| ()).ok_or(Error::Exhausted)
    }
    /// Called by trusted discovery after observing a card, not by an application.
    pub fn insert_subscription(
        &mut self,
        kind: SimKind,
        capabilities: Capabilities,
    ) -> Result<SubscriptionId, Error> {
        if self
            .state
            .subscriptions
            .iter()
            .flatten()
            .any(|s| s.kind == kind)
        {
            return Err(Error::Busy);
        }
        let slot = self
            .state
            .subscriptions
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Bounds)?;
        let id = SubscriptionId::from_raw(self.id()?).expect("nonzero identity");
        self.state.subscriptions[slot] = Some(Subscription {
            id,
            kind,
            sim: SimState::Unknown,
            pin_remaining: None,
            puk_remaining: None,
            registration: Registration::Unknown,
            radio_enabled: false,
            capabilities,
        });
        self.bump();
        Ok(id)
    }
    pub fn remove_subscription(&mut self, id: SubscriptionId) -> Result<(), Error> {
        let slot = self.subscription_slot(id)?;
        self.state.subscriptions[slot] = None;
        for i in 0..self.pending.len() {
            if self.pending[i].is_some_and(|p| p.ticket.subscription == id) {
                let operation = self.pending[i].take().expect("present operation");
                self.uncertain(operation.kind);
                self.retain_outcome(i, operation, Err(Error::Stale));
            }
        }
        for call in self
            .state
            .calls
            .iter_mut()
            .flatten()
            .filter(|c| c.subscription == id)
        {
            if call.state != CallState::Ended {
                call.state = CallState::Unknown;
            }
        }
        // No secrets live in these facts. Keep them until durable journaling,
        // including a card removal occurring in the same poll as a ring.
        for default in [
            &mut self.state.default_voice,
            &mut self.state.default_sms,
            &mut self.state.default_data,
        ] {
            if *default == Some(id) {
                *default = None;
            }
        }
        self.bump();
        Ok(())
    }
    pub fn set_defaults(
        &mut self,
        voice: Option<SubscriptionId>,
        sms: Option<SubscriptionId>,
        data: Option<SubscriptionId>,
    ) -> Result<(), Error> {
        self.require_unlocked()?;
        for id in [voice, sms, data].into_iter().flatten() {
            self.subscription_slot(id)?;
        }
        self.state.default_voice = voice;
        self.state.default_sms = sms;
        self.state.default_data = data;
        self.bump();
        Ok(())
    }
    fn subscription_slot(&self, id: SubscriptionId) -> Result<usize, Error> {
        self.state
            .subscriptions
            .iter()
            .position(|s| s.is_some_and(|s| s.id == id))
            .ok_or(Error::Stale)
    }
    fn subscription(&self, id: SubscriptionId) -> Result<Subscription, Error> {
        Ok(self.state.subscriptions[self.subscription_slot(id)?].expect("subscription"))
    }
    fn require_unlocked(&self) -> Result<(), Error> {
        if self.state.locked || !self.state.first_unlock_done {
            Err(Error::Locked)
        } else {
            Ok(())
        }
    }
    fn require_service(&self, id: SubscriptionId) -> Result<Subscription, Error> {
        if !self.state.first_unlock_done {
            return Err(Error::Locked);
        }
        if !self.state.allowed {
            return Err(Error::Forbidden);
        }
        let sub = self.subscription(id)?;
        if sub.sim != SimState::Ready {
            return Err(Error::SimLocked);
        }
        if !sub.radio_enabled || !sub.registration.ordinary_service() {
            return Err(Error::NoService);
        }
        Ok(sub)
    }
    fn submit<B: Backend>(
        &mut self,
        subscription: SubscriptionId,
        kind: CommandKind,
        operation_kind: OperationKind,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        if self.modem_reinit_required {
            return Err(Error::Unavailable);
        }
        let revoked_epoch = self.state.modem_epoch;
        if let Err(error) = self.now(now) {
            let _ = backend.revoke(revoked_epoch);
            return Err(error);
        }
        if timeout == 0 {
            return Err(Error::Invalid);
        }
        let deadline = now.checked_add(timeout).ok_or(Error::Bounds)?;
        let slot = self
            .pending
            .iter()
            .enumerate()
            .position(|(i, p)| {
                p.is_none() && self.accepted_segments[i].is_none() && self.outcomes[i].is_none()
            })
            .ok_or(Error::Busy)?;
        let ticket = Ticket {
            operation: OperationId::from_raw(self.id()?).expect("nonzero identity"),
            subscription,
            modem_epoch: self.state.modem_epoch,
        };
        // No mutable owner reference is handed to a backend. A synchronous error
        // means no I/O started and leaves no operation eligible for a late reply.
        let expected_call = match kind {
            CommandKind::Dial { .. } => Some(CallState::Alerting),
            CommandKind::Answer(_) | CommandKind::Resume(_) => Some(CallState::Active),
            CommandKind::Hold(_) => Some(CallState::Held),
            CommandKind::Hangup(_) => Some(CallState::Ended),
            _ => None,
        };
        backend.submit(Command { ticket, kind })?;
        self.pending[slot] = Some(Pending {
            ticket,
            deadline,
            kind: operation_kind,
            expected_call,
        });
        self.bump();
        Ok(ticket)
    }
    fn exclusive(
        &self,
        subscription: SubscriptionId,
        predicate: impl Fn(OperationKind) -> bool,
    ) -> Result<(), Error> {
        if self
            .pending
            .iter()
            .flatten()
            .any(|p| p.ticket.subscription == subscription && predicate(p.kind))
        {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }
    pub fn set_radio<B: Backend>(
        &mut self,
        id: SubscriptionId,
        enabled: bool,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        self.subscription(id)?;
        if enabled {
            self.require_unlocked()?;
            if !self.state.allowed {
                return Err(Error::Forbidden);
            }
        }
        self.exclusive(id, |k| k == OperationKind::Radio)?;
        self.submit(
            id,
            CommandKind::SetRadio(enabled),
            OperationKind::Radio,
            now,
            timeout,
            backend,
        )
    }
    pub fn unlock_pin<B: Backend>(
        &mut self,
        id: SubscriptionId,
        pin: SecretDigits,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        self.require_unlocked()?;
        if self.subscription(id)?.sim != SimState::PinRequired {
            return Err(Error::Invalid);
        }
        self.exclusive(id, |k| k == OperationKind::Pin)?;
        self.submit(
            id,
            CommandKind::UnlockPin(pin),
            OperationKind::Pin,
            now,
            timeout,
            backend,
        )
    }
    pub fn unblock_pin<B: Backend>(
        &mut self,
        id: SubscriptionId,
        puk: SecretDigits,
        new_pin: SecretDigits,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        self.require_unlocked()?;
        if puk.expose().len() != 8 || self.subscription(id)?.sim != SimState::PukRequired {
            return Err(Error::Invalid);
        }
        self.exclusive(id, |k| k == OperationKind::Pin)?;
        self.submit(
            id,
            CommandKind::UnblockPin { puk, new_pin },
            OperationKind::Pin,
            now,
            timeout,
            backend,
        )
    }
    pub fn dial<B: Backend>(
        &mut self,
        id: SubscriptionId,
        number: DialNumber,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<(CallId, Ticket), Error> {
        self.require_unlocked()?;
        if !self.require_service(id)?.capabilities.voice {
            return Err(Error::Unsupported);
        }
        self.start_call(id, number, false, now, timeout, backend)
    }
    /// Trusted emergency UI only: the number must be resolved by the emergency
    /// policy. Applications must not be given this entry point through generic dial.
    pub fn emergency_call<B: Backend>(
        &mut self,
        id: SubscriptionId,
        number: DialNumber,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<(CallId, Ticket), Error> {
        if !self.subscription(id)?.capabilities.emergency {
            return Err(Error::Unsupported);
        }
        self.start_call(id, number, true, now, timeout, backend)
    }
    fn start_call<B: Backend>(
        &mut self,
        id: SubscriptionId,
        number: DialNumber,
        emergency: bool,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<(CallId, Ticket), Error> {
        if self.state.calls.iter().enumerate().any(|(i, c)| {
            self.call_epochs[i] == self.state.modem_epoch
                && c.is_some_and(|c| c.state != CallState::Ended && c.state != CallState::Held)
        }) {
            return Err(Error::Busy);
        }
        let slot = self
            .state
            .calls
            .iter()
            .enumerate()
            .position(|(index, c)| {
                c.is_none_or(|c| c.state == CallState::Ended) && self.incoming[index].is_none()
            })
            .ok_or(Error::Bounds)?;
        let call = CallId::from_raw(self.id()?).expect("nonzero identity");
        let ticket = self.submit(
            id,
            CommandKind::Dial {
                call,
                number,
                emergency,
            },
            OperationKind::Call(call),
            now,
            timeout,
            backend,
        )?;
        self.state.calls[slot] = Some(Call {
            id: call,
            subscription: id,
            network_id: None,
            state: CallState::Dialling,
            emergency,
        });
        self.call_epochs[slot] = self.state.modem_epoch;
        Ok((call, ticket))
    }
    pub fn call_action<B: Backend>(
        &mut self,
        call_id: CallId,
        action: CallAction,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        let call = *self
            .state
            .calls
            .iter()
            .flatten()
            .find(|c| c.id == call_id)
            .ok_or(Error::Stale)?;
        if self.state.calls.iter().enumerate().any(|(i, c)| {
            c.is_some_and(|c| c.id == call_id) && self.call_epochs[i] != self.state.modem_epoch
        }) {
            return Err(Error::Stale);
        }
        if call.state == CallState::Ended {
            return Err(Error::Stale);
        }
        // Minimal answer/reject/hangup remains available on the lock screen.
        if matches!(action, CallAction::Hold | CallAction::Resume) {
            self.require_unlocked()?;
        }
        if !matches!(action, CallAction::Hangup) && !call.emergency {
            self.require_service(call.subscription)?;
        }
        let valid = match action {
            CallAction::Answer => call.state == CallState::Incoming,
            CallAction::Hangup => true,
            CallAction::Hold => call.state == CallState::Active,
            CallAction::Resume => call.state == CallState::Held,
        };
        if !valid {
            return Err(Error::Invalid);
        }
        if matches!(action, CallAction::Hold | CallAction::Resume)
            && !self.subscription(call.subscription)?.capabilities.hold
        {
            return Err(Error::Unsupported);
        }
        self.exclusive(call.subscription, |k| k == OperationKind::Call(call_id))?;
        let kind = match action {
            CallAction::Answer => CommandKind::Answer(call_id),
            CallAction::Hangup => CommandKind::Hangup(call_id),
            CallAction::Hold => CommandKind::Hold(call_id),
            CallAction::Resume => CommandKind::Resume(call_id),
        };
        self.submit(
            call.subscription,
            kind,
            OperationKind::Call(call_id),
            now,
            timeout,
            backend,
        )
    }
    pub fn send_sms<B: Backend>(
        &mut self,
        id: SubscriptionId,
        tpdu: SubmitPdu,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<(MessageId, Ticket), Error> {
        self.require_unlocked()?;
        if !self.require_service(id)?.capabilities.sms {
            return Err(Error::Unsupported);
        }
        let slot = self
            .state
            .messages
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Bounds)?;
        let message = MessageId::from_raw(self.id()?).expect("nonzero identity");
        let ticket = self.submit(
            id,
            CommandKind::SendSms { message, tpdu },
            OperationKind::Sms(message),
            now,
            timeout,
            backend,
        )?;
        self.state.messages[slot] = Some(Message {
            id: message,
            subscription: id,
            state: MessageState::Submitting,
            network_reference: None,
            parts_total: 1,
            parts_submitted: 0,
        });
        Ok((message, ticket))
    }
    pub(crate) fn reserve_text(
        &mut self,
        subscription: SubscriptionId,
        parts_total: u8,
        now: u64,
    ) -> Result<MessageId, Error> {
        self.now(now)?;
        self.require_unlocked()?;
        if !self.require_service(subscription)?.capabilities.sms {
            return Err(Error::Unsupported);
        }
        if parts_total == 0 || parts_total as usize > crate::sms::MAX_PARTS {
            return Err(Error::Bounds);
        }
        let slot = self
            .state
            .messages
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Busy)?;
        let id = MessageId::from_raw(self.id()?).expect("nonzero identity");
        self.state.messages[slot] = Some(Message {
            id,
            subscription,
            state: MessageState::Submitting,
            network_reference: None,
            parts_total,
            parts_submitted: 0,
        });
        self.bump();
        Ok(id)
    }
    pub(crate) fn submit_text_part<B: Backend>(
        &mut self,
        message: MessageId,
        part: u8,
        tpdu: SubmitPdu,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        self.require_unlocked()?;
        let m = *self
            .state
            .messages
            .iter()
            .flatten()
            .find(|m| m.id == message)
            .ok_or(Error::Stale)?;
        self.require_service(m.subscription)?;
        if m.state != MessageState::Submitting || part != m.parts_submitted || part >= m.parts_total
        {
            return Err(Error::Invalid);
        }
        self.exclusive(m.subscription, |kind| kind == OperationKind::Sms(message))?;
        self.submit(
            m.subscription,
            CommandKind::SendSms { message, tpdu },
            OperationKind::Sms(message),
            now,
            timeout,
            backend,
        )
    }
    pub(crate) fn abort_text(&mut self, message: MessageId) {
        let mut in_flight = false;
        for slot in &mut self.pending {
            if slot.is_some_and(|p| p.kind == OperationKind::Sms(message)) {
                *slot = None;
                in_flight = true;
            }
        }
        if let Some(m) = self
            .state
            .messages
            .iter_mut()
            .flatten()
            .find(|m| m.id == message)
            && m.state == MessageState::Submitting
        {
            m.state = if in_flight {
                MessageState::Unknown
            } else {
                MessageState::Failed
            };
            self.state.reconciliation_required |= in_flight;
            self.bump();
        }
    }
    /// Removal follows durable archival by the caller. Unknown outcomes remain
    /// retained until explicitly reconciled; this never retries a transmission.
    pub fn release_message(&mut self, id: MessageId) -> Result<(), Error> {
        if self
            .accepted_segments
            .iter()
            .flatten()
            .any(|s| s.message == id)
        {
            return Err(Error::Busy);
        }
        let slot = self
            .state
            .messages
            .iter()
            .position(|m| m.is_some_and(|m| m.id == id))
            .ok_or(Error::Stale)?;
        if matches!(
            self.state.messages[slot].expect("message").state,
            MessageState::Submitting | MessageState::Unknown
        ) {
            return Err(Error::Busy);
        }
        self.state.messages[slot] = None;
        self.bump();
        Ok(())
    }
    pub fn query<B: Backend>(
        &mut self,
        id: SubscriptionId,
        now: u64,
        timeout: u64,
        backend: &mut B,
    ) -> Result<Ticket, Error> {
        self.subscription(id)?;
        self.exclusive(id, |k| k == OperationKind::Query)?;
        self.submit(
            id,
            CommandKind::Query,
            OperationKind::Query,
            now,
            timeout,
            backend,
        )
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.pending
            .iter()
            .flatten()
            .map(|p| p.deadline)
            .chain(self.recovery.map(|r| r.deadline))
            .min()
    }
    pub fn tick(&mut self, now: u64) -> Result<(), Error> {
        self.now(now)?;
        let mut changed = false;
        for i in 0..self.pending.len() {
            if self.pending[i].is_some_and(|p| now >= p.deadline) {
                let p = self.pending[i].take().expect("pending");
                self.uncertain(p.kind);
                self.retain_outcome(i, p, Err(Error::Timeout));
                changed = true;
            }
        }
        if changed {
            self.state.reconciliation_required = true;
            self.bump();
        }
        Ok(())
    }
    /// Process at most `budget` backend events; callers own the scheduling quota.
    pub fn poll<B: Backend>(
        &mut self,
        backend: &mut B,
        now: u64,
        budget: usize,
    ) -> Result<usize, Error> {
        let revoked_epoch = self.state.modem_epoch;
        if let Err(error) = self.tick(now) {
            let _ = backend.revoke(revoked_epoch);
            return Err(error);
        }
        if self.modem_reinit_required {
            backend.set_private_reception(false);
            return Err(Error::Unavailable);
        }
        backend.set_time(now);
        backend.set_private_reception(
            self.state.first_unlock_done && self.state.allowed && !self.state.locked,
        );
        let mut consumed = 0;
        while consumed < budget.min(MAX_OPERATIONS) {
            let Some(event) = backend.poll() else {
                break;
            };
            match self.apply(event, now) {
                Ok(()) => {
                    if let Event::IncomingCall {
                        subscription,
                        network_id,
                        ..
                    } = event
                        && let Some(call) = self.state.calls.iter().flatten().find(|c| {
                            c.subscription == subscription
                                && c.network_id == Some(network_id)
                                && c.state != CallState::Ended
                        })
                    {
                        backend.bind_call(call.id, network_id);
                    }
                }
                Err(Error::Stale) => {}
                Err(error) => return Err(error),
            }
            consumed += 1;
        }
        if backend.requires_reinitialize() {
            self.revoke();
        }
        Ok(consumed)
    }
    pub fn apply(&mut self, event: Event, now: u64) -> Result<(), Error> {
        self.tick(now)?;
        if self.modem_reinit_required {
            return Err(Error::Stale);
        }
        let (id, epoch) = match event {
            Event::Sim {
                subscription,
                modem_epoch,
                ..
            }
            | Event::Registration {
                subscription,
                modem_epoch,
                ..
            }
            | Event::Radio {
                subscription,
                modem_epoch,
                ..
            }
            | Event::CallChanged {
                subscription,
                modem_epoch,
                ..
            }
            | Event::IncomingCall {
                subscription,
                modem_epoch,
                ..
            }
            | Event::Delivery {
                subscription,
                modem_epoch,
                ..
            } => (subscription, modem_epoch),
            Event::Completed { ticket, .. } | Event::SmsAccepted { ticket, .. } => {
                (ticket.subscription, ticket.modem_epoch)
            }
        };
        if epoch != self.state.modem_epoch {
            return Err(Error::Stale);
        }
        let sub_slot = self.subscription_slot(id)?;
        match event {
            Event::Sim {
                state,
                pin_remaining,
                puk_remaining,
                ..
            } => {
                let sub = self.state.subscriptions[sub_slot]
                    .as_mut()
                    .expect("subscription");
                sub.sim = state;
                sub.pin_remaining = pin_remaining;
                sub.puk_remaining = puk_remaining;
            }
            Event::Registration { state, .. } => {
                self.state.subscriptions[sub_slot]
                    .as_mut()
                    .expect("subscription")
                    .registration = state
            }
            Event::Radio { enabled, .. } => {
                self.state.subscriptions[sub_slot]
                    .as_mut()
                    .expect("subscription")
                    .radio_enabled = enabled
            }
            Event::Completed { ticket, result } => {
                let slot = self
                    .pending
                    .iter()
                    .position(|p| p.is_some_and(|p| p.ticket == ticket))
                    .ok_or(Error::Stale)?;
                let operation = self.pending[slot].take().expect("operation");
                match (operation.kind, result) {
                    // Generic OK is not SMS acceptance: only SmsAccepted proves it.
                    (OperationKind::Sms(_), Ok(())) => {
                        self.pending[slot] = Some(operation);
                        return Err(Error::Invalid);
                    }
                    (OperationKind::Sms(message), Err(error)) => {
                        let m = self
                            .state
                            .messages
                            .iter_mut()
                            .flatten()
                            .find(|m| m.id == message)
                            .ok_or(Error::Stale)?;
                        m.state = if matches!(error, Error::OutcomeUnknown | Error::Timeout) {
                            MessageState::Unknown
                        } else {
                            MessageState::Failed
                        };
                    }
                    (OperationKind::Call(call), Err(error)) => {
                        let c = self
                            .state
                            .calls
                            .iter_mut()
                            .flatten()
                            .find(|c| c.id == call)
                            .ok_or(Error::Stale)?;
                        if matches!(error, Error::OutcomeUnknown | Error::Timeout) {
                            c.state = CallState::Unknown;
                        } else if c.state == CallState::Dialling {
                            c.state = CallState::Ended;
                        }
                    }
                    (_, Err(Error::OutcomeUnknown | Error::Timeout)) => {
                        self.state.reconciliation_required = true
                    }
                    _ => {}
                }
                self.retain_outcome(slot, operation, result);
            }
            Event::CallChanged {
                call,
                state,
                network_id,
                ..
            } => {
                let index = self
                    .state
                    .calls
                    .iter()
                    .position(|c| c.is_some_and(|c| c.id == call && c.subscription == id))
                    .ok_or(Error::Stale)?;
                if self.call_epochs[index] != epoch {
                    return Err(Error::Stale);
                }
                let c = self.state.calls[index].as_mut().ok_or(Error::Stale)?;
                if c.state == CallState::Ended && state != CallState::Ended {
                    return Err(Error::Stale);
                }
                if c.network_id.is_some() && network_id.is_some() && c.network_id != network_id {
                    return Err(Error::Stale);
                }
                c.state = state;
                if network_id.is_some() {
                    c.network_id = network_id;
                }
                if matches!(state, CallState::Active | CallState::Held)
                    && let Some(facts) = self
                        .incoming
                        .iter_mut()
                        .flatten()
                        .find(|facts| facts.call == call)
                {
                    facts.answered = true;
                }
                // An unrelated observation cannot complete an in-flight hold,
                // answer or hangup. Ended always retires the action; a dial may
                // connect without an intermediate alerting indication.
                for pending in &mut self.pending {
                    if pending.is_some_and(|p| {
                        p.kind == OperationKind::Call(call)
                            && (state == CallState::Ended
                                || p.expected_call == Some(state)
                                || (p.expected_call == Some(CallState::Alerting)
                                    && state == CallState::Active))
                    }) {
                        *pending = None;
                    }
                }
            }
            Event::IncomingCall { network_id, .. } => {
                self.require_service(id)?;
                if self.state.calls.iter().flatten().any(|c| {
                    c.subscription == id
                        && c.network_id == Some(network_id)
                        && c.state != CallState::Ended
                }) {
                    return Ok(());
                }
                let slot = self
                    .state
                    .calls
                    .iter()
                    .enumerate()
                    .position(|(index, c)| {
                        c.is_none_or(|c| c.state == CallState::Ended)
                            && self.incoming[index].is_none()
                    })
                    .ok_or(Error::Bounds)?;
                let call = CallId::from_raw(self.id()?).expect("nonzero identity");
                self.state.calls[slot] = Some(Call {
                    id: call,
                    subscription: id,
                    network_id: Some(network_id),
                    state: CallState::Incoming,
                    emergency: false,
                });
                self.incoming[slot] = Some(IncomingCallFacts {
                    call,
                    answered: false,
                    modem_epoch: epoch,
                });
                self.call_epochs[slot] = epoch;
            }
            Event::SmsAccepted { ticket, reference } => {
                let slot = self
                    .pending
                    .iter()
                    .position(|p| p.is_some_and(|p| p.ticket == ticket))
                    .ok_or(Error::Stale)?;
                let OperationKind::Sms(message) = self.pending[slot].expect("pending").kind else {
                    return Err(Error::Invalid);
                };
                let m = self
                    .state
                    .messages
                    .iter_mut()
                    .flatten()
                    .find(|m| m.id == message)
                    .ok_or(Error::Stale)?;
                if m.parts_submitted >= m.parts_total {
                    return Err(Error::Invalid);
                }
                m.parts_submitted += 1;
                self.accepted_segments[slot] = Some(SegmentAccepted {
                    ticket,
                    message,
                    part: m.parts_submitted,
                    total: m.parts_total,
                    reference,
                });
                m.state = if m.parts_submitted == m.parts_total {
                    MessageState::Submitted
                } else {
                    MessageState::Submitting
                };
                m.network_reference = Some(reference);
                self.pending[slot] = None;
            }
            Event::Delivery {
                message, delivered, ..
            } => {
                let m = self
                    .state
                    .messages
                    .iter_mut()
                    .flatten()
                    .find(|m| m.id == message && m.subscription == id)
                    .ok_or(Error::Stale)?;
                if m.state == MessageState::Delivered {
                    return if delivered { Ok(()) } else { Err(Error::Stale) };
                }
                if !matches!(m.state, MessageState::Submitted | MessageState::Unknown) {
                    return Err(Error::Invalid);
                }
                m.state = if delivered {
                    MessageState::Delivered
                } else {
                    MessageState::Failed
                };
            }
        }
        self.bump();
        Ok(())
    }
}
