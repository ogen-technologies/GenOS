//! Strict ES10 framing for the SGP.22 v2 consumer path. Authentication remains
//! inside the eUICC: no certificate/signature success is inferred from SW=9000.
//! Protocol source: SGP.22 §§2.5.5, 5.7; encodings independently cross-checked
//! against AOSP EuiccPort and the published RSPDefinitions ASN.1 module.
use crate::private_io::{Blob, Store};
use crate::{Error, esim::TlvReader, uicc::Apdu};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

pub const ISDR_AID: [u8; 16] = [
    0xa0, 0, 0, 5, 0x59, 0x10, 0x10, 0xff, 0xff, 0xff, 0xff, 0x89, 0, 0, 1, 0,
];
pub fn validate_device_info(device_info: &[u8]) -> Result<(), Error> {
    let info = only(device_info, 0xa1)?;
    let mut d = TlvReader::new(info, 512, 16)?;
    let tac = d.read()?.ok_or(Error::Invalid)?;
    if tac.tag != 0x80 || tac.value.len() != 4 || tac.value.iter().any(|b| b & 15 > 9 || b >> 4 > 9)
    {
        return Err(Error::Invalid);
    }
    let caps = d.read()?.ok_or(Error::Invalid)?;
    if caps.tag != 0xa1 {
        return Err(Error::Invalid);
    }
    let mut caps = TlvReader::new(caps.value, 128, 10)?;
    let mut last = None;
    while let Some(cap) = caps.read()? {
        if !(0x80..=0x88).contains(&cap.tag)
            || cap.value.len() != 3
            || last.is_some_and(|v| v >= cap.tag)
        {
            return Err(Error::Unsupported);
        }
        last = Some(cap.tag);
    }
    if let Some(imei) = d.read()?
        && (imei.tag != 0x82 || imei.value.len() != 8 || d.read()?.is_some())
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
pub const MAX_AUTH: usize = 16 * 1024;
pub const MAX_BPP: usize = 1024 * 1024;
pub const MAX_SEGMENTS: usize = 1024;

/// Sequence and destination from a signed installation receipt. The caller
/// still authenticates HTTPS for this exact host; a notification is retained
/// until the server has accepted it durably.
pub fn installation_notification(bytes: &[u8]) -> Result<(u32, &str), Error> {
    let mut root = TlvReader::new(only(bytes, 0xbf37)?, MAX_AUTH, 3)?;
    let data = root.read()?.ok_or(Error::Invalid)?;
    if data.tag != 0xbf27 {
        return Err(Error::Invalid);
    }
    let mut fields = TlvReader::new(data.value, MAX_AUTH, 5)?;
    let tx = fields.read()?.ok_or(Error::Invalid)?;
    if tx.tag != 0x80 || tx.value.is_empty() || tx.value.len() > 16 {
        return Err(Error::Invalid);
    }
    let metadata = fields.read()?.ok_or(Error::Invalid)?;
    if metadata.tag != 0xbf2f {
        return Err(Error::Invalid);
    }
    notification_metadata(metadata.value)
}
pub(crate) fn notification_metadata(bytes: &[u8]) -> Result<(u32, &str), Error> {
    let mut r = TlvReader::new(bytes, 512, 5)?;
    let sequence = r.read()?.ok_or(Error::Invalid)?;
    if sequence.tag != 0x80
        || sequence.value.is_empty()
        || sequence.value.len() > 5
        || sequence.value[0] & 128 != 0
        || (sequence.value.len() > 1 && sequence.value[0] == 0 && sequence.value[1] & 128 == 0)
    {
        return Err(Error::Invalid);
    }
    let mut number = 0u32;
    for b in sequence.value {
        number = number
            .checked_mul(256)
            .and_then(|n| n.checked_add(*b as u32))
            .ok_or(Error::Bounds)?;
    }
    let event = r.read()?.ok_or(Error::Invalid)?;
    if event.tag != 0x81 || event.value != [7, 0x80] {
        return Err(Error::Unsupported);
    }
    let address = r.read()?.ok_or(Error::Invalid)?;
    if address.tag != 0x82 {
        return Err(Error::Invalid);
    }
    let host = core::str::from_utf8(address.value).map_err(|_| Error::Invalid)?;
    let mut url = [0; 261];
    if host.len() > 253 {
        return Err(Error::Bounds);
    }
    url[..8].copy_from_slice(b"https://");
    url[8..8 + host.len()].copy_from_slice(host.as_bytes());
    let validated = crate::carrier::HttpUrl::new(
        core::str::from_utf8(&url[..8 + host.len()]).map_err(|_| Error::Invalid)?,
    )?;
    if validated.host() != host || validated.port() != 443 {
        return Err(Error::Invalid);
    }
    if let Some(iccid) = r.read()? {
        if iccid.tag != 0x5a {
            return Err(Error::Invalid);
        }
        Iccid::new(iccid.value.try_into().map_err(|_| Error::Invalid)?)?;
    }
    if r.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok((number, host))
}
pub fn notification_sent(sequence: u32, output: &mut [u8]) -> Result<usize, Error> {
    let mut value = [0; 5];
    value[1..].copy_from_slice(&sequence.to_be_bytes());
    let mut start = 1;
    while start < 4 && value[start] == 0 {
        start += 1;
    }
    if value[start] & 128 != 0 {
        start -= 1;
    }
    let mut inner = [0; 7];
    let n = wrap(0x80, &[&value[start..]], &mut inner)?;
    wrap(0xbf30, &[&inner[..n]], output)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Management {
    Enable,
    Disable,
    Delete,
}
impl Management {
    pub const fn tag(self) -> u32 {
        match self {
            Self::Enable => 0xbf31,
            Self::Disable => 0xbf32,
            Self::Delete => 0xbf33,
        }
    }
}

/// ICCID encoded as EF-ICCID low nibble first. A final high F nibble pads 19
/// digits; 20 digits have no padding. No other nondecimal nibble is accepted.
#[derive(Clone, Eq, PartialEq)]
pub struct Iccid([u8; 10]);
impl Iccid {
    pub fn new(bytes: [u8; 10]) -> Result<Self, Error> {
        if bytes
            .iter()
            .enumerate()
            .any(|(i, b)| b & 15 > 9 || b >> 4 > 9 && !(i == 9 && b >> 4 == 15))
        {
            return Err(Error::Invalid);
        }
        Ok(Self(bytes))
    }
    pub fn bytes(&self) -> &[u8; 10] {
        &self.0
    }
}
impl Drop for Iccid {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
impl core::fmt::Debug for Iccid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Iccid([redacted])")
    }
}

pub fn only(bytes: &[u8], tag: u32) -> Result<&[u8], Error> {
    let mut r = TlvReader::new(bytes, MAX_BPP, 2)?;
    let value = r.read()?.ok_or(Error::Invalid)?;
    if value.tag != tag || r.read()?.is_some() {
        return Err(Error::Invalid);
    }
    Ok(value.value)
}
fn header(tag: u32, len: usize, output: &mut [u8]) -> Result<usize, Error> {
    if len > MAX_BPP || output.len() < 7 {
        return Err(Error::Bounds);
    }
    let tag_bytes = tag.to_be_bytes();
    let start = tag_bytes
        .iter()
        .position(|b| *b != 0)
        .ok_or(Error::Invalid)?;
    let mut pos = 4 - start;
    output[..pos].copy_from_slice(&tag_bytes[start..]);
    if len < 128 {
        output[pos] = len as u8;
        pos += 1;
    } else {
        let n = if len <= 255 {
            1
        } else if len <= 65535 {
            2
        } else {
            3
        };
        output[pos] = 0x80 | n;
        pos += 1;
        for shift in (0..n).rev() {
            output[pos] = (len >> (shift * 8)) as u8;
            pos += 1;
        }
    }
    Ok(pos)
}
pub(crate) fn wrap(tag: u32, parts: &[&[u8]], output: &mut [u8]) -> Result<usize, Error> {
    let len = parts
        .iter()
        .try_fold(0usize, |n, p| n.checked_add(p.len()).ok_or(Error::Bounds))?;
    let mut head = [0; 7];
    let h = header(tag, len, &mut head)?;
    let end = h.checked_add(len).ok_or(Error::Bounds)?;
    if end > output.len() {
        return Err(Error::Bounds);
    }
    output[..h].copy_from_slice(&head[..h]);
    let mut pos = h;
    for p in parts {
        output[pos..pos + p.len()].copy_from_slice(p);
        pos += p.len();
    }
    Ok(pos)
}

pub fn select(channel: u8) -> Result<Apdu, Error> {
    Apdu::short(cla(channel, false)?, 0xa4, 4, 0, &ISDR_AID, Some(256))
}
fn cla(channel: u8, proprietary: bool) -> Result<u8, Error> {
    let c = match channel {
        0..=3 => channel,
        4..=19 => 0x40 | (channel - 4),
        _ => return Err(Error::Invalid),
    };
    Ok(c | if proprietary { 0x80 } else { 0 })
}
/// STORE DATA sequence within one ES10 data object. Each data object starts at
/// block zero. A result is accepted only after the final block and GET RESPONSE.
pub fn store_data(channel: u8, block: u8, last: bool, data: &[u8]) -> Result<Apdu, Error> {
    if data.is_empty() {
        return Err(Error::Invalid);
    }
    Apdu::short(
        cla(channel, true)?,
        0xe2,
        if last { 0x91 } else { 0x11 },
        block,
        data,
        Some(256),
    )
}
pub fn get_response(channel: u8, remaining: u16) -> Result<Apdu, Error> {
    Apdu::short(cla(channel, false)?, 0xc0, 0, 0, &[], Some(remaining))
}

pub fn management(action: Management, iccid: &Iccid, output: &mut [u8]) -> Result<usize, Error> {
    let mut id = [0; 12];
    id[..2].copy_from_slice(&[0x5a, 10]);
    id[2..].copy_from_slice(iccid.bytes());
    let result = if action == Management::Delete {
        wrap(action.tag(), &[&id], output)
    } else {
        // A0 is the profileIdentifier CHOICE; refresh=true forces an observed
        // refresh/reconciliation before any claim that a profile is usable.
        let mut choice = [0; 14];
        choice[..2].copy_from_slice(&[0xa0, 12]);
        choice[2..].copy_from_slice(&id);
        let result = wrap(action.tag(), &[&choice, &[0x81, 1, 0xff]], output);
        choice.zeroize();
        result
    };
    id.zeroize();
    result
}
pub fn management_result(action: Management, bytes: &[u8]) -> Result<(), Error> {
    let result = only(only(bytes, action.tag())?, 0x80)?;
    if result == [0] {
        Ok(())
    } else if result.len() == 1 {
        Err(Error::Rejected)
    } else {
        Err(Error::Invalid)
    }
}

pub fn profile_query(iccid: &Iccid, output: &mut [u8]) -> Result<usize, Error> {
    let mut id = [0; 14];
    id[..4].copy_from_slice(&[0xa0, 12, 0x5a, 10]);
    id[4..].copy_from_slice(iccid.bytes());
    let result = wrap(0xbf2d, &[&id, &[0x5c, 3, 0x5a, 0x9f, 0x70]], output);
    id.zeroize();
    result
}
/// Result of a read-only, ICCID-filtered GetProfilesInfo. Empty list means the
/// profile is absent; extra profiles or fields not requested are rejected.
pub fn observed_profile(bytes: &[u8], iccid: &Iccid) -> Result<Option<bool>, Error> {
    let list = only(only(bytes, 0xbf2d)?, 0xa0)?;
    if list.is_empty() {
        return Ok(None);
    }
    let mut r = TlvReader::new(only(list, 0xe3)?, MAX_AUTH, 3)?;
    let id = r.read()?.ok_or(Error::Invalid)?;
    let state = r.read()?.ok_or(Error::Invalid)?;
    if id.tag != 0x5a
        || id.value != iccid.bytes()
        || state.tag != 0x9f70
        || state.value.len() != 1
        || r.read()?.is_some()
    {
        return Err(Error::Invalid);
    }
    match state.value[0] {
        0 => Ok(Some(false)),
        1 => Ok(Some(true)),
        _ => Err(Error::Invalid),
    }
}
pub fn challenge(bytes: &[u8]) -> Result<[u8; 16], Error> {
    only(only(bytes, 0xbf2e)?, 0x80)?
        .try_into()
        .map_err(|_| Error::Invalid)
}
pub fn eid(bytes: &[u8]) -> Result<[u8; 16], Error> {
    let eid: [u8; 16] = only(only(bytes, 0xbf3e)?, 0x5a)?
        .try_into()
        .map_err(|_| Error::Invalid)?;
    if eid.iter().any(|b| b & 15 > 9 || b >> 4 > 9) {
        return Err(Error::Invalid);
    }
    Ok(eid)
}

/// SHA256(SHA256(UTF-8 confirmation code) || binary TransactionID), SGP.22.
/// Neither intermediate hash nor caller-owned confirmation text is logged.
pub fn confirmation_hash(code: &str, transaction: &[u8]) -> Result<[u8; 32], Error> {
    if code.is_empty()
        || code.len() > 64
        || code.chars().any(char::is_control)
        || transaction.is_empty()
        || transaction.len() > 16
    {
        return Err(Error::Invalid);
    }
    let mut first = Sha256::digest(code.as_bytes());
    let mut hash = Sha256::new();
    hash.update(first.as_slice());
    hash.update(transaction);
    first.zeroize();
    Ok(hash.finalize().into())
}

pub struct ServerAuthentication<'a> {
    pub signed: &'a [u8],
    pub signature: &'a [u8],
    pub ci_key: &'a [u8],
    pub certificate: &'a [u8],
}
impl ServerAuthentication<'_> {
    /// Bind the server's signed data to this exact challenge, transaction and
    /// configured SM-DP+. The eUICC still must validate certificate and signature.
    pub fn validate(
        &self,
        transaction: &[u8],
        challenge: &[u8; 16],
        host: &str,
    ) -> Result<(), Error> {
        let mut r = TlvReader::new(only(self.signed, 0x30)?, MAX_AUTH, 5)?;
        for (tag, expected) in [
            (0x80, transaction),
            (0x81, challenge.as_slice()),
            (0x83, host.as_bytes()),
        ] {
            let field = r.read()?.ok_or(Error::Invalid)?;
            if field.tag != tag || field.value != expected {
                return Err(Error::Stale);
            }
        }
        let server = r.read()?.ok_or(Error::Invalid)?;
        if server.tag != 0x84 || server.value.len() != 16 || r.read()?.is_some() {
            return Err(Error::Invalid);
        }
        if only(self.signature, 0x5f37)?.len() != 64
            || only(self.ci_key, 4)?.len() != 20
            || only(self.certificate, 0x30)?.is_empty()
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    /// device_info is a validated/context-specific A1 containing actual TAC and
    /// device capabilities from the BSP. It is never synthesized as "supported".
    pub fn encode(
        &self,
        matching_id: &str,
        device_info: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Error> {
        if matching_id.len() > 256 || matching_id.chars().any(char::is_control) {
            return Err(Error::Bounds);
        }
        validate_device_info(device_info)?;
        let mut matching = [0; 263];
        let ml = wrap(0x80, &[matching_id.as_bytes()], &mut matching)?;
        let mut context = [0; 800];
        let cl = wrap(0xa0, &[&matching[..ml], device_info], &mut context)?;
        let result = wrap(
            0xbf38,
            &[
                self.signed,
                self.signature,
                self.ci_key,
                self.certificate,
                &context[..cl],
            ],
            output,
        );
        matching.zeroize();
        context.zeroize();
        result
    }
}

pub struct Prepare<'a> {
    pub signed: &'a [u8],
    pub signature: &'a [u8],
    pub certificate: &'a [u8],
}
impl Prepare<'_> {
    pub fn confirmation_required(&self, transaction: &[u8]) -> Result<bool, Error> {
        let mut r = TlvReader::new(only(self.signed, 0x30)?, MAX_AUTH, 4)?;
        let tx = r.read()?.ok_or(Error::Invalid)?;
        if tx.tag != 0x80 || tx.value != transaction {
            return Err(Error::Stale);
        }
        let cc = r.read()?.ok_or(Error::Invalid)?;
        if cc.tag != 1 || cc.value.len() != 1 || !matches!(cc.value[0], 0 | 255) {
            return Err(Error::Invalid);
        }
        if let Some(key) = r.read()?
            && (key.tag != 0x5f49 || key.value.len() != 65 || r.read()?.is_some())
        {
            return Err(Error::Unsupported);
        }
        if only(self.signature, 0x5f37)?.len() != 64 || only(self.certificate, 0x30)?.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(cc.value[0] != 0)
    }
    pub fn encode(
        &self,
        transaction: &[u8],
        confirmation: Option<&str>,
        output: &mut [u8],
    ) -> Result<usize, Error> {
        let required = self.confirmation_required(transaction)?;
        if required != confirmation.is_some() {
            return Err(Error::Forbidden);
        }
        let mut hash = [0; 34];
        let mut length = 0;
        if let Some(code) = confirmation {
            hash[..2].copy_from_slice(&[4, 32]);
            hash[2..].copy_from_slice(&confirmation_hash(code, transaction)?);
            length = 34;
        }
        let result = wrap(
            0xbf21,
            &[
                self.signed,
                self.signature,
                &hash[..length],
                self.certificate,
            ],
            output,
        );
        hash.zeroize();
        result
    }
}

