//! SGP.22 ES9+ HTTPS JSON binding. No unverified status flag or certificate
//! bypass: successful envelopes still require correlated ES10 validation.
//! HTTPS transport must verify the configured SM-DP+ name/chain/time and forbid
//! redirects. JSON duplicate keys, escapes in protocol identifiers and unknown
//! response fields are refused by this bounded baseline profile.
use super::{TlvReader, es10};
use crate::{
    Error,
    private_io::{Blob, CHUNK_BYTES, Store},
};
use base64ct::{Base64, Encoding};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_JSON: usize = es10::MAX_BPP.div_ceil(3) * 4 + 4096;
pub const INITIATE: &str = "/gsma/rsp2/es9plus/initiateAuthentication";
pub const AUTHENTICATE: &str = "/gsma/rsp2/es9plus/authenticateClient";
pub const PACKAGE: &str = "/gsma/rsp2/es9plus/getBoundProfilePackage";
pub const NOTIFY: &str = "/gsma/rsp2/es9plus/handleNotification";
pub const CANCEL: &str = "/gsma/rsp2/es9plus/cancelSession";

struct Writer<'a> {
    out: &'a mut [u8],
    pos: usize,
}
impl Writer<'_> {
    fn bytes(&mut self, value: &[u8]) -> Result<(), Error> {
        let end = self.pos.checked_add(value.len()).ok_or(Error::Bounds)?;
        self.out
            .get_mut(self.pos..end)
            .ok_or(Error::Bounds)?
            .copy_from_slice(value);
        self.pos = end;
        Ok(())
    }
    fn text(&mut self, value: &str) -> Result<(), Error> {
        if value.bytes().any(|b| b < 32 || matches!(b, b'"' | b'\\')) {
            return Err(Error::Unsupported);
        }
        self.bytes(b"\"")?;
        self.bytes(value.as_bytes())?;
        self.bytes(b"\"")
    }
    fn name(&mut self, name: &str) -> Result<(), Error> {
        if self.pos > 1 {
            self.bytes(b",")?;
        }
        self.text(name)?;
        self.bytes(b":")
    }
    fn binary(&mut self, name: &str, value: &[u8]) -> Result<(), Error> {
        self.name(name)?;
        self.bytes(b"\"")?;
        let n = Base64::encoded_len(value);
        let end = self.pos.checked_add(n).ok_or(Error::Bounds)?;
        Base64::encode(value, self.out.get_mut(self.pos..end).ok_or(Error::Bounds)?)
            .map_err(|_| Error::Bounds)?;
        self.pos = end;
        self.bytes(b"\"")
    }
}
pub fn initiate(
    challenge: &[u8; 16],
    info1: &[u8],
    host: &str,
    output: &mut [u8],
) -> Result<usize, Error> {
    validate_info(info1)?;
    let mut w = Writer {
        out: output,
        pos: 0,
    };
    w.bytes(b"{")?;
    w.binary("euiccChallenge", challenge)?;
    w.binary("euiccInfo1", info1)?;
    w.name("smdpAddress")?;
    w.text(host)?;
    w.bytes(b"}")?;
    Ok(w.pos)
}
pub fn validate_info(info1: &[u8]) -> Result<(), Error> {
    let mut r = TlvReader::new(es10::only(info1, 0xbf20)?, 4096, 4)?;
    let version = r.read()?.ok_or(Error::Invalid)?;
    if version.tag != 0x82 || version.value.len() != 3 || version.value[0] != 2 {
        return Err(Error::Unsupported);
    }
    for tag in [0xa9, 0xaa] {
        let list = r.read()?.ok_or(Error::Invalid)?;
        if list.tag != tag || list.value.is_empty() {
            return Err(Error::Invalid);
        }
        let mut ids = TlvReader::new(list.value, 4096, 32)?;
        while let Some(id) = ids.read()? {
            if id.tag != 4 || id.value.len() != 20 {
                return Err(Error::Invalid);
            }
        }
    }
    if r.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok(())
}
pub fn request(
    path: &str,
    transaction: &[u8],
    response: &[u8],
    output: &mut [u8],
) -> Result<usize, Error> {
    let key = match path {
        AUTHENTICATE => "authenticateServerResponse",
        PACKAGE => "prepareDownloadResponse",
        CANCEL => "cancelSessionResponse",
        NOTIFY => "pendingNotification",
        _ => return Err(Error::Unsupported),
    };
    if path == AUTHENTICATE {
        es10::authenticated_response(0xbf38, response, transaction)?;
    } else if path == PACKAGE {
        es10::authenticated_response(0xbf21, response, transaction)?;
    } else if path == NOTIFY {
        super::maintenance::pending(response)?;
    } else if path == CANCEL {
        super::maintenance::cancel_response(response, transaction, None)?;
    }
    let mut w = Writer {
        out: output,
        pos: 0,
    };
    w.bytes(b"{")?;
    if path != NOTIFY {
        if transaction.is_empty() || transaction.len() > 16 {
            return Err(Error::Invalid);
        }
        let mut hex = [0; 32];
        for (i, b) in transaction.iter().enumerate() {
            hex[i * 2] = b"0123456789ABCDEF"[(b >> 4) as usize];
            hex[i * 2 + 1] = b"0123456789ABCDEF"[(b & 15) as usize];
        }
        w.name("transactionId")?;
        w.text(core::str::from_utf8(&hex[..transaction.len() * 2]).map_err(|_| Error::Invalid)?)?;
        hex.zeroize();
    }
    w.binary(key, response)?;
    w.bytes(b"}")?;
    Ok(w.pos)
}
pub fn empty_success(json: &[u8]) -> Result<(), Error> {
    Fields::parse(json)?.success(&[])
}

