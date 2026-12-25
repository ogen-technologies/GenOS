//! Bounded MM1/WSP codecs and service transactions, with no allocation or I/O
//! in the codec. Wire profile: MMS 1.0–1.3, WSP multipart/mixed, at most eight
//! recipients and parts, numeric PLMN/shortcode addresses, UTF-8/US-ASCII
//! strings. Only To recipients are supported; Cc/Bcc, email/IP addresses,
//! unknown headers, charsets,
//! multipart/related, SMIL presentation, DRM, MMBox, delivery/read reports and
//! confirmed WSP push are explicitly unsupported. Attachments remain opaque.
//!
//! References: [OMA MMS ENC 1.3](https://www.openmobilealliance.org/release/MMS/V1_3-20110913-A/OMA-TS-MMS_ENC-V1_3-20110913-A.pdf)
//! §§6–8 and [WAP WSP 230](https://www.openmobilealliance.org/tech/affiliates/wap/wap-230-wsp-20010705-a.pdf)
//! §§8.1, 8.4.2, 8.5. These are a usable subset, not a
//! claim of full MMS conformance. HTTP, TLS, push SMS reassembly, durable
//! storage, user admission and operator/BSP routes belong to the supervisor.
//!
//! The supervisor provides PDU buffers up to 300 KiB (carrier limit may be
//! smaller). Headers are limited to 4 KiB overall and 1 KiB per part. Codec
//! scratch is 1 KiB, Message metadata <=1 KiB, Client metadata <=256 bytes.
//! Encoders and decoders allocate nothing; the transport must bound its own
//! buffers. Decoded payloads are borrowed; callers erase buffers on revocation.
use crate::{
    Error, Text,
    carrier::{Binding, HttpUrl, Profile, Role},
};
use zeroize::Zeroize;

#[cfg(feature = "network")]
pub mod network;
pub mod stream;

pub const MAX_PDU: usize = 300 * 1024;
pub const MAX_PARTS: usize = 8;
pub const MAX_RECIPIENTS: usize = 8;
pub const MAX_HEADERS: usize = 4096;
pub const MAX_TRANSACTION_ID: usize = 64;
pub const MIME: &str = "application/vnd.wap.mms-message";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    SendRequest = 0x80,
    SendConfirmation = 0x81,
    Notification = 0x82,
    NotifyResponse = 0x83,
    RetrieveConfirmation = 0x84,
    Acknowledge = 0x85,
}
impl Kind {
    fn parse(value: u8) -> Result<Self, Error> {
        match value {
            0x80 => Ok(Self::SendRequest),
            0x81 => Ok(Self::SendConfirmation),
            0x82 => Ok(Self::Notification),
            0x83 => Ok(Self::NotifyResponse),
            0x84 => Ok(Self::RetrieveConfirmation),
            0x85 => Ok(Self::Acknowledge),
            _ => Err(Error::Unsupported),
        }
    }
}

/// Borrowed attachment bytes and metadata. Names never authorize filesystem
/// access or URL fetching. The source buffer remains owned by the caller.
#[derive(Clone, Copy)]
pub struct Part<'a> {
    pub media_type: &'a str,
    pub charset: Option<u16>,
    pub name: Option<&'a str>,
    pub content_location: Option<&'a str>,
    pub content_id: Option<&'a str>,
    pub data: &'a [u8],
}

