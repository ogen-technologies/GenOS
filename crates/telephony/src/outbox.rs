//! Bounded sequential SMS submission, outside the graphics cadence.
//!
//! This is a volatile execution queue, not a durable store. Its owner must
//! persist user intent and subsequent outcomes before acknowledging durability.
//! Losing a modem result never retries a segment automatically.
use crate::{Backend, Error, MessageId, MessageState, SubscriptionId, Telephony, sms};

pub const CAPACITY: usize = 4;
struct Entry {
    message: MessageId,
    epoch: u64,
    expires: u64,
    parts: sms::Parts,
    started: u8,
}
pub struct TextOutbox {
    entries: [Option<Entry>; CAPACITY],
    next_reference: Option<u16>,
    last_now: u64,
}
impl Default for TextOutbox {
    fn default() -> Self {
        Self::new()
    }
}
impl TextOutbox {
    pub const fn new() -> Self {
        Self {
            entries: [const { None }; CAPACITY],
            next_reference: Some(1),
            last_now: 0,
        }
    }
    /// Restore a reserved concatenation-reference cursor from the durable
    /// outbox, never reset it merely because a transient connection failed.
    pub const fn with_reference(next: u16) -> Self {
        Self {
            entries: [const { None }; CAPACITY],
            next_reference: Some(next),
            last_now: 0,
        }
    }
    pub fn next_reference(&self) -> Option<u16> {
        self.next_reference
    }
    /// Restore a committed cursor on an idle owner. Never move backwards or
    /// reopen an exhausted cursor; exhaustion is durable, not a reboot reset.
    pub fn restore_reference(&mut self, next: Option<u16>) -> Result<(), Error> {
        if !self.is_empty() {
            return Err(Error::Busy);
        }
        if next.is_some_and(|n| n == 0 || self.next_reference.is_none_or(|old| n < old)) {
            return Err(Error::Stale);
        }
        self.next_reference = next;
        Ok(())
    }
    /// The caller must durably reserve this reference before invoking this
    /// method. Gaps are allowed; a failed/cancelled message consumes its lease.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_reserved(
        &mut self,
        owner: &mut Telephony,
        subscription: SubscriptionId,
        destination: &str,
        text: &str,
        reference: u16,
        now: u64,
        timeout: u64,
    ) -> Result<MessageId, Error> {
        self.submit_reserved_with_reports(
            owner,
            subscription,
            destination,
            text,
            reference,
            false,
            now,
            timeout,
        )
    }
    /// Request network delivery reports only when the trusted supervisor can
    /// correlate them durably. An ordinary RTC observation is not that proof.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_reserved_with_reports(
        &mut self,
        owner: &mut Telephony,
        subscription: SubscriptionId,
        destination: &str,
        text: &str,
        reference: u16,
        request_status: bool,
        now: u64,
        timeout: u64,
    ) -> Result<MessageId, Error> {
        if reference == 0 || self.next_reference.is_none_or(|next| reference < next) {
            return Err(Error::Stale);
        }
        self.next_reference = Some(reference);
        let result = self.submit_with_reports(
            owner,
            subscription,
            destination,
            text,
            request_status,
            now,
            timeout,
        );
        self.next_reference = reference.checked_add(1);
        result
    }
    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Reserve and encode one message. A busy channel leaves it queued. The
    /// timeout bounds the entire transmission, including time waiting in queue.
    /// No modem I/O occurs here; call `progress` after durable admission.
    pub fn submit(
        &mut self,
        owner: &mut Telephony,
        subscription: SubscriptionId,
        destination: &str,
        text: &str,
        now: u64,
        timeout: u64,
    ) -> Result<MessageId, Error> {
        self.submit_with_reports(owner, subscription, destination, text, false, now, timeout)
    }
    #[allow(clippy::too_many_arguments)]
    fn submit_with_reports(
        &mut self,
        owner: &mut Telephony,
        subscription: SubscriptionId,
        destination: &str,
        text: &str,
        request_status: bool,
        now: u64,
        timeout: u64,
    ) -> Result<MessageId, Error> {
        self.clock(owner, now)?;
        if text.is_empty() || timeout == 0 {
            return Err(Error::Invalid);
        }
        let expires = now.checked_add(timeout).ok_or(Error::Bounds)?;
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Busy)?;
        let reference = self.next_reference.ok_or(Error::Exhausted)?;
        let parts = sms::encode_multipart(destination, text, reference, request_status)?;
        let message = owner.reserve_text(subscription, parts.len() as u8, now)?;
        self.next_reference = reference.checked_add(1);
        self.entries[slot] = Some(Entry {
            message,
            epoch: owner.snapshot().modem_epoch,
            expires,
            parts,
            started: 0,
        });
        Ok(message)
    }
    fn clock(&mut self, owner: &mut Telephony, now: u64) -> Result<(), Error> {
        if now < self.last_now {
            self.clear(owner);
            return Err(Error::Invalid);
        }
        self.last_now = now;
        Ok(())
    }
    /// Zeroize queued plaintext on logout/revocation. In-flight outcomes remain
    /// unknown; this does not claim to cancel work already accepted by a modem.
    pub fn clear(&mut self, owner: &mut Telephony) {
        for slot in &mut self.entries {
            if let Some(entry) = slot.take() {
                owner.abort_text(entry.message);
            }
        }
    }
    /// Abandon only a RAM reservation that has never reached a transport.
    /// Other queued/in-flight messages are untouched; private parts are dropped.
    pub fn cancel_queued(
        &mut self,
        owner: &mut Telephony,
        message: MessageId,
    ) -> Result<(), Error> {
        let slot = self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.message == message))
            .ok_or(Error::Stale)?;
        if self.entries[slot].as_ref().is_none_or(|e| e.started != 0) {
            return Err(Error::Busy);
        }
        self.entries[slot] = None;
        owner.abort_text(message);
        Ok(())
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.entries
            .iter()
            .flatten()
            .map(|entry| entry.expires)
            .min()
    }
    /// Consume confirmed owner state, retire completed/failed entries and start
    /// at most one segment. Poll the backend through Telephony first. This
    /// method is bounded to four entries and performs no allocation or waiting.
    pub fn progress<B: Backend>(
        &mut self,
        owner: &mut Telephony,
        now: u64,
        backend: &mut B,
    ) -> Result<usize, Error> {
        if let Err(error) = self.clock(owner, now) {
            let _ = owner.revoke_backend(backend);
            return Err(error);
        }
        let state = owner.snapshot();
        if state.locked || !state.allowed || !state.first_unlock_done {
            self.clear(owner);
            return Ok(0);
        }
        for index in 0..CAPACITY {
            let Some(entry) = self.entries[index].as_mut() else {
                continue;
            };
            let message = state
                .messages
                .iter()
                .flatten()
                .find(|m| m.id == entry.message);
            let Some(message) = message else {
                self.entries[index] = None;
                continue;
            };
            if message.state != MessageState::Submitting {
                self.entries[index] = None;
                continue;
            }
            if entry.epoch != state.modem_epoch || now >= entry.expires {
                owner.abort_text(entry.message);
                self.entries[index] = None;
                continue;
            }
            if message.parts_submitted != entry.started {
                // This segment is already in flight. Never retransmit it just
                // because there has not yet been a confirmation.
                continue;
            }
            let Some(pdu) = entry.parts.get(entry.started as usize) else {
                owner.abort_text(entry.message);
                self.entries[index] = None;
                return Err(Error::Invalid);
            };
            match owner.submit_text_part(
                entry.message,
                entry.started,
                pdu.clone(),
                now,
                entry.expires - now,
                backend,
            ) {
                Ok(_) => {
                    // The backend owns its copy; erase the queued original.
                    entry.parts.take(entry.started as usize);
                    entry.started += 1;
                    return Ok(1);
                }
                Err(Error::Busy) => return Ok(0),
                Err(error) => {
                    owner.abort_text(entry.message);
                    self.entries[index] = None;
                    return Err(error);
                }
            }
        }
        Ok(0)
    }
}