#[derive(Clone, Copy)]
struct Field<'a> {
    name: &'a str,
    value: &'a [u8],
}
struct Fields<'a> {
    fields: [Option<Field<'a>>; 12],
    len: usize,
}
struct Json<'a> {
    data: &'a [u8],
    pos: usize,
    nodes: u16,
}
impl<'a> Json<'a> {
    fn ws(&mut self) {
        while self
            .data
            .get(self.pos)
            .is_some_and(|b| b" \t\r\n".contains(b))
        {
            self.pos += 1;
        }
    }
    fn byte(&mut self, b: u8) -> Result<(), Error> {
        self.ws();
        if self.data.get(self.pos) != Some(&b) {
            return Err(Error::Invalid);
        }
        self.pos += 1;
        Ok(())
    }
    fn string(&mut self) -> Result<&'a str, Error> {
        self.byte(b'"')?;
        let start = self.pos;
        loop {
            let b = *self.data.get(self.pos).ok_or(Error::Bounds)?;
            self.pos += 1;
            if b == b'"' {
                return core::str::from_utf8(&self.data[start..self.pos - 1])
                    .map_err(|_| Error::Invalid);
            }
            if b < 32 {
                return Err(Error::Invalid);
            }
            if b == b'\\' {
                return Err(Error::Unsupported);
            }
        }
    }
    fn value(&mut self, depth: u8) -> Result<&'a [u8], Error> {
        if depth > 4 || self.nodes >= 96 {
            return Err(Error::Bounds);
        }
        self.nodes += 1;
        self.ws();
        let start = self.pos;
        match self.data.get(self.pos).copied().ok_or(Error::Bounds)? {
            b'"' => {
                self.string()?;
            }
            b'{' => {
                self.pos += 1;
                self.ws();
                if self.data.get(self.pos) != Some(&b'}') {
                    loop {
                        self.string()?;
                        self.byte(b':')?;
                        self.value(depth + 1)?;
                        self.ws();
                        if self.data.get(self.pos) != Some(&b',') {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                self.byte(b'}')?;
            }
            b'[' => {
                self.pos += 1;
                self.ws();
                if self.data.get(self.pos) != Some(&b']') {
                    loop {
                        self.value(depth + 1)?;
                        self.ws();
                        if self.data.get(self.pos) != Some(&b',') {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                self.byte(b']')?;
            }
            _ => return Err(Error::Unsupported),
        }
        Ok(&self.data[start..self.pos])
    }
}
impl<'a> Fields<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_JSON {
            return Err(Error::Bounds);
        }
        let mut r = Json {
            data: bytes,
            pos: 0,
            nodes: 0,
        };
        r.byte(b'{')?;
        let mut fields = Self {
            fields: [None; 12],
            len: 0,
        };
        r.ws();
        if r.data.get(r.pos) != Some(&b'}') {
            loop {
                if fields.len == 12 {
                    return Err(Error::Bounds);
                }
                let name = r.string()?;
                if name.len() > 64 || fields.fields.iter().flatten().any(|f| f.name == name) {
                    return Err(Error::Invalid);
                }
                r.byte(b':')?;
                let value = r.value(0)?;
                fields.fields[fields.len] = Some(Field { name, value });
                fields.len += 1;
                r.ws();
                if r.data.get(r.pos) != Some(&b',') {
                    break;
                }
                r.pos += 1;
            }
        }
        r.byte(b'}')?;
        r.ws();
        if r.pos != bytes.len() {
            return Err(Error::Invalid);
        }
        Ok(fields)
    }
    fn get(&self, name: &str) -> Result<&'a [u8], Error> {
        self.fields
            .iter()
            .flatten()
            .find(|f| f.name == name)
            .map(|f| f.value)
            .ok_or(Error::Invalid)
    }
    fn text(&self, name: &str) -> Result<&'a str, Error> {
        let bytes = self.get(name)?;
        let mut r = Json {
            data: bytes,
            pos: 0,
            nodes: 0,
        };
        let text = r.string()?;
        if r.pos != bytes.len() {
            return Err(Error::Invalid);
        }
        Ok(text)
    }
    fn success(&self, allowed: &[&str]) -> Result<(), Error> {
        if self
            .fields
            .iter()
            .flatten()
            .any(|f| f.name != "header" && !allowed.contains(&f.name))
        {
            return Err(Error::Unsupported);
        }
        let header = Self::parse(self.get("header")?)?;
        let status = Self::parse(header.get("functionExecutionStatus")?)?;
        if status.text("status")? != "Executed-Success" {
            return Err(Error::Rejected);
        }
        Ok(())
    }
    fn transaction(&self) -> Result<([u8; 16], usize), Error> {
        let value = self.text("transactionId")?;
        if value.is_empty() || value.len() > 32 || !value.len().is_multiple_of(2) {
            return Err(Error::Invalid);
        }
        let mut tx = [0; 16];
        for (i, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            let nibble = |b: u8| match b {
                b'0'..=b'9' => Ok(b - b'0'),
                b'a'..=b'f' => Ok(b - b'a' + 10),
                b'A'..=b'F' => Ok(b - b'A' + 10),
                _ => Err(Error::Invalid),
            };
            tx[i] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
        }
        Ok((tx, value.len() / 2))
    }
    fn binary(&self, name: &str, out: &mut [u8]) -> Result<usize, Error> {
        Base64::decode(self.text(name)?, out)
            .map(|b| b.len())
            .map_err(|_| Error::Invalid)
    }
}

