use super::{
    Credentials, Error, MESSAGE_BYTES, Result,
    buffer::{Queue, append, consume},
    value,
};
use alloc::{vec, vec::Vec};
use embedded_websocket::{
    WebSocketClient, WebSocketKey, WebSocketOptions, WebSocketSendMessageType as Send,
};
use gen_network::websocket::wire;
use gen_studio::Value;
use rand_chacha::ChaCha20Rng;
use rand_core::SeedableRng;
use zeroize::{Zeroize, Zeroizing};
pub(crate) struct WebSocket {
    codec: WebSocketClient<ChaCha20Rng>,
    key: Option<WebSocketKey>,
    incoming: Zeroizing<Vec<u8>>,
    message: Zeroizing<Vec<u8>>,
    fragment: wire::Message,
    binary: bool,
    input: Option<Zeroizing<Vec<u8>>>,
    finished: Option<Value>,
}
impl WebSocket {
    pub fn new(
        path: &str,
        host: &str,
        credentials: &Credentials,
        input: &Value,
        subscribe: bool,
        seed: &mut [u8; 32],
        queue: &mut Queue,
    ) -> Result<Self> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.bytes().any(|b| b <= 32 || b == 127 || b == b'#')
        {
            seed.zeroize();
            return Err(Error::Invalid);
        }
        let mut codec = WebSocketClient::new_client(ChaCha20Rng::from_seed(*seed));
        seed.zeroize();
        let auth = credentials.header()?;
        let auth = auth.trim_end_matches("\r\n");
        let extra = [auth];
        let options = WebSocketOptions {
            path,
            host,
            origin: "https://ogen.os",
            sub_protocols: None,
            additional_headers: if auth.is_empty() { None } else { Some(&extra) },
        };
        let mut buffer = Zeroizing::new(vec![0; 4096]);
        let (n, key) = codec
            .client_connect(&options, &mut buffer)
            .map_err(|_| Error::Protocol)?;
        queue.push(buffer[..n].to_vec(), false, false)?;
        let input = if subscribe {
            if input != &Value::Null {
                return Err(Error::Invalid);
            }
            None
        } else {
            Some(value::encode(input)?)
        };
        Ok(Self {
            codec,
            key: Some(key),
            incoming: Zeroizing::new(Vec::new()),
            message: Zeroizing::new(Vec::new()),
            fragment: wire::Message::default(),
            binary: false,
            input,
            finished: None,
        })
    }
    pub fn receive(&mut self, bytes: &[u8], queue: &mut Queue) -> Result<()> {
        if self.finished.is_some() {
            return if bytes.is_empty() {
                Ok(())
            } else {
                Err(Error::Protocol)
            };
        }
        append(&mut self.incoming, bytes, MESSAGE_BYTES + 4096)?;
        if let Some(key) = self.key.as_ref() {
            let Some(end) = self
                .incoming
                .windows(4)
                .position(|b| b == b"\r\n\r\n")
                .map(|n| n + 4)
            else {
                if self.incoming.len() > 4096 {
                    return Err(Error::Capacity);
                }
                return Ok(());
            };
            wire::upgrade(&self.incoming[..end]).map_err(map)?;
            let (n, protocol) = self
                .codec
                .client_accept(key, &self.incoming[..end])
                .map_err(|_| Error::Protocol)?;
            if n != end || protocol.is_some() {
                return Err(Error::Protocol);
            }
            consume(&mut self.incoming, end);
            self.key = None;
            if let Some(payload) = self.input.take() {
                self.send(Send::Text, &payload, true, queue)?;
            }
        }
        // Four wire frames per service turn, with unread bytes retained for the next
        // poll. A fragmented data frame never bypasses the shared RFC guard.
        for _ in 0..4 {
            let Some(header) = wire::header_with_binary(&self.incoming, true).map_err(map)? else {
                return Ok(());
            };
            let end = header.start + header.len;
            if self.incoming.len() < end {
                return Ok(());
            }
            self.fragment.admit_with_binary(header, true).map_err(map)?;
            if header.opcode == 1 || header.opcode == 2 {
                self.binary = header.opcode == 2;
            }
            let mut decoded = Zeroizing::new(vec![0; header.len.max(1)]);
            let result = self
                .codec
                .read(&self.incoming[..end], &mut decoded)
                .map_err(|_| Error::Protocol)?;
            if result.len_from != end || result.len_to != header.len {
                return Err(Error::Protocol);
            }
            match header.opcode {
                0..=2 => {
                    append(&mut self.message, &decoded[..header.len], MESSAGE_BYTES)?;
                    self.fragment.len = self.message.len();
                    if header.fin {
                        if !self.binary && core::str::from_utf8(&self.message).is_err() {
                            return Err(Error::Protocol);
                        }
                        self.finished = Some(value::decode(
                            &self.message,
                            !self.binary && looks_json(&self.message),
                        )?);
                        self.message.zeroize();
                        self.fragment.reset();
                    }
                }
                9 => self.send(Send::Pong, &decoded[..header.len], false, queue)?,
                10 => {}
                8 => {
                    wire::close_code(&decoded[..header.len]).map_err(map)?;
                    self.send(Send::CloseReply, &decoded[..header.len], false, queue)?;
                    if self.finished.is_none() {
                        return Err(Error::Closed);
                    }
                }
                _ => return Err(Error::Protocol),
            }
            consume(&mut self.incoming, end);
            if self.finished.is_some() {
                break;
            }
        }
        Ok(())
    }
    fn send(&mut self, kind: Send, bytes: &[u8], effect: bool, queue: &mut Queue) -> Result<()> {
        let mut wire = Zeroizing::new(vec![0; bytes.len() + 14]);
        let n = self
            .codec
            .write(kind, true, bytes, &mut wire)
            .map_err(|_| Error::Protocol)?;
        queue.push(wire[..n].to_vec(), effect, false)
    }
    pub fn take(&mut self) -> Option<Value> {
        self.finished.take()
    }
    pub fn ready(&self) -> bool {
        self.finished.is_some()
    }
    pub fn buffered_work(&self) -> bool {
        self.key.is_none()
            && wire::header_with_binary(&self.incoming, true)
                .ok()
                .flatten()
                .is_some_and(|h| self.incoming.len() >= h.start + h.len)
    }
}
fn map(error: gen_network::Error) -> Error {
    if error == gen_network::Error::Capacity {
        Error::Capacity
    } else {
        Error::Protocol
    }
}
fn looks_json(bytes: &[u8]) -> bool {
    let bytes = bytes.trim_ascii();
    matches!(bytes.first(), Some(b'{' | b'[' | b'"' | b'-' | b'0'..=b'9'))
        || matches!(bytes, b"true" | b"false" | b"null")
}
impl Drop for WebSocket {
    fn drop(&mut self) {
        if let Some(v) = &mut self.finished {
            v.erase();
        }
    }
}