/// Validate response CHOICE, transaction and signature object. SW=9000 with
/// an A1 error choice is a rejection; empty A0 never establishes authentication.
pub fn authenticated_response(tag: u32, bytes: &[u8], transaction: &[u8]) -> Result<(), Error> {
    if !matches!(tag, 0xbf38 | 0xbf21) {
        return Err(Error::Unsupported);
    }
    let mut root = TlvReader::new(only(bytes, tag)?, MAX_AUTH, 2)?;
    let choice = root.read()?.ok_or(Error::Invalid)?;
    if root.read()?.is_some() {
        return Err(Error::Invalid);
    }
    if choice.tag == 0xa1 {
        return Err(Error::Rejected);
    }
    if choice.tag != 0xa0 {
        return Err(Error::Invalid);
    }
    let mut fields = TlvReader::new(choice.value, MAX_AUTH, 5)?;
    let signed = fields.read()?.ok_or(Error::Invalid)?;
    if signed.tag != 0x30 {
        return Err(Error::Invalid);
    }
    let mut inner = TlvReader::new(signed.value, MAX_AUTH, 8)?;
    let tx = inner.read()?.ok_or(Error::Invalid)?;
    if tx.tag != 0x80 || tx.value != transaction {
        return Err(Error::Stale);
    }
    if tag == 0xbf38 {
        for (tag, min, max) in [
            (0x83, 1, 253),
            (0x84, 16, 16),
            (0xbf22, 1, 4096),
            (0xa0, 1, 4096),
        ] {
            let value = inner.read()?.ok_or(Error::Invalid)?;
            if value.tag != tag || !(min..=max).contains(&value.value.len()) {
                return Err(Error::Invalid);
            }
        }
    } else if tag == 0xbf21 {
        let key = inner.read()?.ok_or(Error::Invalid)?;
        if key.tag != 0x5f49 || key.value.len() != 65 || key.value[0] != 4 {
            return Err(Error::Invalid);
        }
        if let Some(hash) = inner.read()?
            && (hash.tag != 4 || hash.value.len() != 32)
        {
            return Err(Error::Invalid);
        }
    } else {
        return Err(Error::Unsupported);
    }
    if inner.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    let sig = fields.read()?.ok_or(Error::Invalid)?;
    if sig.tag != 0x5f37 || sig.value.len() != 64 {
        return Err(Error::Invalid);
    }
    if tag == 0xbf38 {
        for _ in 0..2 {
            let cert = fields.read()?.ok_or(Error::Invalid)?;
            if cert.tag != 0x30 || cert.value.is_empty() {
                return Err(Error::Invalid);
            }
        }
    }
    if fields.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok(())
}

