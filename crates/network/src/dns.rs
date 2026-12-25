//! Bounded DNS wire codec and incremental UDP exchange. Resolution does not
//! grant trust: DNSSEC, TLS identity and operator policy belong to their owners.
//! No resolver, socket, sleep or heap access occurs inside the decoder.
use crate::resident::{Authority, Channel, DatagramOwner, Endpoint};
use gen_hal::services::NetworkDevice;
use zeroize::Zeroize;

pub const MAX_MESSAGE: usize = 4096;
pub const MAX_RECORDS: usize = 64;
pub const MAX_QUERY: usize = 271;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Name,
    Capacity,
    Malformed,
    Mismatch,
    /// UDP truncation requires a separately admitted TCP exchange.
    Truncated,
    Response(u8),
    Timeout,
    Clock,
    Transport(crate::resident::Error),
    Complete,
}
impl From<crate::resident::Error> for Error {
    fn from(value: crate::resident::Error) -> Self {
        Self::Transport(value)
    }
}

/// Canonical ASCII DNS wire name, including the terminating root label.
/// IDNA conversion is explicit at the caller; already encoded A-labels work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Name {
    wire: [u8; 255],
    len: u8,
}
impl Name {
    pub const ROOT: Self = Self {
        wire: [0; 255],
        len: 1,
    };
    pub fn parse(value: &str) -> Result<Self, Error> {
        if value == "." {
            return Ok(Self::ROOT);
        }
        let value = value.strip_suffix('.').unwrap_or(value);
        if value.is_empty() {
            return Err(Error::Name);
        }
        let mut out = Self::ROOT;
        let mut used = 0;
        for label in value.split('.') {
            if label.is_empty()
                || label.len() > 63
                || used + 1 + label.len() >= 255
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(Error::Name);
            }
            out.wire[used] = label.len() as u8;
            used += 1;
            for byte in label.bytes() {
                out.wire[used] = byte.to_ascii_lowercase();
                used += 1;
            }
        }
        out.len = (used + 1) as u8;
        Ok(out)
    }
    pub fn wire(&self) -> &[u8] {
        &self.wire[..usize::from(self.len)]
    }
    pub fn is_root(&self) -> bool {
        self.len == 1
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum Kind {
    A = 1,
    Aaaa = 28,
    Srv = 33,
    Naptr = 35,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Query {
    pub name: Name,
    pub kind: Kind,
}
impl Query {
    pub fn encode(&self, id: u16, out: &mut [u8]) -> Result<usize, Error> {
        let length = 16 + self.name.wire().len();
        let out = out.get_mut(..length).ok_or(Error::Capacity)?;
        out.fill(0);
        out[..2].copy_from_slice(&id.to_be_bytes());
        out[2] = 1; // recursion desired; never assert authentic data
        out[5] = 1;
        let end = 12 + self.name.wire().len();
        out[12..end].copy_from_slice(self.name.wire());
        out[end..end + 2].copy_from_slice(&(self.kind as u16).to_be_bytes());
        out[end + 3] = 1; // Internet
        Ok(length)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Answer,
    Authority,
    Additional,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Data<'a> {
    A([u8; 4]),
    Aaaa([u8; 16]),
    Cname(Name),
    Srv {
        priority: u16,
        weight: u16,
        port: u16,
        target: Name,
    },
    Naptr {
        order: u16,
        preference: u16,
        flags: &'a str,
        service: &'a str,
        regexp: &'a str,
        replacement: Name,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record<'a> {
    pub owner: Name,
    pub ttl: u32,
    pub section: Section,
    pub data: Data<'a>,
}

fn u16_at(message: &[u8], at: usize) -> Result<u16, Error> {
    let bytes = message.get(at..at + 2).ok_or(Error::Malformed)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn name(message: &[u8], start: usize, compressed: bool) -> Result<(Name, usize), Error> {
    let mut out = Name::ROOT;
    let mut at = start;
    let mut used = 0usize;
    let mut end = None;
    let mut hops = 0;
    loop {
        let tag = *message.get(at).ok_or(Error::Malformed)?;
        if tag & 0xc0 == 0xc0 {
            if !compressed || hops == 32 {
                return Err(Error::Malformed);
            }
            let offset = usize::from(u16_at(message, at)? & 0x3fff);
            // Backward-only references bound traversal and reject cycles.
            if offset >= at || offset < 12 {
                return Err(Error::Malformed);
            }
            end.get_or_insert(at + 2);
            at = offset;
            hops += 1;
        } else if tag == 0 {
            out.len = (used + 1) as u8;
            return Ok((out, end.unwrap_or(at + 1)));
        } else {
            let length = usize::from(tag);
            if tag & 0xc0 != 0 || used + length + 1 >= 255 {
                return Err(Error::Malformed);
            }
            let label = message
                .get(at + 1..at + 1 + length)
                .ok_or(Error::Malformed)?;
            if !label
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
            {
                return Err(Error::Name);
            }
            out.wire[used] = tag;
            used += 1;
            for byte in label {
                out.wire[used] = byte.to_ascii_lowercase();
                used += 1;
            }
            at += 1 + length;
        }
    }
}
fn character<'a>(message: &'a [u8], at: &mut usize, end: usize) -> Result<&'a str, Error> {
    let length = usize::from(*message.get(*at).ok_or(Error::Malformed)?);
    *at += 1;
    if *at + length > end {
        return Err(Error::Malformed);
    }
    let value = core::str::from_utf8(&message[*at..*at + length]).map_err(|_| Error::Malformed)?;
    *at += length;
    Ok(value)
}

/// Decode only a correlated reply. A malformed record clears every output;
/// additional records retain their section/owner and never become trusted
/// answers implicitly. At most 64 wire records and 32 pointer hops per name.
pub fn decode<'a>(
    message: &'a [u8],
    id: u16,
    query: &Query,
    out: &mut [Option<Record<'a>>],
) -> Result<usize, Error> {
    out.fill(None);
    let result = decode_inner(message, id, query, out);
    if result.is_err() {
        out.fill(None);
    }
    result
}
fn decode_inner<'a>(
    message: &'a [u8],
    id: u16,
    query: &Query,
    out: &mut [Option<Record<'a>>],
) -> Result<usize, Error> {
    if message.len() < 12 || message.len() > MAX_MESSAGE {
        return Err(Error::Malformed);
    }
    if u16_at(message, 0)? != id {
        return Err(Error::Mismatch);
    }
    let flags = u16_at(message, 2)?;
    if flags & 0xf840 != 0x8000 || u16_at(message, 4)? != 1 {
        return Err(Error::Malformed);
    }
    let (question, mut at) = name(message, 12, true)?;
    if question != query.name
        || u16_at(message, at)? != query.kind as u16
        || u16_at(message, at + 2)? != 1
    {
        return Err(Error::Mismatch);
    }
    at += 4;
    if flags & 0x0200 != 0 {
        return Err(Error::Truncated);
    }
    if flags & 15 != 0 {
        return Err(Error::Response((flags & 15) as u8));
    }
    let counts = [
        u16_at(message, 6)?,
        u16_at(message, 8)?,
        u16_at(message, 10)?,
    ];
    if counts.iter().map(|n| usize::from(*n)).sum::<usize>() > MAX_RECORDS {
        return Err(Error::Capacity);
    }
    let mut written = 0;
    for (section, count) in [Section::Answer, Section::Authority, Section::Additional]
        .into_iter()
        .zip(counts)
    {
        for _ in 0..count {
            let (owner, next) = name(message, at, true)?;
            at = next;
            let kind = u16_at(message, at)?;
            let class = u16_at(message, at + 2)?;
            let ttl =
                u32::from(u16_at(message, at + 4)?) << 16 | u32::from(u16_at(message, at + 6)?);
            let length = usize::from(u16_at(message, at + 8)?);
            at += 10;
            let end = at
                .checked_add(length)
                .filter(|v| *v <= message.len())
                .ok_or(Error::Malformed)?;
            let data = if class != 1 {
                None
            } else {
                match kind {
                    1 => Some(Data::A(
                        message[at..end].try_into().map_err(|_| Error::Malformed)?,
                    )),
                    28 => Some(Data::Aaaa(
                        message[at..end].try_into().map_err(|_| Error::Malformed)?,
                    )),
                    5 => {
                        let (target, next) = name(message, at, true)?;
                        if next != end {
                            return Err(Error::Malformed);
                        }
                        Some(Data::Cname(target))
                    }
                    33 => {
                        if length < 7 {
                            return Err(Error::Malformed);
                        }
                        let (target, next) = name(message, at + 6, false)?;
                        if next != end {
                            return Err(Error::Malformed);
                        }
                        Some(Data::Srv {
                            priority: u16_at(message, at)?,
                            weight: u16_at(message, at + 2)?,
                            port: u16_at(message, at + 4)?,
                            target,
                        })
                    }
                    35 => {
                        if length < 8 {
                            return Err(Error::Malformed);
                        }
                        let order = u16_at(message, at)?;
                        let preference = u16_at(message, at + 2)?;
                        let mut pos = at + 4;
                        let flags = character(message, &mut pos, end)?;
                        if !flags.bytes().all(|b| b.is_ascii_alphanumeric()) {
                            return Err(Error::Malformed);
                        }
                        let service = character(message, &mut pos, end)?;
                        let regexp = character(message, &mut pos, end)?;
                        let (replacement, next) = name(message, pos, false)?;
                        if next != end || (!regexp.is_empty() && !replacement.is_root()) {
                            return Err(Error::Malformed);
                        }
                        Some(Data::Naptr {
                            order,
                            preference,
                            flags,
                            service,
                            regexp,
                            replacement,
                        })
                    }
                    _ => None,
                }
            };
            if let Some(data) = data {
                *out.get_mut(written).ok_or(Error::Capacity)? = Some(Record {
                    owner,
                    ttl,
                    section,
                    data,
                });
                written += 1;
            }
            at = end;
        }
    }
    if at != message.len() {
        return Err(Error::Malformed);
    }
    Ok(written)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Pending { next_ms: u64 },
    Answer { records: usize },
}
/// One independently admitted query; compose a fixed set for concurrency. The
/// caller owns server policy and must provide unpredictable ID/source port.
/// Explicit `cancel` releases the channel; its hard expiry also bounds Drop.
pub struct Exchange {
    channel: Channel,
    query: Query,
    id: u16,
    request: [u8; MAX_QUERY],
    length: usize,
    next: u64,
    deadline: u64,
    now: u64,
    attempts: u8,
    complete: bool,
}
impl Exchange {
    #[allow(clippy::too_many_arguments)]
    pub fn start<D: NetworkDevice>(
        owner: &mut DatagramOwner<D>,
        authority: Authority,
        server: Endpoint,
        local_port: u16,
        id: u16,
        query: Query,
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        if deadline <= now {
            return Err(Error::Timeout);
        }
        let mut request = [0; MAX_QUERY];
        let length = query.encode(id, &mut request)?;
        let channel = owner.open(authority, local_port, server, Some(deadline), now)?;
        if let Err(error) = owner.send(channel, &request[..length], now) {
            let _ = owner.close(channel);
            request.zeroize();
            return Err(error.into());
        }
        Ok(Self {
            channel,
            query,
            id,
            request,
            length,
            next: now.saturating_add(500).min(deadline),
            deadline,
            now,
            attempts: 1,
            complete: false,
        })
    }
    pub fn cancel<D: NetworkDevice>(&mut self, owner: &mut DatagramOwner<D>) {
        let _ = owner.close(self.channel);
        self.clear();
    }
    fn clear(&mut self) {
        self.complete = true;
        self.request.zeroize();
        self.query.name.wire.zeroize();
    }
    /// Does at most one receive, one bounded decode, and one send. The link
    /// owner is polled separately; this call never blocks or sleeps.
    pub fn poll<'a, D: NetworkDevice>(
        &mut self,
        owner: &mut DatagramOwner<D>,
        now: u64,
        packet: &'a mut [u8],
        records: &mut [Option<Record<'a>>],
    ) -> Result<Progress, Error> {
        records.fill(None);
        if self.complete {
            return Err(Error::Complete);
        }
        if now < self.now {
            self.cancel(owner);
            return Err(Error::Clock);
        }
        self.now = now;
        if now >= self.deadline {
            self.cancel(owner);
            return Err(Error::Timeout);
        }
        match owner.receive(self.channel, packet, now) {
            Ok(Some(length)) => match decode(&packet[..length], self.id, &self.query, records) {
                Ok(count) => {
                    self.cancel(owner);
                    return Ok(Progress::Answer { records: count });
                }
                Err(error @ (Error::Truncated | Error::Response(_) | Error::Capacity)) => {
                    self.cancel(owner);
                    return Err(error);
                }
                // Uncorrelated or malformed UDP does not settle a live query.
                Err(_) => {}
            },
            Ok(None) => {}
            Err(error) => {
                self.cancel(owner);
                return Err(error.into());
            }
        }
        if now >= self.next && self.attempts < 4 {
            match owner.send(self.channel, &self.request[..self.length], now) {
                Ok(()) => {
                    self.attempts += 1;
                    self.next = if self.attempts == 4 {
                        self.deadline
                    } else {
                        now.saturating_add(500u64 << (self.attempts - 1))
                            .min(self.deadline)
                    };
                }
                Err(crate::resident::Error::Capacity) => {
                    self.next = now.saturating_add(20).min(self.deadline)
                }
                Err(error) => {
                    self.cancel(owner);
                    return Err(error.into());
                }
            }
        }
        Ok(Progress::Pending { next_ms: self.next })
    }
}
impl Drop for Exchange {
    fn drop(&mut self) {
        self.clear();
    }
}

/// DNS exchange on the same single-context owner as TCP/TLS. Device polling is
/// explicit and spends the owner's shared packet quota. Drop releases the
/// admitted channel even when no response has arrived.
pub struct SharedExchange<D: NetworkDevice> {
    exchange: Exchange,
    network: crate::resident::SharedNetwork<D>,
}
impl<D: NetworkDevice> SharedExchange<D> {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        network: crate::resident::SharedNetwork<D>,
        authority: Authority,
        server: Endpoint,
        local_port: u16,
        id: u16,
        query: Query,
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        let exchange = network.with(|owner| {
            Ok(Exchange::start(
                owner, authority, server, local_port, id, query, now, deadline,
            ))
        })??;
        Ok(Self { exchange, network })
    }
    pub fn poll<'a>(
        &mut self,
        now: u64,
        packet: &'a mut [u8],
        records: &mut [Option<Record<'a>>],
    ) -> Result<Progress, Error> {
        records.fill(None);
        match self.network.poll(now) {
            Ok(_) => {}
            Err(crate::resident::Error::Busy) => {
                return Ok(Progress::Pending {
                    next_ms: now.saturating_add(1),
                });
            }
            Err(e) => return Err(e.into()),
        }
        self.network
            .with(|owner| Ok(self.exchange.poll(owner, now, packet, records)))?
    }
    pub fn cancel(&mut self) {
        let _ = self.network.with(|owner| {
            self.exchange.cancel(owner);
            Ok(())
        });
    }
}
impl<D: NetworkDevice> Drop for SharedExchange<D> {
    fn drop(&mut self) {
        self.cancel();
    }
}
