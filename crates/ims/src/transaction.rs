//! Client transactions with caller-owned transport and monotonic milliseconds.
//!
//! One transaction owns one branch/CSeq/method. CANCEL is a separate transaction
//! sharing the INVITE branch, and ACK for a 2xx is a dialog-layer request. The
//! actions below intentionally do not claim a call is established or ended.

use crate::{
    Error,
    sip::{Message, Method, StartLine, Transport},
};

use zeroize::Zeroize;

const T1: u64 = 500;
const T2: u64 = 4_000;
const T4: u64 = 5_000;
const TIMEOUT: u64 = 64 * T1;
pub const MAX_CALL_ID: usize = 128;
pub const MAX_BRANCH: usize = 96;

#[derive(Clone, Eq, PartialEq)]
struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Text<N> {
    fn new(value: &str) -> Result<Self, Error> {
        if value.is_empty() || value.len() > N {
            return Err(Error::Capacity);
        }
        if value.bytes().any(|b| b <= 32 || b >= 127) {
            return Err(Error::Syntax);
        }
        let mut text = Self {
            bytes: [0; N],
            len: value.len(),
        };
        text.bytes[..text.len].copy_from_slice(value.as_bytes());
        Ok(text)
    }
    fn equals(&self, other: &str) -> bool {
        self.bytes[..self.len] == *other.as_bytes()
    }
}

impl<const N: usize> Drop for Text<N> {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}

