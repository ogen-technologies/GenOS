use crate::Error;
use alloc::{format, string::String, vec::Vec};
use embedded_io_async::{Read, Write};
pub const HEADER_LIMIT: usize = 8192;
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    Json,
    Package,
}
pub struct Response {
    pub content: Content,
    pub body: Vec<u8>,
}
/// Public application/origin context for an admitted browser-compatible API.
/// These headers are not credentials and never replace endpoint authorization.
#[derive(Clone, Copy, Debug)]
pub struct BrowserContext<'a> {
    pub origin: &'a str,
    pub application: &'a str,
}
impl BrowserContext<'_> {
    fn origin_port(&self, host: &str) -> Result<Option<u16>, Error> {
        let authority = self
            .origin
            .strip_prefix("https://")
            .ok_or(Error::Configuration)?;
        let (origin_host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if self.origin.len() > 268
            || origin_host != host
            || host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            || self.application.is_empty()
            || self.application.len() > 128
            || !self
                .application
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Error::Configuration);
        }
        match port {
            None => Ok(None),
            Some(value)
                if !value.is_empty()
                    && value.len() <= 5
                    && !value.starts_with('0')
                    && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let port = value.parse::<u16>().map_err(|_| Error::Configuration)?;
                if port == 0 || port == 443 {
                    return Err(Error::Configuration);
                }
                Ok(Some(port))
            }
            Some(_) => Err(Error::Configuration),
        }
    }
    /// Bind public application headers to the exact HTTPS authority. The context
    /// never supplies credentials or changes the admitted destination.
    pub fn validate(&self, host: &str, port: Option<u16>) -> Result<(), Error> {
        if self.origin_port(host)?.unwrap_or(443) != port.unwrap_or(443) {
            return Err(Error::Configuration);
        }
        Ok(())
    }
}
pub fn application_request(
    host: &str,
    path: &str,
    context: BrowserContext<'_>,
) -> Result<String, Error> {
    let port = context.origin_port(host)?;
    let authority = context
        .origin
        .strip_prefix("https://")
        .ok_or(Error::Configuration)?;
    let mut value = request(host, path)?;
    if port.is_some() {
        value = value.replacen(
            &format!("Host: {host}\r\n"),
            &format!("Host: {authority}\r\n"),
            1,
        );
    }
    value.truncate(value.len() - 2);
    use core::fmt::Write;
    write!(
        value,
        "Origin: {}\r\nX-App: {}\r\n\r\n",
        context.origin, context.application
    )
    .map_err(|_| Error::Capacity)?;
    Ok(value)
}
pub fn request(host: &str, path: &str) -> Result<String, Error> {
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        || path.len() > 512
        || !path.starts_with('/')
        || !path.bytes().all(|b| b.is_ascii_graphic() && b != b'#')
    {
        return Err(Error::Configuration);
    }
    Ok(format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, application/vnd.ogen.application\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    ))
}
pub async fn exchange<S: Read + Write>(
    stream: &mut S,
    host: &str,
    path: &str,
) -> Result<Response, Error> {
    exchange_context(stream, host, path, None).await
}
pub async fn exchange_context<S: Read + Write>(
    stream: &mut S,
    host: &str,
    path: &str,
    context: Option<BrowserContext<'_>>,
) -> Result<Response, Error> {
    let request = match context {
        Some(context) => application_request(host, path, context)?,
        None => request(host, path)?,
    };
    let mut sent = 0;
    while sent < request.len() {
        let n = stream
            .write(&request.as_bytes()[sent..])
            .await
            .map_err(|_| Error::Tls)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        sent += n;
    }
    stream.flush().await.map_err(|_| Error::Tls)?;
    let mut decoder = Decoder::new();
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).await.map_err(|_| Error::Tls)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        if decoder.feed(&buffer[..n])? {
            return decoder.finish();
        }
    }
}
pub struct Decoder {
    header: Vec<u8>,
    body: Vec<u8>,
    expected: Option<(usize, Content)>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Decoder {
    pub fn new() -> Self {
        Self {
            header: Vec::new(),
            body: Vec::new(),
            expected: None,
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Result<bool, Error> {
        let mut offset = 0;
        if self.expected.is_none() {
            for &byte in bytes {
                if self.header.len() == HEADER_LIMIT {
                    return Err(Error::Capacity);
                }
                self.header.push(byte);
                offset += 1;
                if self.header.ends_with(b"\r\n\r\n") {
                    let parsed = parse_header(&self.header)?;
                    self.body
                        .try_reserve_exact(parsed.0)
                        .map_err(|_| Error::Capacity)?;
                    self.expected = Some(parsed);
                    break;
                }
            }
        }
        if let Some((length, _)) = self.expected {
            if self.body.len() + bytes.len() - offset > length {
                return Err(Error::Protocol);
            }
            self.body.extend_from_slice(&bytes[offset..]);
            Ok(self.body.len() == length)
        } else {
            Ok(false)
        }
    }
    pub fn finish(self) -> Result<Response, Error> {
        let (length, content) = self.expected.ok_or(Error::Protocol)?;
        if self.body.len() != length {
            return Err(Error::Protocol);
        }
        Ok(Response {
            content,
            body: self.body,
        })
    }
}
fn parse_header(bytes: &[u8]) -> Result<(usize, Content), Error> {
    let text = core::str::from_utf8(bytes).map_err(|_| Error::Protocol)?;
    let mut lines = text.split("\r\n");
    if !lines.next().is_some_and(|s| s.starts_with("HTTP/1.1 200 ")) {
        return Err(Error::Protocol);
    }
    let mut length = None;
    let mut content = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        let (key, value) = line.split_once(':').ok_or(Error::Protocol)?;
        let value = value.trim();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.bytes().any(|b| b < 32 || b == 127)
        {
            return Err(Error::Protocol);
        }
        if key.eq_ignore_ascii_case("content-length") {
            if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::Protocol);
            }
            let n = value.parse::<usize>().map_err(|_| Error::Capacity)?;
            if n > BODY_LIMIT {
                return Err(Error::Capacity);
            }
            length = Some(n);
        } else if key.eq_ignore_ascii_case("content-type") {
            if content.is_some() {
                return Err(Error::Protocol);
            }
            content = Some(match value.split(';').next().unwrap_or("") {
                "application/json" => Content::Json,
                "application/vnd.ogen.application" => Content::Package,
                _ => return Err(Error::Protocol),
            });
        } else if key.eq_ignore_ascii_case("transfer-encoding")
            || (key.eq_ignore_ascii_case("content-encoding") && value != "identity")
        {
            return Err(Error::Protocol);
        }
    }
    Ok((
        length.ok_or(Error::Protocol)?,
        content.ok_or(Error::Protocol)?,
    ))
}