/// Borrowed MM1 PDU. No content-bearing Debug and no owned plaintext copies.
/// Status is the wire status byte: SendConfirmation uses Response-Status,
/// RetrieveConfirmation uses Retrieve-Status, NotifyResponse uses X-Mms-Status.
pub struct Message<'a> {
    pub kind: Kind,
    /// Packed major/minor version without the short-integer marker.
    pub version: u8,
    pub transaction_id: Option<&'a str>,
    /// None in SendRequest encodes Insert-address-token.
    pub from: Option<&'a str>,
    pub to: [Option<&'a str>; MAX_RECIPIENTS],
    pub subject: Option<&'a str>,
    pub message_id: Option<&'a str>,
    pub date: Option<u64>,
    pub message_class: Option<u8>,
    pub message_size: Option<u64>,
    /// Relative seconds; absolute expiration is outside this profile.
    pub expiry_seconds: Option<u64>,
    pub content_location: Option<&'a str>,
    pub status: Option<u8>,
    pub response_text: Option<&'a str>,
    pub report_allowed: Option<bool>,
    pub delivery_report: Option<bool>,
    pub read_report: Option<bool>,
    pub priority: Option<u8>,
    pub parts: [Option<Part<'a>>; MAX_PARTS],
}
impl Message<'_> {
    pub const fn new(kind: Kind) -> Self {
        Self {
            kind,
            version: 0x13,
            transaction_id: None,
            from: None,
            to: [None; MAX_RECIPIENTS],
            subject: None,
            message_id: None,
            date: None,
            message_class: None,
            message_size: None,
            expiry_seconds: None,
            content_location: None,
            status: None,
            response_text: None,
            report_allowed: None,
            delivery_report: None,
            read_report: None,
            priority: None,
            parts: [None; MAX_PARTS],
        }
    }
    fn validate_fields(&self) -> Result<(), Error> {
        if !(0x10..=0x13).contains(&self.version) {
            return Err(Error::Unsupported);
        }
        if let Some(id) = self.transaction_id {
            token(id, MAX_TRANSACTION_ID)?;
        }
        if self.kind != Kind::RetrieveConfirmation && self.transaction_id.is_none() {
            return Err(Error::Invalid);
        }
        if let Some(value) = self.from {
            address(value)?;
        }
        for value in self.to.iter().flatten() {
            address(value)?;
        }
        if let Some(value) = self.subject {
            string(value, 256)?;
        }
        if let Some(value) = self.response_text {
            string(value, 256)?;
        }
        if let Some(value) = self.message_id {
            token(value, 256)?;
        }
        if let Some(value) = self.content_location {
            HttpUrl::new(value)?;
        }
        if self
            .message_class
            .is_some_and(|v| !(0x80..=0x83).contains(&v))
            || self.priority.is_some_and(|v| !(0x80..=0x82).contains(&v))
        {
            return Err(Error::Invalid);
        }
        if self
            .message_size
            .is_some_and(|s| s == 0 || s > MAX_PDU as u64)
        {
            return Err(Error::Bounds);
        }
        if self.expiry_seconds == Some(0) {
            return Err(Error::Invalid);
        }
        if self.kind == Kind::SendRequest
            && self.message_class == Some(0x83)
            && (self.delivery_report != Some(false) || self.read_report != Some(false))
        {
            return Err(Error::Invalid);
        }
        // Do not silently encode fields into PDU kinds for which they have no meaning.
        let content = matches!(self.kind, Kind::SendRequest | Kind::RetrieveConfirmation);
        let notification = self.kind == Kind::Notification;
        if (!content && self.to.iter().any(Option::is_some))
            || (!content
                && !notification
                && (self.from.is_some()
                    || self.subject.is_some()
                    || self.message_class.is_some()
                    || self.delivery_report.is_some()
                    || self.priority.is_some()))
            || (!content && (self.date.is_some() || self.read_report.is_some()))
            || (self.kind != Kind::SendConfirmation
                && self.kind != Kind::RetrieveConfirmation
                && self.message_id.is_some())
            || (!notification && (self.message_size.is_some() || self.content_location.is_some()))
            || (!notification && self.kind != Kind::SendRequest && self.expiry_seconds.is_some())
            || (!matches!(self.kind, Kind::NotifyResponse | Kind::Acknowledge)
                && self.report_allowed.is_some())
            || (!matches!(
                self.kind,
                Kind::SendConfirmation | Kind::RetrieveConfirmation
            ) && self.response_text.is_some())
            || (!matches!(
                self.kind,
                Kind::SendConfirmation | Kind::RetrieveConfirmation | Kind::NotifyResponse
            ) && self.status.is_some())
        {
            return Err(Error::Invalid);
        }
        match self.kind {
            Kind::SendRequest if self.to.iter().all(Option::is_none) => return Err(Error::Invalid),
            Kind::SendConfirmation
                if self.status.is_none()
                    || (self.status == Some(0x80) && self.message_id.is_none()) =>
            {
                return Err(Error::Invalid);
            }
            Kind::Notification
                if self.message_class.is_none()
                    || self.message_size.is_none()
                    || self.expiry_seconds.is_none()
                    || self.content_location.is_none() =>
            {
                return Err(Error::Invalid);
            }
            Kind::NotifyResponse if !self.status.is_some_and(|s| (0x80..=0x87).contains(&s)) => {
                return Err(Error::Invalid);
            }
            Kind::RetrieveConfirmation
                if self.date.is_none()
                    || (self.status.unwrap_or(0x80) == 0x80 && self.message_id.is_none()) =>
            {
                return Err(Error::Invalid);
            }
            _ => {}
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), Error> {
        self.validate_fields()?;
        let content = matches!(self.kind, Kind::SendRequest | Kind::RetrieveConfirmation);
        if content != self.parts.iter().any(Option::is_some) {
            return Err(Error::Invalid);
        }
        let mut total = 0usize;
        for part in self.parts.iter().flatten() {
            media_type(part.media_type)?;
            if part.charset.is_some_and(|v| v != 3 && v != 106) {
                return Err(Error::Unsupported);
            }
            if let Some(name) = part.name {
                string(name, 128)?;
            }
            if let Some(location) = part.content_location {
                token(location, 256)?;
            }
            if let Some(id) = part.content_id {
                token(id, 128)?;
            }
            total = total.checked_add(part.data.len()).ok_or(Error::Bounds)?;
        }
        if total > MAX_PDU {
            return Err(Error::Bounds);
        }
        Ok(())
    }
}
impl core::fmt::Debug for Message<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Message")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

fn string(value: &str, max: usize) -> Result<(), Error> {
    if value.len() > max {
        return Err(Error::Bounds);
    }
    if value.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn token(value: &str, max: usize) -> Result<(), Error> {
    string(value, max)?;
    if value.is_empty() || !value.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn address(value: &str) -> Result<(), Error> {
    token(value, 128)?;
    // Numeric PLMN addresses only. Email and IPv4/IPv6 MMS recipients are
    // refused explicitly rather than partially interpreting their grammar.
    let number = value.strip_suffix("/TYPE=PLMN").unwrap_or(value);
    let digits = number.strip_prefix('+').unwrap_or(number);
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|v| v.is_ascii_digit()) {
        return Err(Error::Unsupported);
    }
    Ok(())
}
fn media_type(value: &str) -> Result<(), Error> {
    token(value, 127)?;
    let (top, sub) = value.split_once('/').ok_or(Error::Invalid)?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    if !valid(top) || !valid(sub) {
        return Err(Error::Invalid);
    }
    if top.eq_ignore_ascii_case("multipart")
        || value
            .get(..29)
            .is_some_and(|s| s.eq_ignore_ascii_case("application/vnd.wap.multipart"))
        || value
            .get(..23)
            .is_some_and(|s| s.eq_ignore_ascii_case("application/vnd.oma.drm"))
    {
        return Err(Error::Unsupported);
    }
    Ok(())
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn byte(&mut self) -> Result<u8, Error> {
        let value = *self.data.get(self.pos).ok_or(Error::Bounds)?;
        self.pos += 1;
        Ok(value)
    }
    fn peek(&self) -> Result<u8, Error> {
        self.data.get(self.pos).copied().ok_or(Error::Bounds)
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(len).ok_or(Error::Bounds)?;
        let value = self.data.get(self.pos..end).ok_or(Error::Bounds)?;
        self.pos = end;
        Ok(value)
    }
    fn done(&self) -> bool {
        self.pos == self.data.len()
    }
    fn finish(self) -> Result<(), Error> {
        if self.done() {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
    fn uintvar(&mut self) -> Result<usize, Error> {
        let mut value = 0u32;
        for _ in 0..5 {
            let b = self.byte()?;
            value = value
                .checked_mul(128)
                .and_then(|v| v.checked_add(u32::from(b & 127)))
                .ok_or(Error::Bounds)?;
            if b & 128 == 0 {
                return usize::try_from(value).map_err(|_| Error::Bounds);
            }
        }
        Err(Error::Bounds)
    }
    fn length(&mut self) -> Result<usize, Error> {
        match self.byte()? {
            n @ 0..=30 => Ok(n as usize),
            31 => self.uintvar(),
            _ => Err(Error::Invalid),
        }
    }
    fn long(&mut self) -> Result<u64, Error> {
        let len = self.byte()? as usize;
        if len == 0 || len > 8 {
            return Err(Error::Bounds);
        }
        let mut value = 0;
        for b in self.take(len)? {
            value = (value << 8) | u64::from(*b);
        }
        Ok(value)
    }
    fn integer(&mut self) -> Result<u64, Error> {
        if self.peek()? >= 128 {
            Ok(u64::from(self.byte()? & 127))
        } else {
            self.long()
        }
    }
    fn text(&mut self, max: usize) -> Result<&'a str, Error> {
        if self.peek()? == 127 {
            self.byte()?;
        }
        let rest = &self.data[self.pos..];
        let len = rest
            .iter()
            .take(max + 1)
            .position(|v| *v == 0)
            .ok_or(Error::Bounds)?;
        let value = core::str::from_utf8(self.take(len)?).map_err(|_| Error::Invalid)?;
        self.byte()?;
        string(value, max)?;
        Ok(value)
    }
    fn encoded(&mut self, max: usize) -> Result<&'a str, Error> {
        if self.peek()? > 31 {
            return self.text(max);
        }
        let len = self.length()?;
        let mut inner = Reader::new(self.take(len)?);
        let charset = inner.integer()?;
        if charset != 3 && charset != 106 {
            return Err(Error::Unsupported);
        }
        let result = inner.text(max)?;
        if charset == 3 && !result.is_ascii() {
            return Err(Error::Invalid);
        }
        inner.finish()?;
        Ok(result)
    }
    fn yes_no(&mut self) -> Result<bool, Error> {
        match self.byte()? {
            0x80 => Ok(true),
            0x81 => Ok(false),
            _ => Err(Error::Invalid),
        }
    }
}

struct Writer<'a> {
    data: &'a mut [u8],
    pos: usize,
}
impl Writer<'_> {
    fn bytes(&mut self, data: &[u8]) -> Result<(), Error> {
        let end = self.pos.checked_add(data.len()).ok_or(Error::Bounds)?;
        self.data
            .get_mut(self.pos..end)
            .ok_or(Error::Bounds)?
            .copy_from_slice(data);
        self.pos = end;
        Ok(())
    }
    fn byte(&mut self, byte: u8) -> Result<(), Error> {
        self.bytes(&[byte])
    }
    fn uintvar(&mut self, mut value: usize) -> Result<(), Error> {
        let mut encoded = [0u8; 5];
        let mut pos = 4;
        encoded[pos] = (value & 127) as u8;
        value >>= 7;
        while value > 0 {
            pos = pos.checked_sub(1).ok_or(Error::Bounds)?;
            encoded[pos] = (value & 127) as u8 | 128;
            value >>= 7;
        }
        self.bytes(&encoded[pos..])
    }
    fn length(&mut self, value: usize) -> Result<(), Error> {
        if value <= 30 {
            self.byte(value as u8)
        } else {
            self.byte(31)?;
            self.uintvar(value)
        }
    }
    fn long(&mut self, value: u64) -> Result<(), Error> {
        let bytes = value.to_be_bytes();
        let start = bytes.iter().position(|v| *v != 0).unwrap_or(7);
        self.byte((8 - start) as u8)?;
        self.bytes(&bytes[start..])
    }
    fn text(&mut self, value: &str) -> Result<(), Error> {
        if value.as_bytes().first().is_some_and(|b| *b >= 128) {
            self.byte(127)?;
        }
        self.bytes(value.as_bytes())?;
        self.byte(0)
    }
    fn encoded(&mut self, value: &str) -> Result<(), Error> {
        let quote = usize::from(value.as_bytes().first().is_some_and(|b| *b >= 128));
        self.length(value.len() + quote + 2)?;
        self.byte(0xea)?;
        self.text(value)
    }
    fn text_header(&mut self, field: u8, value: Option<&str>, encoded: bool) -> Result<(), Error> {
        if let Some(value) = value {
            self.byte(field)?;
            if encoded {
                self.encoded(value)?;
            } else {
                self.text(value)?;
            }
        }
        Ok(())
    }
    fn octet_header(&mut self, field: u8, value: Option<u8>) -> Result<(), Error> {
        if let Some(value) = value {
            self.bytes(&[field, value])?;
        }
        Ok(())
    }
    fn long_header(&mut self, field: u8, value: Option<u64>) -> Result<(), Error> {
        if let Some(value) = value {
            self.byte(field)?;
            self.long(value)?;
        }
        Ok(())
    }
}

