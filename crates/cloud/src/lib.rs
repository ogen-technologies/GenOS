//! OGEN Cloud v1 client protocol. Bounded untrusted replies and opaque sessions;
//! transport, signing keys and account binding belong to the supervisor.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod lifecycle;
pub mod pairing;
pub mod publishing;
pub mod push;
pub mod recovery;
pub mod signers;
pub mod wallet;
use alloc::{format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use gen_app_contract::{AppError, Text};
use gen_system::account::{AccountId, valid_address};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};
pub const AUTH_CONTEXT: &[u8] = b"ogen.cloud.authentication.v1";
pub const RESPONSE_BYTES: usize = 16 * 1024;
pub const PUBLIC_KEY_BYTES: usize = 1952;
pub const SIGNATURE_BYTES: usize = 3309;
const JS_INTEGER_MAX: u64 = (1u64 << 53) - 1;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Register,
    Login,
}
impl Purpose {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Login => "login",
        }
    }
}
fn nonzero(value: [u8; 32]) -> Result<[u8; 32], AppError> {
    if value == [0; 32] {
        Err(AppError::Invalid)
    } else {
        Ok(value)
    }
}
pub fn hex(bytes: &[u8; 32]) -> String {
    use core::fmt::Write;
    let mut result = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    result
}
fn decode_hex(text: &str) -> Result<[u8; 32], AppError> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AppError::Invalid);
    }
    let mut bytes = [0; 32];
    for (out, pair) in bytes.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let digit = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
        *out = digit(pair[0]) * 16 + digit(pair[1]);
    }
    nonzero(bytes)
}
fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, AppError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(AppError::Invalid)
}
fn integer(value: &Value, key: &str) -> Result<u64, AppError> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .filter(|v| *v <= JS_INTEGER_MAX)
        .ok_or(AppError::Invalid)
}
fn response(bytes: &[u8]) -> Result<Value, AppError> {
    if bytes.len() > RESPONSE_BYTES {
        return Err(AppError::Capacity);
    }
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| AppError::Invalid)?;
    // gen-node's envelope is accepted only as a successful response. Raw
    // fixture responses remain useful to protocol tests and dedicated peers.
    if value
        .get("success")
        .is_some_and(|flag| flag != &Value::Bool(true))
    {
        return Err(AppError::Denied);
    }
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(AppError::Denied);
    }
    if value
        .get("code")
        .is_some_and(|code| code.as_u64() != Some(200))
    {
        return Err(AppError::Denied);
    }
    if value
        .get("errors")
        .is_some_and(|errors| errors.as_array().is_none_or(|array| !array.is_empty()))
    {
        return Err(AppError::Denied);
    }
    if let Some(data) = value.get_mut("data") {
        Ok(data.take())
    } else {
        Ok(value)
    }
}
fn validate_audience(value: &str) -> Result<(), AppError> {
    let authority = value.strip_prefix("https://").ok_or(AppError::Invalid)?;
    if authority.is_empty()
        || value.len() > 253
        || authority.contains(['/', '@', '?', '#'])
        || !authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return Err(AppError::Invalid);
    }
    Ok(())
}
pub struct Login {
    purpose: Purpose,
    address: Text<86>,
    device: [u8; 32],
    public: Vec<u8>,
    operation: [u8; 32],
    epoch: u64,
}
impl Login {
    pub fn new(
        purpose: Purpose,
        address: &str,
        public: Vec<u8>,
        operation: [u8; 32],
        epoch: u64,
    ) -> Result<Self, AppError> {
        let address = address.to_ascii_lowercase();
        if !valid_address(&address) || public.len() != PUBLIC_KEY_BYTES || epoch == 0 {
            return Err(AppError::Invalid);
        }
        let device = gen_crypto::digest(&public);
        Ok(Self {
            purpose,
            address: Text::new(&address)?,
            device,
            public,
            operation: nonzero(operation)?,
            epoch,
        })
    }
    pub fn device(&self) -> [u8; 32] {
        self.device
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn challenge_request(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        serde_json::to_vec(&json!({
            "purpose":self.purpose.as_str(), "address":self.address.as_str(),
            "deviceId":hex(&self.device), "operationId":hex(&self.operation),
            "publicKey":Base64::encode_string(&self.public)
        }))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
    }
    pub fn challenge(
        &self,
        bytes: &[u8],
        audience: &str,
        now: u64,
        epoch: u64,
    ) -> Result<Challenge, AppError> {
        validate_audience(audience)?;
        if epoch != self.epoch {
            return Err(AppError::StaleInstance);
        }
        let value = response(bytes)?;
        if string(&value, "audience")? != audience {
            return Err(AppError::Authentication);
        }
        let id = decode_hex(string(&value, "challengeId")?)?;
        let nonce = decode_hex(string(&value, "nonce")?)?;
        let expires = integer(&value, "expiresAt")?;
        if expires <= now || expires - now > 120 {
            return Err(AppError::StaleInstance);
        }
        let message = Zeroizing::new(
            format!(
                "OGEN-CLOUD-AUTH-1\n{audience}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{expires}",
                self.purpose.as_str(),
                self.address.as_str(),
                hex(&self.device),
                hex(&gen_crypto::digest(&self.public)),
                hex(&self.operation),
                hex(&id),
                hex(&nonce)
            )
            .into_bytes(),
        );
        let supplied = Zeroizing::new(
            Base64::decode_vec(string(&value, "message")?).map_err(|_| AppError::Invalid)?,
        );
        if *supplied != *message {
            return Err(AppError::Authentication);
        }
        Ok(Challenge {
            id,
            issued: now,
            expires,
            epoch,
            message,
        })
    }
    pub fn session(&self, bytes: &[u8], now: u64, epoch: u64) -> Result<Session, AppError> {
        if epoch != self.epoch {
            return Err(AppError::StaleInstance);
        }
        let mut value = response(bytes)?;
        let encoded_token = match value.get_mut("sessionToken").map(Value::take) {
            Some(Value::String(token)) => Zeroizing::new(token),
            _ => return Err(AppError::Invalid),
        };
        if decode_hex(string(&value, "deviceId")?)? != self.device {
            return Err(AppError::Authentication);
        }
        let expires = integer(&value, "expiresAt")?;
        if expires <= now || expires - now > 900 {
            return Err(AppError::StaleInstance);
        }
        Ok(Session {
            account: AccountId(decode_hex(string(&value, "accountId")?)?),
            device: self.device,
            token: Zeroizing::new(decode_hex(&encoded_token)?),
            expires,
            issued: now,
            epoch,
            device_epoch: match value.get("deviceEpoch") {
                Some(value) => value
                    .as_u64()
                    .filter(|epoch| *epoch > 0 && *epoch <= JS_INTEGER_MAX)
                    .ok_or(AppError::Invalid)?,
                // v1 devices were permanently retired rather than reactivated.
                None => 1,
            },
        })
    }
}
impl Drop for Login {
    fn drop(&mut self) {
        self.address.clear();
        self.operation.zeroize();
    }
}
pub struct Challenge {
    id: [u8; 32],
    issued: u64,
    expires: u64,
    epoch: u64,
    message: Zeroizing<Vec<u8>>,
}
impl Challenge {
    pub fn message(&self, now: u64, epoch: u64) -> Result<&[u8], AppError> {
        if epoch != self.epoch || now < self.issued || now >= self.expires {
            return Err(AppError::StaleInstance);
        }
        Ok(&self.message)
    }
    pub fn completion(
        &self,
        signature: &mut [u8],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now, epoch)?;
            if signature.len() != SIGNATURE_BYTES {
                return Err(AppError::Invalid);
            }
            serde_json::to_vec(
                &json!({"challengeId":hex(&self.id), "signature":Base64::encode_string(signature)}),
            )
            .map(Zeroizing::new)
            .map_err(|_| AppError::Invalid)
        })();
        signature.zeroize();
        result
    }
}
pub struct Session {
    account: AccountId,
    device: [u8; 32],
    token: Zeroizing<[u8; 32]>,
    issued: u64,
    expires: u64,
    epoch: u64,
    device_epoch: u64,
}
impl Session {
    pub fn device_epoch(&self) -> u64 {
        self.device_epoch
    }
    pub fn valid(&self, now: u64, epoch: u64) -> bool {
        epoch == self.epoch && now >= self.issued && now < self.expires
    }
    pub fn expires_at(&self) -> u64 {
        self.expires
    }
    pub fn account(&self) -> AccountId {
        self.account
    }
    pub fn device(&self) -> [u8; 32] {
        self.device
    }
    pub fn bearer(&self, now: u64, epoch: u64) -> Result<Zeroizing<String>, AppError> {
        if epoch != self.epoch || now < self.issued || now >= self.expires {
            return Err(AppError::StaleInstance);
        }
        Ok(Zeroizing::new(hex(&self.token)))
    }
}
