use super::{
    Credentials, Error, MESSAGE_BYTES, Result,
    buffer::{Queue, append, consume},
    value,
};
use alloc::{string::String, vec, vec::Vec};
use gen_studio::Value;
use mqtt_protocol_core::mqtt::{
    self,
    connection::{ConnectionOptions, Event, TimerKind},
    packet::{Packet, Qos, SubEntry, SubOpts},
    prelude::*,
};
use zeroize::Zeroizing;

pub(crate) struct Mqtt {
    codec: mqtt::Connection<mqtt::role::Client>,
    version5: bool,
    topic: String,
    qos: Qos,
    subscribe: bool,
    retain: bool,
    input: Zeroizing<Vec<u8>>,
    incoming: Zeroizing<Vec<u8>>,
    packet_id: Option<u16>,
    connected: bool,
    subscribed: bool,
    waiting_pubrel: Option<u16>,
    pending: Option<Value>,
    finished: Option<Value>,
    timers: [Option<u64>; 3],
    now: u64,
}
pub(crate) struct Settings<'a> {
    pub version5: bool,
    pub topic: &'a str,
    pub qos: u8,
    pub subscribe: bool,
    pub retain: bool,
    pub client_id: &'a str,
    pub now: u64,
}
impl Mqtt {
    pub fn new(
        settings: Settings<'_>,
        input: &Value,
        credentials: &Credentials,
        queue: &mut Queue,
    ) -> Result<Self> {
        let Settings {
            version5,
            topic,
            qos,
            subscribe,
            retain,
            client_id,
            now,
        } = settings;
        topic_filter(topic, subscribe)?;
        let qos = Qos::try_from(qos).map_err(|_| Error::Invalid)?;
        let mut codec = mqtt::Connection::with_options(
            if version5 {
                mqtt::Version::V5_0
            } else {
                mqtt::Version::V3_1_1
            },
            ConnectionOptions::new()
                .maximum_packet_size_recv((MESSAGE_BYTES + 5) as u32)
                .receive_maximum(1),
        );
        codec.set_auto_pub_response(true);
        codec.set_auto_ping_response(true);
        codec.set_offline_publish(false);
        codec.set_pingresp_recv_timeout(5000);
        let mut this = Self {
            codec,
            version5,
            topic: topic.into(),
            qos,
            subscribe,
            retain,
            input: if subscribe {
                if input != &Value::Null {
                    return Err(Error::Invalid);
                }
                Zeroizing::new(Vec::new())
            } else {
                value::encode(input)?
            },
            incoming: Zeroizing::new(Vec::new()),
            packet_id: None,
            connected: false,
            subscribed: false,
            waiting_pubrel: None,
            pending: None,
            finished: None,
            timers: [None; 3],
            now,
        };
        let (user, password) = credentials.mqtt()?;
        let events = if version5 {
            let mut builder = mqtt::packet::v5_0::Connect::builder()
                .client_id(client_id)
                .map_err(|_| Error::Invalid)?
                .clean_start(true)
                .keep_alive(20);
            if let Some((user, password)) = user.zip(password) {
                builder = builder
                    .user_name(user)
                    .map_err(|_| Error::Invalid)?
                    .password(core::str::from_utf8(password).map_err(|_| Error::Invalid)?)
                    .map_err(|_| Error::Invalid)?;
            }
            this.codec
                .checked_send(builder.build().map_err(|_| Error::Invalid)?)
        } else {
            let mut builder = mqtt::packet::v3_1_1::Connect::builder()
                .client_id(client_id)
                .map_err(|_| Error::Invalid)?
                .clean_session(true)
                .keep_alive(20);
            if let Some((user, password)) = user.zip(password) {
                builder = builder
                    .user_name(user)
                    .map_err(|_| Error::Invalid)?
                    .password(core::str::from_utf8(password).map_err(|_| Error::Invalid)?)
                    .map_err(|_| Error::Invalid)?;
            }
            this.codec
                .checked_send(builder.build().map_err(|_| Error::Invalid)?)
        };
        this.events(events, queue)?;
        Ok(this)
    }
    fn request(&mut self, queue: &mut Queue) -> Result<()> {
        let packet_id = if self.subscribe || self.qos != Qos::AtMostOnce {
            Some(
                self.codec
                    .acquire_packet_id()
                    .map_err(|_| Error::Capacity)?,
            )
        } else {
            None
        };
        self.packet_id = packet_id;
        let events = if self.subscribe {
            let entry = SubEntry::new(&self.topic, SubOpts::new().set_qos(self.qos))
                .map_err(|_| Error::Invalid)?;
            if self.version5 {
                self.codec.checked_send(
                    mqtt::packet::v5_0::Subscribe::builder()
                        .packet_id(packet_id.ok_or(Error::Protocol)?)
                        .entries(vec![entry])
                        .build()
                        .map_err(|_| Error::Invalid)?,
                )
            } else {
                self.codec.checked_send(
                    mqtt::packet::v3_1_1::Subscribe::builder()
                        .packet_id(packet_id.ok_or(Error::Protocol)?)
                        .entries(vec![entry])
                        .build()
                        .map_err(|_| Error::Invalid)?,
                )
            }
        } else if self.version5 {
            let mut b = mqtt::packet::v5_0::Publish::builder()
                .topic_name(&self.topic)
                .map_err(|_| Error::Invalid)?
                .qos(self.qos)
                .retain(self.retain)
                .payload(self.input.as_slice());
            if let Some(id) = packet_id {
                b = b.packet_id(id);
            }
            self.codec
                .checked_send(b.build().map_err(|_| Error::Invalid)?)
        } else {
            let mut b = mqtt::packet::v3_1_1::Publish::builder()
                .topic_name(&self.topic)
                .map_err(|_| Error::Invalid)?
                .qos(self.qos)
                .retain(self.retain)
                .payload(self.input.as_slice());
            if let Some(id) = packet_id {
                b = b.packet_id(id);
            }
            self.codec
                .checked_send(b.build().map_err(|_| Error::Invalid)?)
        };
        self.events(events, queue)
    }
    fn events(&mut self, events: Vec<Event>, queue: &mut Queue) -> Result<()> {
        if events.len() > 16 {
            return Err(Error::Capacity);
        }
        for event in events {
            match event {
                Event::RequestSendPacket { packet, .. } => {
                    let effect =
                        matches!(packet, Packet::V3_1_1Publish(_) | Packet::V5_0Publish(_));
                    let complete = effect && self.qos == Qos::AtMostOnce;
                    let mut bytes = Zeroizing::new(packet.to_continuous_buffer());
                    if bytes.len() > MESSAGE_BYTES + 5 {
                        return Err(Error::Capacity);
                    }
                    queue.push(core::mem::take(&mut *bytes), effect, complete)?;
                }
                Event::NotifyPacketReceived(packet) => match packet {
                    Packet::V3_1_1Connack(p) => {
                        if !p.return_code().is_success() || p.session_present() {
                            return Err(Error::Denied);
                        }
                        self.connected = true;
                        self.request(queue)?;
                    }
                    Packet::V5_0Connack(p) => {
                        if p.reason_code() as u8 != 0 || p.session_present() {
                            return Err(Error::Denied);
                        }
                        self.connected = true;
                        self.request(queue)?;
                    }
                    Packet::V3_1_1Suback(p) => {
                        if Some(p.packet_id()) != self.packet_id
                            || p.return_codes().len() != 1
                            || p.return_codes().iter().any(|v| v.is_failure())
                        {
                            return Err(Error::Denied);
                        }
                        self.subscribed = true;
                    }
                    Packet::V5_0Suback(p) => {
                        if Some(p.packet_id()) != self.packet_id
                            || p.reason_codes().len() != 1
                            || p.reason_codes().iter().any(|v| *v as u8 >= 128)
                        {
                            return Err(Error::Denied);
                        }
                        self.subscribed = true;
                    }
                    Packet::V3_1_1Puback(p) => self.ack(p.packet_id(), 1, None)?,
                    Packet::V5_0Puback(p) => {
                        self.ack(p.packet_id(), 1, p.reason_code().map(|r| r as u8))?
                    }
                    Packet::V3_1_1Pubrec(p) => {
                        self.validate_ack(p.packet_id(), 2, None)?;
                    }
                    Packet::V5_0Pubrec(p) => {
                        self.validate_ack(p.packet_id(), 2, p.reason_code().map(|r| r as u8))?;
                    }
                    Packet::V3_1_1Pubcomp(p) => self.ack(p.packet_id(), 2, None)?,
                    Packet::V5_0Pubcomp(p) => {
                        self.ack(p.packet_id(), 2, p.reason_code().map(|r| r as u8))?
                    }
                    Packet::V3_1_1Publish(p) => self.delivery(
                        p.topic_name(),
                        p.payload().as_slice(),
                        p.qos(),
                        p.packet_id(),
                    )?,
                    Packet::V5_0Publish(p) => self.delivery(
                        p.topic_name(),
                        p.payload().as_slice(),
                        p.qos(),
                        p.packet_id(),
                    )?,
                    Packet::V3_1_1Pubrel(p) => self.received_rel(p.packet_id())?,
                    Packet::V5_0Pubrel(p) => self.received_rel(p.packet_id())?,
                    Packet::V3_1_1Disconnect(_) | Packet::V5_0Disconnect(_) => {
                        return Err(Error::Closed);
                    }
                    _ => {}
                },
                Event::RequestTimerReset { kind, duration_ms } => {
                    self.timers[timer(kind)] =
                        Some(self.now.checked_add(duration_ms).ok_or(Error::Capacity)?)
                }
                Event::RequestTimerCancel(kind) => self.timers[timer(kind)] = None,
                Event::NotifyPacketIdReleased(_) => {}
                Event::NotifyError(_) => return Err(Error::Protocol),
                Event::RequestClose => return Err(Error::Closed),
            }
        }
        Ok(())
    }
    fn validate_ack(&self, id: u16, qos: u8, reason: Option<u8>) -> Result<()> {
        if self.subscribe || !self.connected || self.packet_id != Some(id) || self.qos as u8 != qos
        {
            return Err(Error::Protocol);
        }
        if reason.is_some_and(|r| r >= 128) {
            return Err(Error::Denied);
        }
        Ok(())
    }
    fn ack(&mut self, id: u16, qos: u8, reason: Option<u8>) -> Result<()> {
        self.validate_ack(id, qos, reason)?;
        self.finished = Some(receipt(qos));
        Ok(())
    }
    fn delivery(&mut self, topic: &str, payload: &[u8], qos: Qos, id: Option<u16>) -> Result<()> {
        if !self.subscribed
            || !matches_topic(&self.topic, topic)
            || self.pending.is_some()
            || self.finished.is_some()
        {
            return Err(Error::Protocol);
        }
        let value = Value::Object(vec![
            ("topic".into(), Value::Text(topic.into())),
            ("payload".into(), value::decode(payload, false)?),
        ]);
        if qos == Qos::ExactlyOnce {
            self.waiting_pubrel = Some(id.ok_or(Error::Protocol)?);
            self.pending = Some(value);
        } else {
            self.finished = Some(value);
        }
        Ok(())
    }
    fn received_rel(&mut self, id: u16) -> Result<()> {
        if self.waiting_pubrel != Some(id) {
            return Err(Error::Protocol);
        }
        self.waiting_pubrel = None;
        self.finished = self.pending.take();
        Ok(())
    }
    pub fn sent_qos0(&mut self) {
        if !self.subscribe && self.qos == Qos::AtMostOnce {
            self.finished = Some(receipt(0));
        }
    }
    pub fn receive(&mut self, bytes: &[u8], queue: &mut Queue) -> Result<()> {
        if self.finished.is_some() {
            return if bytes.is_empty() {
                Ok(())
            } else {
                Err(Error::Protocol)
            };
        }
        append(&mut self.incoming, bytes, MESSAGE_BYTES + 5)?;
        for _ in 0..4 {
            let Some(n) = packet_len(&self.incoming)? else {
                return Ok(());
            };
            if self.incoming.len() < n {
                return Ok(());
            }
            let mut cursor = mqtt::common::Cursor::new(&self.incoming[..n]);
            let events = self.codec.recv(&mut cursor);
            self.events(events, queue)?;
            consume(&mut self.incoming, n);
        }
        Ok(())
    }
    pub fn tick(&mut self, now: u64, queue: &mut Queue) -> Result<()> {
        self.now = now;
        for (kind, index) in [
            (TimerKind::PingreqSend, 0),
            (TimerKind::PingreqRecv, 1),
            (TimerKind::PingrespRecv, 2),
        ] {
            if self.timers[index].is_some_and(|t| t <= now) {
                self.timers[index] = None;
                let events = self.codec.notify_timer_fired(kind);
                self.events(events, queue)?;
            }
        }
        Ok(())
    }
    pub fn take(&mut self) -> Option<Value> {
        self.finished.take()
    }
    pub fn ready(&self) -> bool {
        self.finished.is_some()
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.timers.iter().flatten().copied().min()
    }
    pub fn buffered_work(&self) -> bool {
        packet_len(&self.incoming)
            .ok()
            .flatten()
            .is_some_and(|n| self.incoming.len() >= n)
    }
}
fn timer(kind: TimerKind) -> usize {
    match kind {
        TimerKind::PingreqSend => 0,
        TimerKind::PingreqRecv => 1,
        TimerKind::PingrespRecv => 2,
    }
}
fn receipt(qos: u8) -> Value {
    Value::Object(vec![
        (
            "receipt".into(),
            Value::Text(if qos == 0 { "transport" } else { "broker" }.into()),
        ),
        ("qos".into(), Value::Integer(i64::from(qos))),
    ])
}
fn packet_len(bytes: &[u8]) -> Result<Option<usize>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut size = 0usize;
    for i in 0..4 {
        let Some(b) = bytes.get(i + 1).copied() else {
            return Ok(None);
        };
        size |= usize::from(b & 127) << (i * 7);
        if b & 128 == 0 {
            if i > 0 && b == 0 {
                return Err(Error::Protocol);
            }
            let n = size + i + 2;
            if n > MESSAGE_BYTES + 5 {
                return Err(Error::Capacity);
            }
            return Ok(Some(n));
        }
    }
    Err(Error::Protocol)
}
fn topic_filter(topic: &str, subscribe: bool) -> Result<()> {
    if topic.is_empty() || topic.len() > 253 || topic.bytes().any(|b| b == 0) {
        return Err(Error::Invalid);
    }
    let levels: Vec<_> = topic.split('/').collect();
    for (i, level) in levels.iter().enumerate() {
        if level.contains('#') && (!subscribe || *level != "#" || i + 1 != levels.len())
            || level.contains('+') && (!subscribe || *level != "+")
        {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}
fn matches_topic(filter: &str, topic: &str) -> bool {
    if topic.starts_with('$') && (filter.starts_with('#') || filter.starts_with('+')) {
        return false;
    }
    let mut values = topic.split('/');
    for level in filter.split('/') {
        if level == "#" {
            return true;
        }
        let Some(value) = values.next() else {
            return false;
        };
        if level != "+" && level != value {
            return false;
        }
    }
    values.next().is_none()
}
impl Drop for Mqtt {
    fn drop(&mut self) {
        if let Some(v) = &mut self.finished {
            v.erase();
        }
        if let Some(v) = &mut self.pending {
            v.erase();
        }
    }
}