/// Write a complete PDU. Caller owns/zeroizes the output; on failure the entire
/// output slice is erased, so partially encoded private data cannot escape.
pub fn encode(message: &Message<'_>, output: &mut [u8]) -> Result<usize, Error> {
    let result = encode_inner(message, output);
    if result.is_err() {
        output.zeroize();
    }
    result
}
fn encode_inner(message: &Message<'_>, output: &mut [u8]) -> Result<usize, Error> {
    message.validate()?;
    let capacity = output.len().min(MAX_PDU);
    let mut w = Writer {
        data: &mut output[..capacity],
        pos: 0,
    };
    w.bytes(&[0x8c, message.kind as u8])?;
    w.text_header(0x98, message.transaction_id, false)?;
    w.bytes(&[0x8d, message.version | 128])?;
    if let Some(from) = message.from {
        // Address profile is ASCII, so no WSP quote is necessary.
        w.byte(0x89)?;
        let encoded_len = from.len() + 2;
        let length_bytes = if encoded_len <= 30 {
            1
        } else {
            1 + (usize::BITS - encoded_len.leading_zeros()).div_ceil(7) as usize
        };
        w.length(1 + length_bytes + encoded_len)?;
        w.byte(0x80)?;
        w.encoded(from)?;
    } else if message.kind == Kind::SendRequest {
        w.bytes(&[0x89, 1, 0x81])?;
    }
    for to in message.to.iter().flatten() {
        w.text_header(0x97, Some(to), true)?;
    }
    w.text_header(0x96, message.subject, true)?;
    w.text_header(0x8b, message.message_id, false)?;
    w.long_header(0x85, message.date)?;
    w.octet_header(0x8a, message.message_class)?;
    w.long_header(0x8e, message.message_size)?;
    if let Some(seconds) = message.expiry_seconds {
        let bytes = ((64 - seconds.leading_zeros()).div_ceil(8)).max(1) as usize;
        w.byte(0x88)?;
        w.length(bytes + 2)?;
        w.byte(0x81)?;
        w.long(seconds)?;
    }
    w.text_header(0x83, message.content_location, false)?;
    let status_field = match message.kind {
        Kind::SendConfirmation => 0x92,
        Kind::RetrieveConfirmation => 0x99,
        _ => 0x95,
    };
    w.octet_header(status_field, message.status)?;
    w.text_header(
        if message.kind == Kind::RetrieveConfirmation {
            0x9a
        } else {
            0x93
        },
        message.response_text,
        true,
    )?;
    let yes_no = |value: bool| if value { 0x80 } else { 0x81 };
    w.octet_header(0x91, message.report_allowed.map(yes_no))?;
    w.octet_header(0x86, message.delivery_report.map(yes_no))?;
    w.octet_header(0x90, message.read_report.map(yes_no))?;
    w.octet_header(0x8f, message.priority)?;
    if w.pos > MAX_HEADERS {
        return Err(Error::Bounds);
    }
    if matches!(message.kind, Kind::SendRequest | Kind::RetrieveConfirmation) {
        w.bytes(&[0x84, 0xa3])?; // application/vnd.wap.multipart.mixed
        w.uintvar(message.parts.iter().flatten().count())?;
        for part in message.parts.iter().flatten() {
            let mut header = [0u8; 1024];
            let result = (|| {
                let mut h = Writer {
                    data: &mut header,
                    pos: 0,
                };
                let params = usize::from(part.charset.is_some()) * 2
                    + part.name.map_or(0, |n| {
                        n.len() + 2 + usize::from(n.as_bytes().first().is_some_and(|b| *b >= 128))
                    });
                if params > 0 {
                    h.length(part.media_type.len() + 1 + params)?;
                }
                h.text(part.media_type)?;
                if let Some(charset) = part.charset {
                    h.bytes(&[0x81, charset as u8 | 128])?;
                }
                if let Some(name) = part.name {
                    h.byte(0x85)?;
                    h.text(name)?;
                }
                h.text_header(0x8e, part.content_location, false)?;
                if let Some(id) = part.content_id {
                    h.bytes(&[0xc0, b'"'])?;
                    h.text(id)?;
                }
                let len = h.pos;
                w.uintvar(len)?;
                w.uintvar(part.data.len())?;
                w.bytes(&header[..len])?;
                w.bytes(part.data)
            })();
            header.zeroize();
            result?;
        }
    }
    Ok(w.pos)
}

