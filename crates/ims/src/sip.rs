//! SIP/2.0 framing and encoding (RFC 3261 sections 7, 18 and 20).
//!
//! The admitted wire profile is deliberately strict: CRLF line endings, no
//! obsolete header folding, at most 64 fields and an explicit Content-Length
//! on stream transports. Compact header names are recognised. Unknown headers
//! remain available to the caller, never silently rewritten.

use crate::Error;
use zeroize::Zeroize;

pub const MAX_HEADER_BYTES: usize = 8 * 1024;
pub const MAX_BODY_BYTES: usize = 16 * 1024;
pub const MAX_HEADERS: usize = 64;
pub const MAX_MESSAGE_BYTES: usize = MAX_HEADER_BYTES + MAX_BODY_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Datagram,
    Stream,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Register,
    Invite,
    Ack,
    Cancel,
    Bye,
    Options,
    Update,
    Prack,
    Subscribe,
    Notify,
    Message,
    Info,
    Refer,
    Publish,
}
impl Method {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Register => "REGISTER",
            Self::Invite => "INVITE",
            Self::Ack => "ACK",
            Self::Cancel => "CANCEL",
            Self::Bye => "BYE",
            Self::Options => "OPTIONS",
            Self::Update => "UPDATE",
            Self::Prack => "PRACK",
            Self::Subscribe => "SUBSCRIBE",
            Self::Notify => "NOTIFY",
            Self::Message => "MESSAGE",
            Self::Info => "INFO",
            Self::Refer => "REFER",
            Self::Publish => "PUBLISH",
        }
    }
    pub fn parse(input: &str) -> Result<Self, Error> {
        match input {
            "REGISTER" => Ok(Self::Register),
            "INVITE" => Ok(Self::Invite),
            "ACK" => Ok(Self::Ack),
            "CANCEL" => Ok(Self::Cancel),
            "BYE" => Ok(Self::Bye),
            "OPTIONS" => Ok(Self::Options),
            "UPDATE" => Ok(Self::Update),
            "PRACK" => Ok(Self::Prack),
            "SUBSCRIBE" => Ok(Self::Subscribe),
            "NOTIFY" => Ok(Self::Notify),
            "MESSAGE" => Ok(Self::Message),
            "INFO" => Ok(Self::Info),
            "REFER" => Ok(Self::Refer),
            "PUBLISH" => Ok(Self::Publish),
            value if !value.is_empty() && value.bytes().all(token) => Err(Error::Unsupported),
            _ => Err(Error::Syntax),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum StartLine<'a> {
    Request { method: Method, uri: &'a str },
    Response { status: u16, reason: &'a str },
}

#[derive(Clone, Copy)]
pub struct Header<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

#[derive(Clone, Copy)]
pub struct Message<'a> {
    pub start: StartLine<'a>,
    fields: &'a str,
    pub body: &'a [u8],
    wire_len: usize,
}

impl<'a> Message<'a> {
    /// Parses exactly one datagram, rejecting concatenated/trailing bytes.
    pub fn datagram(input: &'a [u8]) -> Result<Self, Error> {
        let message = parse_prefix(input, Transport::Datagram)?;
        if message.wire_len != input.len() {
            return Err(Error::Syntax);
        }
        Ok(message)
    }
    pub fn headers(&self) -> impl Iterator<Item = Header<'a>> {
        self.fields.split("\r\n").filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some(Header {
                name: name.trim_end_matches([' ', '\t']),
                value: value.trim_matches([' ', '\t']),
            })
        })
    }
    /// Returns a singleton field; duplicates, including compact aliases, fail.
    pub fn header(&self, name: &str) -> Result<Option<&'a str>, Error> {
        let mut result = None;
        for header in self.headers().filter(|h| header_name_eq(h.name, name)) {
            if result.replace(header.value).is_some() {
                return Err(Error::Duplicate);
            }
        }
        Ok(result)
    }
    /// Via is repeatable; transaction matching uses the first value only.
    pub fn top_via(&self) -> Option<&'a str> {
        self.headers()
            .find(|h| header_name_eq(h.name, "Via"))
            .map(|h| h.value.split(',').next().unwrap_or(h.value).trim())
    }
    pub const fn wire_len(&self) -> usize {
        self.wire_len
    }
    pub fn cseq(&self) -> Result<(u32, Method), Error> {
        let field = self.header("CSeq")?.ok_or(Error::Missing)?;
        let mut parts = field.split_ascii_whitespace();
        let number = decimal(parts.next().ok_or(Error::Syntax)?)?;
        if number >= (1 << 31) {
            return Err(Error::Syntax);
        }
        let method = Method::parse(parts.next().ok_or(Error::Syntax)?)?;
        if parts.next().is_some() {
            return Err(Error::Syntax);
        }
        if let StartLine::Request { method: actual, .. } = self.start
            && method != actual
        {
            return Err(Error::Syntax);
        }
        Ok((number, method))
    }
}