/// Identity contains routing metadata; deliberately has no Debug implementation.
#[derive(Clone, Eq, PartialEq)]
pub struct Key {
    branch: Text<MAX_BRANCH>,
    call_id: Text<MAX_CALL_ID>,
    pub cseq: u32,
    pub method: Method,
}
impl Key {
    pub fn new(branch: &str, call_id: &str, cseq: u32, method: Method) -> Result<Self, Error> {
        if !branch.starts_with("z9hG4bK") || branch.len() == 7 || cseq >= (1 << 31) {
            return Err(Error::Syntax);
        }
        if !branch.bytes().all(crate::sip::token) {
            return Err(Error::Syntax);
        }
        Ok(Self {
            branch: Text::new(branch)?,
            call_id: Text::new(call_id)?,
            cseq,
            method,
        })
    }
    pub(crate) fn clear(&mut self) {
        self.branch.bytes.zeroize();
        self.branch.len = 0;
        self.call_id.bytes.zeroize();
        self.call_id.len = 0;
        self.cseq = 0;
    }
    pub fn matches(&self, message: &Message<'_>) -> Result<bool, Error> {
        let (sequence, method) = message.cseq()?;
        let call_id = message.header("Call-ID")?.ok_or(Error::Missing)?;
        let via = message.top_via().ok_or(Error::Missing)?;
        let mut pieces = via.split(';');
        let protocol = pieces.next().ok_or(Error::Syntax)?;
        let mut protocol = protocol.split_ascii_whitespace();
        let transport = protocol.next().ok_or(Error::Syntax)?;
        if !matches!(transport, "SIP/2.0/UDP" | "SIP/2.0/TCP" | "SIP/2.0/TLS")
            || protocol.next().is_none()
            || protocol.next().is_some()
        {
            return Err(Error::Syntax);
        }
        let mut branch = None;
        for parameter in pieces {
            let Some((name, value)) = parameter.trim().split_once('=') else {
                continue;
            };
            if name.trim().eq_ignore_ascii_case("branch") && branch.replace(value.trim()).is_some()
            {
                return Err(Error::Duplicate);
            }
        }
        Ok(sequence == self.cseq
            && method == self.method
            && self.call_id.equals(call_id)
            && self.branch.equals(branch.ok_or(Error::Missing)?))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Calling,
    Trying,
    Proceeding,
    Completed,
    Accepted,
    Terminated,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    None,
    Retransmit,
    Provisional {
        status: u16,
        send_cancel: bool,
    },
    Final {
        status: u16,
    },
    /// INVITE 3xx–6xx, including retransmission of a final response.
    AckFailure {
        status: u16,
    },
    /// ACK every 2xx, including a late/forked success. If cancelled, the dialog
    /// owner must ACK then BYE the accepted dialog; CANCEL cannot undo it.
    AckSuccess {
        terminate_dialog: bool,
    },
    OutcomeUnknown,
    Terminated,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancel {
    WaitForProvisional,
    Send,
    AlreadyRequested,
    AlreadyFinal,
}

pub struct ClientTransaction {
    key: Key,
    generation: u64,
    transport: Transport,
    state: State,
    last_now: u64,
    timeout_at: u64,
    retransmit_at: Option<u64>,
    interval: u64,
    cancel_requested: bool,
    cancel_sent: bool,
}
impl ClientTransaction {
    /// Create only after the first request has been accepted by its transport.
    pub fn sent(
        key: Key,
        generation: u64,
        transport: Transport,
        now_ms: u64,
    ) -> Result<Self, Error> {
        if matches!(key.method, Method::Ack) {
            return Err(Error::Unsupported);
        }
        let timeout_at = now_ms.checked_add(TIMEOUT).ok_or(Error::Exhausted)?;
        let retransmit_at = if transport == Transport::Datagram {
            Some(now_ms.checked_add(T1).ok_or(Error::Exhausted)?)
        } else {
            None
        };
        let state = if key.method == Method::Invite {
            State::Calling
        } else {
            State::Trying
        };
        Ok(Self {
            key,
            generation,
            transport,
            state,
            last_now: now_ms,
            timeout_at,
            retransmit_at,
            interval: T1,
            cancel_requested: false,
            cancel_sent: false,
        })
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub const fn generation(&self) -> u64 {
        self.generation
    }
    pub fn deadline(&self) -> Option<u64> {
        if self.state == State::Terminated {
            return None;
        }
        Some(
            self.retransmit_at
                .map_or(self.timeout_at, |at| at.min(self.timeout_at)),
        )
    }
    pub fn cancel(&mut self) -> Result<Cancel, Error> {
        if self.key.method != Method::Invite {
            return Err(Error::Unsupported);
        }
        if matches!(
            self.state,
            State::Completed | State::Accepted | State::Terminated
        ) {
            return Ok(Cancel::AlreadyFinal);
        }
        if self.cancel_requested {
            return Ok(Cancel::AlreadyRequested);
        }
        self.cancel_requested = true;
        if self.state == State::Proceeding {
            self.cancel_sent = true;
            Ok(Cancel::Send)
        } else {
            Ok(Cancel::WaitForProvisional)
        }
    }
    pub fn response(
        &mut self,
        message: &Message<'_>,
        generation: u64,
        now_ms: u64,
    ) -> Result<Action, Error> {
        self.check_time(generation, now_ms)?;
        let StartLine::Response { status, .. } = message.start else {
            return Err(Error::Syntax);
        };
        if !self.key.matches(message)? {
            return Err(Error::Stale);
        }
        if self.state == State::Terminated {
            return Err(Error::Stale);
        }
        // A timer is not silently extended by a delayed response.
        if now_ms >= self.timeout_at {
            return Ok(self.expire());
        }
        if status < 200 {
            if matches!(self.state, State::Completed | State::Accepted) {
                return Ok(Action::None);
            }
            let first = self.state != State::Proceeding;
            self.state = State::Proceeding;
            if self.key.method == Method::Invite {
                self.retransmit_at = None;
            } else if first && self.transport == Transport::Datagram {
                self.interval = T2;
                self.retransmit_at = Some(now_ms.checked_add(T2).ok_or(Error::Exhausted)?);
            }
            let send_cancel = self.cancel_requested && !self.cancel_sent;
            self.cancel_sent |= send_cancel;
            return Ok(Action::Provisional {
                status,
                send_cancel,
            });
        }
        if self.key.method == Method::Invite {
            if status < 300 {
                // RFC 6026 accepted state retains the transaction for repeated
                // 2xx; each response still needs dialog-level ACK handling.
                if self.state != State::Accepted {
                    self.timeout_at = now_ms.checked_add(TIMEOUT).ok_or(Error::Exhausted)?;
                }
                self.state = State::Accepted;
                self.retransmit_at = None;
                return Ok(Action::AckSuccess {
                    terminate_dialog: self.cancel_requested,
                });
            }
            if self.state == State::Accepted {
                return Ok(Action::None);
            }
            if self.state != State::Completed {
                self.timeout_at = if self.transport == Transport::Datagram {
                    now_ms.checked_add(32_000).ok_or(Error::Exhausted)?
                } else {
                    now_ms
                };
            }
            self.state = State::Completed;
            self.retransmit_at = None;
            return Ok(Action::AckFailure { status });
        }
        if self.state == State::Completed {
            return Ok(Action::None);
        }
        self.state = State::Completed;
        self.retransmit_at = None;
        self.timeout_at = if self.transport == Transport::Datagram {
            now_ms.checked_add(T4).ok_or(Error::Exhausted)?
        } else {
            now_ms
        };
        Ok(Action::Final { status })
    }
    pub fn poll(&mut self, generation: u64, now_ms: u64) -> Result<Action, Error> {
        self.check_time(generation, now_ms)?;
        if self.state == State::Terminated {
            return Ok(Action::None);
        }
        if now_ms >= self.timeout_at {
            return Ok(self.expire());
        }
        if self.retransmit_at.is_some_and(|at| now_ms >= at) {
            self.interval = if self.state == State::Proceeding {
                T2
            } else if self.key.method == Method::Invite {
                self.interval.checked_mul(2).ok_or(Error::Exhausted)?
            } else {
                self.interval.saturating_mul(2).min(T2)
            };
            self.retransmit_at = Some(now_ms.checked_add(self.interval).ok_or(Error::Exhausted)?);
            return Ok(Action::Retransmit);
        }
        Ok(Action::None)
    }
    /// Connection loss after send is ambiguous; never advise automatic replay.
    pub fn transport_lost(&mut self) -> Action {
        let unresolved = matches!(
            self.state,
            State::Calling | State::Trying | State::Proceeding
        );
        self.key.clear();
        self.state = State::Terminated;
        self.retransmit_at = None;
        if unresolved {
            Action::OutcomeUnknown
        } else {
            Action::Terminated
        }
    }
    pub fn revoke(&mut self) {
        self.key.clear();
        self.state = State::Terminated;
        self.retransmit_at = None;
    }
    fn check_time(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        if generation != self.generation {
            return Err(Error::Stale);
        }
        if now_ms < self.last_now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.last_now = now_ms;
        Ok(())
    }
    fn expire(&mut self) -> Action {
        let resolved = matches!(self.state, State::Completed | State::Accepted);
        self.revoke();
        if resolved {
            Action::Terminated
        } else {
            Action::OutcomeUnknown
        }
    }
}

/// Registrar response/lifetime bookkeeping, independent from the screen.
/// No state of this type authenticates a subscriber or admits telephony.
/// The service owns access security separately; even `BindingObserved` only
/// records what a correlated registrar response said.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationPhase {
    Unregistered,
    Registering,
    ChallengeRequired,
    BindingObserved,
    Expired,
}
pub struct RegistrationLifetime {
    generation: u64,
    state: RegistrationPhase,
    last_now: u64,
    expires_at: Option<u64>,
    refresh_at: Option<u64>,
}
impl RegistrationLifetime {
    pub const fn new(generation: u64) -> Self {
        Self {
            generation,
            state: RegistrationPhase::Unregistered,
            last_now: 0,
            expires_at: None,
            refresh_at: None,
        }
    }
    pub const fn state(&self) -> RegistrationPhase {
        self.state
    }
    pub fn begin(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        self.check(generation, now_ms)?;
        self.state = RegistrationPhase::Registering;
        Ok(())
    }
    pub fn challenge(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        self.check(generation, now_ms)?;
        if self.state != RegistrationPhase::Registering {
            return Err(Error::Stale);
        }
        self.state = RegistrationPhase::ChallengeRequired;
        Ok(())
    }
    /// Records the expiry from a correlated registrar response. This primitive
    /// does not parse Contact, validate credentials, or grant registration.
    pub fn record_binding(
        &mut self,
        generation: u64,
        now_ms: u64,
        seconds: u32,
    ) -> Result<(), Error> {
        self.check(generation, now_ms)?;
        if self.state != RegistrationPhase::Registering {
            return Err(Error::Stale);
        }
        if seconds == 0 {
            self.clear();
            return Ok(());
        }
        let duration = u64::from(seconds)
            .checked_mul(1000)
            .ok_or(Error::Exhausted)?;
        self.expires_at = Some(now_ms.checked_add(duration).ok_or(Error::Exhausted)?);
        self.refresh_at = Some(
            now_ms
                .checked_add(duration - duration / 5)
                .ok_or(Error::Exhausted)?,
        );
        self.state = RegistrationPhase::BindingObserved;
        Ok(())
    }
    pub fn poll(&mut self, generation: u64, now_ms: u64) -> Result<bool, Error> {
        self.check(generation, now_ms)?;
        if self.expires_at.is_some_and(|at| now_ms >= at) {
            self.clear();
            self.state = RegistrationPhase::Expired;
            return Ok(false);
        }
        Ok(self.refresh_at.is_some_and(|at| now_ms >= at))
    }
    pub fn revoke(&mut self) {
        self.clear();
    }
    fn clear(&mut self) {
        self.state = RegistrationPhase::Unregistered;
        self.expires_at = None;
        self.refresh_at = None;
    }
    fn check(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        if generation != self.generation {
            return Err(Error::Stale);
        }
        if now_ms < self.last_now {
            self.clear();
            return Err(Error::ClockRollback);
        }
        self.last_now = now_ms;
        Ok(())
    }
}