fn read_media<'a>(r: &mut Reader<'a>) -> Result<&'a str, Error> {
    if r.peek()? < 128 {
        return r.text(127);
    }
    match r.byte()? {
        0x83 => Ok("text/plain"),
        0x82 => Ok("text/html"),
        0x9d => Ok("image/gif"),
        0x9e => Ok("image/jpeg"),
        0xa0 => Ok("image/png"),
        0xa1 => Ok("image/vnd.wap.wbmp"),
        0xa3 => Ok("application/vnd.wap.multipart.mixed"),
        0xbe => Ok(MIME),
        _ => Err(Error::Unsupported),
    }
}
fn content_type<'a>(r: &mut Reader<'a>) -> Result<(&'a str, Option<u16>, Option<&'a str>), Error> {
    if r.peek()? > 31 {
        return Ok((read_media(r)?, None, None));
    }
    let len = r.length()?;
    if len > 512 {
        return Err(Error::Bounds);
    }
    let mut inner = Reader::new(r.take(len)?);
    let media = read_media(&mut inner)?;
    let mut charset = None;
    let mut name = None;
    while !inner.done() {
        match inner.byte()? {
            0x81 if charset.is_none() => {
                let value = inner.integer()?;
                if value != 3 && value != 106 {
                    return Err(Error::Unsupported);
                }
                charset = Some(value as u16);
            }
            0x85 | 0x97 if name.is_none() => {
                name = Some(inner.text(128)?);
            }
            _ => return Err(Error::Unsupported),
        }
    }
    Ok((media, charset, name))
}