pub fn parse_prefix(input: &[u8], transport: Transport) -> Result<Message<'_>, Error> {
    let header_end = match input[..input.len().min(MAX_HEADER_BYTES)]
        .windows(4)
        .position(|v| v == b"\r\n\r\n")
    {
        Some(at) if at + 4 <= MAX_HEADER_BYTES => at + 4,
        Some(_) => return Err(Error::Capacity),
        None if input.len() >= MAX_HEADER_BYTES => return Err(Error::Capacity),
        None => return Err(Error::Incomplete),
    };
    let head = core::str::from_utf8(&input[..header_end - 4]).map_err(|_| Error::Syntax)?;
    // Reject bare CR/LF and control characters before exposing any field.
    for line in head.split("\r\n") {
        if line.bytes().any(|b| (b < 32 && b != b'\t') || b == 127) {
            return Err(Error::Syntax);
        }
    }
    let (first, fields) = head.split_once("\r\n").unwrap_or((head, ""));
    let start = parse_start(first)?;
    let mut count = 0;
    let mut content_length = None;
    for line in fields.split("\r\n").filter(|line| !line.is_empty()) {
        count += 1;
        if count > MAX_HEADERS {
            return Err(Error::Capacity);
        }
        if line.starts_with([' ', '\t']) {
            return Err(Error::Unsupported);
        }
        let (name, value) = line.split_once(':').ok_or(Error::Syntax)?;
        let name = name.trim_end_matches([' ', '\t']);
        if name.is_empty() || !name.bytes().all(token) {
            return Err(Error::Syntax);
        }
        if header_name_eq(name, "Content-Length") {
            let length = decimal(value.trim_matches([' ', '\t']))? as usize;
            if length > MAX_BODY_BYTES {
                return Err(Error::Capacity);
            }
            if content_length.replace(length).is_some() {
                return Err(Error::Duplicate);
            }
        }
    }
    let length = match (content_length, transport) {
        (Some(length), _) => length,
        (None, Transport::Stream) => return Err(Error::Missing),
        (None, Transport::Datagram) => input.len() - header_end,
    };
    if length > MAX_BODY_BYTES {
        return Err(Error::Capacity);
    }
    let end = header_end.checked_add(length).ok_or(Error::Capacity)?;
    let body = input.get(header_end..end).ok_or(Error::Incomplete)?;
    Ok(Message {
        start,
        fields,
        body,
        wire_len: end,
    })
}

fn parse_start(line: &str) -> Result<StartLine<'_>, Error> {
    if let Some(rest) = line.strip_prefix("SIP/2.0 ") {
        let (code, reason) = rest.split_once(' ').ok_or(Error::Syntax)?;
        if code.len() != 3 || !reason.bytes().all(|b| b >= 32 && b != 127) {
            return Err(Error::Syntax);
        }
        let status = decimal(code)?;
        if !(100..=699).contains(&status) {
            return Err(Error::Syntax);
        }
        return Ok(StartLine::Response {
            status: status as u16,
            reason,
        });
    }
    let mut parts = line.split(' ');
    let method = Method::parse(parts.next().ok_or(Error::Syntax)?)?;
    let uri = parts.next().ok_or(Error::Syntax)?;
    if uri.is_empty()
        || uri.bytes().any(|b| b <= 32 || b == 127)
        || parts.next() != Some("SIP/2.0")
        || parts.next().is_some()
    {
        return Err(Error::Syntax);
    }
    Ok(StartLine::Request { method, uri })
}

pub(crate) fn decimal(value: &str) -> Result<u32, Error> {
    if value.is_empty() {
        return Err(Error::Syntax);
    }
    value.bytes().try_fold(0u32, |acc, b| {
        if !b.is_ascii_digit() {
            return Err(Error::Syntax);
        }
        acc.checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(b - b'0')))
            .ok_or(Error::Capacity)
    })
}

