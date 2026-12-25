//! Bounded SDP audio descriptions (RFC 8866). Negotiation and security policy
//! belong to the call owner; parsing an offer never admits its media transport.

use crate::{Error, sip::decimal};
use core::{
    fmt::Write,
    net::{Ipv4Addr, Ipv6Addr},
};
use zeroize::Zeroize;

pub const MAX_BYTES: usize = 8 * 1024;
pub const MAX_LINES: usize = 128;
pub const MAX_FORMATS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Address {
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Avp,
    Avpf,
    Savp,
    Savpf,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    SendRecv,
    SendOnly,
    RecvOnly,
    Inactive,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Format<'a> {
    pub payload: u8,
    pub encoding: Option<&'a str>,
    pub clock_hz: Option<u32>,
    pub channels: u8,
    pub parameters: Option<&'a str>,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Audio<'a> {
    pub address: Address,
    /// Zero is a rejected media section, never a usable UDP port.
    pub port: u16,
    pub profile: Profile,
    pub direction: Direction,
    pub packet_time_ms: Option<u16>,
    formats: [Option<Format<'a>>; MAX_FORMATS],
    format_count: usize,
}
impl<'a> Audio<'a> {
    pub fn formats(&self) -> impl Iterator<Item = &Format<'a>> {
        self.formats[..self.format_count].iter().flatten()
    }
    pub fn format(&self, payload: u8) -> Option<&Format<'a>> {
        self.formats().find(|f| f.payload == payload)
    }
}

/// A locally chosen media description. These fields are wire data, not codec,
/// bearer, or media-security admission. Session identity and revision come from
/// the call owner and must survive renegotiation of the same dialog.
pub struct Description<'a> {
    pub session_id: u64,
    pub revision: u64,
    pub address: Address,
    pub port: u16,
    pub profile: Profile,
    pub direction: Direction,
    pub packet_time_ms: Option<u16>,
    pub formats: &'a [Format<'a>],
}

/// Encodes a single audio section without allocation. An error erases the
/// written prefix. Validation is shared with the parser to prevent divergence.
pub fn encode<'a>(description: &Description<'_>, output: &'a mut [u8]) -> Result<&'a str, Error> {
    let mut writer = Writer { output, length: 0 };
    let result = encode_inner(description, &mut writer);
    if let Err(error) = result {
        writer.output[..writer.length].zeroize();
        return Err(error);
    }
    let text = core::str::from_utf8(&writer.output[..writer.length]).map_err(|_| Error::Syntax)?;
    if let Err(error) = parse(text) {
        writer.output[..writer.length].zeroize();
        return Err(error);
    }
    core::str::from_utf8(&writer.output[..writer.length]).map_err(|_| Error::Syntax)
}

fn encode_inner(description: &Description<'_>, writer: &mut Writer<'_>) -> Result<(), Error> {
    if description.formats.is_empty() || description.formats.len() > MAX_FORMATS {
        return Err(Error::Capacity);
    }
    for format in description.formats {
        if format
            .encoding
            .is_some_and(|value| value.is_empty() || !value.bytes().all(crate::sip::token))
            || format
                .parameters
                .is_some_and(|value| value.is_empty() || value.bytes().any(|b| b < 32 || b == 127))
            || format.encoding.is_some() != format.clock_hz.is_some()
        {
            return Err(Error::Syntax);
        }
    }
    writer
        .write_str("v=0\r\no=- ")
        .map_err(|_| Error::Capacity)?;
    write!(
        writer,
        "{} {} IN ",
        description.session_id, description.revision
    )
    .map_err(|_| Error::Capacity)?;
    address_text(writer, description.address)?;
    writer
        .write_str("\r\ns=-\r\nc=IN ")
        .map_err(|_| Error::Capacity)?;
    address_text(writer, description.address)?;
    let profile = match description.profile {
        Profile::Avp => "RTP/AVP",
        Profile::Avpf => "RTP/AVPF",
        Profile::Savp => "RTP/SAVP",
        Profile::Savpf => "RTP/SAVPF",
    };
    write!(
        writer,
        "\r\nt=0 0\r\nm=audio {} {}",
        description.port, profile
    )
    .map_err(|_| Error::Capacity)?;
    for format in description.formats {
        write!(writer, " {}", format.payload).map_err(|_| Error::Capacity)?;
    }
    let direction = match description.direction {
        Direction::SendRecv => "sendrecv",
        Direction::SendOnly => "sendonly",
        Direction::RecvOnly => "recvonly",
        Direction::Inactive => "inactive",
    };
    write!(writer, "\r\na={}\r\n", direction).map_err(|_| Error::Capacity)?;
    for format in description.formats {
        if let (Some(encoding), Some(clock)) = (format.encoding, format.clock_hz) {
            write!(
                writer,
                "a=rtpmap:{} {}/{}/{}\r\n",
                format.payload, encoding, clock, format.channels
            )
            .map_err(|_| Error::Capacity)?;
        }
        if let Some(parameters) = format.parameters {
            write!(writer, "a=fmtp:{} {}\r\n", format.payload, parameters)
                .map_err(|_| Error::Capacity)?;
        }
    }
    if let Some(ptime) = description.packet_time_ms {
        write!(writer, "a=ptime:{}\r\n", ptime).map_err(|_| Error::Capacity)?;
    }
    Ok(())
}