/// Decode only fully validated, bounded PDUs. No partial result is published.
pub fn decode(input: &[u8]) -> Result<Message<'_>, Error> {
    decode_internal(input, false).map(|(message, _)| message)
}
fn decode_internal(input: &[u8], header_only: bool) -> Result<(Message<'_>, Option<usize>), Error> {
    if input.len() > MAX_PDU {
        return Err(Error::Bounds);
    }
    let mut r = Reader::new(input);
    if r.byte()? != 0x8c {
        return Err(Error::Invalid);
    }
    let mut m = Message::new(Kind::parse(r.byte()?)?);
    if r.peek()? == 0x98 {
        r.byte()?;
        m.transaction_id = Some(r.text(MAX_TRANSACTION_ID)?);
    }
    if r.byte()? != 0x8d {
        return Err(Error::Invalid);
    }
    let version = r.byte()?;
    if version & 128 == 0 {
        return Err(Error::Invalid);
    }
    m.version = version & 127;
    let mut seen = 0u64;
    let mut to = 0;
    let mut from_seen = false;
    let mut body_seen = false;
    while !r.done() {
        if r.pos > MAX_HEADERS {
            return Err(Error::Bounds);
        }
        let field = r.byte()?;
        if !(0x80..=0xbf).contains(&field) {
            return Err(Error::Unsupported);
        }
        let bit = 1u64 << (field & 63);
        if field != 0x97 && seen & bit != 0 {
            return Err(Error::Invalid);
        }
        seen |= bit;
        match field {
            0x89 => {
                from_seen = true;
                let len = r.length()?;
                let mut inner = Reader::new(r.take(len)?);
                match inner.byte()? {
                    0x80 => m.from = Some(inner.encoded(128)?),
                    0x81 if m.kind == Kind::SendRequest => {}
                    _ => return Err(Error::Invalid),
                }
                inner.finish()?;
            }
            0x97 => {
                if to == MAX_RECIPIENTS {
                    return Err(Error::Bounds);
                }
                m.to[to] = Some(r.encoded(128)?);
                to += 1;
            }
            0x96 => m.subject = Some(r.encoded(256)?),
            0x8b => m.message_id = Some(r.text(256)?),
            0x85 => m.date = Some(r.long()?),
            0x8a => m.message_class = Some(r.byte()?),
            0x8e => m.message_size = Some(r.long()?),
            0x88 => {
                let len = r.length()?;
                let mut inner = Reader::new(r.take(len)?);
                if inner.byte()? != 0x81 {
                    return Err(Error::Unsupported);
                }
                m.expiry_seconds = Some(inner.long()?);
                inner.finish()?;
            }
            0x83 => m.content_location = Some(r.text(512)?),
            0x92 if m.kind == Kind::SendConfirmation => m.status = Some(r.byte()?),
            0x99 if m.kind == Kind::RetrieveConfirmation => m.status = Some(r.byte()?),
            0x95 if m.kind == Kind::NotifyResponse => m.status = Some(r.byte()?),
            0x93 if m.kind == Kind::SendConfirmation => m.response_text = Some(r.encoded(256)?),
            0x9a if m.kind == Kind::RetrieveConfirmation => m.response_text = Some(r.encoded(256)?),
            0x91 => m.report_allowed = Some(r.yes_no()?),
            0x86 => m.delivery_report = Some(r.yes_no()?),
            0x90 => m.read_report = Some(r.yes_no()?),
            0x8f => m.priority = Some(r.byte()?),
            0x84 => {
                let (media, charset, name) = content_type(&mut r)?;
                if !media.eq_ignore_ascii_case("application/vnd.wap.multipart.mixed")
                    || charset.is_some()
                    || name.is_some()
                {
                    return Err(Error::Unsupported);
                }
                if r.pos > MAX_HEADERS {
                    return Err(Error::Bounds);
                }
                if header_only {
                    if !matches!(m.kind, Kind::SendRequest | Kind::RetrieveConfirmation)
                        || (m.kind == Kind::SendRequest && !from_seen)
                    {
                        return Err(Error::Invalid);
                    }
                    m.validate_fields()?;
                    return Ok((m, Some(r.pos)));
                }
                let parts = r.uintvar()?;
                if parts == 0 || parts > MAX_PARTS {
                    return Err(Error::Bounds);
                }
                for part in m.parts.iter_mut().take(parts) {
                    let header_len = r.uintvar()?;
                    let data_len = r.uintvar()?;
                    if header_len > 1024 {
                        return Err(Error::Bounds);
                    }
                    let mut h = Reader::new(r.take(header_len)?);
                    let (media_type, charset, name) = content_type(&mut h)?;
                    let mut content_location = None;
                    let mut content_id = None;
                    while !h.done() {
                        match h.byte()? {
                            0x8e if content_location.is_none() => {
                                content_location = Some(h.text(256)?)
                            }
                            0xc0 if content_id.is_none() => {
                                if h.byte()? != b'"' {
                                    return Err(Error::Invalid);
                                }
                                content_id = Some(h.text(128)?);
                            }
                            _ => return Err(Error::Unsupported),
                        }
                    }
                    *part = Some(Part {
                        media_type,
                        charset,
                        name,
                        content_location,
                        content_id,
                        data: r.take(data_len)?,
                    });
                }
                body_seen = true;
                break;
            }
            _ => return Err(Error::Unsupported),
        }
    }
    if r.pos > MAX_HEADERS && !body_seen {
        return Err(Error::Bounds);
    }
    r.finish()?;
    if m.kind == Kind::SendRequest && !from_seen {
        return Err(Error::Invalid);
    }
    m.validate()?;
    Ok((m, None))
}

