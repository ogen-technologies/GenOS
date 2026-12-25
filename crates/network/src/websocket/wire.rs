//! Strict RFC 6455 admission in front of the upstream byte-slice codec.
use crate::Error;
pub const MESSAGE_BYTES: usize = 16_384;
pub const WIRE_BYTES: usize = MESSAGE_BYTES + 14;
pub const HEADER_BYTES: usize = 4_096;
pub const FRAGMENTS: usize = 64;

/// Require the complete upgrade headers, including mandatory unique fields.
/// embedded-websocket checks the accept hash after this structural gate.
pub fn upgrade(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() > HEADER_BYTES || !bytes.ends_with(b"\r\n\r\n") || !bytes.is_ascii() {
        return Err(Error::Protocol);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| Error::Protocol)?;
    let mut lines = text.split("\r\n");
    let status = lines.next().ok_or(Error::Protocol)?;
    if !status.starts_with("HTTP/1.1 101 ") {
        return Err(Error::Protocol);
    }
    let mut names = [""; 32];
    let (mut connection, mut websocket, mut accept) = (false, false, false);
    for (count, line) in lines.enumerate() {
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(Error::Protocol)?;
        if count == names.len()
            || name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7f)
            || names[..count]
                .iter()
                .any(|old| name.eq_ignore_ascii_case(old))
        {
            return Err(Error::Protocol);
        }
        names[count] = name;
        let value = value.trim_matches([' ', '\t']);
        if name.eq_ignore_ascii_case("connection") {
            connection = value
                .split(',')
                .any(|v| v.trim().eq_ignore_ascii_case("upgrade"));
        } else if name.eq_ignore_ascii_case("upgrade") {
            websocket = value.eq_ignore_ascii_case("websocket");
        } else if name.eq_ignore_ascii_case("sec-websocket-accept") {
            accept = value.len() == 28
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
        } else if name.eq_ignore_ascii_case("sec-websocket-protocol")
            || name.eq_ignore_ascii_case("sec-websocket-extensions")
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            return Err(Error::Protocol);
        }
    }
    if connection && websocket && accept {
        Ok(())
    } else {
        Err(Error::Protocol)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub start: usize,
    pub len: usize,
    pub opcode: u8,
    pub fin: bool,
}
pub fn header(bytes: &[u8]) -> Result<Option<Header>, Error> {
    header_with_binary(bytes, false)
}
/// Binary messages require an explicit protocol-owner decision. Push continues
/// to call `header`, whose default remains text-only.
pub fn header_with_binary(bytes: &[u8], allow_binary: bool) -> Result<Option<Header>, Error> {
    if bytes.len() < 2 {
        return Ok(None);
    }
    let first = bytes[0];
    let opcode = first & 15;
    let fin = first & 0x80 != 0;
    if first & 0x70 != 0
        || bytes[1] & 0x80 != 0
        || !(matches!(opcode, 0 | 1 | 8 | 9 | 10) || allow_binary && opcode == 2)
    {
        return Err(Error::Protocol);
    }
    let short = bytes[1] & 127;
    let (start, len) = match short {
        126 => {
            if bytes.len() < 4 {
                return Ok(None);
            }
            let n = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
            if n < 126 {
                return Err(Error::Protocol);
            }
            (4, n)
        }
        127 => {
            if bytes.len() < 10 {
                return Ok(None);
            }
            if bytes[2] & 0x80 != 0 {
                return Err(Error::Protocol);
            }
            let n = u64::from_be_bytes(bytes[2..10].try_into().map_err(|_| Error::Protocol)?);
            if n < 65_536 {
                return Err(Error::Protocol);
            }
            (10, usize::try_from(n).map_err(|_| Error::Capacity)?)
        }
        n => (2, usize::from(n)),
    };
    if opcode >= 8 && (!fin || len > 125) || len > MESSAGE_BYTES {
        return Err(if len > MESSAGE_BYTES {
            Error::Capacity
        } else {
            Error::Protocol
        });
    }
    Ok(Some(Header {
        start,
        len,
        opcode,
        fin,
    }))
}

