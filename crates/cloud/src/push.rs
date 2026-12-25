//! Receive-only Cloud push protocol. No vault session is retained here, and no
//! plaintext title/body is ever parsed from the locked transport.
use super::*;
use alloc::string::ToString;
use core::fmt;
use gen_app_contract::{AppId, notifications::management};
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
pub const ORIGIN: &str = "https://ogen.os";
pub const PATH: &str = "/sockets/push";
pub const MAX_MESSAGE: usize = 16384;
pub const MAX_SEALED: usize = 7991;

struct Seed<'a> {
    depth: u8,
    nodes: &'a mut usize,
}
impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        *self.nodes += 1;
        if self.depth > 4 || *self.nodes > 128 {
            return Err(serde::de::Error::custom("push_json_budget"));
        }
        de.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Seed<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("bounded unique-key JSON")
    }
    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Value, E> {
        self.visit_string(v.into())
    }
    fn visit_string<E: serde::de::Error>(self, mut v: String) -> Result<Value, E> {
        if !v.is_ascii() || v.len() > MAX_MESSAGE || v.bytes().any(|b| b < 32) {
            v.zeroize();
            return Err(E::custom("push_ascii_required"));
        }
        Ok(Value::String(v))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut owner = SecureValue(Value::Object(serde_json::Map::new()));
        while let Some(key) = map.next_key::<String>()? {
            let mut key = Zeroizing::new(key);
            let out = owner
                .0
                .as_object_mut()
                .ok_or_else(|| serde::de::Error::custom("push_object_required"))?;
            if key.len() > 96 || out.len() >= 24 || out.contains_key(key.as_str()) {
                return Err(serde::de::Error::custom("push_duplicate_or_capacity"));
            }
            let value = map.next_value_seed(Seed {
                depth: self.depth + 1,
                nodes: self.nodes,
            })?;
            out.insert(core::mem::take(&mut *key), value);
        }
        Ok(core::mem::take(&mut owner.0))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut owner = SecureValue(Value::Array(Vec::new()));
        while let Some(value) = seq.next_element_seed(Seed {
            depth: self.depth + 1,
            nodes: self.nodes,
        })? {
            let mut value = SecureValue(value);
            let out = owner
                .0
                .as_array_mut()
                .ok_or_else(|| serde::de::Error::custom("push_array_required"))?;
            if out.len() >= 16 {
                return Err(serde::de::Error::custom("push_array_capacity"));
            }
            out.push(core::mem::take(&mut value.0));
        }
        Ok(core::mem::take(&mut owner.0))
    }
}
struct SecureValue(Value);
impl Drop for SecureValue {
    fn drop(&mut self) {
        fn clear(value: &mut Value) {
            match value {
                Value::String(s) => s.zeroize(),
                Value::Array(a) => {
                    for v in a {
                        clear(v)
                    }
                }
                Value::Object(o) => {
                    for (mut key, mut v) in core::mem::take(o) {
                        key.zeroize();
                        clear(&mut v)
                    }
                }
                _ => {}
            }
        }
        clear(&mut self.0);
    }
}
/// Serde's `arbitrary_precision` feature changes deserialize_any: a decimal or
/// overflowing integer is delivered as a synthetic map, rather than visit_f64.
/// Enforce our integer-only wire grammar on the borrowed bytes first, without
/// decoding strings or retaining any copied credential/scratch bytes. Serde
/// still validates the complete JSON syntax, object uniqueness and budgets.
fn integer_tokens(bytes: &[u8]) -> Result<(), AppError> {
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        match byte {
            b'"' => {
                at += 1;
                // parse() has already forbidden escapes, so a quote always
                // ends this string. Numeric-looking string contents are data.
                while bytes.get(at).is_some_and(|b| *b != b'"') {
                    at += 1;
                }
                if bytes.get(at).is_none() {
                    return Err(AppError::Invalid);
                }
                at += 1;
            }
            b'-' | b'0'..=b'9' => {
                let negative = *byte == b'-';
                at += usize::from(negative);
                let start = at;
                let mut value = 0u64;
                while let Some(b @ b'0'..=b'9') = bytes.get(at) {
                    value = value
                        .checked_mul(10)
                        .and_then(|v| v.checked_add(u64::from(*b - b'0')))
                        .ok_or(AppError::Invalid)?;
                    at += 1;
                }
                if at == start
                    || at - start > 1 && bytes[start] == b'0'
                    || negative && (value == 0 || value > (1u64 << 63))
                    || bytes.get(at).is_some_and(|b| {
                        !matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}')
                    })
                {
                    return Err(AppError::Invalid);
                }
            }
            _ => at += 1,
        }
    }
    Ok(())
}
fn parse(bytes: &[u8]) -> Result<SecureValue, AppError> {
    if bytes.is_empty() || bytes.len() > MAX_MESSAGE {
        return Err(AppError::Capacity);
    }
    // Protocol fields are ASCII/base64/hex. Escapes are unnecessary and would
    // create unowned decoder scratch containing copied credential bytes.
    if !bytes.is_ascii() || bytes.contains(&b'\\') {
        return Err(AppError::Invalid);
    }
    integer_tokens(bytes)?;
    let mut nodes = 0;
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = SecureValue(
        Seed {
            depth: 0,
            nodes: &mut nodes,
        }
        .deserialize(&mut de)
        .map_err(|_| AppError::Invalid)?,
    );
    de.end().map_err(|_| AppError::Invalid)?;
    Ok(value)
}
fn exact(value: &Value, keys: &[&str]) -> Result<(), AppError> {
    let object = value.as_object().ok_or(AppError::Invalid)?;
    if object.len() != keys.len() || object.keys().any(|key| !keys.contains(&key.as_str())) {
        return Err(AppError::Invalid);
    }
    Ok(())
}
fn decimal(value: &Value, key: &str, zero: bool) -> Result<u64, AppError> {
    let text = string(value, key)?;
    if text.is_empty()
        || text.len() > 20
        || text.len() > 1 && text.starts_with('0')
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(AppError::Invalid);
    }
    let n = text.parse::<u64>().map_err(|_| AppError::Invalid)?;
    if n == 0 && !zero {
        return Err(AppError::Invalid);
    }
    Ok(n)
}
fn encoded(value: Value) -> Result<Zeroizing<String>, AppError> {
    let bytes = serde_json::to_string(&value).map_err(|_| AppError::Invalid)?;
    if bytes.len() > MAX_MESSAGE {
        return Err(AppError::Capacity);
    }
    Ok(Zeroizing::new(bytes))
}
pub fn registration(
    scope: [u8; 32],
    key_id: [u8; 32],
    public: &[u8],
    preferences: &management::Projection,
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    if public.len() != 1184 || gen_crypto::digest(public) != key_id || !preferences.push {
        return Err(AppError::Denied);
    }
    let subscriptions:Vec<Value>=preferences.channels.iter().flatten().filter(|c|c.subscribed&&c.policy.enabled)
        .map(|c|json!({"application":hex(&c.key.application.0),"channel":c.key.channel,"generation":c.key.generation.to_string()})).collect();
    serde_json::to_vec(&json!({"scope":hex(&scope),"keyId":hex(&key_id),"publicKey":Base64::encode_string(public),"subscriptions":subscriptions}))
        .map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub struct Credential {
    receiver: [u8; 32],
    key: [u8; 32],
    token: Zeroizing<[u8; 32]>,
    issued: u64,
    expires: u64,
    renew: u64,
}
impl Credential {
    pub fn registration(bytes: &[u8], key: [u8; 32], now: u64) -> Result<Self, AppError> {
        let mut value = parse(bytes)?;
        if value.0.get("code").is_some_and(|c| c.as_u64() != Some(200)) {
            return Err(AppError::Denied);
        }
        if let Some(data) = value.0.get_mut("data") {
            let next = data.take();
            drop(SecureValue(core::mem::replace(&mut value.0, next)));
        }
        exact(
            &value.0,
            &["receiverId", "token", "expiresAt", "renewAt", "keyId"],
        )?;
        let receiver = decode_hex(string(&value.0, "receiverId")?)?;
        if decode_hex(string(&value.0, "keyId")?)? != key {
            return Err(AppError::Authentication);
        }
        let (expires, renew) = times(&value.0, now)?;
        Ok(Self {
            receiver,
            key,
            token: Zeroizing::new(decode_hex(string(&value.0, "token")?)?),
            issued: now,
            expires,
            renew,
        })
    }
    pub fn valid(&self, now: u64) -> bool {
        now >= self.issued && now < self.expires
    }
    pub fn receiver(&self) -> [u8; 32] {
        self.receiver
    }
    pub fn expires(&self) -> u64 {
        self.expires
    }
    pub fn renew_at(&self) -> u64 {
        self.renew
    }
    pub fn bearer(&self, now: u64) -> Result<Zeroizing<String>, AppError> {
        if !self.valid(now) {
            return Err(AppError::StaleInstance);
        }
        Ok(Zeroizing::new(hex(&self.token)))
    }
    pub fn hello(&self, cursor: u64, credit: bool) -> Result<Zeroizing<String>, AppError> {
        encoded(
            json!({"type":"push.hello","data":{"v":1,"receiverId":hex(&self.receiver),"cursor":cursor.to_string(),"credit":u8::from(credit)}}),
        )
    }
    pub fn frame(&mut self, bytes: &[u8], now: u64) -> Result<Frame, AppError> {
        if !self.valid(now) {
            return Err(AppError::StaleInstance);
        }
        let value = parse(bytes)?;
        exact(&value.0, &["type", "data"])?;
        let data = value.0.get("data").ok_or(AppError::Invalid)?;
        if integer(data, "v")? != 1 {
            return Err(AppError::Unsupported);
        }
        match string(&value.0, "type")? {
            "push.ready" => {
                exact(data, &["v", "receiverId", "connection"])?;
                if decode_hex(string(data, "receiverId")?)? != self.receiver {
                    return Err(AppError::Authentication);
                }
                Ok(Frame::Ready {
                    connection: decimal(data, "connection", false)?,
                })
            }
            "push.credential" => {
                exact(data, &["v", "token", "expiresAt", "renewAt"])?;
                let (expires, renew) = times(data, now)?;
                self.token = Zeroizing::new(decode_hex(string(data, "token")?)?);
                self.issued = now;
                self.expires = expires;
                self.renew = renew;
                Ok(Frame::Renewed)
            }
            "push.event" => {
                exact(
                    data,
                    &[
                        "v",
                        "receiverId",
                        "application",
                        "channel",
                        "generation",
                        "publisherSequence",
                        "deliveryId",
                        "expiresAt",
                        "keyId",
                        "source",
                        "sealed",
                        "digest",
                        "sequence",
                    ],
                )?;
                let application = AppId(decode_hex(string(data, "source")?)?);
                if decode_hex(string(data, "receiverId")?)? != self.receiver
                    || decode_hex(string(data, "keyId")?)? != self.key
                    || decode_hex(string(data, "application")?)? != application.0
                    || application.reserved()
                {
                    return Err(AppError::Authentication);
                }
                let generation = decimal(data, "generation", false)?;
                let channel = integer(data, "channel")?;
                let expires = integer(data, "expiresAt")?;
                if generation > management::MAX_GENERATION
                    || !(1..=65535).contains(&channel)
                    || expires <= now
                    || expires - now > 7 * 86400
                {
                    return Err(AppError::Invalid);
                }
                let text = string(data, "sealed")?;
                if text.len() > MAX_SEALED.div_ceil(3) * 4 {
                    return Err(AppError::Capacity);
                }
                let sealed =
                    Zeroizing::new(Base64::decode_vec(text).map_err(|_| AppError::Invalid)?);
                let digest = decode_hex(string(data, "digest")?)?;
                if sealed.len() < 1168
                    || sealed.len() > MAX_SEALED
                    || gen_crypto::digest(&sealed) != digest
                {
                    return Err(AppError::Authentication);
                }
                Ok(Frame::Event(Delivery {
                    delivery: decode_hex(string(data, "deliveryId")?)?,
                    sequence: decimal(data, "sequence", false)?,
                    publisher_sequence: decimal(data, "publisherSequence", false)?,
                    application,
                    channel: channel as u16,
                    generation,
                    expires,
                    key_id: self.key,
                    digest,
                    sealed,
                }))
            }
            _ => Err(AppError::Unsupported),
        }
    }
}
fn times(value: &Value, now: u64) -> Result<(u64, u64), AppError> {
    let expires = integer(value, "expiresAt")?;
    let renew = integer(value, "renewAt")?;
    if expires <= now
        || expires - now > 86400
        || renew <= now
        || renew >= expires
        || expires - renew != 14400
    {
        return Err(AppError::StaleInstance);
    }
    Ok((expires, renew))
}
pub enum Frame {
    Ready { connection: u64 },
    Renewed,
    Event(Delivery),
}
pub struct Delivery {
    pub delivery: [u8; 32],
    pub sequence: u64,
    pub publisher_sequence: u64,
    pub application: AppId,
    pub channel: u16,
    pub generation: u64,
    pub expires: u64,
    pub key_id: [u8; 32],
    pub digest: [u8; 32],
    pub sealed: Zeroizing<Vec<u8>>,
}
pub fn ack(
    delivery: [u8; 32],
    sequence: u64,
    digest: [u8; 32],
) -> Result<Zeroizing<String>, AppError> {
    if sequence == 0 {
        return Err(AppError::Invalid);
    }
    encoded(
        json!({"type":"push.ack","data":{"v":1,"deliveryId":hex(&delivery),"sequence":sequence.to_string(),"digest":hex(&digest)}}),
    )
}
pub fn flow(credit: bool) -> Result<Zeroizing<String>, AppError> {
    encoded(json!({"type":"push.flow","data":{"v":1,"credit":u8::from(credit)}}))
}
pub fn renew() -> Result<Zeroizing<String>, AppError> {
    encoded(json!({"type":"push.renew","data":{"v":1}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_rejects_duplicates_depth_capacity_and_trailing_input() {
        for bytes in [
            b"{\"a\":1,\"a\":2}".as_slice(),
            b"{\"a\":{\"a\":{\"a\":{\"a\":{\"a\":1}}}}}",
            b"{}{}",
            b"{\"a\":0.1}",
        ] {
            assert!(
                parse(bytes).is_err(),
                "accepted strict JSON fixture: {bytes:?}"
            );
        }
        assert!(parse(b"{\"a\":1,\"b\":{\"a\":2}}").is_ok());
        assert!(parse(&alloc::vec![b' ';MAX_MESSAGE+1]).is_err());
    }
    #[test]
    fn number_grammar_is_feature_independent_and_does_not_scan_string_contents() {
        for literal in [
            "0.1",
            "1.0",
            "-0.0",
            "-0",
            "1e0",
            "0e1",
            "1E+1",
            "-1e-1",
            "1e99999",
            "18446744073709551616",
            "-9223372036854775809",
            "00",
            "-01",
            "+1",
            "1.",
            "1.e2",
            "1e-0",
            "-",
        ] {
            let bytes = format!("{{\"n\":{literal}}}");
            assert!(parse(bytes.as_bytes()).is_err(), "accepted {literal}");
        }
        for (literal, expected) in [
            ("0", Value::from(0u64)),
            ("18446744073709551615", Value::from(u64::MAX)),
            ("-1", Value::from(-1i64)),
            ("-9223372036854775808", Value::from(i64::MIN)),
        ] {
            let bytes = format!("{{\"n\":{literal}}}");
            let parsed = parse(bytes.as_bytes()).unwrap();
            assert_eq!(parsed.0.get("n"), Some(&expected));
        }
        let bytes = br#"{"0.1":"1e99","n":"18446744073709551616","a":[0,-1,18446744073709551615],"b":true,"c":false,"d":null}"#;
        assert!(
            parse(bytes).is_ok(),
            "numeric-looking strings and other JSON types stay intact"
        );
        assert!(parse(br#"{"a":"unterminated}"#).is_err());
        assert!(parse(br#"{"a":"escaped\u0031"}"#).is_err());
    }
    #[test]
    fn receive_capability_is_short_lived_and_frames_have_no_private_body() {
        let key = [3; 32];
        let now = 1_800_000_000;
        let response = json!({"code":200,"data":{"receiverId":hex(&[1;32]),"keyId":hex(&key),"token":hex(&[2;32]),"expiresAt":now+86400,"renewAt":now+72000}});
        let mut credential =
            Credential::registration(&serde_json::to_vec(&response).unwrap(), key, now).unwrap();
        assert!(credential.bearer(now + 1).is_ok());
        assert!(credential.bearer(now - 1).is_err());
        assert!(credential.bearer(now + 86400).is_err());
        let bad = json!({"type":"push.ready","data":{"v":1,"receiverId":hex(&[1;32]),"connection":"1","body":"secret"}});
        assert!(
            credential
                .frame(&serde_json::to_vec(&bad).unwrap(), now + 1)
                .is_err()
        );
        assert!(!credential.hello(0, true).unwrap().contains("token"));
    }
}