/// Unconfirmed WSP Push on an already reassembled/admitted WDP port. The
/// optional X-Wap-Application-Id must be x-wap-application:mms.ua (code 4).
/// Session, confirmed push and other application headers are refused.
pub fn decode_push(input: &[u8]) -> Result<Message<'_>, Error> {
    decode(push_payload(input)?)
}
/// Return the validated MM1 notification bytes for durable storage; no URL is
/// fetched and no consent is implied by this pure protocol validation.
pub fn push_payload(input: &[u8]) -> Result<&[u8], Error> {
    if input.len() > MAX_PDU {
        return Err(Error::Bounds);
    }
    let mut r = Reader::new(input);
    r.byte()?; // WSP transaction ID is not the MM1 transaction ID.
    if r.byte()? != 0x06 {
        return Err(Error::Unsupported);
    }
    let len = r.uintvar()?;
    if len > MAX_HEADERS {
        return Err(Error::Bounds);
    }
    let mut h = Reader::new(r.take(len)?);
    let (media, charset, name) = content_type(&mut h)?;
    if !media.eq_ignore_ascii_case(MIME) || charset.is_some() || name.is_some() {
        return Err(Error::Unsupported);
    }
    if !h.done() && (h.byte()? != 0xaf || h.integer()? != 4) {
        return Err(Error::Unsupported);
    }
    h.finish()?;
    let message = decode(&input[r.pos..])?;
    if message.kind != Kind::Notification {
        return Err(Error::Unsupported);
    }
    Ok(&input[r.pos..])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub serial: u64,
    pub binding: Binding,
    pub profile_revision: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Get,
    Post,
}

/// Borrowed for the duration of `Transport::begin`. Any retained transport
/// copy is private, bounded by `max_response`/MAX_PDU, and erased on cancellation.
pub struct Request<'a> {
    pub profile: &'a Profile,
    pub method: Method,
    pub url: &'a HttpUrl,
    pub body: &'a [u8],
    pub max_response: usize,
    pub deadline_micros: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Response {
    pub ticket: Ticket,
    pub http_status: u16,
    /// True only for the parsed HTTP media type application/vnd.wap.mms-message.
    pub mms_content_type: bool,
    pub len: usize,
}