pub fn close_code(payload: &[u8]) -> Result<Option<u16>, Error> {
    if payload.is_empty() {
        return Ok(None);
    }
    if payload.len() == 1 {
        return Err(Error::Protocol);
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
        || core::str::from_utf8(&payload[2..]).is_err()
    {
        return Err(Error::Protocol);
    }
    Ok(Some(code))
}

#[derive(Default)]
pub struct Message {
    pub len: usize,
    fragments: usize,
    fragmented: bool,
}
impl Message {
    pub fn admit(&mut self, frame: Header) -> Result<(), Error> {
        self.admit_with_binary(frame, false)
    }
    pub fn admit_with_binary(&mut self, frame: Header, allow_binary: bool) -> Result<(), Error> {
        if frame.opcode == 2 && !allow_binary {
            return Err(Error::Protocol);
        }
        match frame.opcode {
            1 | 2 if self.fragmented => return Err(Error::Protocol),
            0 if !self.fragmented => return Err(Error::Protocol),
            0..=2 => {
                if self.fragments == FRAGMENTS
                    || self
                        .len
                        .checked_add(frame.len)
                        .is_none_or(|len| len > MESSAGE_BYTES)
                {
                    return Err(Error::Capacity);
                }
                self.fragments += 1;
                self.fragmented = !frame.fin;
            }
            _ => {}
        }
        Ok(())
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
    #[test]
    fn upgrade_requires_all_fields_unique_and_no_unnegotiated_extensions() {
        assert_eq!(upgrade(VALID), Ok(()));
        for field in ["Upgrade", "Connection", "Sec-WebSocket-Accept"] {
            let text = core::str::from_utf8(VALID).unwrap();
            let missing = text
                .split("\r\n")
                .filter(|s| !s.starts_with(field))
                .collect::<alloc::vec::Vec<_>>()
                .join("\r\n");
            assert_eq!(upgrade(missing.as_bytes()), Err(Error::Protocol));
            let dup = alloc::format!("{}{}: invalid\r\n\r\n", &text[..text.len() - 2], field);
            assert_eq!(upgrade(dup.as_bytes()), Err(Error::Protocol));
        }
        for extra in [
            "Sec-WebSocket-Extensions: permessage-deflate",
            "Sec-WebSocket-Protocol: other",
            "Transfer-Encoding: chunked",
            " folded: nope",
        ] {
            let mut bytes = VALID[..VALID.len() - 2].to_vec();
            bytes.extend_from_slice(extra.as_bytes());
            bytes.extend_from_slice(b"\r\n\r\n");
            assert_eq!(upgrade(&bytes), Err(Error::Protocol));
        }
    }
    #[test]
    fn wire_rejects_mask_rsv_binary_reserved_fragmented_controls_and_nonminimal_lengths() {
        for bad in [
            &[0xC1, 0][..],
            &[0x81, 0x80],
            &[0x82, 0],
            &[0x83, 0],
            &[0x09, 0],
            &[0x89, 126, 0, 126],
            &[0x81, 126, 0, 125],
            &[0x81, 127, 0, 0, 0, 0, 0, 0, 0, 126],
        ] {
            assert_eq!(header(bad), Err(Error::Protocol));
        }
        assert_eq!(
            header(&[0x81, 127, 0x80, 0, 0, 0, 0, 0, 0, 0]),
            Err(Error::Protocol)
        );
        assert_eq!(header(&[0x81, 126, 0x40, 1]), Err(Error::Capacity));
        assert_eq!(header(&[0x81, 126]), Ok(None));
        assert_eq!(close_code(&4003u16.to_be_bytes()), Ok(Some(4003)));
        for code in [999u16, 1004, 1005, 1006, 1015, 2000, 5000] {
            assert_eq!(close_code(&code.to_be_bytes()), Err(Error::Protocol));
        }
        assert_eq!(close_code(&[0]), Err(Error::Protocol));
    }
    #[test]
    fn binary_is_explicit_and_keeps_fragment_and_control_guards() {
        let frame = header_with_binary(&[0x02, 1, 0xff], true).unwrap().unwrap();
        assert_eq!(header(&[0x02, 1, 0xff]), Err(Error::Protocol));
        let mut message = Message::default();
        assert_eq!(message.admit(frame), Err(Error::Protocol));
        message.admit_with_binary(frame, true).unwrap();
        message.len = 1;
        assert_eq!(
            message.admit_with_binary(
                Header {
                    start: 2,
                    len: 1,
                    opcode: 2,
                    fin: true
                },
                true
            ),
            Err(Error::Protocol)
        );
        message
            .admit_with_binary(
                Header {
                    start: 2,
                    len: 1,
                    opcode: 0,
                    fin: true,
                },
                true,
            )
            .unwrap();
        assert_eq!(
            header_with_binary(&[0x82, 0x80], true),
            Err(Error::Protocol)
        );
        assert_eq!(header_with_binary(&[0xC2, 0], true), Err(Error::Protocol));
    }
    #[test]
    fn fragments_are_ordered_bounded_and_controls_do_not_change_the_message() {
        let mut m = Message::default();
        assert_eq!(
            m.admit(Header {
                start: 2,
                len: 1,
                opcode: 0,
                fin: true
            }),
            Err(Error::Protocol)
        );
        m.admit(Header {
            start: 2,
            len: 1,
            opcode: 1,
            fin: false,
        })
        .unwrap();
        m.len = 1;
        m.admit(Header {
            start: 2,
            len: 1,
            opcode: 9,
            fin: true,
        })
        .unwrap();
        assert_eq!(
            m.admit(Header {
                start: 2,
                len: 1,
                opcode: 1,
                fin: true
            }),
            Err(Error::Protocol)
        );
        for _ in 1..FRAGMENTS {
            m.admit(Header {
                start: 2,
                len: 0,
                opcode: 0,
                fin: false,
            })
            .unwrap();
        }
        assert_eq!(
            m.admit(Header {
                start: 2,
                len: 0,
                opcode: 0,
                fin: true
            }),
            Err(Error::Capacity)
        );
    }
}