pub(crate) fn token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-.!%*_+`'~".contains(&b)
}

pub fn header_name_eq(left: &str, right: &str) -> bool {
    fn canonical(name: &str) -> &str {
        match name.as_bytes() {
            [b'v' | b'V'] => "Via",
            [b'f' | b'F'] => "From",
            [b't' | b'T'] => "To",
            [b'i' | b'I'] => "Call-ID",
            [b'm' | b'M'] => "Contact",
            [b'l' | b'L'] => "Content-Length",
            [b'c' | b'C'] => "Content-Type",
            [b'k' | b'K'] => "Supported",
            [b's' | b'S'] => "Subject",
            _ => name,
        }
    }
    canonical(left).eq_ignore_ascii_case(canonical(right))
}

/// One fixed stream accumulator. The caller drains complete messages before
/// appending further bytes; unread pipelined messages remain intact.
pub struct StreamDecoder<const N: usize = MAX_MESSAGE_BYTES> {
    bytes: [u8; N],
    used: usize,
    failed: bool,
}
impl<const N: usize> Default for StreamDecoder<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> StreamDecoder<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            used: 0,
            failed: false,
        }
    }
    pub fn push(&mut self, input: &[u8]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Stale);
        }
        let end = self.used.checked_add(input.len()).ok_or(Error::Capacity)?;
        if end > N {
            self.fail();
            return Err(Error::Capacity);
        }
        self.bytes[self.used..end].copy_from_slice(input);
        self.used = end;
        match self.message() {
            Ok(_) => Ok(()),
            Err(error) => {
                self.fail();
                Err(error)
            }
        }
    }
    pub fn message(&self) -> Result<Option<Message<'_>>, Error> {
        if self.failed {
            return Err(Error::Stale);
        }
        if self.used == 0 {
            return Ok(None);
        }
        match parse_prefix(&self.bytes[..self.used], Transport::Stream) {
            Ok(message) => Ok(Some(message)),
            Err(Error::Incomplete) => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub fn consume(&mut self) -> Result<(), Error> {
        let length = self.message()?.ok_or(Error::Incomplete)?.wire_len();
        self.bytes.copy_within(length..self.used, 0);
        let remaining = self.used - length;
        self.bytes[remaining..self.used].zeroize();
        self.used = remaining;
        Ok(())
    }
    /// Only use after the underlying connection has been discarded/replaced.
    pub fn reset(&mut self) {
        self.bytes.zeroize();
        self.used = 0;
        self.failed = false;
    }
    fn fail(&mut self) {
        self.bytes.zeroize();
        self.used = 0;
        self.failed = true;
    }
}
impl<const N: usize> Drop for StreamDecoder<N> {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

/// Bounded encoder; callers discard output after any error. User-provided
/// fields cannot inject lines or override the computed framing length.
pub struct Encoder<'a> {
    output: &'a mut [u8],
    used: usize,
    fields: usize,
}
impl<'a> Encoder<'a> {
    pub fn request(output: &'a mut [u8], method: Method, uri: &str) -> Result<Self, Error> {
        if uri.is_empty() || uri.bytes().any(|b| b <= 32 || b == 127) {
            return Err(Error::Syntax);
        }
        let mut writer = Self {
            output,
            used: 0,
            fields: 0,
        };
        writer.write(method.as_str().as_bytes())?;
        writer.write(b" ")?;
        writer.write(uri.as_bytes())?;
        writer.write(b" SIP/2.0\r\n")?;
        Ok(writer)
    }
    pub fn response(output: &'a mut [u8], status: u16, reason: &str) -> Result<Self, Error> {
        if !(100..=699).contains(&status) || reason.bytes().any(|b| b < 32 || b == 127) {
            return Err(Error::Syntax);
        }
        let mut writer = Self {
            output,
            used: 0,
            fields: 0,
        };
        writer.write(b"SIP/2.0 ")?;
        writer.number(u32::from(status))?;
        writer.write(b" ")?;
        writer.write(reason.as_bytes())?;
        writer.write(b"\r\n")?;
        Ok(writer)
    }
    pub fn header(&mut self, name: &str, value: &str) -> Result<(), Error> {
        if name.is_empty()
            || !name.bytes().all(token)
            || value.bytes().any(|b| (b < 32 && b != b'\t') || b == 127)
        {
            return Err(Error::Syntax);
        }
        if header_name_eq(name, "Content-Length") {
            return Err(Error::Duplicate);
        }
        if self.fields >= MAX_HEADERS - 1 {
            return Err(Error::Capacity);
        }
        self.write(name.as_bytes())?;
        self.write(b": ")?;
        self.write(value.as_bytes())?;
        self.write(b"\r\n")?;
        self.fields += 1;
        Ok(())
    }
    pub fn finish(mut self, body: &[u8]) -> Result<usize, Error> {
        if body.len() > MAX_BODY_BYTES {
            return Err(Error::Capacity);
        }
        self.write(b"Content-Length: ")?;
        self.number(body.len() as u32)?;
        self.write(b"\r\n\r\n")?;
        if self.used > MAX_HEADER_BYTES {
            return Err(Error::Capacity);
        }
        self.write(body)?;
        Ok(self.used)
    }
    fn number(&mut self, mut number: u32) -> Result<(), Error> {
        let mut digits = [0; 10];
        let mut offset = digits.len();
        loop {
            offset -= 1;
            digits[offset] = b'0' + (number % 10) as u8;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        self.write(&digits[offset..])
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let end = self.used.checked_add(bytes.len()).ok_or(Error::Capacity)?;
        self.output
            .get_mut(self.used..end)
            .ok_or(Error::Capacity)?
            .copy_from_slice(bytes);
        self.used = end;
        Ok(())
    }
}
