//! Durable bridge owned by the service actor, outside the rendering cadence.
//! Twenty opaque live associations, one private receipt and eight notification
//! facts are retained. No request text is copied into the association table.
use gen_app_contract::{
    AppError, AppId,
    telephony_request::{IntentId, Request},
};
use gen_hal::services::BlockDevice;
use gen_runtime::{
    Runtime,
    communication_store::{IncomingSms, JournalId, OutgoingContext, SaveIntent, State},
};
use gen_telephony::{
    Backend, CallId, CallState, MessageId, MessageState, Snapshot, inbox::ReceivedSms,
};

const CAPACITY: usize = gen_telephony::MAX_CALLS + gen_telephony::MAX_MESSAGES;
const NOTICE_CAPACITY: usize = 8;
const MAX_RETRIES: u8 = 6;

/// This narrow seam is also exercised with fault-injecting host stores. The
/// production implementation preserves the Runtime's authenticated scope checks.
pub trait Store {
    fn intent_identified(
        &mut self,
        owner: AppId,
        intent: IntentId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<SaveIntent, AppError>;
    fn intent(
        &mut self,
        owner: AppId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError>;
    fn status(&mut self, id: JournalId, state: State) -> Result<(), AppError>;
    fn received(&mut self, received: IncomingSms<'_>) -> Result<JournalId, AppError>;
    fn received_sealed(&mut self, received: IncomingSms<'_>) -> Result<(), AppError>;
    fn incoming_call(
        &mut self,
        context: OutgoingContext,
        state: State,
    ) -> Result<JournalId, AppError>;
}
impl<D: BlockDevice> Store for Runtime<D> {
    fn intent_identified(
        &mut self,
        owner: AppId,
        intent: IntentId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<SaveIntent, AppError> {
        self.save_outgoing_intent_identified(owner, intent, request, context)
    }
    fn intent(
        &mut self,
        owner: AppId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError> {
        self.save_outgoing_intent_for(owner, request, context)
    }
    fn status(&mut self, id: JournalId, state: State) -> Result<(), AppError> {
        self.update_communication_status(id, state)
    }
    fn received(&mut self, received: IncomingSms<'_>) -> Result<JournalId, AppError> {
        self.save_received_sms(received)
    }
    fn received_sealed(&mut self, received: IncomingSms<'_>) -> Result<(), AppError> {
        self.save_sealed_received_sms(received).map(|_| ())
    }
    fn incoming_call(
        &mut self,
        context: OutgoingContext,
        state: State,
    ) -> Result<JournalId, AppError> {
        self.save_incoming_call(context, state)
    }
}

#[derive(Clone, Copy)]
enum Link {
    Reserved,
    Call(CallId),
    Message(MessageId),
}
struct Entry {
    id: JournalId,
    epoch: u64,
    link: Link,
    committed: State,
    desired: State,
    notified: Option<State>,
    retry: Retry,
    segments: Option<(u8, u8)>,
}
#[derive(Clone, Copy)]
pub struct Reservation {
    slot: usize,
    id: JournalId,
}
pub enum Prepared {
    New(Reservation),
    /// This intent was already durable. It must never be submitted again,
    /// including after a terminal failure or an uncertain prior submission.
    Existing {
        id: JournalId,
        state: State,
    },
}
#[derive(Clone, Copy)]
struct Retry {
    at: u64,
    attempts: u8,
}
impl Retry {
    const READY: Self = Self { at: 0, attempts: 0 };
    fn ready(self, now: u64) -> bool {
        self.attempts < MAX_RETRIES && now >= self.at
    }
    fn failed(&mut self, now: u64) {
        self.attempts = self.attempts.saturating_add(1).min(MAX_RETRIES);
        self.at = now.saturating_add(1_000_000u64 << self.attempts);
    }
    fn deadline(self) -> Option<u64> {
        (self.attempts < MAX_RETRIES).then_some(self.at)
    }
}
struct Receipt {
    sms: ReceivedSms,
    committed: Option<ReceiptCommit>,
    notified: bool,
    retry: Retry,
}
#[derive(Clone, Copy)]
enum ReceiptCommit {
    Journal(JournalId),
    Sealed,
}
struct IncomingCall {
    call: CallId,
    subscription: gen_telephony::SubscriptionId,
    epoch: u64,
    at: u64,
    id: Option<JournalId>,
    committed: Option<State>,
    desired: State,
    answered: bool,
    present: bool,
    notified: bool,
    uncertain_insert: bool,
    retry: Retry,
}

pub struct Journal {
    entries: [Option<Entry>; CAPACITY],
    incoming: [Option<IncomingCall>; gen_telephony::MAX_CALLS],
    receipt: Option<Receipt>,
    notices: [Option<JournalId>; NOTICE_CAPACITY],
    cursor: usize,
    suspended: bool,
}
impl Journal {
    pub const fn new() -> Self {
        Self {
            entries: [const { None }; CAPACITY],
            incoming: [const { None }; gen_telephony::MAX_CALLS],
            receipt: None,
            notices: [None; NOTICE_CAPACITY],
            cursor: 0,
            suspended: true,
        }
    }
    pub fn unlock(&mut self) {
        self.suspended = false;
        for entry in self.entries.iter_mut().flatten() {
            entry.retry = Retry::READY;
        }
        for entry in self.incoming.iter_mut().flatten() {
            if !entry.uncertain_insert {
                entry.retry = Retry::READY;
            }
        }
    }
    /// Normal lock keeps only opaque IDs, so later confirmed terminal outcomes
    /// may be committed after unlock. Account exit abandons all associations.
    pub fn lock(&mut self, shutdown: bool) {
        self.suspended = true;
        self.receipt = None; // OwnedTpdu and decoded Text erase their bytes.
        self.notices.fill(None);
        if shutdown {
            self.entries.fill_with(|| None);
            self.incoming.fill_with(|| None);
        }
    }
    pub fn clear_receipt(&mut self) {
        self.receipt = None;
    }
    pub fn capacity_available(&self) -> bool {
        self.entries.iter().any(Option::is_none)
    }
    #[cfg(test)]
    pub fn prepare<S: Store>(
        &mut self,
        store: &mut S,
        owner: AppId,
        request: &Request,
        context: OutgoingContext,
        epoch: u64,
        current: impl Fn() -> bool,
    ) -> Result<Reservation, AppError> {
        match self.prepare_identified(store, owner, None, request, context, epoch, current)? {
            Prepared::New(reservation) => Ok(reservation),
            Prepared::Existing { .. } => Err(AppError::Invalid),
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_identified<S: Store>(
        &mut self,
        store: &mut S,
        owner: AppId,
        intent: Option<IntentId>,
        request: &Request,
        context: OutgoingContext,
        epoch: u64,
        current: impl Fn() -> bool,
    ) -> Result<Prepared, AppError> {
        if self.suspended || !current() {
            return Err(AppError::Locked);
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        // Durable identities are supplied only by the trusted backend/UICC.
        if context.subscription == 0
            || context.stable_sim == [0; 32]
            || context.modem_identity == [0; 32]
        {
            return Err(AppError::Invalid);
        }
        let id = if let Some(intent) = intent {
            let saved = store.intent_identified(owner, intent, request, context)?;
            if !current() {
                return Err(AppError::StaleInstance);
            }
            if !saved.created {
                return Ok(Prepared::Existing {
                    id: saved.id,
                    state: saved.state,
                });
            }
            saved.id
        } else {
            store.intent(owner, request, context)?
        };
        self.entries[slot] = Some(Entry {
            id,
            epoch,
            link: Link::Reserved,
            committed: State::Intent,
            desired: State::Failed,
            notified: None,
            retry: Retry::READY,
            segments: None,
        });
        if !current() {
            return Err(AppError::StaleInstance);
        }
        store.status(id, State::InFlight)?;
        let entry = self.entries[slot].as_mut().expect("reserved journal entry");
        entry.committed = State::InFlight;
        if !current() {
            return Err(AppError::StaleInstance);
        }
        entry.desired = State::InFlight;
        Ok(Prepared::New(Reservation { slot, id }))
    }
    fn reservation(&mut self, reservation: Reservation) -> Option<&mut Entry> {
        self.entries
            .get_mut(reservation.slot)?
            .as_mut()
            .filter(|entry| entry.id == reservation.id)
    }
    pub fn bind_call(&mut self, reservation: Reservation, call: CallId) {
        if let Some(entry) = self.reservation(reservation) {
            entry.link = Link::Call(call);
        }
    }
    pub fn bind_message(&mut self, reservation: Reservation, message: MessageId) {
        if let Some(entry) = self.reservation(reservation) {
            entry.link = Link::Message(message);
        }
    }
    pub fn message_record(&self, message: MessageId) -> Option<JournalId> {
        self.entries
            .iter()
            .flatten()
            .find(|e| matches!(e.link,Link::Message(id) if id==message))
            .map(|e| e.id)
    }
    pub fn segment_committed(&mut self, accepted: gen_telephony::SegmentAccepted) {
        if accepted.part == 0 || accepted.part > accepted.total || accepted.total > 8 {
            return;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .flatten()
            .find(|e| matches!(e.link,Link::Message(id) if id==accepted.message))
        {
            let (total, mask) = entry.segments.get_or_insert((accepted.total, 0));
            if *total == accepted.total {
                *mask |= 1 << (accepted.part - 1);
            }
        }
    }
    pub fn delivery_committed(&mut self, id: JournalId, state: State) {
        if let Some(entry) = self.entries.iter_mut().flatten().find(|e| e.id == id)
            && entry.committed.may_advance_to(state)
        {
            entry.committed = state;
            entry.desired = state;
        }
        if matches!(state, State::Failed | State::Unknown) {
            let _ = self.notify(id);
        }
    }
    /// Wake the durable notification scanner after an independent durable
    /// import. Queue saturation is safe: already queued IDs wake a full scan.
    pub fn imported(&mut self, id: JournalId) {
        let _ = self.notify(id);
    }
    /// Only use when the backend guarantees that submission did not begin.
    pub fn rejected(&mut self, reservation: Reservation) {
        if let Some(entry) = self.reservation(reservation) {
            entry.desired = State::Failed;
        }
    }
    pub fn observe(&mut self, snapshot: &Snapshot) {
        for entry in self.entries.iter_mut().flatten() {
            if terminal(entry.desired) {
                continue;
            }
            let observed = if entry.epoch != snapshot.modem_epoch {
                Some(State::Unknown)
            } else {
                match entry.link {
                    Link::Reserved => None,
                    Link::Message(id) => Some(
                        snapshot
                            .messages
                            .iter()
                            .flatten()
                            .find(|m| m.id == id)
                            .map(|m| match m.state {
                                MessageState::Submitting => State::InFlight,
                                MessageState::Submitted => State::Submitted,
                                MessageState::Delivered => State::Delivered,
                                MessageState::Failed => State::Failed,
                                MessageState::Unknown => State::Unknown,
                            })
                            .unwrap_or(State::Unknown),
                    ),
                    Link::Call(id) => Some(
                        snapshot
                            .calls
                            .iter()
                            .flatten()
                            .find(|c| c.id == id)
                            .map(|c| match c.state {
                                CallState::Dialling => State::InFlight,
                                CallState::Alerting | CallState::Incoming => State::Ringing,
                                CallState::Active | CallState::Held => State::Active,
                                CallState::Ended => State::Ended,
                                CallState::Unknown => State::Unknown,
                                CallState::Releasing => entry.desired,
                            })
                            .unwrap_or(State::Unknown),
                    ),
                }
            };
            if let Some(next) = observed {
                // A recovered snapshot cannot resurrect uncertain work. A
                // delayed terminal fact may reconcile it; nothing is resent.
                if entry.desired.may_advance_to(next) && next != entry.desired {
                    entry.desired = next;
                    entry.retry = Retry::READY;
                }
            }
        }
    }
    /// Facts are latched by the modem owner while consuming events, so a call
    /// that rings, is answered and ends in one poll is not falsely missed.
    pub fn observe_incoming(
        &mut self,
        snapshot: &Snapshot,
        facts: &[Option<gen_telephony::IncomingCallFacts>; gen_telephony::MAX_CALLS],
        now: u64,
    ) {
        for entry in self.incoming.iter_mut().flatten() {
            // Once the modem epoch changed, a current SIM identity cannot
            // retrospectively identify an uncommitted call from the old run.
            if entry.id.is_none() && entry.epoch != snapshot.modem_epoch {
                entry.uncertain_insert = true;
            }
            let call = snapshot.calls.iter().flatten().find(|c| c.id == entry.call);
            entry.present = call.is_some()
                && facts
                    .iter()
                    .flatten()
                    .any(|fact| fact.call == entry.call && fact.modem_epoch == entry.epoch);
            if let Some(fact) = facts
                .iter()
                .flatten()
                .find(|f| f.call == entry.call && f.modem_epoch == entry.epoch)
            {
                entry.answered |= fact.answered;
            }
            let next = if !entry.present || entry.epoch != snapshot.modem_epoch {
                State::Unknown
            } else {
                match call.expect("present incoming call").state {
                    CallState::Incoming | CallState::Alerting | CallState::Dialling => {
                        State::Ringing
                    }
                    CallState::Active | CallState::Held => {
                        entry.answered = true;
                        State::Active
                    }
                    CallState::Ended => {
                        if entry.answered {
                            State::Ended
                        } else {
                            State::Missed
                        }
                    }
                    CallState::Unknown => State::Unknown,
                    CallState::Releasing => entry.desired,
                }
            };
            if entry.desired.may_advance_to(next) && next != entry.desired {
                entry.desired = next;
                if !entry.uncertain_insert {
                    entry.retry = Retry::READY;
                }
            }
        }
        // Keep a terminal tombstone until the owner drops that exact CallId;
        // repeated snapshots must not append the same incoming call again.
        for slot in &mut self.incoming {
            if slot.as_ref().is_some_and(|e| {
                !e.present
                    && e.committed == Some(e.desired)
                    && (e.desired != State::Missed || e.notified)
            }) {
                *slot = None;
            }
        }
        for fact in facts.iter().flatten() {
            if self
                .incoming
                .iter()
                .flatten()
                .any(|e| e.epoch == fact.modem_epoch && e.call == fact.call)
            {
                continue;
            }
            let Some(call) = snapshot.calls.iter().flatten().find(|c| c.id == fact.call) else {
                continue;
            };
            let Some(slot) = self.incoming.iter_mut().find(|s| s.is_none()) else {
                break;
            };
            let state = if fact.modem_epoch != snapshot.modem_epoch {
                State::Unknown
            } else {
                match call.state {
                    CallState::Ended => {
                        if fact.answered {
                            State::Ended
                        } else {
                            State::Missed
                        }
                    }
                    CallState::Active | CallState::Held => State::Active,
                    CallState::Unknown => State::Unknown,
                    _ => State::Ringing,
                }
            };
            *slot = Some(IncomingCall {
                call: call.id,
                subscription: call.subscription,
                epoch: fact.modem_epoch,
                at: now / 1_000_000,
                id: None,
                committed: None,
                desired: state,
                answered: fact.answered,
                present: true,
                notified: false,
                uncertain_insert: fact.modem_epoch != snapshot.modem_epoch,
                retry: Retry::READY,
            });
        }
    }
    pub fn committed_incoming(&self) -> [Option<CallId>; gen_telephony::MAX_CALLS] {
        core::array::from_fn(|index| {
            self.incoming[index]
                .as_ref()
                .filter(|entry| {
                    matches!(entry.desired, State::Ended | State::Missed)
                        && entry.committed == Some(entry.desired)
                        && (entry.desired != State::Missed || entry.notified)
                })
                .map(|entry| entry.call)
        })
    }
    /// One bounded incoming call mutation. There is no replayable external ACK;
    /// Runtime allocates a durable monotone record ID, not an epoch-derived key.
    pub fn flush_incoming<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &B,
        now: u64,
        current: impl Fn() -> bool,
    ) -> bool {
        if self.suspended || !current() {
            return false;
        }
        for slot in 0..gen_telephony::MAX_CALLS {
            let Some(entry) = self.incoming[slot].as_mut() else {
                continue;
            };
            if !entry.retry.ready(now) || entry.uncertain_insert {
                continue;
            }
            let needs_write = entry.committed != Some(entry.desired);
            if needs_write {
                let result = if let Some(id) = entry.id {
                    store.status(id, entry.desired).map(|()| id)
                } else {
                    let Some(identity) = backend.subscription_identity(entry.subscription) else {
                        entry.retry.failed(now);
                        continue;
                    };
                    store.incoming_call(
                        OutgoingContext {
                            subscription: entry.subscription.raw(),
                            stable_sim: identity.stable_sim,
                            modem_identity: identity.modem_identity,
                            at: entry.at,
                        },
                        entry.desired,
                    )
                };
                match result {
                    Ok(id) => {
                        entry.id = Some(id);
                        entry.committed = Some(entry.desired);
                    }
                    Err(error) => {
                        entry.retry.failed(now);
                        // A failed disk flush could already have published the
                        // record. Never append it twice after an ambiguous I/O.
                        if entry.id.is_none() && error == AppError::Storage {
                            entry.uncertain_insert = true;
                        }
                        return true;
                    }
                }
            }
            if !current() {
                self.lock(false);
                return needs_write;
            }
            let entry = self.incoming[slot].as_ref().expect("incoming entry");
            if entry.desired == State::Missed && !entry.notified {
                let id = entry.id.expect("durable incoming call");
                let notified = self.notify(id);
                let entry = self.incoming[slot].as_mut().expect("incoming entry");
                entry.notified = notified;
                if !notified {
                    entry.retry.at = now.saturating_add(1_000_000);
                }
            }
            if needs_write {
                return true;
            }
        }
        false
    }
    fn notify(&mut self, id: JournalId) -> bool {
        if self.notices.contains(&Some(id)) {
            return true;
        }
        if let Some(slot) = self.notices.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(id);
            true
        } else {
            false
        }
    }
    pub fn take_notification(&mut self) -> Option<JournalId> {
        let index = self.notices.iter().position(Option::is_some)?;
        let result = self.notices[index].take();
        self.notices[index..].rotate_left(1);
        result
    }
    /// At most one storage mutation per turn; failures have six exponential
    /// retries, then require an unlock/recovery event. No polling while locked.
    pub fn flush<S: Store>(&mut self, store: &mut S, now: u64, current: impl Fn() -> bool) -> bool {
        if self.suspended || !current() {
            return false;
        }
        for offset in 0..CAPACITY {
            let slot = (self.cursor + offset) % CAPACITY;
            let Some(entry) = self.entries[slot].as_mut() else {
                continue;
            };
            if !entry.retry.ready(now) {
                continue;
            }
            let needs_write = entry.committed != entry.desired;
            if needs_write {
                if store.status(entry.id, entry.desired).is_err() {
                    entry.retry.failed(now);
                    self.cursor = (slot + 1) % CAPACITY;
                    return true;
                }
                entry.committed = entry.desired;
            }
            let id = entry.id;
            let state = entry.committed;
            let needs_notice = matches!(state, State::Failed | State::Unknown | State::Missed)
                && entry.notified != Some(state);
            // Revocation can preempt disk I/O. Never publish private facts for
            // the abandoned operation; the committed journal remains valid.
            if !current() {
                self.lock(false);
                return needs_write;
            }
            let notified = !needs_notice || self.notify(id);
            let entry = self.entries[slot].as_mut().expect("live entry");
            if notified {
                if needs_notice {
                    entry.notified = Some(state);
                }
                if terminal(state) && matches!(entry.link, Link::Reserved) {
                    self.entries[slot] = None;
                }
            } else {
                entry.retry.at = now.saturating_add(1_000_000);
            }
            if needs_write {
                self.cursor = (slot + 1) % CAPACITY;
                return true;
            }
        }
        false
    }
    /// Submitted messages release volatile slots only after every segment has
    /// durable delivery tracking. Unknown remains for explicit reconciliation.
    pub fn take_completed_message(&mut self) -> Option<MessageId> {
        let slot = self.entries.iter().position(|entry| {
            entry.as_ref().is_some_and(|entry| {
                matches!(entry.link, Link::Message(_))
                    && (terminal(entry.committed)
                        || (entry.committed == State::Submitted
                            && entry.segments.is_some_and(|(total, mask)| {
                                u16::from(mask) == (1u16 << total) - 1
                            })))
                    && entry.committed == entry.desired
                    && (entry.committed != State::Failed || entry.notified == Some(State::Failed))
            })
        })?;
        let entry = self.entries[slot]
            .take()
            .expect("committed terminal message");
        let Link::Message(message) = entry.link else {
            unreachable!("message selection")
        };
        Some(message)
    }
    pub fn take_completed_call(&mut self) -> Option<CallId> {
        let slot = self.entries.iter().position(|entry| {
            entry.as_ref().is_some_and(|entry| {
                matches!(entry.link, Link::Call(_))
                    && terminal(entry.committed)
                    && entry.committed == entry.desired
                    && (entry.committed != State::Failed || entry.notified == Some(State::Failed))
            })
        })?;
        let entry = self.entries[slot].take().expect("durable terminal call");
        match entry.link {
            Link::Call(id) => Some(id),
            _ => unreachable!("call selection"),
        }
    }
    /// Inbound data is never accepted as durable merely because it reached RAM.
    /// A missing identity, revoked epoch or failed commit cannot delete the SMS.
    pub fn receive<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &mut B,
        epoch: u64,
        now: u64,
        current: impl Fn() -> bool,
    ) {
        self.receive_mode(store, backend, epoch, now, false, current);
    }
    pub fn receive_sealed<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &mut B,
        epoch: u64,
        now: u64,
        current: impl Fn() -> bool,
    ) {
        self.receive_mode(store, backend, epoch, now, true, current);
    }
    fn receive_mode<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &mut B,
        epoch: u64,
        now: u64,
        sealed: bool,
        current: impl Fn() -> bool,
    ) {
        if (self.suspended && !sealed) || !current() {
            self.clear_receipt();
            return;
        }
        if self.receipt.is_none() {
            self.receipt = backend.poll_received().map(|sms| Receipt {
                sms,
                committed: None,
                notified: false,
                retry: Retry::READY,
            });
        }
        let Some(receipt) = self.receipt.as_mut() else {
            return;
        };
        if receipt.sms.token.modem_epoch() != epoch {
            self.receipt = None;
            return;
        }
        if !receipt.retry.ready(now) {
            return;
        }
        if receipt.committed.is_none() {
            let Some(identity) = backend.subscription_identity(receipt.sms.token.subscription())
            else {
                receipt.retry.failed(now);
                return;
            };
            if identity.stable_sim == [0; 32] || identity.modem_identity == [0; 32] {
                receipt.retry.failed(now);
                return;
            }
            let sms = &receipt.sms;
            let received = IncomingSms {
                subscription: sms.token.subscription().raw(),
                stable_sim: identity.stable_sim,
                modem_identity: identity.modem_identity,
                tpdu: sms.raw_tpdu.as_bytes(),
                origin: sms.message.origin.as_str(),
                text: sms.message.text.as_str(),
                at: now / 1_000_000,
            };
            let result = if sealed {
                store
                    .received_sealed(received)
                    .map(|()| ReceiptCommit::Sealed)
            } else {
                store.received(received).map(ReceiptCommit::Journal)
            };
            match result {
                Ok(id) => {
                    receipt.committed = Some(id);
                    receipt.retry = Retry::READY;
                }
                Err(_) => {
                    receipt.retry.failed(now);
                    return;
                }
            }
        }
        if !current() {
            self.lock(false);
            return;
        }
        let receipt = self.receipt.as_ref().expect("live receipt");
        let committed = receipt.committed.expect("durable receipt");
        let notified = receipt.notified
            || match committed {
                ReceiptCommit::Journal(id) => self.notify(id),
                ReceiptCommit::Sealed => true,
            };
        let receipt = self.receipt.as_mut().expect("live receipt");
        if !notified {
            receipt.retry.at = now.saturating_add(1_000_000);
            return;
        }
        receipt.notified = true;
        match backend.acknowledge_received(receipt.sms.token) {
            Ok(()) | Err(gen_telephony::Error::Stale) => self.receipt = None,
            Err(_) => receipt.retry.failed(now),
        }
    }
    pub fn next_deadline(&self) -> Option<u64> {
        if self.suspended {
            return self
                .receipt
                .as_ref()
                .and_then(|receipt| receipt.retry.deadline());
        }
        self.entries
            .iter()
            .flatten()
            .filter(|entry| {
                entry.committed != entry.desired
                    || (matches!(
                        entry.committed,
                        State::Failed | State::Unknown | State::Missed
                    ) && entry.notified != Some(entry.committed))
            })
            .filter_map(|entry| entry.retry.deadline())
            .chain(
                self.incoming
                    .iter()
                    .flatten()
                    .filter(|e| {
                        !e.uncertain_insert
                            && (e.committed != Some(e.desired)
                                || (e.desired == State::Missed && !e.notified))
                    })
                    .filter_map(|e| e.retry.deadline()),
            )
            .chain(
                self.receipt
                    .as_ref()
                    .and_then(|receipt| receipt.retry.deadline()),
            )
            .min()
    }
}
fn terminal(state: State) -> bool {
    matches!(
        state,
        State::Delivered | State::Failed | State::Ended | State::Missed
    )
}
const _: () = assert!(core::mem::size_of::<Journal>() <= 4096);