pub struct Initial<'a> {
    pub transaction: [u8; 16],
    pub transaction_len: usize,
    pub server: es10::ServerAuthentication<'a>,
}
pub fn initial<'a>(json: &[u8], scratch: &'a mut [u8]) -> Result<Initial<'a>, Error> {
    let f = Fields::parse(json)?;
    f.success(&[
        "transactionId",
        "serverSigned1",
        "serverSignature1",
        "euiccCiPKIdToBeUsed",
        "serverCertificate",
    ])?;
    let (tx, tx_len) = f.transaction()?;
    let mut offsets = [0usize; 5];
    for (i, key) in [
        "serverSigned1",
        "serverSignature1",
        "euiccCiPKIdToBeUsed",
        "serverCertificate",
    ]
    .iter()
    .enumerate()
    {
        offsets[i + 1] =
            offsets[i] + f.binary(key, scratch.get_mut(offsets[i]..).ok_or(Error::Bounds)?)?;
    }
    Ok(Initial {
        transaction: tx,
        transaction_len: tx_len,
        server: es10::ServerAuthentication {
            signed: &scratch[offsets[0]..offsets[1]],
            signature: &scratch[offsets[1]..offsets[2]],
            ci_key: &scratch[offsets[2]..offsets[3]],
            certificate: &scratch[offsets[3]..offsets[4]],
        },
    })
}
pub struct Offer<'a> {
    pub metadata: &'a [u8],
    pub prepare: es10::Prepare<'a>,
}
pub fn offer<'a>(
    json: &[u8],
    transaction: &[u8],
    scratch: &'a mut [u8],
) -> Result<Offer<'a>, Error> {
    let f = Fields::parse(json)?;
    f.success(&[
        "transactionId",
        "profileMetadata",
        "smdpSigned2",
        "smdpSignature2",
        "smdpCertificate",
    ])?;
    let (tx, len) = f.transaction()?;
    if &tx[..len] != transaction {
        return Err(Error::Stale);
    }
    let mut offsets = [0usize; 5];
    for (i, key) in [
        "profileMetadata",
        "smdpSigned2",
        "smdpSignature2",
        "smdpCertificate",
    ]
    .iter()
    .enumerate()
    {
        offsets[i + 1] =
            offsets[i] + f.binary(key, scratch.get_mut(offsets[i]..).ok_or(Error::Bounds)?)?;
    }
    let metadata = &scratch[..offsets[1]];
    validate_metadata(metadata)?;
    let prepare = es10::Prepare {
        signed: &scratch[offsets[1]..offsets[2]],
        signature: &scratch[offsets[2]..offsets[3]],
        certificate: &scratch[offsets[3]..offsets[4]],
    };
    prepare.confirmation_required(transaction)?;
    Ok(Offer { metadata, prepare })
}
pub fn validate_metadata(bytes: &[u8]) -> Result<(), Error> {
    let mut r = TlvReader::new(es10::only(bytes, 0xbf25)?, 4096, 12)?;
    let iccid = r.read()?.ok_or(Error::Invalid)?;
    if iccid.tag != 0x5a {
        return Err(Error::Invalid);
    }
    es10::Iccid::new(iccid.value.try_into().map_err(|_| Error::Invalid)?)?;
    for (tag, max) in [(0x91, 32), (0x92, 64)] {
        let v = r.read()?.ok_or(Error::Invalid)?;
        if v.tag != tag
            || v.value.len() > max
            || core::str::from_utf8(v.value)
                .map_err(|_| Error::Invalid)?
                .chars()
                .any(char::is_control)
        {
            return Err(Error::Invalid);
        }
    }
    // This baseline has no RAT/PPR consent workflow. Reject restricted profiles
    // rather than silently discarding policy or approving unpresented terms.
    if r.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok(())
}
pub fn offer_summary(
    json: &[u8],
    transaction: &[u8],
    scratch: &mut [u8],
) -> Result<gen_app_contract::connectivity::esim::Offer, Error> {
    let offer = offer(json, transaction, scratch)?;
    let mut r = TlvReader::new(es10::only(offer.metadata, 0xbf25)?, 4096, 4)?;
    r.read()?;
    let operator = r.read()?.ok_or(Error::Invalid)?;
    let profile = r.read()?.ok_or(Error::Invalid)?;
    Ok(gen_app_contract::connectivity::esim::Offer {
        operator: gen_app_contract::Text::new(
            core::str::from_utf8(operator.value).map_err(|_| Error::Invalid)?,
        )
        .map_err(|_| Error::Bounds)?,
        profile: gen_app_contract::Text::new(
            core::str::from_utf8(profile.value).map_err(|_| Error::Invalid)?,
        )
        .map_err(|_| Error::Bounds)?,
        confirmation_required: offer.prepare.confirmation_required(transaction)?,
    })
}
/// Stage base64 package data in <=3072-byte writes, verify DER segmentation
/// separately before any eUICC load. JSON remains a caller-owned borrowed input;
/// no additional full decoded BPP buffer is allocated here.
pub fn package<S: Store>(store: &mut S, json: &[u8], transaction: &[u8]) -> Result<Blob, Error> {
    let f = Fields::parse(json)?;
    f.success(&["transactionId", "boundProfilePackage"])?;
    let (tx, len) = f.transaction()?;
    if &tx[..len] != transaction {
        return Err(Error::Stale);
    }
    let encoded = f.text("boundProfilePackage")?.as_bytes();
    if encoded.is_empty() || !encoded.len().is_multiple_of(4) {
        return Err(Error::Invalid);
    }
    let maximum = encoded.len() / 4 * 3;
    if maximum > es10::MAX_BPP + 2 {
        return Err(Error::Bounds);
    }
    let id = store.reserve(maximum.min(es10::MAX_BPP) as u32)?;
    let mut clear = [0; CHUNK_BYTES];
    let mut offset = 0u32;
    let mut hash = Sha256::new();
    let result = (|| {
        let blocks = encoded.len().div_ceil(4096);
        for (index, chunk) in encoded.chunks(4096).enumerate() {
            if index + 1 < blocks && chunk.contains(&b'=') {
                return Err(Error::Invalid);
            }
            let n = Base64::decode(chunk, &mut clear)
                .map_err(|_| Error::Invalid)?
                .len();
            store.append(id, offset, &clear[..n])?;
            hash.update(&clear[..n]);
            offset = offset.checked_add(n as u32).ok_or(Error::Bounds)?;
            clear.zeroize();
        }
        store.seal(id, offset, hash.finalize().into())
    })();
    clear.zeroize();
    if result.is_err() {
        let _ = store.discard(id);
    }
    result
}