/// Nonblocking, service-only interface. Each call performs a bounded work
/// quantum. The implementation owns real APN routing, proxy HTTP, TLS server
/// validation and bounded receive accumulation. It must not follow redirects,
/// switch SIMs, retry POSTs, or treat HTTP success as MMS acceptance.
pub trait Transport {
    /// Errors other than OutcomeUnknown guarantee that no request was sent.
    fn begin(&mut self, ticket: Ticket, request: Request<'_>) -> Result<(), Error>;
    /// None means pending. Response bytes are complete (not a partial PDU).
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<Response>, Error>;
    /// Stop/retire the ticket and erase retained private buffers; this cannot
    /// retract a POST already received by the MMSC or prove radio power-off.
    fn cancel(&mut self, ticket: Ticket);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetrievalMode {
    Immediate,
    Deferred,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationDecision {
    Deferred,
    Rejected,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Operation {
    Send,
    Retrieve(RetrievalMode),
    Notify,
    Ack,
    AwaitCommit(Option<Kind>),
}
struct Active {
    ticket: Ticket,
    operation: Operation,
    transaction_id: Text<MAX_TRANSACTION_ID>,
    version: u8,
    deadline: u64,
}

/// Successful SendConfirmation proves MMSC submission only. Received is a
/// volatile, unacknowledged PDU; persist it before `acknowledge_committed`.
pub enum Progress<'a> {
    Pending,
    Submitted {
        ticket: Ticket,
        message_id: &'a str,
    },
    Received {
        ticket: Ticket,
        /// Complete validated PDU; `decode` provides borrowed attachment views.
        pdu: &'a [u8],
    },
    ControlAccepted {
        ticket: Ticket,
    },
}

/// One exclusive transport transaction, under 256 bytes excluding T. No body
/// copies, queue, retry loop, implicit permission, or claim of network readiness.
/// All time values are monotonic microseconds. Caller admission must cover the
/// selected SIM, data charges, roaming and private-content access on every call.
/// On lock/revocation call revoke() and erase caller-owned PDU/response buffers.
pub struct Client<T: Transport> {
    transport: T,
    active: Option<Active>,
    next_serial: Option<u64>,
    last_now: u64,
}
impl<T: Transport> Client<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            active: None,
            next_serial: Some(1),
            last_now: 0,
        }
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.active.as_ref().map(|a| a.deadline)
    }
    pub fn ticket(&self) -> Option<Ticket> {
        self.active.as_ref().map(|a| a.ticket)
    }
    fn begin(&mut self, ticket: Ticket, request: Request<'_>) -> Result<(), Error> {
        if let Err(error) = self.transport.begin(ticket, request) {
            self.transport.cancel(ticket);
            if error == Error::OutcomeUnknown {
                self.revoke();
            }
            return Err(error);
        }
        Ok(())
    }
    fn failed(&mut self, error: Error) -> Error {
        if self.revoke() {
            Error::OutcomeUnknown
        } else {
            error
        }
    }
    fn clock(&mut self, now: u64) -> Result<(), Error> {
        if now < self.last_now {
            return Err(self.failed(Error::Invalid));
        }
        self.last_now = now;
        if self.active.as_ref().is_some_and(|a| now >= a.deadline) {
            let unknown = self
                .active
                .as_ref()
                .is_some_and(|a| a.operation == Operation::Send);
            self.revoke();
            return Err(if unknown {
                Error::OutcomeUnknown
            } else {
                Error::Timeout
            });
        }
        Ok(())
    }
    fn check(&mut self, profile: &Profile, binding: Binding, now: u64) -> Result<(), Error> {
        self.clock(now)?;
        if let Err(error) = profile.select(binding, Role::Mms) {
            return Err(self.failed(error));
        }
        if self.active.as_ref().is_some_and(|a| {
            a.ticket.binding != binding || a.ticket.profile_revision != profile.revision()
        }) {
            return Err(self.failed(Error::Stale));
        }
        Ok(())
    }
    fn reserve(
        &mut self,
        profile: &Profile,
        binding: Binding,
        now: u64,
        timeout: u64,
    ) -> Result<(Ticket, u64), Error> {
        self.check(profile, binding, now)?;
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        if timeout == 0 {
            return Err(Error::Invalid);
        }
        let deadline = now.checked_add(timeout).ok_or(Error::Bounds)?;
        let serial = self.next_serial.ok_or(Error::Exhausted)?;
        self.next_serial = serial.checked_add(1);
        Ok((
            Ticket {
                serial,
                binding,
                profile_revision: profile.revision(),
            },
            deadline,
        ))
    }
    /// No automatic retry: intent and ticket outcomes belong in a durable outbox.
    pub fn submit(
        &mut self,
        profile: &Profile,
        binding: Binding,
        pdu: &[u8],
        now: u64,
        timeout: u64,
    ) -> Result<Ticket, Error> {
        self.check(profile, binding, now)?;
        let message = decode(pdu)?;
        if message.kind != Kind::SendRequest {
            return Err(Error::Invalid);
        }
        let settings = profile.mms().ok_or(Error::Unsupported)?;
        if pdu.len() > settings.max_bytes() {
            return Err(Error::Bounds);
        }
        let transaction_id = Text::new(message.transaction_id.ok_or(Error::Invalid)?)?;
        let (ticket, deadline) = self.reserve(profile, binding, now, timeout)?;
        self.begin(
            ticket,
            Request {
                profile,
                method: Method::Post,
                url: settings.mmsc(),
                body: pdu,
                max_response: settings.max_bytes(),
                deadline_micros: deadline,
            },
        )?;
        self.active = Some(Active {
            ticket,
            operation: Operation::Send,
            transaction_id,
            version: message.version,
            deadline,
        });
        Ok(ticket)
    }
    /// The original receipt timestamp prevents repeatedly extending notification
    /// expiry. Only the configured MMSC origin is admitted; redirects are refused.
    #[allow(clippy::too_many_arguments)]
    pub fn retrieve(
        &mut self,
        profile: &Profile,
        binding: Binding,
        notification: &Message<'_>,
        received_at: u64,
        mode: RetrievalMode,
        now: u64,
        timeout: u64,
    ) -> Result<Ticket, Error> {
        self.check(profile, binding, now)?;
        notification.validate()?;
        if notification.kind != Kind::Notification || received_at > now {
            return Err(Error::Invalid);
        }
        let expires = received_at
            .checked_add(
                notification
                    .expiry_seconds
                    .ok_or(Error::Invalid)?
                    .checked_mul(1_000_000)
                    .ok_or(Error::Bounds)?,
            )
            .ok_or(Error::Bounds)?;
        if now >= expires {
            return Err(Error::Timeout);
        }
        let settings = profile.mms().ok_or(Error::Unsupported)?;
        if notification.message_size.ok_or(Error::Invalid)? > settings.max_bytes() as u64 {
            return Err(Error::Bounds);
        }
        let url = HttpUrl::new(notification.content_location.ok_or(Error::Invalid)?)?;
        if !settings.permits(&url) {
            return Err(Error::Forbidden);
        }
        let transaction_id = Text::new(notification.transaction_id.ok_or(Error::Invalid)?)?;
        let (ticket, deadline) = self.reserve(profile, binding, now, timeout)?;
        let deadline = deadline.min(expires);
        self.begin(
            ticket,
            Request {
                profile,
                method: Method::Get,
                url: &url,
                body: &[],
                max_response: settings.max_bytes(),
                deadline_micros: deadline,
            },
        )?;
        self.active = Some(Active {
            ticket,
            operation: Operation::Retrieve(mode),
            transaction_id,
            version: notification.version,
            deadline,
        });
        Ok(ticket)
    }
    pub fn notify(
        &mut self,
        profile: &Profile,
        binding: Binding,
        notification: &Message<'_>,
        decision: NotificationDecision,
        now: u64,
        timeout: u64,
    ) -> Result<Ticket, Error> {
        self.check(profile, binding, now)?;
        notification.validate()?;
        if notification.kind != Kind::Notification {
            return Err(Error::Invalid);
        }
        let transaction_id = Text::new(notification.transaction_id.ok_or(Error::Invalid)?)?;
        let (ticket, deadline) = self.reserve(profile, binding, now, timeout)?;
        let mut message = Message::new(Kind::NotifyResponse);
        message.version = notification.version;
        message.transaction_id = Some(transaction_id.as_str());
        message.status = Some(match decision {
            NotificationDecision::Deferred => 0x83,
            NotificationDecision::Rejected => 0x82,
        });
        message.report_allowed = Some(false);
        self.control(profile, ticket, deadline, &message)?;
        self.active = Some(Active {
            ticket,
            operation: Operation::Notify,
            transaction_id,
            version: notification.version,
            deadline,
        });
        Ok(ticket)
    }
    fn control(
        &mut self,
        profile: &Profile,
        ticket: Ticket,
        deadline: u64,
        message: &Message<'_>,
    ) -> Result<(), Error> {
        let settings = profile.mms().ok_or(Error::Unsupported)?;
        let mut scratch = [0u8; 128];
        let result = (|| {
            let len = encode(message, &mut scratch)?;
            if len > settings.max_bytes() {
                return Err(Error::Bounds);
            }
            self.begin(
                ticket,
                Request {
                    profile,
                    method: Method::Post,
                    url: settings.mmsc(),
                    body: &scratch[..len],
                    max_response: settings.max_bytes(),
                    deadline_micros: deadline,
                },
            )
        })();
        scratch.zeroize();
        result
    }
    /// One transport poll; no polling loop. The caller owns and must erase output
    /// on lock and after consuming it, including rejected/truncated responses.
    pub fn poll<'a>(
        &mut self,
        profile: &Profile,
        binding: Binding,
        now: u64,
        output: &'a mut [u8],
    ) -> Result<Progress<'a>, Error> {
        self.check(profile, binding, now)?;
        let active = self.active.as_ref().ok_or(Error::Stale)?;
        if matches!(active.operation, Operation::AwaitCommit(_)) {
            return Ok(Progress::Pending);
        }
        let response = match self.transport.poll(output) {
            Ok(None) => return Ok(Progress::Pending),
            Ok(Some(response)) => response,
            Err(error) => {
                return Err(self.failed(error));
            }
        };
        let active = self.active.as_ref().ok_or(Error::Stale)?;
        if response.ticket != active.ticket {
            return Err(Error::Stale);
        }
        let max = profile.mms().ok_or(Error::Unsupported)?.max_bytes();
        if response.len > output.len() || response.len > max {
            return Err(self.failed(Error::Bounds));
        }
        if !(200..300).contains(&response.http_status) {
            return Err(self.failed(Error::Rejected));
        }
        let ticket = active.ticket;
        if matches!(active.operation, Operation::Notify | Operation::Ack) {
            if response.len != 0 {
                self.revoke();
                return Err(Error::Invalid);
            }
            self.active = None;
            return Ok(Progress::ControlAccepted { ticket });
        }
        if !response.mms_content_type {
            return Err(self.failed(Error::Invalid));
        }
        let message = match decode(&output[..response.len]) {
            Ok(message) => message,
            Err(error) => {
                return Err(self.failed(error));
            }
        };
        let active = self.active.as_mut().ok_or(Error::Stale)?;
        match active.operation {
            Operation::Send => {
                if message.kind != Kind::SendConfirmation
                    || message.transaction_id != Some(active.transaction_id.as_str())
                {
                    return Err(self.failed(Error::Stale));
                }
                if message.status != Some(0x80) {
                    self.active = None;
                    return Err(Error::Rejected);
                }
                let message_id = message.message_id.ok_or(Error::Invalid)?;
                self.active = None;
                Ok(Progress::Submitted { ticket, message_id })
            }
            Operation::Retrieve(mode) => {
                if message.kind != Kind::RetrieveConfirmation {
                    self.revoke();
                    return Err(Error::Invalid);
                }
                if message.status.unwrap_or(0x80) != 0x80 {
                    self.active = None;
                    return Err(Error::Rejected);
                }
                let reply = match mode {
                    RetrievalMode::Immediate => {
                        if message
                            .transaction_id
                            .is_some_and(|id| id != active.transaction_id.as_str())
                        {
                            self.revoke();
                            return Err(Error::Stale);
                        }
                        Some(Kind::NotifyResponse)
                    }
                    RetrievalMode::Deferred => {
                        if let Some(id) = message.transaction_id {
                            active.transaction_id = Text::new(id)?;
                            Some(Kind::Acknowledge)
                        } else {
                            None
                        }
                    }
                };
                active.version = message.version;
                active.operation = Operation::AwaitCommit(reply);
                Ok(Progress::Received {
                    ticket,
                    pdu: &output[..response.len],
                })
            }
            _ => Err(Error::Invalid),
        }
    }
    /// Invoke only after durable commit of exactly the Received ticket. A failed
    /// or timed-out commit must use revoke, never this method. No response can
    /// trigger an acknowledgement on its own. False is the privacy default for
    /// delivery reports; callers must explicitly choose their admitted policy.
    /// Returns a fresh ticket for the acknowledgement HTTP transaction, or None
    /// when deferred retrieval did not request an acknowledgement. Reusing the
    /// retrieval ticket would let a delayed GET response complete the POST.
    pub fn acknowledge_committed(
        &mut self,
        profile: &Profile,
        binding: Binding,
        ticket: Ticket,
        report_allowed: bool,
        now: u64,
    ) -> Result<Option<Ticket>, Error> {
        self.check(profile, binding, now)?;
        let active = self.active.as_ref().ok_or(Error::Stale)?;
        if active.ticket != ticket {
            return Err(Error::Stale);
        }
        let Operation::AwaitCommit(reply) = active.operation else {
            return Err(Error::Invalid);
        };
        let Some(kind) = reply else {
            self.active = None;
            return Ok(None);
        };
        let transaction_id = Text::<MAX_TRANSACTION_ID>::new(active.transaction_id.as_str())?;
        let mut message = Message::new(kind);
        message.version = active.version;
        message.transaction_id = Some(transaction_id.as_str());
        message.report_allowed = Some(report_allowed);
        if kind == Kind::NotifyResponse {
            message.status = Some(0x81);
        }
        let deadline = active.deadline;
        let serial = self.next_serial.ok_or(Error::Exhausted)?;
        self.next_serial = serial.checked_add(1);
        let acknowledgement = Ticket { serial, ..ticket };
        self.control(profile, acknowledgement, deadline, &message)?;
        if let Some(active) = self.active.as_mut() {
            active.operation = Operation::Ack;
            active.ticket = acknowledgement;
        }
        Ok(Some(acknowledgement))
    }
    /// Returns whether a send may already have reached the MMSC. Never retries
    /// that submission automatically. IDs are wiped by Text::drop.
    pub fn revoke(&mut self) -> bool {
        if let Some(active) = self.active.take() {
            self.transport.cancel(active.ticket);
            active.operation == Operation::Send
        } else {
            false
        }
    }
}
impl<T: Transport> Drop for Client<T> {
    fn drop(&mut self) {
        self.revoke();
    }
}