fn address_text(writer: &mut Writer<'_>, address: Address) -> Result<(), Error> {
    match address {
        Address::V4(address) => write!(writer, "IP4 {}", address),
        Address::V6(address) => write!(writer, "IP6 {}", address),
    }
    .map_err(|_| Error::Capacity)
}
struct Writer<'a> {
    output: &'a mut [u8],
    length: usize,
}
impl Write for Writer<'_> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let end = self
            .length
            .checked_add(text.len())
            .ok_or(core::fmt::Error)?;
        if end > self.output.len().min(MAX_BYTES) {
            return Err(core::fmt::Error);
        }
        self.output[self.length..end].copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

pub fn parse(input: &str) -> Result<Audio<'_>, Error> {
    if input.len() > MAX_BYTES {
        return Err(Error::Capacity);
    }
    if input
        .as_bytes()
        .iter()
        .any(|&b| (b < 32 && b != b'\r' && b != b'\n' && b != b'\t') || b == 127)
    {
        return Err(Error::Syntax);
    }
    let mut version = false;
    let mut origin = false;
    let mut name = false;
    let mut timing = false;
    let mut address = None;
    let mut session_direction = Direction::SendRecv;
    let mut session_direction_seen = false;
    let mut in_audio = false;
    let mut in_media = false;
    let mut audio = None;
    let mut audio_address = None;
    let mut media_address_seen = false;
    let mut media_direction_seen = false;
    let mut lines = 0;
    for raw in input.split_terminator('\n') {
        lines += 1;
        if lines > MAX_LINES {
            return Err(Error::Capacity);
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.len() < 2 || line.as_bytes()[1] != b'=' || line.contains('\r') {
            return Err(Error::Syntax);
        }
        let value = &line[2..];
        match line.as_bytes()[0] {
            b'v' => {
                if version || lines != 1 || value != "0" {
                    return Err(Error::Syntax);
                }
                version = true;
            }
            b'o' => {
                if origin || in_media {
                    return Err(Error::Duplicate);
                }
                let mut fields = value.split_ascii_whitespace();
                let user = fields.next().ok_or(Error::Syntax)?;
                let session = fields.next().ok_or(Error::Syntax)?;
                let revision = fields.next().ok_or(Error::Syntax)?;
                if user.is_empty()
                    || session.parse::<u64>().is_err()
                    || revision.parse::<u64>().is_err()
                    || fields.next() != Some("IN")
                {
                    return Err(Error::Syntax);
                }
                let family = fields.next().ok_or(Error::Syntax)?;
                let ip = fields.next().ok_or(Error::Syntax)?;
                parse_address(family, ip)?;
                if fields.next().is_some() {
                    return Err(Error::Syntax);
                }
                origin = true;
            }
            b's' => {
                if name || in_media || value.is_empty() {
                    return Err(Error::Syntax);
                }
                name = true;
            }
            b't' => {
                if in_media {
                    return Err(Error::Syntax);
                }
                let mut parts = value.split_ascii_whitespace();
                if parts.next().and_then(|s| s.parse::<u64>().ok()).is_none()
                    || parts.next().and_then(|s| s.parse::<u64>().ok()).is_none()
                    || parts.next().is_some()
                {
                    return Err(Error::Syntax);
                }
                timing = true;
            }
            b'c' => {
                let parsed = connection(value)?;
                if !in_media {
                    if address.replace(parsed).is_some() {
                        return Err(Error::Duplicate);
                    }
                } else if in_audio {
                    if media_address_seen {
                        return Err(Error::Duplicate);
                    }
                    media_address_seen = true;
                    audio_address = Some(parsed);
                }
            }
            b'm' => {
                if !version || !origin || !name || !timing {
                    return Err(Error::Missing);
                }
                in_media = true;
                let mut parts = value.split_ascii_whitespace();
                let media = parts.next().ok_or(Error::Syntax)?;
                in_audio = media == "audio";
                if !in_audio {
                    continue;
                }
                if audio.is_some() {
                    return Err(Error::Unsupported);
                }
                let port = decimal(parts.next().ok_or(Error::Syntax)?)?;
                if port > u32::from(u16::MAX) {
                    return Err(Error::Syntax);
                }
                let profile = match parts.next().ok_or(Error::Syntax)? {
                    "RTP/AVP" => Profile::Avp,
                    "RTP/AVPF" => Profile::Avpf,
                    "RTP/SAVP" => Profile::Savp,
                    "RTP/SAVPF" => Profile::Savpf,
                    _ => return Err(Error::Unsupported),
                };
                let mut formats = [None; MAX_FORMATS];
                let mut count = 0;
                for payload in parts {
                    let payload = decimal(payload)?;
                    if payload > 127 {
                        return Err(Error::Syntax);
                    }
                    if count == MAX_FORMATS {
                        return Err(Error::Capacity);
                    }
                    if formats[..count]
                        .iter()
                        .flatten()
                        .any(|f: &Format<'_>| f.payload == payload as u8)
                    {
                        return Err(Error::Duplicate);
                    }
                    formats[count] = Some(Format {
                        payload: payload as u8,
                        encoding: None,
                        clock_hz: None,
                        channels: 1,
                        parameters: None,
                    });
                    count += 1;
                }
                if count == 0 {
                    return Err(Error::Missing);
                }
                audio_address = address;
                audio = Some(Audio {
                    address: Address::V4(Ipv4Addr::UNSPECIFIED),
                    port: port as u16,
                    profile,
                    direction: session_direction,
                    packet_time_ms: None,
                    formats,
                    format_count: count,
                });
            }
            b'a' => {
                let direction = match value {
                    "sendrecv" => Some(Direction::SendRecv),
                    "sendonly" => Some(Direction::SendOnly),
                    "recvonly" => Some(Direction::RecvOnly),
                    "inactive" => Some(Direction::Inactive),
                    _ => None,
                };
                if let Some(direction) = direction {
                    if !in_media {
                        if session_direction_seen {
                            return Err(Error::Duplicate);
                        }
                        session_direction_seen = true;
                        session_direction = direction;
                    } else if in_audio {
                        if media_direction_seen {
                            return Err(Error::Duplicate);
                        }
                        media_direction_seen = true;
                        audio.as_mut().ok_or(Error::Missing)?.direction = direction;
                    }
                    continue;
                }
                if !in_audio {
                    continue;
                }
                let audio = audio.as_mut().ok_or(Error::Missing)?;
                if let Some(value) = value.strip_prefix("rtpmap:") {
                    let (payload, mapping) = value.split_once(' ').ok_or(Error::Syntax)?;
                    let payload = decimal(payload)?;
                    let format = audio
                        .formats
                        .iter_mut()
                        .flatten()
                        .find(|f| u32::from(f.payload) == payload)
                        .ok_or(Error::Syntax)?;
                    if format.encoding.is_some() {
                        return Err(Error::Duplicate);
                    }
                    let mut fields = mapping.split('/');
                    let encoding = fields.next().ok_or(Error::Syntax)?;
                    let clock_hz = decimal(fields.next().ok_or(Error::Syntax)?)?;
                    let channels = fields.next().map(decimal).transpose()?.unwrap_or(1);
                    if encoding.is_empty()
                        || !encoding.bytes().all(crate::sip::token)
                        || clock_hz == 0
                        || !(1..=8).contains(&channels)
                        || fields.next().is_some()
                    {
                        return Err(Error::Syntax);
                    }
                    format.encoding = Some(encoding);
                    format.clock_hz = Some(clock_hz);
                    format.channels = channels as u8;
                } else if let Some(value) = value.strip_prefix("fmtp:") {
                    let (payload, parameters) = value.split_once(' ').ok_or(Error::Syntax)?;
                    let payload = decimal(payload)?;
                    let format = audio
                        .formats
                        .iter_mut()
                        .flatten()
                        .find(|f| u32::from(f.payload) == payload)
                        .ok_or(Error::Syntax)?;
                    if parameters.is_empty() {
                        return Err(Error::Syntax);
                    }
                    if format.parameters.replace(parameters).is_some() {
                        return Err(Error::Duplicate);
                    }
                } else if let Some(value) = value.strip_prefix("ptime:") {
                    let ptime = decimal(value)?;
                    if ptime == 0 || ptime > 1000 {
                        return Err(Error::Unsupported);
                    }
                    if audio.packet_time_ms.replace(ptime as u16).is_some() {
                        return Err(Error::Duplicate);
                    }
                }
            }
            b'i' | b'u' | b'e' | b'p' | b'b' | b'r' | b'z' | b'k' => {}
            _ => return Err(Error::Unsupported),
        }
    }
    let mut audio = audio.ok_or(Error::Missing)?;
    audio.address = audio_address.ok_or(Error::Missing)?;
    for format in audio.formats() {
        if format.payload >= 96 && format.encoding.is_none() {
            return Err(Error::Missing);
        }
    }
    Ok(audio)
}

fn connection(value: &str) -> Result<Address, Error> {
    let mut parts = value.split_ascii_whitespace();
    if parts.next() != Some("IN") {
        return Err(Error::Unsupported);
    }
    let family = parts.next().ok_or(Error::Syntax)?;
    let address = parts.next().ok_or(Error::Syntax)?;
    if parts.next().is_some() {
        return Err(Error::Syntax);
    }
    parse_address(family, address)
}
fn parse_address(family: &str, address: &str) -> Result<Address, Error> {
    match family {
        "IP4" => address
            .parse::<Ipv4Addr>()
            .map(Address::V4)
            .map_err(|_| Error::Syntax),
        "IP6" => address
            .parse::<Ipv6Addr>()
            .map(Address::V6)
            .map_err(|_| Error::Syntax),
        _ => Err(Error::Unsupported),
    }
}
