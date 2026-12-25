//! Bounded HTTP/1.1 streaming over an already admitted TCP/TLS stream.
//! No DNS, redirect, retry, ambient credentials or body-sized allocation occurs
//! here. TLS/server identity and PDP/SIM admission belong to the stream owner.
//! This strict profile requires Content-Length (no chunked/close-delimited body).
mod task;
use crate::Error;
use core::fmt::Write as _;
use embedded_io_async::{Read, Write};
pub use task::Task;
use zeroize::Zeroize;

pub const HEADER_BYTES: usize = 8192;
pub const CHUNK_BYTES: usize = 4096;
pub const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Get,
    Post,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminProtocol {
    GsmaRspV2_2_2,
}
pub struct Request<'a> {
    pub method: Method,
    pub host: &'a str,
    /// Explicit HTTP authority port, kept separate from the TLS server name.
    pub port: Option<u16>,
    pub admin_protocol: Option<AdminProtocol>,
    /// Explicit service-owned credential, never ambient browser state. The
    /// request owner erases its copied token and encoded header on drop.
    pub bearer: Option<&'a str>,
    pub path: &'a str,
    pub content_type: &'a str,
    pub body_bytes: u64,
    pub max_response_bytes: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Head {
    pub status: u16,
    pub body_bytes: u64,
    content_type: [u8; 96],
    content_type_len: u8,
}
impl Head {
    pub fn content_type(&self) -> &str {
        core::str::from_utf8(&self.content_type[..usize::from(self.content_type_len)]).unwrap_or("")
    }
}
/// Owned by the service, allocated outside progression and erased on drop.
pub struct Scratch {
    header: [u8; HEADER_BYTES],
    request: [u8; 1024],
    chunk: [u8; CHUNK_BYTES],
}
impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}
impl Scratch {
    pub const fn new() -> Self {
        Self {
            header: [0; HEADER_BYTES],
            request: [0; 1024],
            chunk: [0; CHUNK_BYTES],
        }
    }
    pub fn clear(&mut self) {
        self.header.zeroize();
        self.request.zeroize();
        self.chunk.zeroize();
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        self.clear();
    }
}
/// Append goes to uncommitted staging. Returning from exchange is not a durable
/// receipt: the service commits its journal before acknowledging an operator.
#[allow(async_fn_in_trait)]
pub trait Sink {
    async fn begin(&mut self, head: &Head) -> Result<(), Error>;
    async fn append(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

pub async fn exchange<S: Read + Write, B: Read, T: Sink>(
    stream: &mut S,
    request: Request<'_>,
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    exchange_context(stream, request, None, body, sink, scratch).await
}

/// Streaming API exchange with an explicit, authority-bound application context.
pub async fn exchange_application<S: Read + Write, B: Read, T: Sink>(
    stream: &mut S,
    request: Request<'_>,
    context: crate::http::BrowserContext<'_>,
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    exchange_context(stream, request, Some(context), body, sink, scratch).await
}

async fn exchange_context<S: Read + Write, B: Read, T: Sink>(
    stream: &mut S,
    request: Request<'_>,
    context: Option<crate::http::BrowserContext<'_>>,
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    struct Erase<'a>(&'a mut Scratch);
    impl Drop for Erase<'_> {
        fn drop(&mut self) {
            self.0.clear();
        }
    }
    // Cancellation drops this guard even though the caller retains Scratch.
    let guard = Erase(scratch);
    exchange_inner(stream, request, context, body, sink, guard.0).await
}

