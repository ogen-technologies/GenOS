//! Incremental, bounded AT line framing. Drivers retain transaction ownership;
//! unsolicited notifications are never treated as acknowledgements to commands.
use crate::{Error, Text, service::SimState};
use zeroize::Zeroize;

pub const MAX_LINE: usize = 512;
pub struct Decoder {
    bytes: [u8; MAX_LINE],
    len: usize,
    dropping: bool,
    cr: bool,
    prompt: bool,
}
impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Decoder {
    pub const fn new() -> Self {
        Self {
            bytes: [0; MAX_LINE],
            len: 0,
            dropping: false,
            cr: false,
            prompt: false,
        }
    }
    /// Enable only after the backend has issued AT+CMGS and awaits its prompt.
    pub fn expect_prompt(&mut self, expected: bool) {
        self.prompt = expected;
    }
    pub fn reset(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
        self.dropping = false;
        self.cr = false;
        self.prompt = false;
    }
    pub fn push(&mut self, byte: u8) -> Option<Result<Frame, Error>> {
        if byte == b'\n' {
            if self.dropping {
                self.clear_line();
                return Some(Err(Error::Bounds));
            }
            if self.len == 0 {
                self.clear_line();
                return None;
            }
            let text = core::str::from_utf8(&self.bytes[..self.len])
                .ok()
                .and_then(|s| Text::new(s).ok());
            self.clear_line();
            return Some(text.map(Frame::Line).ok_or(Error::Invalid));
        }
        if self.dropping {
            return None;
        }
        if byte == b'\r' {
            self.cr = true;
            return None;
        }
        if self.prompt && self.len == 0 && byte == b'>' {
            self.prompt = false;
            self.cr = false;
            return Some(Ok(Frame::SmsPrompt));
        }
        if self.cr || !(0x20..=0x7e).contains(&byte) || self.len == MAX_LINE {
            self.dropping = true;
            self.bytes.zeroize();
            self.len = 0;
            return None;
        }
        if self.len == 0 && byte == b' ' {
            return None;
        }
        self.bytes[self.len] = byte;
        self.len += 1;
        None
    }
    fn clear_line(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
        self.dropping = false;
        self.cr = false;
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        self.reset();
    }
}
#[derive(Debug, Eq, PartialEq)]
// Fixed 528-byte transfer value: boxing would allocate on every modem line.
#[allow(clippy::large_enum_variant)]
pub enum Frame {
    Line(Text<MAX_LINE>),
    SmsPrompt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Terminal {
    Ok,
    Error,
    NoCarrier,
    Busy,
    NoAnswer,
    NoDialtone,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Response<'a> {
    Terminal(Terminal),
    Ring,
    CmeError(u16),
    CmsError(u16),
    Sim(SimState),
    SmsSubmitted(u8),
    SmsStored {
        memory: &'a str,
        index: u16,
    },
    ReportStored {
        memory: &'a str,
        index: u16,
    },
    ReportDirect {
        length: u16,
    },
    PinRetries {
        puk: bool,
        remaining: u8,
    },
    /// The backend queries/reconciles the registration domain indicated here.
    Registration {
        domain: RegistrationDomain,
        status: u8,
    },
    Call {
        index: u16,
        incoming: bool,
        status: u8,
        voice: bool,
        multiparty: bool,
    },
    Other,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationDomain {
    Circuit,
    Packet,
    Eps,
    FiveGs,
}

pub fn parse(line: &str) -> Result<Response<'_>, Error> {
    if line.len() > MAX_LINE || !line.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(Error::Invalid);
    }
    let line = line.trim();
    match line {
        "OK" => return Ok(Response::Terminal(Terminal::Ok)),
        "ERROR" => return Ok(Response::Terminal(Terminal::Error)),
        "NO CARRIER" => return Ok(Response::Terminal(Terminal::NoCarrier)),
        "BUSY" => return Ok(Response::Terminal(Terminal::Busy)),
        "NO ANSWER" => return Ok(Response::Terminal(Terminal::NoAnswer)),
        "NO DIALTONE" => return Ok(Response::Terminal(Terminal::NoDialtone)),
        "RING" => return Ok(Response::Ring),
        _ => {}
    }
    if let Some(rest) = line.strip_prefix("+CME ERROR:") {
        return Ok(Response::CmeError(decimal(rest.trim())?));
    }
    if let Some(rest) = line.strip_prefix("+CMS ERROR:") {
        return Ok(Response::CmsError(decimal(rest.trim())?));
    }
    if let Some(rest) = line.strip_prefix("+CPIN:") {
        return Ok(Response::Sim(match rest.trim() {
            "READY" => SimState::Ready,
            "SIM PIN" => SimState::PinRequired,
            "SIM PUK" => SimState::PukRequired,
            _ => return Err(Error::Unsupported),
        }));
    }
    if let Some(rest) = line.strip_prefix("+CMGS:") {
        let mut fields = Fields::new(rest);
        let value = decimal(fields.next()?.ok_or(Error::Invalid)?)?;
        if value > 255 {
            return Err(Error::Invalid);
        }
        if fields.next()?.is_some() {
            return Err(Error::Unsupported);
        }
        return Ok(Response::SmsSubmitted(value as u8));
    }
    if let Some(rest) = line.strip_prefix("+CDS:") {
        let length = decimal(rest.trim())?;
        if length == 0 || length as usize > crate::sms::MAX_TPDU {
            return Err(Error::Bounds);
        }
        return Ok(Response::ReportDirect { length });
    }
    if let Some(rest) = line.strip_prefix("+CPINR:") {
        let mut fields = Fields::new(rest);
        let code = fields.next()?.ok_or(Error::Invalid)?;
        let code = if code.starts_with('"') {
            quoted(code)?
        } else {
            code
        };
        let puk = match code {
            "SIM PIN" => Some(false),
            "SIM PUK" => Some(true),
            _ => None,
        };
        let remaining = decimal(fields.next()?.ok_or(Error::Invalid)?)?;
        if remaining > 255 {
            return Err(Error::Bounds);
        }
        if let Some(default) = fields.next()?
            && decimal(default)? < remaining
        {
            return Err(Error::Invalid);
        }
        if fields.next()?.is_some() {
            return Err(Error::Invalid);
        }
        return Ok(match puk {
            Some(puk) => Response::PinRetries {
                puk,
                remaining: remaining as u8,
            },
            None => Response::Other,
        });
    }
    if let Some(rest) = line
        .strip_prefix("+CMTI:")
        .or_else(|| line.strip_prefix("+CDSI:"))
    {
        let mut fields = Fields::new(rest);
        let memory = fields.next()?.ok_or(Error::Invalid)?;
        let memory = quoted(memory)?;
        if !matches!(memory, "SM" | "ME" | "MT" | "SR" | "BM" | "TA") {
            return Err(Error::Unsupported);
        }
        let index = decimal(fields.next()?.ok_or(Error::Invalid)?)?;
        if fields.next()?.is_some() {
            return Err(Error::Invalid);
        }
        return Ok(if line.starts_with("+CDSI:") {
            Response::ReportStored { memory, index }
        } else {
            Response::SmsStored { memory, index }
        });
    }
    for (prefix, domain) in [
        ("+CREG:", RegistrationDomain::Circuit),
        ("+CGREG:", RegistrationDomain::Packet),
        ("+CEREG:", RegistrationDomain::Eps),
        ("+C5GREG:", RegistrationDomain::FiveGs),
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            let mut fields = Fields::new(rest);
            let first = decimal(fields.next()?.ok_or(Error::Invalid)?)?;
            let second = fields.next()?;
            // A query response is <n>,<stat>; URCs have <stat>,"<location>".
            let status =
                if let Some(value) = second.filter(|v| !v.starts_with('"') && !v.is_empty()) {
                    if first > 5 {
                        return Err(Error::Invalid);
                    }
                    decimal(value)?
                } else {
                    first
                };
            if status > 10 {
                return Err(Error::Unsupported);
            }
            while fields.next()?.is_some() {}
            return Ok(Response::Registration {
                domain,
                status: status as u8,
            });
        }
    }
    if let Some(rest) = line.strip_prefix("+CLCC:") {
        let mut f = Fields::new(rest);
        let index = decimal(f.next()?.ok_or(Error::Invalid)?)?;
        let direction = decimal(f.next()?.ok_or(Error::Invalid)?)?;
        let status = decimal(f.next()?.ok_or(Error::Invalid)?)?;
        let mode = decimal(f.next()?.ok_or(Error::Invalid)?)?;
        let mpty = decimal(f.next()?.ok_or(Error::Invalid)?)?;
        if index == 0 || direction > 1 || status > 6 || mode > 9 || mpty > 1 {
            return Err(Error::Invalid);
        }
        // Optional identity is validated structurally but never copied to the
        // public call projection. Access to it belongs to a separate private query.
        while f.next()?.is_some() {}
        return Ok(Response::Call {
            index,
            incoming: direction == 1,
            status: status as u8,
            voice: mode == 0,
            multiparty: mpty == 1,
        });
    }
    Ok(Response::Other)
}
fn decimal(s: &str) -> Result<u16, Error> {
    if s.is_empty() || s.len() > 5 {
        return Err(Error::Invalid);
    }
    s.bytes().try_fold(0u16, |v, b| {
        if b.is_ascii_digit() {
            v.checked_mul(10)
                .and_then(|v| v.checked_add((b - b'0') as u16))
                .ok_or(Error::Bounds)
        } else {
            Err(Error::Invalid)
        }
    })
}
fn quoted(s: &str) -> Result<&str, Error> {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(Error::Invalid)
}
struct Fields<'a> {
    rest: &'a str,
    done: bool,
}
impl<'a> Fields<'a> {
    fn new(rest: &'a str) -> Self {
        Self {
            rest: rest.trim(),
            done: false,
        }
    }
    fn next(&mut self) -> Result<Option<&'a str>, Error> {
        if self.done {
            return Ok(None);
        }
        if self.rest.is_empty() {
            self.done = true;
            return Ok(Some(""));
        }
        let mut quote = false;
        for (i, b) in self.rest.bytes().enumerate() {
            if b == b'"' {
                quote = !quote;
            }
            if b == b',' && !quote {
                let value = self.rest[..i].trim();
                self.rest = self.rest[i + 1..].trim();
                return Ok(Some(value));
            }
        }
        if quote {
            return Err(Error::Invalid);
        }
        let value = self.rest.trim();
        self.done = true;
        Ok(Some(value))
    }
}