/// Decode a sealed HTTPS response without a complete JSON/BPP memory buffer.
/// The Background worker owns this preemptible validation pass. Store reads and
/// writes remain <=4 KiB, input is at most MAX_JSON, nesting at most four.
pub fn package_blob<S: Store>(
    store: &mut S,
    json: &Blob,
    transaction: &[u8],
) -> Result<Blob, Error> {
    if json.length as usize > MAX_JSON {
        return Err(Error::Bounds);
    }
    let mut reader = StoredJson {
        store,
        blob: json,
        position: 0,
        base: 0,
        length: 0,
        buffer: [0; CHUNK_BYTES],
    };
    reader.expect(b'{')?;
    let mut header = None;
    let mut tx = None;
    let mut package = None;
    let mut fields = 0;
    loop {
        reader.ws()?;
        if reader.peek()? == Some(b'}') {
            reader.position += 1;
            break;
        }
        if fields != 0 {
            reader.expect(b',')?;
        }
        if fields == 3 {
            return Err(Error::Unsupported);
        }
        let (start, end) = reader.string()?;
        let mut key = [0; 32];
        let n = (end - start) as usize;
        if n > key.len() {
            return Err(Error::Unsupported);
        }
        if reader.store.read(json, start, &mut key[..n])? != n {
            return Err(Error::Bounds);
        }
        reader.expect(b':')?;
        reader.ws()?;
        let value_start = reader.position;
        match &key[..n] {
            b"header" => {
                if header.is_some() {
                    return Err(Error::Invalid);
                }
                reader.object(0)?;
                header = Some((value_start, reader.position));
            }
            b"transactionId" => {
                if tx.is_some() {
                    return Err(Error::Invalid);
                }
                reader.string()?;
                tx = Some((value_start, reader.position));
            }
            b"boundProfilePackage" => {
                if package.is_some() {
                    return Err(Error::Invalid);
                }
                package = Some(reader.string()?);
            }
            _ => return Err(Error::Unsupported),
        }
        fields += 1;
    }
    reader.ws()?;
    if reader.peek()?.is_some() {
        return Err(Error::Invalid);
    }
    let (hs, he) = header.ok_or(Error::Invalid)?;
    let (ts, te) = tx.ok_or(Error::Invalid)?;
    let (start, end) = package.ok_or(Error::Invalid)?;
    reader.buffer.zeroize();
    let mut envelope = Zeroizing::new([0; 1536]);
    let mut n = 0;
    for (prefix, a, b) in [
        (b"{\"header\":".as_slice(), hs, he),
        (b",\"transactionId\":".as_slice(), ts, te),
    ] {
        envelope[n..n + prefix.len()].copy_from_slice(prefix);
        n += prefix.len();
        let length = (b - a) as usize;
        if length > 1024 || n + length >= envelope.len() {
            return Err(Error::Bounds);
        }
        if reader.store.read(json, a, &mut envelope[n..n + length])? != length {
            return Err(Error::Bounds);
        }
        n += length;
    }
    envelope[n] = b'}';
    n += 1;
    let fields = Fields::parse(&envelope[..n])?;
    fields.success(&["transactionId"])?;
    let (tx, len) = fields.transaction()?;
    if &tx[..len] != transaction {
        return Err(Error::Stale);
    }
    envelope.zeroize();
    let length = (end - start) as usize;
    if length == 0 || !length.is_multiple_of(4) {
        return Err(Error::Invalid);
    }
    let maximum = length / 4 * 3;
    if maximum > es10::MAX_BPP + 2 {
        return Err(Error::Bounds);
    }
    let id = reader.store.reserve(maximum.min(es10::MAX_BPP) as u32)?;
    let mut clear = [0; 3072];
    let mut offset = 0;
    let mut position = start;
    let mut hash = Sha256::new();
    let result = (|| {
        while position < end {
            let n = (end - position).min(CHUNK_BYTES as u32) as usize;
            if reader.store.read(json, position, &mut reader.buffer[..n])? != n {
                return Err(Error::Bounds);
            }
            if position + (n as u32) < end && reader.buffer[..n].contains(&b'=') {
                return Err(Error::Invalid);
            }
            let decoded = Base64::decode(&reader.buffer[..n], &mut clear)
                .map_err(|_| Error::Invalid)?
                .len();
            reader.store.append(id, offset, &clear[..decoded])?;
            hash.update(&clear[..decoded]);
            clear.zeroize();
            position += n as u32;
            offset += decoded as u32;
        }
        reader.store.seal(id, offset, hash.finalize().into())
    })();
    clear.zeroize();
    if result.is_err() {
        let _ = reader.store.discard(id);
    }
    result
}
struct StoredJson<'a, S: Store> {
    store: &'a mut S,
    blob: &'a Blob,
    position: u32,
    base: u32,
    length: usize,
    buffer: [u8; CHUNK_BYTES],
}
impl<S: Store> StoredJson<'_, S> {
    fn peek(&mut self) -> Result<Option<u8>, Error> {
        if self.position >= self.blob.length {
            return Ok(None);
        }
        if self.position < self.base || self.position >= self.base + self.length as u32 {
            self.base = self.position;
            self.length = self.store.read(self.blob, self.base, &mut self.buffer)?;
            if self.length != (self.blob.length - self.base).min(CHUNK_BYTES as u32) as usize {
                return Err(Error::Bounds);
            }
        }
        Ok(Some(self.buffer[(self.position - self.base) as usize]))
    }
    fn ws(&mut self) -> Result<(), Error> {
        while self.peek()?.is_some_and(|b| b" \r\n\t".contains(&b)) {
            self.position += 1;
        }
        Ok(())
    }
    fn expect(&mut self, b: u8) -> Result<(), Error> {
        self.ws()?;
        if self.peek()? != Some(b) {
            return Err(Error::Invalid);
        }
        self.position += 1;
        Ok(())
    }
    fn string(&mut self) -> Result<(u32, u32), Error> {
        self.expect(b'"')?;
        let start = self.position;
        loop {
            let b = self.peek()?.ok_or(Error::Bounds)?;
            self.position += 1;
            if b == b'"' {
                return Ok((start, self.position - 1));
            }
            if b < 32 || b == b'\\' {
                return Err(Error::Unsupported);
            }
        }
    }
    fn object(&mut self, depth: u8) -> Result<(), Error> {
        if depth == 4 {
            return Err(Error::Bounds);
        }
        self.expect(b'{')?;
        let mut fields = 0;
        loop {
            self.ws()?;
            if self.peek()? == Some(b'}') {
                self.position += 1;
                return Ok(());
            }
            if fields != 0 {
                self.expect(b',')?;
            }
            if fields == 12 {
                return Err(Error::Bounds);
            }
            self.string()?;
            self.expect(b':')?;
            self.ws()?;
            match self.peek()? {
                Some(b'"') => {
                    self.string()?;
                }
                Some(b'{') => self.object(depth + 1)?,
                _ => return Err(Error::Unsupported),
            }
            fields += 1;
        }
    }
}
impl<S: Store> Drop for StoredJson<'_, S> {
    fn drop(&mut self) {
        self.buffer.zeroize();
    }
}
