use super::{
    Credentials, Error, MESSAGE_BYTES, Result,
    buffer::{Queue, append, consume},
    value,
};
use alloc::{string::String, vec, vec::Vec};
use core::fmt::Write as _;
use gen_studio::{Method, Value};
use zeroize::Zeroizing;
const HEADER_BYTES: usize = 4096;
pub(crate) struct Http {
    bytes: Zeroizing<Vec<u8>>,
    body: Zeroizing<Vec<u8>>,
    head: Option<Head>,
    chunks: Chunk,
    interim: u8,
    finished: Option<Value>,
}
struct Head {
    status: u16,
    json: bool,
    body: Body,
}
enum Body {
    Length(usize),
    Chunked,
    Close,
}
enum Chunk {
    Length,
    Data(usize),
    Trailer,
}
impl Http {
    pub fn new(
        method: Method,
        path: &str,
        host: &str,
        credentials: &Credentials,
        input: &Value,
        queue: &mut Queue,
    ) -> Result<Self> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.bytes().any(|b| b <= 32 || b == 127 || b == b'#')
        {
            return Err(Error::Invalid);
        }
        let verb = match method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        };
        let body = if method == Method::Get {
            if input != &Value::Null {
                return Err(Error::Invalid);
            }
            Zeroizing::new(Vec::new())
        } else {
            value::encode(input)?
        };
        let auth = credentials.header()?;
        // This temporary contains no credential. The private header and body
        // enter only the final exact-sized buffer, which can never reallocate.
        let mut head = Zeroizing::new(String::new());
        head.try_reserve_exact(HEADER_BYTES)
            .map_err(|_| Error::Capacity)?;
        write!(&mut *head,
            "{verb} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, */*\r\nAccept-Encoding: identity\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ).map_err(|_|Error::Capacity)?;
        let header_length = head
            .len()
            .checked_add(auth.len())
            .and_then(|n| n.checked_add(2))
            .filter(|n| *n <= HEADER_BYTES)
            .ok_or(Error::Capacity)?;
        let length = header_length
            .checked_add(body.len())
            .filter(|n| *n <= MESSAGE_BYTES + HEADER_BYTES)
            .ok_or(Error::Capacity)?;
        let mut request = Zeroizing::new(Vec::new());
        request
            .try_reserve_exact(length)
            .map_err(|_| Error::Capacity)?;
        request.extend_from_slice(head.as_bytes());
        request.extend_from_slice(auth.as_bytes());
        request.extend_from_slice(b"\r\n");
        request.extend_from_slice(&body);
        queue.push(core::mem::take(&mut *request), method != Method::Get, false)?;
        Ok(Self {
            bytes: Zeroizing::new(Vec::new()),
            body: Zeroizing::new(Vec::new()),
            head: None,
            chunks: Chunk::Length,
            interim: 0,
            finished: None,
        })
    }
    pub fn receive(&mut self, bytes: &[u8]) -> Result<()> {
        if self.finished.is_some() {
            return if bytes.is_empty() {
                Ok(())
            } else {
                Err(Error::Protocol)
            };
        }
        append(&mut self.bytes, bytes, MESSAGE_BYTES + HEADER_BYTES)?;
        self.parse()
    }
    fn parse(&mut self) -> Result<()> {
        if self.head.is_none() {
            let Some(end) = self
                .bytes
                .windows(4)
                .position(|b| b == b"\r\n\r\n")
                .map(|n| n + 4)
            else {
                if self.bytes.len() > HEADER_BYTES {
                    return Err(Error::Capacity);
                }
                return Ok(());
            };
            if end > HEADER_BYTES {
                return Err(Error::Capacity);
            }
            let head = parse_head(&self.bytes[..end])?;
            consume(&mut self.bytes, end);
            if head.status < 200 {
                self.interim += 1;
                if self.interim > 4 || head.status == 101 {
                    return Err(Error::Protocol);
                }
                return self.parse();
            }
            self.head = Some(head);
        }
        let head = self.head.as_ref().ok_or(Error::Protocol)?;
        match head.body {
            Body::Length(n) => {
                if self.bytes.len() > n {
                    return Err(Error::Protocol);
                }
                if self.bytes.len() == n {
                    let bytes = Zeroizing::new(core::mem::take(&mut *self.bytes));
                    self.finish(&bytes)?;
                }
            }
            Body::Close => {}
            Body::Chunked => loop {
                match self.chunks {
                    Chunk::Length => {
                        let Some(end) = self.bytes.windows(2).position(|b| b == b"\r\n") else {
                            if self.bytes.len() > 80 {
                                return Err(Error::Protocol);
                            }
                            return Ok(());
                        };
                        if end == 0 || end > 80 {
                            return Err(Error::Protocol);
                        }
                        let line = core::str::from_utf8(&self.bytes[..end])
                            .map_err(|_| Error::Protocol)?;
                        let size = line.split(';').next().ok_or(Error::Protocol)?;
                        if size.is_empty()
                            || size.len() > 8
                            || !size.bytes().all(|b| b.is_ascii_hexdigit())
                        {
                            return Err(Error::Protocol);
                        }
                        let n = usize::from_str_radix(size, 16).map_err(|_| Error::Protocol)?;
                        if n > MESSAGE_BYTES - self.body.len() {
                            return Err(Error::Capacity);
                        }
                        consume(&mut self.bytes, end + 2);
                        self.chunks = if n == 0 {
                            Chunk::Trailer
                        } else {
                            Chunk::Data(n)
                        };
                    }
                    Chunk::Data(n) => {
                        if self.bytes.len() < n + 2 {
                            return Ok(());
                        }
                        if &self.bytes[n..n + 2] != b"\r\n" {
                            return Err(Error::Protocol);
                        }
                        append(&mut self.body, &self.bytes[..n], MESSAGE_BYTES)?;
                        consume(&mut self.bytes, n + 2);
                        self.chunks = Chunk::Length;
                    }
                    Chunk::Trailer => {
                        if self.bytes.starts_with(b"\r\n") {
                            if self.bytes.len() != 2 {
                                return Err(Error::Protocol);
                            }
                            let bytes = Zeroizing::new(core::mem::take(&mut *self.body));
                            self.finish(&bytes)?;
                            break;
                        }
                        let Some(end) = self
                            .bytes
                            .windows(4)
                            .position(|b| b == b"\r\n\r\n")
                            .map(|n| n + 4)
                        else {
                            if self.bytes.len() > HEADER_BYTES {
                                return Err(Error::Capacity);
                            }
                            return Ok(());
                        };
                        if end != self.bytes.len() || end > HEADER_BYTES {
                            return Err(Error::Protocol);
                        }
                        for line in core::str::from_utf8(&self.bytes[..end - 2])
                            .map_err(|_| Error::Protocol)?
                            .split("\r\n")
                            .filter(|l| !l.is_empty())
                        {
                            let (name, val) = line.split_once(':').ok_or(Error::Protocol)?;
                            if name.eq_ignore_ascii_case("content-length")
                                || name.eq_ignore_ascii_case("transfer-encoding")
                                || !header_name(name)
                                || invalid_value(val)
                            {
                                return Err(Error::Protocol);
                            }
                        }
                        let bytes = Zeroizing::new(core::mem::take(&mut *self.body));
                        self.finish(&bytes)?;
                        break;
                    }
                }
            },
        }
        Ok(())
    }
    fn finish(&mut self, bytes: &[u8]) -> Result<()> {
        let head = self.head.as_ref().ok_or(Error::Protocol)?;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            value::decode(bytes, head.json)?
        };
        self.finished = Some(Value::Object(vec![
            ("status".into(), Value::Integer(i64::from(head.status))),
            ("body".into(), body),
        ]));
        Ok(())
    }
    pub fn eof(&mut self) -> Result<()> {
        if self.finished.is_some() {
            return Ok(());
        }
        if self
            .head
            .as_ref()
            .is_some_and(|h| matches!(h.body, Body::Close))
        {
            let bytes = Zeroizing::new(core::mem::take(&mut *self.bytes));
            self.finish(&bytes)
        } else {
            Err(Error::Protocol)
        }
    }
    pub fn take(&mut self) -> Option<Value> {
        self.finished.take()
    }
    pub fn ready(&self) -> bool {
        self.finished.is_some()
    }
}
fn header_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
fn invalid_value(s: &str) -> bool {
    s.bytes().any(|b| (b < 32 && b != b'\t') || b == 127)
}
fn parse_head(bytes: &[u8]) -> Result<Head> {
    let text = core::str::from_utf8(bytes).map_err(|_| Error::Protocol)?;
    let mut lines = text.split("\r\n");
    let status = lines.next().ok_or(Error::Protocol)?;
    if !status.starts_with("HTTP/1.1 ") && !status.starts_with("HTTP/1.0 ") {
        return Err(Error::Protocol);
    }
    let code = status.get(9..12).ok_or(Error::Protocol)?;
    if !code.bytes().all(|b| b.is_ascii_digit())
        || status.as_bytes().get(12).is_some_and(|b| *b != b' ')
    {
        return Err(Error::Protocol);
    }
    let status = code.parse::<u16>().map_err(|_| Error::Protocol)?;
    if !(100..=599).contains(&status) {
        return Err(Error::Protocol);
    }
    let (mut length, mut chunked, mut json, mut count) = (None, false, false, 0);
    for line in lines.filter(|l| !l.is_empty()) {
        count += 1;
        if count > 48 {
            return Err(Error::Capacity);
        }
        let (name, val) = line.split_once(':').ok_or(Error::Protocol)?;
        if !header_name(name) || invalid_value(val) {
            return Err(Error::Protocol);
        }
        let val = val.trim();
        if name.eq_ignore_ascii_case("content-length") {
            if length.is_some() || val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Protocol);
            }
            let n = val.parse::<usize>().map_err(|_| Error::Capacity)?;
            if n > MESSAGE_BYTES {
                return Err(Error::Capacity);
            }
            length = Some(n);
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            if chunked || !val.eq_ignore_ascii_case("chunked") {
                return Err(Error::Protocol);
            }
            chunked = true;
        }
        if name.eq_ignore_ascii_case("content-encoding") && !val.eq_ignore_ascii_case("identity") {
            return Err(Error::Protocol);
        }
        if name.eq_ignore_ascii_case("content-type") {
            json = val.split(';').next().is_some_and(|s| {
                s.eq_ignore_ascii_case("application/json") || s.ends_with("+json")
            });
        }
    }
    if chunked && length.is_some() {
        return Err(Error::Protocol);
    }
    let body = if status < 200 || status == 204 || status == 304 {
        if chunked || length.is_some_and(|n| n != 0) {
            return Err(Error::Protocol);
        }
        Body::Length(0)
    } else if chunked {
        Body::Chunked
    } else if let Some(n) = length {
        Body::Length(n)
    } else {
        Body::Close
    };
    Ok(Head { status, json, body })
}

impl Drop for Http {
    fn drop(&mut self) {
        if let Some(value) = &mut self.finished {
            value.erase();
        }
    }
}
