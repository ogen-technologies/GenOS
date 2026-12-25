//! Signed device approval and owner recovery protocol. Public-key packages are
//! proposals until the original device/recovery authority approves them.
use super::*;
use gen_app_contract::key_portfolio::{Device, DevicePage, IdentityStrength, PAGE};
pub fn devices_request(after: Option<[u8; 32]>) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let value = after.map_or_else(|| json!({}), |id| json!({"after":hex(&id)}));
    serde_json::to_vec(&value)
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn device_keys_request(id: [u8; 32]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(id)?;
    serde_json::to_vec(&json!({"deviceId":hex(&id)}))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn receiving_message(
    audience: &str,
    account: [u8; 32],
    device: [u8; 32],
    device_epoch: u64,
    operation: [u8; 32],
    public: &[u8],
) -> Result<Vec<u8>, AppError> {
    validate_audience(audience)?;
    nonzero(account)?;
    nonzero(device)?;
    nonzero(operation)?;
    if device_epoch == 0 || device_epoch > JS_INTEGER_MAX || public.len() != 1184 {
        return Err(AppError::Invalid);
    }
    gen_crypto::Vault::validate_ml_kem_public_key(public).map_err(|_| AppError::Invalid)?;
    let value = json!({"schema":"ogen.device.receiver.v1","audience":audience,"accountId":hex(&account),"deviceId":hex(&device),"deviceEpoch":device_epoch,"operationId":hex(&operation),"receivingPublicDigest":hex(&gen_crypto::digest(public)),"receivingKeyVersion":1,"usage":"portfolio.receive"});
    let mut message = Vec::from(b"OGEN-CLOUD-RECEIVER-1\n".as_slice());
    message.extend_from_slice(&serde_json::to_vec(&value).map_err(|_| AppError::Invalid)?);
    Ok(message)
}
pub fn receiving_request(
    operation: [u8; 32],
    public: &[u8],
    message: &[u8],
    signature: &mut [u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let result = (|| {
        nonzero(operation)?;
        if public.len() != 1184
            || signature.len() != 3309
            || message.len() > 2048
            || !message.starts_with(b"OGEN-CLOUD-RECEIVER-1\n{")
        {
            return Err(AppError::Invalid);
        }
        serde_json::to_vec(&json!({"operationId":hex(&operation),"receivingPublic":Base64::encode_string(public),"keyVersion":1,"proofMessage":Base64::encode_string(message),"proofSignature":Base64::encode_string(signature)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
    })();
    signature.zeroize();
    result
}
pub fn receiving_registered(
    bytes: &[u8],
    device: [u8; 32],
    epoch: u64,
    digest: [u8; 32],
) -> Result<(), AppError> {
    let value = wallet::response(bytes)?;
    if decode_hex(string(&value, "deviceId")?)? != device
        || integer(&value, "deviceEpoch")? != epoch
        || decode_hex(string(&value, "receivingPublicDigest")?)? != digest
        || integer(&value, "receivingKeyVersion")? != 1
    {
        return Err(AppError::Authentication);
    }
    Ok(())
}
pub fn devices_page(bytes: &[u8]) -> Result<DevicePage, AppError> {
    let value = wallet::response(bytes)?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    let mut page = DevicePage {
        items: core::array::from_fn(|_| None),
        next: None,
    };
    for (i, item) in items.iter().enumerate() {
        let id = decode_hex(string(item, "deviceId")?)?;
        if i > 0 && page.items[i - 1].as_ref().is_some_and(|p| p.id >= id) {
            return Err(AppError::Invalid);
        }
        let epoch = integer(item, "epoch")?;
        let label = Text::new(string(item, "label")?)?;
        if epoch == 0 || label.is_empty() {
            return Err(AppError::Invalid);
        }
        page.items[i] = Some(Device {
            id,
            label,
            epoch,
            active: item
                .get("active")
                .and_then(Value::as_bool)
                .ok_or(AppError::Invalid)?,
            current: item
                .get("current")
                .and_then(Value::as_bool)
                .ok_or(AppError::Invalid)?,
            strength: match string(item, "identityStrength")? {
                "device-key" => IdentityStrength::DeviceKey,
                "preprovisioned" => IdentityStrength::Preprovisioned,
                _ => return Err(AppError::Unsupported),
            },
            receiving_fingerprint: match item.get("receivingPublicDigest") {
                None | Some(Value::Null) => None,
                Some(Value::String(value)) => Some(decode_hex(value)?),
                _ => return Err(AppError::Invalid),
            },
        });
    }
    if let Some(next) = value.get("next").filter(|v| !v.is_null()) {
        let id = decode_hex(next.as_str().ok_or(AppError::Invalid)?)?;
        if page
            .items
            .iter()
            .flatten()
            .last()
            .is_none_or(|d| d.id != id)
        {
            return Err(AppError::Invalid);
        }
        page.next = Some(id);
    }
    Ok(page)
}
pub fn revoke_device(id: [u8; 32], epoch: u64) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(id)?;
    if epoch == 0 || epoch > JS_INTEGER_MAX {
        return Err(AppError::Invalid);
    }
    serde_json::to_vec(&json!({"deviceId":hex(&id),"expectedEpoch":epoch}))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn revoked(bytes: &[u8]) -> Result<(), AppError> {
    if wallet::response(bytes)?.get("revoked") != Some(&Value::Bool(true)) {
        return Err(AppError::Denied);
    }
    Ok(())
}
pub struct DeviceProposal {
    pub device: [u8; 32],
    pub authentication: Vec<u8>,
    pub receiving: Vec<u8>,
    pub label: Text<64>,
    pub(super) operation: [u8; 32],
}
impl DeviceProposal {
    pub fn new(
        authentication: Vec<u8>,
        receiving: Vec<u8>,
        label: &str,
        operation: [u8; 32],
    ) -> Result<Self, AppError> {
        if authentication.len() != 1952 || receiving.len() != 1184 || label.is_empty() {
            return Err(AppError::Invalid);
        }
        gen_crypto::Vault::validate_ml_kem_public_key(&receiving).map_err(|_| AppError::Invalid)?;
        Ok(Self {
            device: gen_crypto::digest(&authentication),
            authentication,
            receiving,
            label: Text::new(label)?,
            operation: nonzero(operation)?,
        })
    }
    pub(super) fn value(&self) -> Value {
        json!({"deviceId":hex(&self.device),"publicKey":Base64::encode_string(&self.authentication),"receivingPublic":Base64::encode_string(&self.receiving),"label":self.label.as_str()})
    }
    pub fn enrollment_request(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        serde_json::to_vec(&json!({"operationId":hex(&self.operation),"device":self.value()}))
            .map(Zeroizing::new)
            .map_err(|_| AppError::Invalid)
    }
    pub fn recovery_request(&self, address: &str) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if !valid_address(address) {
            return Err(AppError::Invalid);
        }
        serde_json::to_vec(&json!({"address":address.to_ascii_lowercase(),"operationId":hex(&self.operation),"device":self.value()})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
    }
    fn check(&self, value: &Value) -> Result<(), AppError> {
        if string(value, "deviceId")? != hex(&self.device)
            || string(value, "publicKeyDigest")? != hex(&self.device)
            || string(value, "receivingPublicDigest")? != hex(&gen_crypto::digest(&self.receiving))
            || integer(value, "receivingKeyVersion")? != 1
            || string(value, "label")? != self.label.as_str()
            || string(value, "operationId")? != hex(&self.operation)
        {
            return Err(AppError::Authentication);
        }
        Ok(())
    }
    pub fn enrollment_challenge(
        &self,
        bytes: &[u8],
        trust: EnrollmentTrust<'_>,
    ) -> Result<DeviceChallenge, AppError> {
        let value = wallet::response(bytes)?;
        let message = message(&value)?;
        let prefix = b"OGEN-CLOUD-DEVICE-2\n";
        let proposal = transcript(&message, prefix)?;
        let keys = [
            "schema",
            "audience",
            "accountId",
            "approvingDeviceId",
            "operationId",
            "challengeId",
            "nonce",
            "expiresAt",
            "deviceId",
            "publicKeyDigest",
            "receivingPublicDigest",
            "receivingKeyVersion",
            "label",
        ];
        exact_keys(&proposal, &keys)?;
        self.check(&proposal)?;
        validate_audience(trust.audience)?;
        if string(&proposal, "schema")? != "ogen.device.enrollment.v2"
            || string(&proposal, "audience")? != trust.audience
            || decode_hex(string(&proposal, "accountId")?)? != trust.account
            || decode_hex(string(&proposal, "approvingDeviceId")?)? != trust.approver
        {
            return Err(AppError::Authentication);
        }
        DeviceChallenge::new(value, proposal, message, trust.now, trust.epoch)
    }
    pub fn recovery_challenge(
        &self,
        bytes: &[u8],
        trust: RecoveryTrust<'_>,
    ) -> Result<RecoveryChallenge, AppError> {
        validate_audience(trust.audience)?;
        let value = wallet::response(bytes)?;
        let message = message(&value)?;
        let prefix = format!("OGEN-CLOUD-RECOVERY-2\n{}\n", trust.audience);
        let proposal = transcript(&message, prefix.as_bytes())?;
        let keys = [
            "schema",
            "audience",
            "accountId",
            "operationId",
            "challengeId",
            "nonce",
            "expiresAt",
            "recoveryEpoch",
            "kitDigest",
            "deviceId",
            "publicKeyDigest",
            "receivingPublicDigest",
            "receivingKeyVersion",
            "label",
        ];
        exact_keys(&proposal, &keys)?;
        self.check(&proposal)?;
        if string(&proposal, "schema")? != "ogen.account.recovery.v2"
            || string(&proposal, "audience")? != trust.audience
            || decode_hex(string(&proposal, "accountId")?)? != trust.account
            || decode_hex(string(&proposal, "kitDigest")?)? != trust.kit_digest
        {
            return Err(AppError::Authentication);
        }
        let encoded = string(&value, "kit")?;
        if encoded.len() > 21848 {
            return Err(AppError::Capacity);
        }
        let raw = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
        if Base64::encode_string(&raw) != encoded {
            return Err(AppError::Invalid);
        }
        let kit = gen_crypto::RecoveryKit::decode(&raw)?;
        kit.verify(trust.owner_anchor, trust.audience)?;
        if kit.account != trust.account
            || kit.digest()? != trust.kit_digest
            || u64::from(kit.epoch) != integer(&proposal, "recoveryEpoch")?
        {
            return Err(AppError::Authentication);
        }
        Ok(RecoveryChallenge {
            challenge: DeviceChallenge::new(value, proposal, message, trust.now, trust.epoch)?,
            kit,
            owner_anchor: trust.owner_anchor,
        })
    }
}
pub struct EnrollmentTrust<'a> {
    pub audience: &'a str,
    pub account: [u8; 32],
    pub approver: [u8; 32],
    pub now: u64,
    pub epoch: u64,
}
pub struct RecoveryTrust<'a> {
    pub audience: &'a str,
    pub account: [u8; 32],
    pub owner_anchor: [u8; 32],
    pub kit_digest: [u8; 32],
    pub now: u64,
    pub epoch: u64,
}
pub(super) fn exact_keys(value: &Value, keys: &[&str]) -> Result<(), AppError> {
    let object = value.as_object().ok_or(AppError::Invalid)?;
    if object.len() != keys.len() || object.keys().any(|key| !keys.contains(&key.as_str())) {
        return Err(AppError::Invalid);
    }
    Ok(())
}
pub(super) fn message(value: &Value) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let text = string(value, "message")?;
    if text.len() > 2732 {
        return Err(AppError::Capacity);
    }
    let bytes = Base64::decode_vec(text).map_err(|_| AppError::Invalid)?;
    if bytes.len() > 2048 || Base64::encode_string(&bytes) != text {
        return Err(AppError::Invalid);
    }
    Ok(Zeroizing::new(bytes))
}
pub(super) fn transcript(message: &[u8], prefix: &[u8]) -> Result<Value, AppError> {
    let json = message
        .strip_prefix(prefix)
        .ok_or(AppError::Authentication)?;
    let value: Value = serde_json::from_slice(json).map_err(|_| AppError::Invalid)?;
    if serde_json::to_vec(&value).map_err(|_| AppError::Invalid)? != json {
        return Err(AppError::Invalid);
    }
    Ok(value)
}
pub struct DeviceChallenge {
    id: [u8; 32],
    message: Zeroizing<Vec<u8>>,
    began: u64,
    expires: u64,
    epoch: u64,
}
impl DeviceChallenge {
    fn new(
        value: Value,
        proposal: Value,
        message: Zeroizing<Vec<u8>>,
        now: u64,
        epoch: u64,
    ) -> Result<Self, AppError> {
        let id = decode_hex(string(&proposal, "challengeId")?)?;
        let expires = integer(&proposal, "expiresAt")?;
        decode_hex(string(&proposal, "nonce")?)?;
        if epoch == 0
            || expires <= now
            || expires - now > 120
            || string(&value, "challengeId")? != hex(&id)
            || integer(&value, "expiresAt")? != expires
        {
            return Err(AppError::Authentication);
        }
        Ok(Self {
            id,
            message,
            began: now,
            expires,
            epoch,
        })
    }
    pub fn message(&self, now: u64, epoch: u64) -> Result<&[u8], AppError> {
        if now < self.began || now >= self.expires || epoch != self.epoch {
            return Err(AppError::StaleInstance);
        }
        Ok(&self.message)
    }
    pub fn completion(
        &self,
        new_signature: &mut [u8],
        approval_signature: &mut [u8],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now, epoch)?;
            if new_signature.len() != 3309 || approval_signature.len() != 3309 {
                return Err(AppError::Invalid);
            }
            serde_json::to_vec(&json!({"challengeId":hex(&self.id),"newSignature":Base64::encode_string(new_signature),"approvalSignature":Base64::encode_string(approval_signature)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
        })();
        new_signature.zeroize();
        approval_signature.zeroize();
        result
    }
}
pub struct RecoveryChallenge {
    challenge: DeviceChallenge,
    kit: gen_crypto::RecoveryKit,
    owner_anchor: [u8; 32],
}
impl RecoveryChallenge {
    pub fn message(&self, now: u64, epoch: u64) -> Result<&[u8], AppError> {
        self.challenge.message(now, epoch)
    }
    pub fn completion(
        &self,
        secret: &gen_crypto::RecoverySecret,
        new_signature: &mut [u8],
        now: u64,
        epoch: u64,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            let message = self.message(now, epoch)?;
            if new_signature.len() != 3309 {
                return Err(AppError::Invalid);
            }
            let access = gen_crypto::RecoveryAccess::open(
                &self.kit,
                secret,
                self.owner_anchor,
                &self.kit.origin,
            )?;
            let signature = Zeroizing::new(access.sign_challenge(message)?);
            serde_json::to_vec(&json!({"challengeId":hex(&self.challenge.id),"recoverySignature":Base64::encode_string(&signature),"deviceSignature":Base64::encode_string(new_signature)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
        })();
        new_signature.zeroize();
        result
    }
}
