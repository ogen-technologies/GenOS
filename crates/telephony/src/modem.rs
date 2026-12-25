//! AT voice/SMS backend over a nonblocking BSP channel.
//!
//! One instance owns one selected subscription/channel. SIM selection commands
//! are device-specific and must be completed before constructing this adapter.
//! The channel must support numeric errors and standard 27.007 commands. No
//! hardware transport is invented here and no initialization is performed in UI.
use crate::{
    Error,
    at::{self, Decoder, Frame, Response, Terminal},
    service::*,
    sms::SubmitPdu,
};
use zeroize::Zeroize;
mod incoming;

pub trait Transport {
    /// Both methods return immediately. Zero means backpressure/no bytes ready.
    fn try_write(&mut self, bytes: &[u8]) -> Result<usize, Error>;
    fn try_read(&mut self, bytes: &mut [u8]) -> Result<usize, Error>;
    /// Initiate board-owned shutdown/cancellation. This cannot be implemented by
    /// discarding a local receive buffer: queued modem work must be retired.
    fn quiesce(&mut self) -> Result<(), Error>;
    /// Start board-specific reset and AT configuration after quiescence.
    /// Completion must not reuse bytes or observations from the previous link.
    fn begin_reinitialize(&mut self, _epoch: u64) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn poll_reinitialize(&mut self) -> Result<Option<Reinitialized>, Error> {
        Err(Error::Unsupported)
    }
}
/// Facts produced by the BSP after reset, never fabricated by a permission
/// change. None descriptor means that physical discovery found no selected SIM.
pub struct Reinitialized {
    pub descriptor: Option<SubscriptionDescriptor>,
    pub identity: Option<SubscriptionIdentity>,
    /// None disables direct CDS; Some(true) means CSMS=1 and requires CNMA.
    pub direct_report_acknowledgement: Option<bool>,
}
const TX_CAPACITY: usize = 512;
const EVENT_CAPACITY: usize = 16;
#[derive(Clone, Copy)]
struct Binding {
    call: CallId,
    network: Option<u32>,
    seen: bool,
}
#[derive(Clone, Copy)]
enum Stage {
    Simple,
    PinCheck,
    PinRetries,
    QuerySim,
    QueryRetries,
    QueryReg,
    QueryRadio,
    QueryCalls,
    SmsMode,
    SmsPrompt,
    SmsFinish,
}
enum Action {
    Radio(bool),
    Pin,
    Dial(CallId),
    Answer,
    Hangup(CallId),
    Hold,
    Resume,
    Sms(SubmitPdu),
    Query,
}
struct Pending {
    ticket: Ticket,
    action: Action,
    stage: Stage,
    accepted: bool,
    sim: Option<SimState>,
    pin_error: Option<Error>,
    pin_remaining: Option<u8>,
    puk_remaining: Option<u8>,
}
pub struct AtBackend<T: Transport> {
    transport: T,
    subscription: SubscriptionId,
    epoch: u64,
    blocked: bool,
    decoder: Decoder,
    pending: Option<Pending>,
    tx: [u8; TX_CAPACITY],
    tx_len: usize,
    tx_pos: usize,
    events: [Option<Event>; EVENT_CAPACITY],
    head: usize,
    len: usize,
    calls: [Option<Binding>; MAX_CALLS],
    query_requested: bool,
    query_active: bool,
    inbox: incoming::Inbox,
    now: u64,
    descriptor: Option<SubscriptionDescriptor>,
    discovery_supported: bool,
    recovery_epoch: Option<u64>,
    bound: bool,
    identity: Option<SubscriptionIdentity>,
}
impl<T: Transport> AtBackend<T> {
    pub fn new(
        transport: T,
        subscription: SubscriptionId,
        modem_epoch: u64,
    ) -> Result<Self, Error> {
        if modem_epoch == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            transport,
            subscription,
            epoch: modem_epoch,
            blocked: false,
            decoder: Decoder::new(),
            pending: None,
            tx: [0; TX_CAPACITY],
            tx_len: 0,
            tx_pos: 0,
            events: [None; EVENT_CAPACITY],
            head: 0,
            len: 0,
            calls: [None; MAX_CALLS],
            query_requested: false,
            query_active: false,
            inbox: incoming::Inbox::new(),
            now: 0,
            descriptor: None,
            discovery_supported: false,
            recovery_epoch: None,
            bound: true,
            identity: None,
        })
    }
    /// Construct from a card actually observed by the BSP. No I/O or public
    /// events are possible until the service owner binds its stable identity.
    pub fn unbound(
        transport: T,
        descriptor: SubscriptionDescriptor,
        epoch: u64,
    ) -> Result<Self, Error> {
        let mut backend = Self::new(
            transport,
            SubscriptionId::from_raw(1).expect("nonzero placeholder"),
            epoch,
        )?;
        backend.bound = false;
        backend.descriptor = Some(descriptor);
        backend.discovery_supported = true;
        Ok(backend)
    }
    pub fn blocked(&self) -> bool {
        self.blocked
    }
    /// Trusted BSP configuration matching AT+CSMS: direct reports require
    /// CNMA only when service=1. Stored CDSI reports need no such setting.
    pub fn configure_direct_reports(&mut self, acknowledgement: bool) -> Result<(), Error> {
        if self.blocked {
            return Err(Error::Unavailable);
        }
        self.inbox.configure_direct(acknowledgement)
    }
    /// Trusted UICC/BSP discovery installs durable card/equipment digests.
    pub fn set_subscription_identity(
        &mut self,
        identity: SubscriptionIdentity,
    ) -> Result<(), Error> {
        if self.blocked {
            return Err(Error::Unavailable);
        }
        if identity.stable_sim == [0; 32] || identity.modem_identity == [0; 32] {
            return Err(Error::Invalid);
        }
        if let Some(current) = &self.identity {
            return if current.stable_sim == identity.stable_sim
                && current.modem_identity == identity.modem_identity
            {
                Ok(())
            } else {
                Err(Error::Stale)
            };
        }
        if self.pending.is_some() || self.inbox.active() {
            return Err(Error::Busy);
        }
        self.identity = Some(identity);
        Ok(())
    }
    pub fn transport(&self) -> &T {
        &self.transport
    }
    fn enqueue(&mut self, event: Event) {
        if self.len == EVENT_CAPACITY {
            self.fail_transport();
            return;
        }
        self.events[(self.head + self.len) % EVENT_CAPACITY] = Some(event);
        self.len += 1;
    }
    fn pop(&mut self) -> Option<Event> {
        if self.len == 0 {
            return None;
        }
        let event = self.events[self.head].take();
        self.head = (self.head + 1) % EVENT_CAPACITY;
        self.len -= 1;
        event
    }
    fn write_command(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > TX_CAPACITY {
            return Err(Error::Bounds);
        }
        self.tx.zeroize();
        self.tx[..bytes.len()].copy_from_slice(bytes);
        self.tx_len = bytes.len();
        self.tx_pos = 0;
        Ok(())
    }
    fn fail_transport(&mut self) {
        self.blocked = true;
        self.tx.zeroize();
        self.tx_len = 0;
        self.tx_pos = 0;
        self.decoder.reset();
        self.inbox.clear();
        self.identity = None;
        let _ = self.transport.quiesce();
        if let Some(pending) = self.pending.take() {
            // Preserve the operation outcome even if a malicious peer filled the
            // queue. Other lost events require an explicit modem reconciliation.
            if self.len == EVENT_CAPACITY {
                self.events = [None; EVENT_CAPACITY];
                self.head = 0;
                self.len = 0;
            }
            self.enqueue(Event::Completed {
                ticket: pending.ticket,
                result: Err(Error::OutcomeUnknown),
            });
        }
    }
    fn start_queries(&mut self) -> Result<(), Error> {
        if let Some(p) = self.pending.as_mut() {
            p.stage = Stage::QuerySim;
        }
        self.write_command(b"AT+CPIN?\r")
    }
    fn complete(&mut self, result: Result<(), Error>) {
        if let Some(p) = self.pending.take() {
            if result.is_err()
                && let Action::Dial(call) = p.action
            {
                self.remove_binding(call);
            }
            if matches!(p.action, Action::Sms(_)) && p.accepted {
                return;
            }
            self.enqueue(Event::Completed {
                ticket: p.ticket,
                result,
            });
        }
    }
    fn publish_sim_counters(&mut self) {
        if let Some(p) = &self.pending
            && let Some(state) = p.sim
        {
            self.enqueue(Event::Sim {
                subscription: self.subscription,
                modem_epoch: self.epoch,
                state,
                pin_remaining: p.pin_remaining,
                puk_remaining: p.puk_remaining,
            });
        }
    }
    fn finish_pin(&mut self) {
        let result = self
            .pending
            .as_ref()
            .map(|p| {
                if let Some(error) = p.pin_error {
                    Err(error)
                } else {
                    match p.sim {
                        Some(SimState::Ready) => Ok(()),
                        Some(_) => Err(Error::SimLocked),
                        None => Err(Error::OutcomeUnknown),
                    }
                }
            })
            .unwrap_or(Err(Error::Stale));
        self.publish_sim_counters();
        self.complete(result);
    }
    fn terminal(&mut self, terminal: Terminal) {
        if self.tx_pos != self.tx_len {
            self.fail_transport();
            return;
        }
        if self.inbox.active() {
            if let Some(command) = self.inbox.terminal(terminal == Terminal::Ok) {
                let _ = self.write_command(command.bytes());
            }
            return;
        }
        if self.query_active && self.pending.is_none() {
            self.query_active = false;
            if terminal == Terminal::Ok {
                self.finish_call_query();
            }
            return;
        }
        if matches!(terminal, Terminal::NoCarrier) && self.pending.is_none() {
            self.query_requested = true;
            return;
        }
        let Some(p) = self.pending.as_ref() else {
            return;
        };
        if terminal != Terminal::Ok {
            if matches!(p.action, Action::Pin) && matches!(p.stage, Stage::Simple) {
                let p = self.pending.as_mut().expect("pending");
                p.pin_error = Some(Error::Rejected);
                p.stage = Stage::PinCheck;
                let _ = self.write_command(b"AT+CPIN?\r");
                return;
            }
            if matches!(p.stage, Stage::PinRetries) {
                self.finish_pin();
                return;
            }
            if matches!(p.stage, Stage::PinCheck) {
                self.complete(Err(p.pin_error.unwrap_or(Error::OutcomeUnknown)));
                return;
            }
            if matches!(p.stage, Stage::QueryRetries) {
                self.publish_sim_counters();
                self.pending.as_mut().expect("pending").stage = Stage::QueryReg;
                let _ = self.write_command(b"AT+CEREG?\r");
                return;
            }
            self.complete(Err(Error::Rejected));
            return;
        }
        match p.stage {
            Stage::SmsMode => {
                let Action::Sms(pdu) = &p.action else {
                    self.fail_transport();
                    return;
                };
                let mut bytes = [0u8; 32];
                let mut len = 0;
                append(&mut bytes, &mut len, b"AT+CMGS=").expect("fixed command");
                decimal(&mut bytes, &mut len, pdu.as_bytes().len() as u32).expect("bounded TPDU");
                append(&mut bytes, &mut len, b"\r").expect("fixed command");
                self.pending.as_mut().expect("pending").stage = Stage::SmsPrompt;
                self.decoder.expect_prompt(true);
                let _ = self.write_command(&bytes[..len]);
            }
            Stage::SmsPrompt => self.complete(Err(Error::OutcomeUnknown)),
            Stage::SmsFinish => {
                if p.accepted {
                    self.pending = None;
                } else {
                    self.complete(Err(Error::OutcomeUnknown));
                }
            }
            Stage::PinCheck => {
                self.pending.as_mut().expect("pending").stage = Stage::PinRetries;
                let _ = self.write_command(b"AT+CPINR\r");
            }
            Stage::PinRetries => self.finish_pin(),
            Stage::QueryCalls => {
                self.finish_call_query();
                self.complete(Ok(()));
            }
            Stage::QuerySim => {
                self.pending.as_mut().expect("pending").stage = Stage::QueryRetries;
                let _ = self.write_command(b"AT+CPINR\r");
            }
            Stage::QueryRetries => {
                self.publish_sim_counters();
                self.pending.as_mut().expect("pending").stage = Stage::QueryReg;
                let _ = self.write_command(b"AT+CEREG?\r");
            }
            Stage::QueryReg => {
                self.pending.as_mut().expect("pending").stage = Stage::QueryRadio;
                let _ = self.write_command(b"AT+CFUN?\r");
            }
            Stage::QueryRadio => {
                self.pending.as_mut().expect("pending").stage = Stage::QueryCalls;
                for b in self.calls.iter_mut().flatten() {
                    b.seen = false;
                }
                let _ = self.write_command(b"AT+CLCC\r");
            }
            Stage::Simple => match p.action {
                Action::Pin => {
                    self.pending.as_mut().expect("pending").stage = Stage::PinCheck;
                    let _ = self.write_command(b"AT+CPIN?\r");
                }
                Action::Radio(enabled) => {
                    self.enqueue(Event::Radio {
                        subscription: self.subscription,
                        modem_epoch: self.epoch,
                        enabled,
                    });
                    self.complete(Ok(()));
                }
                Action::Hangup(call) => {
                    let network = self
                        .calls
                        .iter()
                        .flatten()
                        .find(|b| b.call == call)
                        .and_then(|b| b.network);
                    self.enqueue(Event::CallChanged {
                        subscription: self.subscription,
                        modem_epoch: self.epoch,
                        call,
                        state: CallState::Ended,
                        network_id: network,
                    });
                    self.remove_binding(call);
                    self.complete(Ok(()));
                }
                Action::Dial(_) | Action::Answer | Action::Hold | Action::Resume => {
                    self.complete(Ok(()));
                    self.query_requested = true;
                }
                _ => self.complete(Ok(())),
            },
        }
    }
    fn frame(&mut self, frame: Frame) {
        match frame {
            Frame::SmsPrompt => {
                if self.tx_pos != self.tx_len {
                    self.fail_transport();
                    return;
                }
                let Some(p) = self.pending.as_ref() else {
                    self.fail_transport();
                    return;
                };
                if !matches!(p.stage, Stage::SmsPrompt) {
                    self.fail_transport();
                    return;
                }
                let Action::Sms(pdu) = &p.action else {
                    self.fail_transport();
                    return;
                };
                let mut bytes = [0u8; TX_CAPACITY];
                let mut len = 0;
                // Empty SMSC address chooses the subscription's configured SMSC.
                bytes[0] = b'0';
                bytes[1] = b'0';
                len += 2;
                for byte in pdu.as_bytes() {
                    bytes[len] = b"0123456789ABCDEF"[(byte >> 4) as usize];
                    bytes[len + 1] = b"0123456789ABCDEF"[(byte & 15) as usize];
                    len += 2;
                }
                bytes[len] = 0x1a;
                len += 1;
                self.pending.as_mut().expect("pending").stage = Stage::SmsFinish;
                let result = self.write_command(&bytes[..len]);
                bytes.zeroize();
                if result.is_err() {
                    self.fail_transport();
                }
            }
            Frame::Line(line) => {
                match self.inbox.line(line.as_str()) {
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(_) => {
                        self.fail_transport();
                        return;
                    }
                }
                // CFUN is a query response in the generic 27.007 adapter.
                if let Some(value) = line.as_str().strip_prefix("+CFUN:") {
                    match value.trim() {
                        "0" | "4" => self.enqueue(Event::Radio {
                            subscription: self.subscription,
                            modem_epoch: self.epoch,
                            enabled: false,
                        }),
                        "1" => self.enqueue(Event::Radio {
                            subscription: self.subscription,
                            modem_epoch: self.epoch,
                            enabled: true,
                        }),
                        _ => self.fail_transport(),
                    };
                    return;
                }
                match at::parse(line.as_str()) {
                    Ok(Response::Terminal(value)) => self.terminal(value),
                    Ok(Response::CmeError(_) | Response::CmsError(_)) => {
                        // Numeric errors terminate the current command exactly
                        // like ERROR, including an internally scheduled CLCC.
                        self.terminal(Terminal::Error)
                    }
                    Ok(Response::Sim(state)) => {
                        if let Some(p) = self.pending.as_mut()
                            && matches!(p.stage, Stage::PinCheck | Stage::QuerySim)
                        {
                            p.sim = Some(state);
                        }
                        self.enqueue(Event::Sim {
                            subscription: self.subscription,
                            modem_epoch: self.epoch,
                            state,
                            pin_remaining: None,
                            puk_remaining: None,
                        });
                    }
                    Ok(Response::PinRetries { puk, remaining }) => {
                        if let Some(p) = self.pending.as_mut()
                            && matches!(p.stage, Stage::PinRetries | Stage::QueryRetries)
                        {
                            if puk {
                                p.puk_remaining = Some(remaining);
                            } else {
                                p.pin_remaining = Some(remaining);
                            }
                        }
                    }
                    Ok(Response::Registration { status, .. }) => {
                        let state = match status {
                            0 => Registration::Offline,
                            1 => Registration::Home,
                            2 => Registration::Searching,
                            3 => Registration::Denied,
                            5 => Registration::Roaming,
                            8 => Registration::EmergencyOnly,
                            _ => Registration::Unknown,
                        };
                        self.enqueue(Event::Registration {
                            subscription: self.subscription,
                            modem_epoch: self.epoch,
                            state,
                        });
                    }
                    Ok(Response::SmsSubmitted(reference)) => {
                        if let Some(p) = self.pending.as_mut()
                            && matches!(p.stage, Stage::SmsFinish)
                            && !p.accepted
                        {
                            p.accepted = true;
                            let ticket = p.ticket;
                            self.enqueue(Event::SmsAccepted { ticket, reference });
                        } else {
                            self.fail_transport();
                        }
                    }
                    Ok(
                        Response::SmsStored { memory, index }
                        | Response::ReportStored { memory, index },
                    ) => {
                        self.inbox
                            .announce(self.subscription, self.epoch, memory, index);
                    }
                    Ok(Response::ReportDirect { length }) => {
                        if self
                            .inbox
                            .direct_report(self.subscription, self.epoch, length as usize, self.now)
                            .is_err()
                        {
                            self.fail_transport();
                        }
                    }
                    Ok(Response::Call {
                        index,
                        incoming,
                        status,
                        voice: true,
                        ..
                    }) => self.call(index as u32, incoming, status),
                    Ok(Response::Ring) => self.query_requested = true,
                    Ok(_) => {}
                    Err(_) => self.fail_transport(),
                }
            }
        }
    }
    fn call(&mut self, network: u32, incoming: bool, status: u8) {
        let state = match status {
            0 => CallState::Active,
            1 => CallState::Held,
            2 => CallState::Dialling,
            3 => CallState::Alerting,
            4 | 5 => CallState::Incoming,
            6 => CallState::Releasing,
            _ => return,
        };
        if let Some(binding) = self
            .calls
            .iter_mut()
            .flatten()
            .find(|b| b.network == Some(network))
        {
            binding.seen = true;
            let call = binding.call;
            self.enqueue(Event::CallChanged {
                subscription: self.subscription,
                modem_epoch: self.epoch,
                call,
                state,
                network_id: Some(network),
            });
        } else if incoming {
            self.enqueue(Event::IncomingCall {
                subscription: self.subscription,
                modem_epoch: self.epoch,
                network_id: network,
            });
        } else if let Some(binding) = self
            .calls
            .iter_mut()
            .flatten()
            .find(|b| b.network.is_none())
        {
            binding.network = Some(network);
            binding.seen = true;
            let call = binding.call;
            self.enqueue(Event::CallChanged {
                subscription: self.subscription,
                modem_epoch: self.epoch,
                call,
                state,
                network_id: Some(network),
            });
        }
    }
    fn remove_binding(&mut self, call: CallId) {
        for slot in &mut self.calls {
            if slot.is_some_and(|b| b.call == call) {
                *slot = None;
            }
        }
    }
    fn finish_call_query(&mut self) {
        for index in 0..self.calls.len() {
            if let Some(binding) = self.calls[index]
                && !binding.seen
            {
                self.calls[index] = None;
                self.enqueue(Event::CallChanged {
                    subscription: self.subscription,
                    modem_epoch: self.epoch,
                    call: binding.call,
                    state: CallState::Ended,
                    network_id: binding.network,
                });
            }
        }
    }
    fn progress(&mut self) {
        if self.blocked || !self.bound {
            return;
        }
        if self.tx_pos < self.tx_len {
            match self.transport.try_write(&self.tx[self.tx_pos..self.tx_len]) {
                Ok(n) if n <= self.tx_len - self.tx_pos => {
                    self.tx[self.tx_pos..self.tx_pos + n].zeroize();
                    self.tx_pos += n;
                }
                _ => {
                    self.fail_transport();
                    return;
                }
            }
        }
        let mut bytes = [0; 64];
        let read = match self.transport.try_read(&mut bytes) {
            Ok(n) if n <= bytes.len() => n,
            _ => {
                self.fail_transport();
                return;
            }
        };
        for byte in &bytes[..read] {
            if let Some(frame) = self.decoder.push(*byte) {
                match frame {
                    Ok(frame) => self.frame(frame),
                    Err(_) => self.fail_transport(),
                }
            }
            if self.blocked {
                break;
            }
        }
        bytes.zeroize();
        if self.query_requested
            && !self.query_active
            && !self.inbox.active()
            && self.pending.is_none()
            && self.tx_pos == self.tx_len
        {
            self.query_requested = false;
            self.query_active = true;
            for binding in self.calls.iter_mut().flatten() {
                binding.seen = false;
            }
            let _ = self.write_command(b"AT+CLCC\r");
        }
        if !self.blocked
            && self.pending.is_none()
            && !self.query_active
            && self.tx_pos == self.tx_len
            && let Some(command) = self.inbox.start(self.now)
        {
            let _ = self.write_command(command.bytes());
        }
    }
}
impl<T: Transport> Backend for AtBackend<T> {
    fn submit(&mut self, command: Command) -> Result<(), Error> {
        if self.blocked || !self.bound {
            return Err(Error::Unavailable);
        }
        if command.ticket.subscription != self.subscription
            || command.ticket.modem_epoch != self.epoch
        {
            return Err(Error::Stale);
        }
        if self.pending.is_some()
            || self.query_active
            || self.inbox.active()
            || self.tx_pos < self.tx_len
        {
            return Err(Error::Busy);
        }
        let mut bytes = [0u8; TX_CAPACITY];
        let mut len = 0;
        let action = match command.kind {
            CommandKind::SetRadio(enabled) => {
                append(
                    &mut bytes,
                    &mut len,
                    if enabled {
                        b"AT+CFUN=1\r"
                    } else {
                        b"AT+CFUN=4\r"
                    },
                )?;
                Action::Radio(enabled)
            }
            CommandKind::UnlockPin(pin) => {
                append(&mut bytes, &mut len, b"AT+CPIN=\"")?;
                append(&mut bytes, &mut len, pin.expose())?;
                append(&mut bytes, &mut len, b"\"\r")?;
                Action::Pin
            }
            CommandKind::UnblockPin { puk, new_pin } => {
                append(&mut bytes, &mut len, b"AT+CPIN=\"")?;
                append(&mut bytes, &mut len, puk.expose())?;
                append(&mut bytes, &mut len, b"\",\"")?;
                append(&mut bytes, &mut len, new_pin.expose())?;
                append(&mut bytes, &mut len, b"\"\r")?;
                Action::Pin
            }
            CommandKind::Dial {
                call,
                number,
                emergency,
            } => {
                // Emergency procedures require a BSP/operator-specific emergency
                // setup; silently treating them as ordinary ATD is forbidden.
                if emergency {
                    return Err(Error::Unsupported);
                }
                let slot = self
                    .calls
                    .iter()
                    .position(Option::is_none)
                    .ok_or(Error::Busy)?;
                append(&mut bytes, &mut len, b"ATD")?;
                append(&mut bytes, &mut len, number.as_str().as_bytes())?;
                append(&mut bytes, &mut len, b";\r")?;
                self.calls[slot] = Some(Binding {
                    call,
                    network: None,
                    seen: false,
                });
                Action::Dial(call)
            }
            CommandKind::Answer(call) => {
                if !self.calls.iter().flatten().any(|b| b.call == call) {
                    return Err(Error::Stale);
                }
                append(&mut bytes, &mut len, b"ATA\r")?;
                Action::Answer
            }
            CommandKind::Hangup(call) => {
                let binding = self
                    .calls
                    .iter()
                    .flatten()
                    .find(|b| b.call == call)
                    .ok_or(Error::Stale)?;
                if let Some(network) = binding.network {
                    if network > 9 {
                        return Err(Error::Unsupported);
                    }
                    append(&mut bytes, &mut len, b"AT+CHLD=1")?;
                    decimal(&mut bytes, &mut len, network)?;
                    append(&mut bytes, &mut len, b"\r")?;
                } else {
                    append(&mut bytes, &mut len, b"ATH\r")?;
                }
                Action::Hangup(call)
            }
            CommandKind::Hold(call) | CommandKind::Resume(call) => {
                let binding = self
                    .calls
                    .iter()
                    .flatten()
                    .find(|b| b.call == call)
                    .ok_or(Error::Stale)?;
                if binding.network.is_none() {
                    return Err(Error::Busy);
                }
                // CHLD=2 swaps all active/held calls. It is safe as a targeted
                // action only when this channel owns exactly one call; a
                // multi-call backend must implement an explicit call policy.
                if self.calls.iter().flatten().count() != 1 {
                    return Err(Error::Unsupported);
                }
                append(&mut bytes, &mut len, b"AT+CHLD=2\r")?;
                if matches!(command.kind, CommandKind::Hold(_)) {
                    Action::Hold
                } else {
                    Action::Resume
                }
            }
            CommandKind::SendSms { tpdu, .. } => {
                append(&mut bytes, &mut len, b"AT+CMGF=0\r")?;
                Action::Sms(tpdu)
            }
            CommandKind::Query => Action::Query,
        };
        let stage = if matches!(action, Action::Sms(_)) {
            Stage::SmsMode
        } else {
            Stage::Simple
        };
        self.pending = Some(Pending {
            ticket: command.ticket,
            action,
            stage,
            accepted: false,
            sim: None,
            pin_error: None,
            pin_remaining: None,
            puk_remaining: None,
        });
        let result = if matches!(
            self.pending.as_ref().expect("pending").action,
            Action::Query
        ) {
            self.start_queries()
        } else {
            self.write_command(&bytes[..len])
        };
        bytes.zeroize();
        result
    }
    fn poll(&mut self) -> Option<Event> {
        if let Some(event) = self.pop() {
            return Some(event);
        }
        self.progress();
        self.pop()
    }
    fn revoke(&mut self, _modem_epoch: u64) -> Result<(), Error> {
        self.blocked = true;
        self.tx.zeroize();
        self.tx_pos = 0;
        self.tx_len = 0;
        self.decoder.reset();
        self.inbox.clear();
        self.identity = None;
        self.pending = None;
        self.events = [None; EVENT_CAPACITY];
        self.head = 0;
        self.len = 0;
        self.recovery_epoch = None;
        self.transport.quiesce()
    }
    fn begin_reinitialize(&mut self, epoch: u64) -> Result<(), Error> {
        if self.recovery_epoch.is_some() {
            return Err(Error::Busy);
        }
        if epoch <= self.epoch {
            return Err(Error::Stale);
        }
        self.revoke(self.epoch)?;
        self.transport.begin_reinitialize(epoch)?;
        self.recovery_epoch = Some(epoch);
        Ok(())
    }
    fn poll_reinitialize(&mut self) -> Result<bool, Error> {
        let epoch = self.recovery_epoch.ok_or(Error::Stale)?;
        let Some(ready) = self.transport.poll_reinitialize()? else {
            return Ok(false);
        };
        if ready
            .identity
            .as_ref()
            .is_some_and(|i| i.stable_sim == [0; 32] || i.modem_identity == [0; 32])
            || (ready.descriptor.is_none() && ready.identity.is_some())
        {
            return Err(Error::Invalid);
        }
        self.descriptor = ready.descriptor;
        self.identity = ready.identity;
        self.discovery_supported = true;
        self.epoch = epoch;
        self.bound = false;
        self.calls = [None; MAX_CALLS];
        self.query_active = false;
        self.query_requested = false;
        self.inbox = incoming::Inbox::new();
        self.inbox.set_enabled(false);
        if let Some(ack) = ready.direct_report_acknowledgement {
            self.inbox.configure_direct(ack)?;
        }
        self.recovery_epoch = None;
        self.blocked = false;
        Ok(true)
    }
    fn requires_reinitialize(&self) -> bool {
        self.blocked
    }
    fn set_time(&mut self, now: u64) {
        if now < self.now || self.inbox.expired(now) {
            self.fail_transport();
        }
        self.now = now;
    }
    fn set_private_reception(&mut self, allowed: bool) {
        self.inbox
            .set_enabled(allowed && !self.blocked && self.bound);
    }
    fn subscription_identity(&self, id: SubscriptionId) -> Option<SubscriptionIdentity> {
        if self.blocked || !self.bound || id != self.subscription {
            return None;
        }
        self.identity.clone()
    }
    fn next_deadline(&self) -> Option<u64> {
        self.inbox.next_deadline()
    }
    fn poll_received(&mut self) -> Option<crate::inbox::ReceivedSms> {
        if self.blocked || !self.bound {
            return None;
        }
        self.inbox.poll()
    }
    fn poll_delivery_report(&mut self) -> Option<crate::inbox::ReceivedReport> {
        if self.blocked || !self.bound {
            return None;
        }
        self.inbox.poll_report()
    }
    fn poll_wap_push(&mut self) -> Option<crate::inbox::ReceivedWap> {
        if self.blocked || !self.bound {
            return None;
        }
        self.inbox.poll_wap()
    }
    fn set_wap_reception(&mut self, allowed: bool) {
        self.inbox.set_wap_enabled(allowed);
    }
    fn acknowledge_received(&mut self, token: crate::inbox::ReceiptToken) -> Result<(), Error> {
        if self.blocked || !self.bound {
            return Err(Error::Unavailable);
        }
        if token.subscription() != self.subscription || token.modem_epoch() != self.epoch {
            return Err(Error::Stale);
        }
        self.inbox.acknowledge(token)
    }
    fn inbox_rescan_required(&self) -> bool {
        self.inbox.rescan_required()
    }
    fn discover_subscriptions(
        &mut self,
    ) -> Result<[Option<SubscriptionDescriptor>; MAX_SUBSCRIPTIONS], Error> {
        if self.blocked {
            return Err(Error::Unavailable);
        }
        if !self.discovery_supported {
            return Err(Error::Unsupported);
        }
        Ok([self.descriptor, None, None, None])
    }
    fn bind_subscription(
        &mut self,
        kind: SimKind,
        id: SubscriptionId,
        epoch: u64,
    ) -> Result<(), Error> {
        if self.blocked {
            return Err(Error::Unavailable);
        }
        if self.descriptor.is_none_or(|d| d.kind != kind) || epoch != self.epoch {
            return Err(Error::Stale);
        }
        if self.bound {
            return if self.subscription == id {
                Ok(())
            } else {
                Err(Error::Busy)
            };
        }
        self.subscription = id;
        self.bound = true;
        Ok(())
    }
    fn bind_call(&mut self, call: CallId, network_id: u32) {
        if self
            .calls
            .iter()
            .flatten()
            .any(|b| b.call == call && b.network == Some(network_id))
        {
            return;
        }
        if let Some(slot) = self.calls.iter_mut().find(|b| b.is_none()) {
            *slot = Some(Binding {
                call,
                network: Some(network_id),
                seen: true,
            });
        } else {
            self.fail_transport();
        }
    }
}
impl<T: Transport> Drop for AtBackend<T> {
    fn drop(&mut self) {
        self.tx.zeroize();
    }
}
fn append(out: &mut [u8], len: &mut usize, bytes: &[u8]) -> Result<(), Error> {
    let end = len.checked_add(bytes.len()).ok_or(Error::Bounds)?;
    out.get_mut(*len..end)
        .ok_or(Error::Bounds)?
        .copy_from_slice(bytes);
    *len = end;
    Ok(())
}
fn decimal(out: &mut [u8], len: &mut usize, value: u32) -> Result<(), Error> {
    let mut digits = [0; 10];
    let mut pos = 10;
    let mut value = value;
    loop {
        pos -= 1;
        digits[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    append(out, len, &digits[pos..])
}
