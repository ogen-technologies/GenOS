use crate::{
    Error, SubscriptionId,
    inbox::{CAPACITY, OwnedTpdu, ReceiptToken, ReceivedReport, ReceivedSms, ReceivedWap},
    sms,
};
use zeroize::Zeroize;

const TRANSACTION_US: u64 = 30_000_000;
#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Queued,
    Reading,
    Ready,
    Issued,
    DeleteRequested,
    Deleting,
}
struct Entry {
    token: ReceiptToken,
    memory: &'static str,
    index: u16,
    state: State,
    receipt: Option<Receipt>,
    direct: Option<(bool, u64)>,
    wap: bool,
}
#[allow(clippy::large_enum_variant)]
enum Receipt {
    Sms(ReceivedSms),
    Report(ReceivedReport),
    Wap(ReceivedWap),
}
struct Direct {
    slot: usize,
    length: usize,
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Stage {
    Mode,
    SelectRead,
    Read,
    SelectDelete,
    Delete,
    Acknowledge,
}
struct Active {
    slot: usize,
    stage: Stage,
    deadline: u64,
    length: Option<usize>,
    invalid: bool,
}
pub(super) struct WireCommand {
    bytes: [u8; 48],
    len: usize,
}
impl WireCommand {
    fn literal(bytes: &[u8]) -> Self {
        let mut value = Self {
            bytes: [0; 48],
            len: bytes.len(),
        };
        value.bytes[..bytes.len()].copy_from_slice(bytes);
        value
    }
    fn index(prefix: &[u8], index: u16) -> Self {
        let mut value = Self::literal(prefix);
        super::decimal(&mut value.bytes, &mut value.len, index as u32)
            .expect("bounded storage index");
        super::append(&mut value.bytes, &mut value.len, b"\r").expect("fixed command");
        value
    }
    fn select(memory: &str) -> Self {
        let mut value = Self::literal(b"AT+CPMS=\"");
        super::append(&mut value.bytes, &mut value.len, memory.as_bytes())
            .expect("whitelisted memory");
        super::append(&mut value.bytes, &mut value.len, b"\"\r").expect("fixed command");
        value
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
pub(super) struct Inbox {
    entries: [Option<Entry>; CAPACITY],
    active: Option<Active>,
    sequence: u64,
    rescan: bool,
    enabled: bool,
    wap_enabled: bool,
    direct_mode: Option<bool>,
    direct: Option<Direct>,
}
impl Inbox {
    pub fn new() -> Self {
        Self {
            entries: [const { None }; CAPACITY],
            active: None,
            sequence: 1,
            rescan: false,
            enabled: true,
            wap_enabled: false,
            direct_mode: None,
            direct: None,
        }
    }
    pub fn clear(&mut self) {
        self.rescan |= self.entries.iter().any(Option::is_some);
        self.entries = [const { None }; CAPACITY];
        self.active = None;
        self.direct = None;
    }
    pub fn rescan_required(&self) -> bool {
        self.rescan
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.direct = None;
            for entry in &mut self.entries {
                if entry.as_ref().is_some_and(|e| {
                    e.direct.is_some()
                        && !matches!(e.state, State::DeleteRequested | State::Deleting)
                }) {
                    *entry = None;
                    self.rescan = true;
                }
            }
            for entry in self.entries.iter_mut().flatten() {
                entry.receipt = None;
                if matches!(entry.state, State::Ready | State::Issued) {
                    entry.state = State::Queued;
                }
                if !matches!(entry.state, State::DeleteRequested | State::Deleting) {
                    if let Some(next) = self.sequence.checked_add(1) {
                        entry.token.sequence = self.sequence;
                        self.sequence = next;
                    } else {
                        self.clear();
                        return;
                    }
                }
            }
        }
    }
    pub fn set_wap_enabled(&mut self, enabled: bool) {
        if self.wap_enabled == enabled {
            return;
        }
        self.wap_enabled = enabled;
        if !enabled {
            for e in self.entries.iter_mut().flatten() {
                if e.wap && !matches!(e.state, State::DeleteRequested | State::Deleting) {
                    e.receipt = None;
                    if !matches!(e.state, State::Reading) {
                        e.state = State::Queued;
                    }
                    let Some(next) = self.sequence.checked_add(1) else {
                        self.clear();
                        return;
                    };
                    e.token.sequence = self.sequence;
                    self.sequence = next;
                }
            }
        }
    }
    pub fn active(&self) -> bool {
        self.active.is_some() || self.direct.is_some()
    }
    pub fn expired(&self, now: u64) -> bool {
        self.next_deadline().is_some_and(|deadline| now >= deadline)
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.active
            .as_ref()
            .map(|a| a.deadline)
            .into_iter()
            .chain(
                self.entries
                    .iter()
                    .flatten()
                    .filter_map(|e| e.direct.map(|(_, d)| d)),
            )
            .min()
    }
    pub fn configure_direct(&mut self, acknowledgement: bool) -> Result<(), Error> {
        if self.active.is_some() || self.entries.iter().any(Option::is_some) {
            return Err(Error::Busy);
        }
        self.direct_mode = Some(acknowledgement);
        Ok(())
    }
    pub fn direct_report(
        &mut self,
        subscription: SubscriptionId,
        epoch: u64,
        length: usize,
        now: u64,
    ) -> Result<(), Error> {
        let ack = self.direct_mode.ok_or(Error::Unsupported)?;
        if !self.enabled
            || self.direct.is_some()
            || self.entries.iter().flatten().any(|e| e.direct.is_some())
        {
            self.rescan = true;
            return Err(Error::Unavailable);
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Bounds)?;
        let next = self.sequence.checked_add(1).ok_or(Error::Exhausted)?;
        let deadline = now.checked_add(TRANSACTION_US).ok_or(Error::Bounds)?;
        self.entries[slot] = Some(Entry {
            token: ReceiptToken {
                subscription,
                modem_epoch: epoch,
                sequence: self.sequence,
            },
            memory: "",
            index: 0,
            state: State::Reading,
            receipt: None,
            direct: Some((ack, deadline)),
            wap: false,
        });
        self.sequence = next;
        self.direct = Some(Direct { slot, length });
        Ok(())
    }
    pub fn announce(&mut self, subscription: SubscriptionId, epoch: u64, memory: &str, index: u16) {
        let memory = match memory {
            "SM" => "SM",
            "ME" => "ME",
            "MT" => "MT",
            "SR" => "SR",
            _ => {
                self.rescan = true;
                return;
            }
        };
        if self
            .entries
            .iter()
            .flatten()
            .any(|e| e.memory == memory && e.index == index)
        {
            return;
        }
        let Some(slot) = self.entries.iter_mut().find(|s| s.is_none()) else {
            self.rescan = true;
            return;
        };
        let Some(next) = self.sequence.checked_add(1) else {
            self.rescan = true;
            return;
        };
        *slot = Some(Entry {
            token: ReceiptToken {
                subscription,
                modem_epoch: epoch,
                sequence: self.sequence,
            },
            memory,
            index,
            state: State::Queued,
            receipt: None,
            direct: None,
            wap: false,
        });
        self.sequence = next;
    }
    pub fn start(&mut self, now: u64) -> Option<WireCommand> {
        if self.active() || !self.enabled {
            return None;
        }
        let slot = self
            .entries
            .iter()
            .position(|e| {
                e.as_ref()
                    .is_some_and(|e| e.state == State::DeleteRequested)
            })
            .or_else(|| {
                self.entries.iter().position(|e| {
                    e.as_ref()
                        .is_some_and(|e| e.state == State::Queued && (!e.wap || self.wap_enabled))
                })
            })?;
        let entry = self.entries[slot].as_mut().expect("entry");
        let deadline = now.checked_add(TRANSACTION_US)?;
        let (stage, command) = if entry.state == State::DeleteRequested && entry.direct.is_some() {
            entry.state = State::Deleting;
            (Stage::Acknowledge, WireCommand::literal(b"AT+CNMA=1\r"))
        } else if entry.state == State::DeleteRequested {
            entry.state = State::Deleting;
            (Stage::SelectDelete, WireCommand::select(entry.memory))
        } else {
            entry.state = State::Reading;
            (Stage::Mode, WireCommand::literal(b"AT+CMGF=0\r"))
        };
        self.active = Some(Active {
            slot,
            stage,
            deadline,
            length: None,
            invalid: false,
        });
        Some(command)
    }
    pub fn line(&mut self, line: &str) -> Result<bool, Error> {
        if let Some(direct) = &self.direct {
            if line.bytes().all(|b| b.is_ascii_hexdigit()) && !line.is_empty() {
                let slot = direct.slot;
                let entry = self.entries[slot].as_mut().ok_or(Error::Stale)?;
                let raw_tpdu = decode_wire(line, direct.length)?;
                let report = sms::decode_status_report(raw_tpdu.as_bytes())?;
                entry.receipt = Some(Receipt::Report(ReceivedReport {
                    token: entry.token,
                    raw_tpdu,
                    report,
                }));
                entry.state = State::Ready;
                self.direct = None;
                return Ok(true);
            }
            if matches!(line, "OK" | "ERROR") {
                return Err(Error::Invalid);
            }
        }
        Ok(self.stored_line(line))
    }
    fn stored_line(&mut self, line: &str) -> bool {
        let Some(active) = self.active.as_mut().filter(|a| a.stage == Stage::Read) else {
            return false;
        };
        if !self.enabled {
            return line.starts_with("+CMGR:") || line.bytes().all(|b| b.is_ascii_hexdigit());
        }
        if let Some(header) = line.strip_prefix("+CMGR:") {
            // PDU mode: <stat>,[<alpha>],<length>. Alphanumeric labels are
            // ignored but field count and decimal length remain strict.
            let mut fields = header.split(',').map(str::trim);
            let status = fields.next();
            let alpha = fields.next();
            let length = fields.next();
            let valid_alpha = alpha.is_some_and(|a| {
                a.is_empty()
                    || (a.len() >= 2
                        && a.starts_with('"')
                        && a.ends_with('"')
                        && !a[1..a.len() - 1].contains('"'))
            });
            let parsed = length
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<usize>().ok());
            if active.length.is_some()
                || !matches!(status, Some("0" | "1"))
                || !valid_alpha
                || fields.next().is_some()
                || parsed.is_none_or(|n| n == 0 || n > sms::MAX_TPDU)
            {
                active.invalid = true;
            } else {
                active.length = parsed;
            }
            return true;
        }
        if active.length.is_none() || line.starts_with('+') || line == "OK" || line == "ERROR" {
            return false;
        }
        // URCs with nonhex text may interleave. Only a complete hexadecimal
        // body is considered; missing/malformed bodies fail at terminal OK.
        if !line.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let entry = self.entries[active.slot].as_mut().expect("active entry");
        let parsed = (|| {
            if active.invalid || entry.receipt.is_some() {
                return Err(Error::Invalid);
            }
            let raw_tpdu = decode_wire(line, active.length.ok_or(Error::Invalid)?)?;
            if raw_tpdu.as_bytes()[0] & 3 == 2 {
                let report = sms::decode_status_report(raw_tpdu.as_bytes())?;
                Ok(Receipt::Report(ReceivedReport {
                    token: entry.token,
                    raw_tpdu,
                    report,
                }))
            } else {
                let message = match sms::decode_deliver(raw_tpdu.as_bytes()) {
                    Ok(message) => message,
                    Err(Error::Unsupported) => {
                        let message = sms::binary::decode_wap_deliver(raw_tpdu.as_bytes())?;
                        entry.wap = true;
                        if !self.wap_enabled {
                            return Err(Error::Locked);
                        }
                        return Ok(Receipt::Wap(ReceivedWap {
                            token: entry.token,
                            raw_tpdu,
                            message,
                        }));
                    }
                    Err(error) => return Err(error),
                };
                Ok(Receipt::Sms(ReceivedSms {
                    token: entry.token,
                    raw_tpdu,
                    message,
                }))
            }
        })();
        match parsed {
            Ok(message) => entry.receipt = Some(message),
            Err(_) => active.invalid = true,
        }
        true
    }
    pub fn terminal(&mut self, success: bool) -> Option<WireCommand> {
        let mut active = self.active.take()?;
        let entry = self.entries[active.slot].as_mut().expect("active entry");
        if (!self.enabled || (entry.wap && !self.wap_enabled))
            && matches!(active.stage, Stage::Mode | Stage::SelectRead | Stage::Read)
        {
            entry.state = State::Queued;
            entry.receipt = None;
            return None;
        }
        if !success {
            self.rescan = true;
            if matches!(
                active.stage,
                Stage::SelectDelete | Stage::Delete | Stage::Acknowledge
            ) {
                entry.state = State::Issued;
            } else {
                self.entries[active.slot] = None;
            }
            return None;
        }
        let command = match active.stage {
            Stage::Mode => {
                active.stage = Stage::SelectRead;
                WireCommand::select(entry.memory)
            }
            Stage::SelectRead => {
                active.stage = Stage::Read;
                WireCommand::index(b"AT+CMGR=", entry.index)
            }
            Stage::Read => {
                if !active.invalid && entry.receipt.is_some() {
                    entry.state = State::Ready;
                } else {
                    self.entries[active.slot] = None;
                    self.rescan = true;
                }
                return None;
            }
            Stage::SelectDelete => {
                active.stage = Stage::Delete;
                WireCommand::index(b"AT+CMGD=", entry.index)
            }
            Stage::Delete | Stage::Acknowledge => {
                self.entries[active.slot] = None;
                return None;
            }
        };
        self.active = Some(active);
        Some(command)
    }
    pub fn poll(&mut self) -> Option<ReceivedSms> {
        if !self.enabled {
            return None;
        }
        let entry = self
            .entries
            .iter_mut()
            .flatten()
            .find(|e| e.state == State::Ready && matches!(e.receipt, Some(Receipt::Sms(_))))?;
        entry.state = State::Issued;
        match entry.receipt.take()? {
            Receipt::Sms(sms) => Some(sms),
            _ => None,
        }
    }
    pub fn poll_report(&mut self) -> Option<ReceivedReport> {
        if !self.enabled {
            return None;
        }
        let entry =
            self.entries.iter_mut().flatten().find(|e| {
                e.state == State::Ready && matches!(e.receipt, Some(Receipt::Report(_)))
            })?;
        entry.state = State::Issued;
        match entry.receipt.take()? {
            Receipt::Report(report) => Some(report),
            _ => None,
        }
    }
    pub fn poll_wap(&mut self) -> Option<ReceivedWap> {
        if !self.enabled || !self.wap_enabled {
            return None;
        }
        let entry = self
            .entries
            .iter_mut()
            .flatten()
            .find(|e| e.state == State::Ready && matches!(e.receipt, Some(Receipt::Wap(_))))?;
        entry.state = State::Issued;
        match entry.receipt.take()? {
            Receipt::Wap(value) => Some(value),
            _ => None,
        }
    }
    pub fn acknowledge(&mut self, token: ReceiptToken) -> Result<(), Error> {
        if !self.enabled {
            return Err(Error::Forbidden);
        }
        let slot = self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.token == token))
            .ok_or(Error::Stale)?;
        let entry = self.entries[slot].as_mut().expect("present receipt");
        if entry.state != State::Issued {
            return Err(Error::Busy);
        }
        if entry.direct.is_some_and(|(ack, _)| !ack) {
            self.entries[slot] = None;
        } else {
            entry.state = State::DeleteRequested;
        }
        Ok(())
    }
}
fn decode_wire(line: &str, length: usize) -> Result<OwnedTpdu, Error> {
    let mut bytes = [0u8; sms::MAX_TPDU + 13];
    let result = (|| {
        let n = sms::decode_hex(line.as_bytes(), &mut bytes)?;
        let smsc = *bytes
            .get(..n)
            .and_then(|b| b.first())
            .ok_or(Error::Invalid)? as usize;
        if smsc > 12 || smsc == 1 {
            return Err(Error::Invalid);
        }
        let tpdu = bytes.get(1 + smsc..n).ok_or(Error::Invalid)?;
        if tpdu.len() != length {
            return Err(Error::Invalid);
        }
        OwnedTpdu::new(tpdu)
    })();
    bytes.zeroize();
    result
}