/// The supervisor supplies a trusted root and civil epoch separately from
/// monotonic transport deadlines. No plaintext fallback is attempted.
pub struct TlsRequest<'a> {
    pub root: &'a [u8],
    pub epoch: u64,
    pub http: Request<'a>,
}
pub async fn exchange_tls<D: gen_hal::services::NetworkDevice, B: Read, T: Sink>(
    connection: crate::Connection<D>,
    request: TlsRequest<'_>,
    seed: &mut [u8; 32],
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    exchange_tls_context(connection, request, None, seed, body, sink, scratch).await
}
async fn exchange_tls_context<D: gen_hal::services::NetworkDevice, B: Read, T: Sink>(
    mut connection: crate::Connection<D>,
    request: TlsRequest<'_>,
    context: Option<crate::http::BrowserContext<'_>>,
    seed: &mut [u8; 32],
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    let mut provider = crate::Provider::new(request.root, request.epoch, seed)?;
    connection.connected().await?;
    let mut rx = zeroize::Zeroizing::new(alloc::vec![0; 18432]);
    let mut tx = zeroize::Zeroizing::new(alloc::vec![0; 18432]);
    let settings = crate::TlsConfig::new().with_server_name(request.http.host);
    let mut tls = crate::TlsConnection::new(connection, &mut rx, &mut tx);
    tls.open(crate::TlsContext::new(&settings, &mut provider))
        .await
        .map_err(|_| Error::Tls)?;
    exchange_context(&mut tls, request.http, context, body, sink, scratch).await
}
async fn exchange_inner<S: Read + Write, B: Read, T: Sink>(
    stream: &mut S,
    request: Request<'_>,
    context: Option<crate::http::BrowserContext<'_>>,
    body: &mut B,
    sink: &mut T,
    scratch: &mut Scratch,
) -> Result<Head, Error> {
    let length = match context {
        Some(context) => encode_application_request(&request, context, &mut scratch.request)?,
        None => encode_request(&request, &mut scratch.request)?,
    };
    write_all(stream, &scratch.request[..length]).await?;
    let mut remaining = request.body_bytes;
    while remaining != 0 {
        let n = body
            .read(&mut scratch.chunk[..remaining.min(CHUNK_BYTES as u64) as usize])
            .await
            .map_err(|_| Error::Device)?;
        if n == 0 || n as u64 > remaining || n > CHUNK_BYTES {
            return Err(Error::Closed);
        }
        write_all(stream, &scratch.chunk[..n]).await?;
        scratch.chunk[..n].zeroize();
        remaining -= n as u64;
    }
    stream.flush().await.map_err(|_| Error::Device)?;
    let mut header_len = 0;
    let mut head = None;
    let mut received = 0u64;
    loop {
        let n = stream
            .read(&mut scratch.chunk)
            .await
            .map_err(|_| Error::Device)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        if n > CHUNK_BYTES {
            return Err(Error::Protocol);
        }
        let mut offset = 0;
        if head.is_none() {
            for &byte in &scratch.chunk[..n] {
                if header_len == HEADER_BYTES {
                    return Err(Error::Capacity);
                }
                scratch.header[header_len] = byte;
                header_len += 1;
                offset += 1;
                if scratch.header[..header_len].ends_with(b"\r\n\r\n") {
                    let parsed =
                        parse_head(&scratch.header[..header_len], request.max_response_bytes)?;
                    sink.begin(&parsed).await?;
                    head = Some(parsed);
                    break;
                }
            }
        }
        if let Some(head) = head {
            let bytes = &scratch.chunk[offset..n];
            if bytes.len() as u64 > head.body_bytes - received {
                return Err(Error::Protocol);
            }
            if !bytes.is_empty() {
                sink.append(bytes).await?;
            }
            received += bytes.len() as u64;
            if received == head.body_bytes {
                return Ok(head);
            }
        }
        scratch.chunk[..n].zeroize();
    }
}
async fn write_all<S: Write>(stream: &mut S, bytes: &[u8]) -> Result<(), Error> {
    let mut sent = 0;
    while sent < bytes.len() {
        let n = stream
            .write(&bytes[sent..])
            .await
            .map_err(|_| Error::Device)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        if n > bytes.len() - sent {
            return Err(Error::Protocol);
        }
        sent += n;
    }
    Ok(())
}
fn host_valid(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}
fn media_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 95
        && value.contains('/')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-/".contains(&b))
}
pub fn encode_request(request: &Request<'_>, output: &mut [u8]) -> Result<usize, Error> {
    if request.port == Some(0)
        || !host_valid(request.host)
        || request.path.len() > 512
        || !request.path.starts_with('/')
        || !request
            .path
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'#')
        || request.body_bytes > MAX_BODY_BYTES
        || request.max_response_bytes > MAX_BODY_BYTES
        || request.bearer.is_some_and(|value| {
            value.is_empty()
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
        })
        || (request.method == Method::Get && request.body_bytes != 0)
        || !media_valid(request.content_type)
    {
        return Err(Error::Configuration);
    }
    struct Encoder<'a> {
        out: &'a mut [u8],
        len: usize,
    }
    impl core::fmt::Write for Encoder<'_> {
        fn write_str(&mut self, value: &str) -> core::fmt::Result {
            let end = self.len.checked_add(value.len()).ok_or(core::fmt::Error)?;
            let out = self.out.get_mut(self.len..end).ok_or(core::fmt::Error)?;
            out.copy_from_slice(value.as_bytes());
            self.len = end;
            Ok(())
        }
    }
    let mut encoder = Encoder {
        out: output,
        len: 0,
    };
    let method = if request.method == Method::Get {
        "GET"
    } else {
        "POST"
    };
    write!(
        encoder,
        "{method} {} HTTP/1.1\r\nHost: {}",
        request.path, request.host
    )
    .map_err(|_| Error::Capacity)?;
    if let Some(port) = request.port {
        write!(encoder, ":{port}").map_err(|_| Error::Capacity)?;
    }
    if request.admin_protocol == Some(AdminProtocol::GsmaRspV2_2_2) {
        encoder
            .write_str("\r\nX-Admin-Protocol: gsma/rsp/v2.2.2")
            .map_err(|_| Error::Capacity)?;
    }
    if let Some(token) = request.bearer {
        write!(encoder, "\r\nAuthorization: Bearer {token}").map_err(|_| Error::Capacity)?;
    }
    write!(encoder, "\r\nContent-Type: {}\r\nAccept: {}\r\nContent-Length: {}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        request.content_type, request.content_type, request.body_bytes).map_err(|_| Error::Capacity)?;
    Ok(encoder.len)
}
pub fn encode_application_request(
    request: &Request<'_>,
    context: crate::http::BrowserContext<'_>,
    output: &mut [u8],
) -> Result<usize, Error> {
    context.validate(request.host, request.port)?;
    let base = encode_request(request, output)?
        .checked_sub(2)
        .ok_or(Error::Protocol)?;
    let values: [&[u8]; 5] = [
        b"Origin: ",
        context.origin.as_bytes(),
        b"\r\nX-App: ",
        context.application.as_bytes(),
        b"\r\n\r\n",
    ];
    let length = values
        .iter()
        .try_fold(base, |n, s| n.checked_add(s.len()).ok_or(Error::Capacity))?;
    if length > output.len() {
        return Err(Error::Capacity);
    }
    let mut at = base;
    for value in values {
        output[at..at + value.len()].copy_from_slice(value);
        at += value.len();
    }
    Ok(length)
}
pub fn parse_head(bytes: &[u8], max_body: u64) -> Result<Head, Error> {
    if bytes.len() > HEADER_BYTES || max_body > MAX_BODY_BYTES || !bytes.ends_with(b"\r\n\r\n") {
        return Err(Error::Protocol);
    }
    let text = core::str::from_utf8(&bytes[..bytes.len() - 4]).map_err(|_| Error::Protocol)?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or(Error::Protocol)?;
    let rest = status_line
        .strip_prefix("HTTP/1.1 ")
        .ok_or(Error::Protocol)?;
    let (code, reason) = rest.split_once(' ').ok_or(Error::Protocol)?;
    if code.len() != 3
        || !code.bytes().all(|b| b.is_ascii_digit())
        || !reason.bytes().all(|b| b >= 32 && b != 127)
    {
        return Err(Error::Protocol);
    }
    let status = code.parse::<u16>().map_err(|_| Error::Protocol)?;
    if !(200..=599).contains(&status) {
        return Err(Error::Protocol);
    }
    let mut length = None;
    let mut content = None;
    let mut encoding = false;
    for (count, line) in lines.enumerate() {
        if count == 64 {
            return Err(Error::Capacity);
        }
        let (key, value) = line.split_once(':').ok_or(Error::Protocol)?;
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(Error::Protocol);
        }
        let value = value.trim_matches(' ');
        if value.bytes().any(|b| b < 32 || b == 127) {
            return Err(Error::Protocol);
        }
        if key.eq_ignore_ascii_case("Content-Length") {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) || length.is_some() {
                return Err(Error::Protocol);
            }
            let n = value.parse::<u64>().map_err(|_| Error::Capacity)?;
            if n > max_body {
                return Err(Error::Capacity);
            }
            length = Some(n);
        } else if key.eq_ignore_ascii_case("Content-Type") {
            if content.is_some() || value.len() > 95 {
                return Err(Error::Protocol);
            }
            // Parameters are retained; the service checks its precise media type.
            content = Some(value);
        } else if key.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(Error::Protocol);
        } else if key.eq_ignore_ascii_case("Content-Encoding") {
            if encoding || !value.eq_ignore_ascii_case("identity") {
                return Err(Error::Protocol);
            }
            encoding = true;
        }
    }
    let body_bytes = length
        .or(if status == 204 || status == 304 {
            Some(0)
        } else {
            None
        })
        .ok_or(Error::Protocol)?;
    if (status == 204 || status == 304) && body_bytes != 0 {
        return Err(Error::Protocol);
    }
    let mut out = Head {
        status,
        body_bytes,
        content_type: [0; 96],
        content_type_len: 0,
    };
    if let Some(content) = content {
        out.content_type[..content.len()].copy_from_slice(content.as_bytes());
        out.content_type_len = content.len() as u8;
    }
    Ok(out)
}