/// Correlate values signed by the eUICC with the exact immutable command it
/// received. Cryptographic verification remains on the card and SM-DP+.
pub fn correlate_authentication(tag: u32, request: &[u8], response: &[u8]) -> Result<(), Error> {
    let mut command = TlvReader::new(only(request, tag)?, MAX_AUTH, 6)?;
    let signed = command.read()?.ok_or(Error::Invalid)?;
    if signed.tag != 0x30 {
        return Err(Error::Invalid);
    }
    let mut expected = TlvReader::new(signed.value, MAX_AUTH, 6)?;
    let transaction = expected.read()?.ok_or(Error::Invalid)?;
    authenticated_response(tag, response, transaction.value)?;
    let mut root = TlvReader::new(only(only(response, tag)?, 0xa0)?, MAX_AUTH, 5)?;
    let signed = root.read()?.ok_or(Error::Invalid)?;
    let mut observed = TlvReader::new(signed.value, MAX_AUTH, 8)?;
    observed.read()?;
    if tag == 0xbf38 {
        expected.read()?; // Original eUICC challenge is in ServerSigned1 only.
        for _ in 0..2 {
            let a = expected.read()?.ok_or(Error::Invalid)?;
            let b = observed.read()?.ok_or(Error::Invalid)?;
            if a.tag != b.tag || a.value != b.value {
                return Err(Error::Stale);
            }
        }
        observed.read()?; // EUICCInfo2 is authored by the eUICC.
        let ctx = observed.read()?.ok_or(Error::Invalid)?;
        for _ in 0..3 {
            command.read()?.ok_or(Error::Invalid)?;
        }
        let original = command.read()?.ok_or(Error::Invalid)?;
        if original.tag != 0xa0 || ctx.tag != 0xa0 || original.value != ctx.value {
            return Err(Error::Stale);
        }
    } else if tag == 0xbf21 {
        expected.read()?;
        let original_key = expected.read()?;
        let key = observed.read()?.ok_or(Error::Invalid)?;
        if original_key.is_some_and(|k| k.tag != key.tag || k.value != key.value) {
            return Err(Error::Stale);
        }
        command.read()?.ok_or(Error::Invalid)?;
        let candidate = command.read()?.ok_or(Error::Invalid)?;
        let hash = observed.read()?;
        if candidate.tag == 4 {
            if hash.is_none_or(|h| h.tag != 4 || h.value != candidate.value) {
                return Err(Error::Stale);
            }
        } else if hash.is_some() {
            return Err(Error::Stale);
        }
    } else {
        return Err(Error::Unsupported);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Segment {
    pub offset: u32,
    pub length: u32,
}
/// Prevalidated BPP segmentation. Ranges partition the original DER without
/// copying private package bytes. No APDU is sent until every range is valid.
pub struct PackagePlan {
    segments: [Segment; MAX_SEGMENTS],
    len: usize,
}
impl PackagePlan {
    /// Validate a sealed BPP by reading DER headers, not its encrypted payloads.
    /// This rejects unknown/missing/order-conflicting blocks before any APDU.
    pub fn from_blob<S: Store>(
        store: &mut S,
        blob: &Blob,
        transaction: &[u8],
    ) -> Result<Self, Error> {
        if blob.length == 0 || blob.length as usize > MAX_BPP {
            return Err(Error::Bounds);
        }
        let (tag, head, len) = frame(store, blob, 0)?;
        if tag != 0xbf36 || head + len != blob.length as usize {
            return Err(Error::Invalid);
        }
        let (tag, first_head, first_len) = frame(store, blob, head)?;
        if tag != 0xbf23 || first_len > 4096 {
            return Err(Error::Invalid);
        }
        let mut secure = [0; 4096];
        let count = store.read(blob, (head + first_head) as u32, &mut secure[..first_len])?;
        let validation = if count == first_len {
            secure_channel(&secure[..count], transaction)
        } else {
            Err(Error::Bounds)
        };
        secure.zeroize();
        validation?;
        let mut plan = Self {
            segments: [Segment::default(); MAX_SEGMENTS],
            len: 0,
        };
        let mut offset = head + first_head + first_len;
        plan.push(0, offset)?;
        let mut expected = 0xa0;
        while offset < blob.length as usize {
            let (tag, header, length) = frame(store, blob, offset)?;
            if tag != expected {
                if expected == 0xa2 && tag == 0xa3 {
                    expected = 0xa3;
                } else {
                    return Err(Error::Unsupported);
                }
            }
            let child = match tag {
                0xa0 | 0xa2 => 0x87,
                0xa1 => 0x88,
                0xa3 => 0x86,
                _ => return Err(Error::Unsupported),
            };
            let end = offset
                .checked_add(header)
                .and_then(|n| n.checked_add(length))
                .ok_or(Error::Bounds)?;
            if end > blob.length as usize {
                return Err(Error::Bounds);
            }
            let split = matches!(tag, 0xa1 | 0xa3);
            plan.push(offset, if split { header } else { header + length })?;
            offset += header;
            let mut count = 0;
            while offset < end {
                if count == MAX_SEGMENTS {
                    return Err(Error::Bounds);
                }
                let (t, h, l) = frame(store, blob, offset)?;
                if t != child || l == 0 || h + l > end - offset {
                    return Err(Error::Invalid);
                }
                if split {
                    plan.push(offset, h + l)?;
                }
                offset += h + l;
                count += 1;
            }
            if count == 0 {
                return Err(Error::Invalid);
            }
            expected += 1;
        }
        if expected != 0xa4 || offset != blob.length as usize {
            return Err(Error::Invalid);
        }
        Ok(plan)
    }
    pub fn new(bytes: &[u8], transaction: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BPP {
            return Err(Error::Bounds);
        }
        let value = only(bytes, 0xbf36)?;
        let outer_header = bytes.len() - value.len();
        let mut r = TlvReader::new(value, MAX_BPP, 6)?;
        let first = r.read()?.ok_or(Error::Invalid)?;
        if first.tag != 0xbf23 {
            return Err(Error::Invalid);
        }
        secure_channel(first.value, transaction)?;
        let first_end = outer_header + r.pos;
        let mut plan = Self {
            segments: [Segment::default(); MAX_SEGMENTS],
            len: 0,
        };
        plan.push(0, first_end)?;
        let mut offset = first_end;
        let mut expected = 0xa0;
        while let Some(sequence) = r.read()? {
            if sequence.tag != expected {
                if expected == 0xa2 && sequence.tag == 0xa3 {
                    expected = 0xa3;
                } else {
                    return Err(Error::Unsupported);
                }
            }
            let head = outer_header + r.pos - offset - sequence.value.len();
            let mut children = TlvReader::new(sequence.value, MAX_BPP, MAX_SEGMENTS as u16)?;
            let child_tag = match sequence.tag {
                0xa0 | 0xa2 => 0x87,
                0xa1 => 0x88,
                0xa3 => 0x86,
                _ => return Err(Error::Unsupported),
            };
            let mut count = 0;
            let mut position = offset + head;
            if sequence.tag == 0xa0 || sequence.tag == 0xa2 {
                plan.push(offset, head + sequence.value.len())?;
            } else {
                plan.push(offset, head)?;
            }
            while let Some(child) = children.read()? {
                if child.tag != child_tag || child.value.is_empty() {
                    return Err(Error::Invalid);
                }
                let end = offset + head + children.pos;
                if sequence.tag == 0xa1 || sequence.tag == 0xa3 {
                    plan.push(position, end - position)?;
                }
                position = end;
                count += 1;
            }
            if count == 0 {
                return Err(Error::Invalid);
            }
            offset += head + sequence.value.len();
            expected += 1;
        }
        if expected != 0xa4 || offset != bytes.len() || outer_header < 3 {
            return Err(Error::Invalid);
        }
        Ok(plan)
    }
    fn push(&mut self, offset: usize, length: usize) -> Result<(), Error> {
        if self.len == MAX_SEGMENTS || length == 0 || length > 255 * 256 {
            return Err(Error::Bounds);
        }
        self.segments[self.len] = Segment {
            offset: offset as u32,
            length: length as u32,
        };
        self.len += 1;
        Ok(())
    }
    pub fn segments(&self) -> &[Segment] {
        &self.segments[..self.len]
    }
}
fn frame<S: Store>(
    store: &mut S,
    blob: &Blob,
    offset: usize,
) -> Result<(u32, usize, usize), Error> {
    if offset >= blob.length as usize {
        return Err(Error::Bounds);
    }
    let mut bytes = [0; 7];
    let count = store.read(blob, offset as u32, &mut bytes)?;
    if count != (blob.length as usize - offset).min(7) {
        return Err(Error::Bounds);
    }
    let mut r = TlvReader::new(&bytes[..count], 7, 1)?;
    let (tag, len) = r.read_header()?;
    if r.pos + len > blob.length as usize - offset {
        return Err(Error::Bounds);
    }
    Ok((tag, r.pos, len))
}
fn secure_channel(bytes: &[u8], transaction: &[u8]) -> Result<(), Error> {
    let mut r = TlvReader::new(bytes, 4096, 6)?;
    let op = r.read()?.ok_or(Error::Invalid)?;
    let tx = r.read()?.ok_or(Error::Invalid)?;
    if op.tag != 0x82 || op.value != [1] || tx.tag != 0x80 || tx.value != transaction {
        return Err(Error::Stale);
    }
    let crt = r.read()?.ok_or(Error::Invalid)?;
    if crt.tag != 0xa6 {
        return Err(Error::Invalid);
    }
    let mut c = TlvReader::new(crt.value, 64, 4)?;
    for (tag, value) in [(0x80, 0x88), (0x81, 0x10)] {
        let f = c.read()?.ok_or(Error::Invalid)?;
        if f.tag != tag || f.value != [value] {
            return Err(Error::Unsupported);
        }
    }
    let host = c.read()?.ok_or(Error::Invalid)?;
    if host.tag != 0x84 || host.value.is_empty() || host.value.len() > 16 || c.read()?.is_some() {
        return Err(Error::Invalid);
    }
    let key = r.read()?.ok_or(Error::Invalid)?;
    let sig = r.read()?.ok_or(Error::Invalid)?;
    if key.tag != 0x5f49
        || key.value.len() != 65
        || key.value[0] != 4
        || sig.tag != 0x5f37
        || sig.value.len() != 64
        || r.read()?.is_some()
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
