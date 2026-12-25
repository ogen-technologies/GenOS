//! TS 23.040 TPDU framing and TS 23.038 default alphabet.
//!
//! Bounded numeric-address SMS-SUBMIT, SMS-DELIVER and STATUS-REPORT. National
//! language tables, compressed DCS and binary payloads return Unsupported rather
//! than displaying text decoded with the wrong alphabet. No SMSC prefix is added.
use crate::{Error, Text};
use zeroize::Zeroize;
pub mod binary;

pub const MAX_TPDU: usize = 176;
pub const MAX_PARTS: usize = 8;
const GSM: [char; 128] = [
    '@', '£', '$', '¥', 'è', 'é', 'ù', 'ì', 'ò', 'Ç', '\n', 'Ø', 'ø', '\r', 'Å', 'å', 'Δ', '_',
    'Φ', 'Γ', 'Λ', 'Ω', 'Π', 'Ψ', 'Σ', 'Θ', 'Ξ', '\u{1b}', 'Æ', 'æ', 'ß', 'É', ' ', '!', '"', '#',
    '¤', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/', '0', '1', '2', '3', '4', '5', '6',
    '7', '8', '9', ':', ';', '<', '=', '>', '?', '¡', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I',
    'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z', 'Ä', 'Ö',
    'Ñ', 'Ü', '§', '¿', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o',
    'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', 'ä', 'ö', 'ñ', 'ü', 'à',
];
const EXT: [(char, u8); 10] = [
    ('\u{c}', 0x0a),
    ('^', 0x14),
    ('{', 0x28),
    ('}', 0x29),
    ('\\', 0x2f),
    ('[', 0x3c),
    ('~', 0x3d),
    (']', 0x3e),
    ('|', 0x40),
    ('€', 0x65),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Alphabet {
    Gsm7,
    Ucs2,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Concatenation {
    pub reference: u16,
    pub total: u8,
    pub part: u8,
    pub wide: bool,
}
impl Concatenation {
    fn validate(self) -> Result<(), Error> {
        if self.total < 2
            || self.part == 0
            || self.part > self.total
            || (!self.wide && self.reference > 255)
        {
            Err(Error::Invalid)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SubmitOptions {
    pub reference: u8,
    pub request_status: bool,
    pub concatenation: Option<Concatenation>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct SubmitPdu {
    bytes: [u8; MAX_TPDU],
    len: u8,
}
impl SubmitPdu {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}
impl core::fmt::Debug for SubmitPdu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SubmitPdu")
            .field("bytes", &self.len)
            .finish_non_exhaustive()
    }
}
impl Drop for SubmitPdu {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}

pub fn alphabet(text: &str) -> Result<Alphabet, Error> {
    let mut gsm = true;
    for c in text.chars() {
        if c as u32 > 0xffff || c == '\0' {
            return Err(Error::Unsupported);
        }
        gsm &= encode_char(c).is_some();
    }
    Ok(if gsm { Alphabet::Gsm7 } else { Alphabet::Ucs2 })
}
fn encode_char(c: char) -> Option<(u8, Option<u8>)> {
    if c == '\u{1b}' {
        return None;
    }
    if let Some(position) = GSM.iter().position(|&v| v == c) {
        return Some((position as u8, None));
    }
    EXT.iter()
        .find(|(v, _)| *v == c)
        .map(|(_, v)| (0x1b, Some(*v)))
}
fn units(text: &str, alphabet: Alphabet) -> Result<usize, Error> {
    text.chars().try_fold(0usize, |count, c| {
        let n = match alphabet {
            Alphabet::Gsm7 => {
                if encode_char(c).ok_or(Error::Unsupported)?.1.is_some() {
                    2
                } else {
                    1
                }
            }
            Alphabet::Ucs2 => {
                if c as u32 <= 0xffff && c != '\0' {
                    1
                } else {
                    return Err(Error::Unsupported);
                }
            }
        };
        count.checked_add(n).ok_or(Error::Bounds)
    })
}
fn pack_septet(out: &mut [u8], bit: usize, value: u8) -> Result<(), Error> {
    if bit.checked_add(7).is_none_or(|end| end > out.len() * 8) {
        return Err(Error::Bounds);
    }
    for i in 0..7 {
        if value & (1 << i) != 0 {
            out[(bit + i) / 8] |= 1 << ((bit + i) % 8);
        }
    }
    Ok(())
}
fn unpack_septet(data: &[u8], bit: usize) -> Result<u8, Error> {
    if bit.checked_add(7).is_none_or(|end| end > data.len() * 8) {
        return Err(Error::Bounds);
    }
    let mut value = 0;
    for i in 0..7 {
        value |= ((data[(bit + i) / 8] >> ((bit + i) % 8)) & 1) << i;
    }
    Ok(value)
}
fn encode_address(number: &str, out: &mut [u8]) -> Result<usize, Error> {
    let (digits, toa) = if let Some(digits) = number.strip_prefix('+') {
        (digits, 0x91)
    } else {
        (number, 0x81)
    };
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    let len = 2 + digits.len().div_ceil(2);
    if out.len() < len {
        return Err(Error::Bounds);
    }
    out[0] = digits.len() as u8;
    out[1] = toa;
    for (i, pair) in digits.as_bytes().chunks(2).enumerate() {
        out[2 + i] = (pair[0] - b'0') | pair.get(1).map_or(0xf0, |v| (*v - b'0') << 4);
    }
    Ok(len)
}

pub fn encode_submit(
    destination: &str,
    text: &str,
    options: SubmitOptions,
) -> Result<SubmitPdu, Error> {
    encode_submit_alphabet(destination, text, options, alphabet(text)?)
}
fn encode_submit_alphabet(
    destination: &str,
    text: &str,
    options: SubmitOptions,
    alphabet: Alphabet,
) -> Result<SubmitPdu, Error> {
    let mut result = SubmitPdu {
        bytes: [0; MAX_TPDU],
        len: 0,
    };
    result.bytes[0] = 0x01
        | if options.request_status { 0x20 } else { 0 }
        | if options.concatenation.is_some() {
            0x40
        } else {
            0
        };
    result.bytes[1] = options.reference;
    let mut pos = 2 + encode_address(destination, &mut result.bytes[2..])?;
    result.bytes[pos] = 0; // TP-PID
    result.bytes[pos + 1] = if alphabet == Alphabet::Gsm7 { 0 } else { 8 };
    let udl_pos = pos + 2;
    pos += 3;
    let data = &mut result.bytes[pos..pos + 140];
    let header = if let Some(c) = options.concatenation {
        c.validate()?;
        if c.wide {
            data[..7].copy_from_slice(&[
                6,
                8,
                4,
                (c.reference >> 8) as u8,
                c.reference as u8,
                c.total,
                c.part,
            ]);
            7
        } else {
            data[..6].copy_from_slice(&[5, 0, 3, c.reference as u8, c.total, c.part]);
            6
        }
    } else {
        0
    };
    let count = units(text, alphabet)?;
    let (udl, octets) = match alphabet {
        Alphabet::Gsm7 => {
            let header_septets = (header * 8usize).div_ceil(7);
            let udl = header_septets.checked_add(count).ok_or(Error::Bounds)?;
            if udl > 160 {
                return Err(Error::Bounds);
            }
            let mut bit = header_septets * 7;
            for c in text.chars() {
                let (first, second) = encode_char(c).ok_or(Error::Unsupported)?;
                pack_septet(data, bit, first)?;
                bit += 7;
                if let Some(second) = second {
                    pack_septet(data, bit, second)?;
                    bit += 7;
                }
            }
            (udl, (udl * 7).div_ceil(8))
        }
        Alphabet::Ucs2 => {
            let bytes = count
                .checked_mul(2)
                .and_then(|n| n.checked_add(header))
                .ok_or(Error::Bounds)?;
            if bytes > 140 {
                return Err(Error::Bounds);
            }
            let mut offset = header;
            for c in text.chars() {
                data[offset..offset + 2].copy_from_slice(&(c as u16).to_be_bytes());
                offset += 2;
            }
            (bytes, bytes)
        }
    };
    result.bytes[udl_pos] = udl as u8;
    result.len = (pos + octets) as u8;
    Ok(result)
}

/// Segmentation never splits an escape pair or UTF-8 character. All segments
/// use the same alphabet and a 16-bit reference supplied by the durable outbox.
pub fn encode_multipart(
    destination: &str,
    text: &str,
    reference: u16,
    request_status: bool,
) -> Result<Parts, Error> {
    let alpha = alphabet(text)?;
    let count = units(text, alpha)?;
    let single = if alpha == Alphabet::Gsm7 { 160 } else { 70 };
    let mut result = Parts {
        pdus: core::array::from_fn(|_| None),
        len: 0,
    };
    if count <= single {
        result.pdus[0] = Some(encode_submit_alphabet(
            destination,
            text,
            SubmitOptions {
                request_status,
                ..SubmitOptions::default()
            },
            alpha,
        )?);
        result.len = 1;
        return Ok(result);
    }
    let capacity = if alpha == Alphabet::Gsm7 { 152 } else { 66 };
    let mut ranges = [(0usize, 0usize); MAX_PARTS];
    let mut start = 0;
    let mut used = 0;
    let mut part = 0;
    for (index, c) in text.char_indices() {
        let cost =
            if alpha == Alphabet::Gsm7 && encode_char(c).ok_or(Error::Unsupported)?.1.is_some() {
                2
            } else {
                1
            };
        if used + cost > capacity {
            if part >= MAX_PARTS {
                return Err(Error::Bounds);
            }
            ranges[part] = (start, index);
            part += 1;
            start = index;
            used = 0;
        }
        used += cost;
    }
    if part >= MAX_PARTS {
        return Err(Error::Bounds);
    }
    ranges[part] = (start, text.len());
    part += 1;
    for (i, &(start, end)) in ranges[..part].iter().enumerate() {
        result.pdus[i] = Some(encode_submit_alphabet(
            destination,
            &text[start..end],
            SubmitOptions {
                reference: 0,
                request_status,
                concatenation: Some(Concatenation {
                    reference,
                    total: part as u8,
                    part: (i + 1) as u8,
                    wide: true,
                }),
            },
            alpha,
        )?);
    }
    result.len = part;
    Ok(result)
}
#[derive(Debug)]
pub struct Parts {
    pdus: [Option<SubmitPdu>; MAX_PARTS],
    len: usize,
}
impl Parts {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, index: usize) -> Option<&SubmitPdu> {
        self.pdus.get(index).and_then(Option::as_ref)
    }
    pub fn take(&mut self, index: usize) -> Option<SubmitPdu> {
        self.pdus.get_mut(index).and_then(Option::take)
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Cursor<'a> {
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(len).ok_or(Error::Bounds)?;
        let data = self.bytes.get(self.pos..end).ok_or(Error::Bounds)?;
        self.pos = end;
        Ok(data)
    }
    fn end(&self) -> Result<(), Error> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
}
fn decode_address(cursor: &mut Cursor<'_>) -> Result<Text<32>, Error> {
    let length = cursor.byte()? as usize;
    let toa = cursor.byte()?;
    if toa & 0x80 == 0 || length == 0 || length > 20 {
        return Err(Error::Invalid);
    }
    if toa & 0x70 == 0x50 {
        return Err(Error::Unsupported);
    }
    if !matches!(toa & 0x70, 0x00 | 0x10 | 0x20) || !matches!(toa & 0x0f, 0 | 1) {
        return Err(Error::Unsupported);
    }
    let data = cursor.take(length.div_ceil(2))?;
    let mut text = Text::empty();
    if toa & 0x70 == 0x10 {
        text.push('+')?;
    }
    for i in 0..length {
        let digit = (data[i / 2] >> (4 * (i % 2))) & 15;
        if digit > 9 {
            return Err(Error::Invalid);
        }
        text.push((b'0' + digit) as char)?;
    }
    if length % 2 == 1 && data[data.len() - 1] >> 4 != 0x0f {
        return Err(Error::Invalid);
    }
    Ok(text)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamp {
    pub year: u8,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub offset_quarters: i8,
}
fn timestamp(cursor: &mut Cursor<'_>) -> Result<Timestamp, Error> {
    let data = cursor.take(7)?;
    fn decimal(b: u8) -> Result<u8, Error> {
        let a = b & 15;
        let z = b >> 4;
        if a > 9 || z > 9 {
            Err(Error::Invalid)
        } else {
            Ok(a * 10 + z)
        }
    }
    let year = decimal(data[0])?;
    let month = decimal(data[1])?;
    let day = decimal(data[2])?;
    let hour = decimal(data[3])?;
    let minute = decimal(data[4])?;
    let second = decimal(data[5])?;
    let quarters = decimal(data[6] & !8)?;
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if year.is_multiple_of(4) {
                29
            } else {
                28
            }
        }
        _ => return Err(Error::Invalid),
    };
    if day == 0 || day > month_days || hour > 23 || minute > 59 || second > 59 || quarters > 96 {
        return Err(Error::Invalid);
    }
    Ok(Timestamp {
        year,
        month,
        day,
        hour,
        minute,
        second,
        offset_quarters: if data[6] & 8 != 0 {
            -(quarters as i8)
        } else {
            quarters as i8
        },
    })
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveredSms {
    pub origin: Text<32>,
    pub timestamp: Timestamp,
    pub alphabet: Alphabet,
    pub concatenation: Option<Concatenation>,
    pub text: Text<512>,
    pub class: Option<u8>,
}
fn dcs(value: u8) -> Result<(Alphabet, Option<u8>), Error> {
    if value & 0xc0 == 0 {
        if value & 0x20 != 0 {
            return Err(Error::Unsupported);
        }
        let a = match (value >> 2) & 3 {
            0 => Alphabet::Gsm7,
            2 => Alphabet::Ucs2,
            _ => return Err(Error::Unsupported),
        };
        Ok((
            a,
            if value & 0x10 != 0 {
                Some(value & 3)
            } else {
                None
            },
        ))
    } else if value & 0xf0 == 0xf0 && value & 0x0c == 0 {
        Ok((Alphabet::Gsm7, Some(value & 3)))
    } else {
        Err(Error::Unsupported)
    }
}
fn user_data(
    cursor: &mut Cursor<'_>,
    alpha: Alphabet,
    has_header: bool,
) -> Result<(Option<Concatenation>, Text<512>), Error> {
    let udl = cursor.byte()? as usize;
    let len = if alpha == Alphabet::Gsm7 {
        (udl * 7).div_ceil(8)
    } else {
        udl
    };
    if len > 140 || (alpha == Alphabet::Gsm7 && udl > 160) {
        return Err(Error::Bounds);
    }
    let data = cursor.take(len)?;
    let mut concat = None;
    let header = if has_header {
        let h = data.first().copied().ok_or(Error::Bounds)? as usize + 1;
        if h > len {
            return Err(Error::Bounds);
        }
        let mut p = 1;
        while p < h {
            if p + 2 > h {
                return Err(Error::Invalid);
            }
            let tag = data[p];
            let n = data[p + 1] as usize;
            p += 2;
            let e = p.checked_add(n).ok_or(Error::Bounds)?;
            if e > h {
                return Err(Error::Invalid);
            }
            let parsed = match (tag, n) {
                (0, 3) => Some(Concatenation {
                    reference: data[p] as u16,
                    total: data[p + 1],
                    part: data[p + 2],
                    wide: false,
                }),
                (8, 4) => Some(Concatenation {
                    reference: u16::from_be_bytes([data[p], data[p + 1]]),
                    total: data[p + 2],
                    part: data[p + 3],
                    wide: true,
                }),
                (0 | 8, _) => return Err(Error::Invalid),
                (0x24 | 0x25, _) => return Err(Error::Unsupported),
                _ => None,
            };
            if let Some(c) = parsed {
                c.validate()?;
                if concat.is_some() {
                    return Err(Error::Invalid);
                }
                concat = Some(c);
            }
            p = e;
        }
        h
    } else {
        0
    };
    let mut text = Text::empty();
    match alpha {
        Alphabet::Gsm7 => {
            let start = (header * 8).div_ceil(7);
            if start > udl {
                return Err(Error::Invalid);
            }
            let mut escape = false;
            for i in start..udl {
                let code = unpack_septet(data, i * 7)?;
                if escape {
                    text.push(
                        EXT.iter()
                            .find(|(_, v)| *v == code)
                            .map(|(c, _)| *c)
                            .ok_or(Error::Unsupported)?,
                    )?;
                    escape = false;
                } else if code == 0x1b {
                    escape = true;
                } else {
                    text.push(GSM[code as usize])?;
                }
            }
            if escape {
                return Err(Error::Invalid);
            }
        }
        Alphabet::Ucs2 => {
            if !(len - header).is_multiple_of(2) {
                return Err(Error::Invalid);
            }
            for pair in data[header..].chunks_exact(2) {
                let value = u16::from_be_bytes([pair[0], pair[1]]);
                if (0xd800..=0xdfff).contains(&value) {
                    return Err(Error::Unsupported);
                }
                text.push(char::from_u32(value as u32).ok_or(Error::Invalid)?)?;
            }
        }
    }
    Ok((concat, text))
}
pub fn decode_deliver(tpdu: &[u8]) -> Result<DeliveredSms, Error> {
    if tpdu.len() > MAX_TPDU {
        return Err(Error::Bounds);
    }
    let mut cursor = Cursor {
        bytes: tpdu,
        pos: 0,
    };
    let first = cursor.byte()?;
    if first & 3 != 0 {
        return Err(Error::Invalid);
    }
    let origin = decode_address(&mut cursor)?;
    let pid = cursor.byte()?;
    if pid != 0 {
        return Err(Error::Unsupported);
    }
    let (alphabet, class) = dcs(cursor.byte()?)?;
    let timestamp = timestamp(&mut cursor)?;
    let (concatenation, text) = user_data(&mut cursor, alphabet, first & 0x40 != 0)?;
    cursor.end()?;
    Ok(DeliveredSms {
        origin,
        timestamp,
        alphabet,
        concatenation,
        text,
        class,
    })
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryStatus {
    Delivered,
    CompletedUnconfirmed,
    TemporaryRetry,
    PermanentFailure,
    TemporaryNoRetry,
    Reserved,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StatusReport {
    pub reference: u8,
    pub recipient: Text<32>,
    pub submitted: Timestamp,
    pub discharged: Timestamp,
    pub status: u8,
    pub category: DeliveryStatus,
}
pub fn decode_status_report(tpdu: &[u8]) -> Result<StatusReport, Error> {
    if tpdu.len() > MAX_TPDU {
        return Err(Error::Bounds);
    }
    let mut c = Cursor {
        bytes: tpdu,
        pos: 0,
    };
    let first = c.byte()?;
    if first & 3 != 2 {
        return Err(Error::Invalid);
    }
    let reference = c.byte()?;
    let recipient = decode_address(&mut c)?;
    let submitted = timestamp(&mut c)?;
    let discharged = timestamp(&mut c)?;
    let status = c.byte()?;
    // Optional TP-PI is accepted only for the explicitly supported fields.
    if c.pos < c.bytes.len() {
        let pi = c.byte()?;
        if pi & 0xf8 != 0 {
            return Err(Error::Unsupported);
        }
        if pi & 1 != 0 && c.byte()? != 0 {
            return Err(Error::Unsupported);
        }
        let alpha = if pi & 2 != 0 {
            dcs(c.byte()?)?.0
        } else {
            Alphabet::Gsm7
        };
        if pi & 4 != 0 {
            let _ = user_data(&mut c, alpha, first & 0x40 != 0)?;
        }
    }
    c.end()?;
    let category = match status {
        0x00 => DeliveryStatus::Delivered,
        0x01..=0x1f => DeliveryStatus::CompletedUnconfirmed,
        0x20..=0x3f => DeliveryStatus::TemporaryRetry,
        0x40..=0x5f => DeliveryStatus::PermanentFailure,
        0x60..=0x7f => DeliveryStatus::TemporaryNoRetry,
        _ => DeliveryStatus::Reserved,
    };
    Ok(StatusReport {
        reference,
        recipient,
        submitted,
        discharged,
        status,
        category,
    })
}

/// Strict hex conversion for AT PDU mode; output remains untouched on failure.
pub fn decode_hex(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    if !input.len().is_multiple_of(2) || input.len() / 2 > out.len() {
        return Err(Error::Bounds);
    }
    fn digit(v: u8) -> Option<u8> {
        match v {
            b'0'..=b'9' => Some(v - b'0'),
            b'a'..=b'f' => Some(v - b'a' + 10),
            b'A'..=b'F' => Some(v - b'A' + 10),
            _ => None,
        }
    }
    if input.iter().any(|&v| digit(v).is_none()) {
        return Err(Error::Invalid);
    }
    for (p, target) in input.chunks_exact(2).zip(out.iter_mut()) {
        *target = digit(p[0]).expect("validated") << 4 | digit(p[1]).expect("validated");
    }
    Ok(input.len() / 2)
}
