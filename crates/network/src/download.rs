//! Streaming system-image transport. The signed target owns the byte limit;
//! the existing application/package decoder keeps its independent 2 MiB limit.
use crate::{
    Error,
    http::{HEADER_LIMIT, request},
};
use alloc::{format, string::String, vec::Vec};
use embedded_io_async::{Read, Write};
pub const LIMIT: u64 = 128 * 1024 * 1024;
/// A transfer is split into bounded requests, each retaining the existing TCP
/// deadline. Durable offsets, rather than one long-lived connection, own resume.
pub const WINDOW_BYTES: u64 = 4 * 1024 * 1024;
#[derive(Clone, Copy)]
pub struct Range {
    pub offset: u64,
    pub total: u64,
}
impl Range {
    pub fn end(self) -> u64 {
        self.offset.saturating_add(WINDOW_BYTES).min(self.total)
    }
    pub fn validate(self) -> Result<(), Error> {
        if self.total == 0 || self.total > LIMIT || self.offset >= self.total {
            Err(Error::Capacity)
        } else {
            Ok(())
        }
    }
}
pub fn request_range(host: &str, path: &str, range: Range) -> Result<String, Error> {
    range.validate()?;
    request(host, path)?;
    Ok(format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/vnd.ogen.system-image\r\nAccept-Encoding: identity\r\nRange: bytes={}-{}\r\nConnection: close\r\n\r\n",
        range.offset,
        range.end() - 1
    ))
}
pub struct Decoder {
    header: Vec<u8>,
    range: Range,
    received: u64,
    ready: bool,
}
impl Decoder {
    pub fn new(range: Range) -> Result<Self, Error> {
        range.validate()?;
        Ok(Self {
            header: Vec::new(),
            range,
            received: 0,
            ready: false,
        })
    }
    /// Returns a borrowed payload, without retaining any image bytes.
    pub fn feed<'a>(&mut self, bytes: &'a [u8]) -> Result<&'a [u8], Error> {
        let mut offset = 0;
        if !self.ready {
            for &byte in bytes {
                if self.header.len() >= HEADER_LIMIT {
                    return Err(Error::Capacity);
                }
                self.header.push(byte);
                offset += 1;
                if self.header.ends_with(b"\r\n\r\n") {
                    self.validate_header()?;
                    self.ready = true;
                    break;
                }
            }
        }
        if !self.ready {
            return Ok(&bytes[bytes.len()..]);
        }
        let data = &bytes[offset..];
        if data.len() as u64 > self.range.end() - self.range.offset - self.received {
            return Err(Error::Protocol);
        }
        self.received += data.len() as u64;
        Ok(data)
    }
    pub fn complete(&self) -> bool {
        self.ready && self.received == self.range.end() - self.range.offset
    }
    fn validate_header(&self) -> Result<(), Error> {
        let text = core::str::from_utf8(&self.header).map_err(|_| Error::Protocol)?;
        let mut lines = text.split("\r\n");
        if !lines
            .next()
            .is_some_and(|line| line.starts_with("HTTP/1.1 206 "))
        {
            return Err(Error::Protocol);
        }
        let (mut length, mut range, mut content, mut encoding) = (None, None, None, None);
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
            let field = if key.eq_ignore_ascii_case("content-length") {
                Some(&mut length)
            } else if key.eq_ignore_ascii_case("content-range") {
                Some(&mut range)
            } else if key.eq_ignore_ascii_case("content-type") {
                Some(&mut content)
            } else if key.eq_ignore_ascii_case("content-encoding") {
                Some(&mut encoding)
            } else if key.eq_ignore_ascii_case("transfer-encoding") {
                return Err(Error::Protocol);
            } else {
                None
            };
            if let Some(field) = field
                && field.replace(value).is_some()
            {
                return Err(Error::Protocol);
            }
        }
        let expected_range = format!(
            "bytes {}-{}/{}",
            self.range.offset,
            self.range.end() - 1,
            self.range.total
        );
        let expected_length = format!("{}", self.range.end() - self.range.offset);
        if length != Some(expected_length.as_str())
            || range != Some(expected_range.as_str())
            || content != Some("application/vnd.ogen.system-image")
            || encoding.is_some_and(|v| v != "identity")
        {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}
#[allow(async_fn_in_trait)]
pub trait Sink {
    /// The sink owns bounded staging. Only its durable journal offset may be
    /// used to resume; buffered bytes can be discarded after cancellation.
    async fn append(&mut self, bytes: &[u8]) -> Result<(), Error>;
}
pub async fn exchange<S: Read + Write, T: Sink>(
    stream: &mut S,
    host: &str,
    path: &str,
    range: Range,
    sink: &mut T,
) -> Result<(), Error> {
    let request = request_range(host, path, range)?;
    let mut offset = 0;
    while offset < request.len() {
        let n = stream
            .write(&request.as_bytes()[offset..])
            .await
            .map_err(|_| Error::Tls)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        offset += n;
    }
    stream.flush().await.map_err(|_| Error::Tls)?;
    let mut decoder = Decoder::new(range)?;
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).await.map_err(|_| Error::Tls)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        let bytes = decoder.feed(&buffer[..n])?;
        if !bytes.is_empty() {
            sink.append(bytes).await?;
        }
        if decoder.complete() {
            return Ok(());
        }
    }
}
