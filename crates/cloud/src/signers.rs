//! Public device-key proposals. A TLS reply alone cannot add a signing anchor
//! or a receiving key: the caller supplies a previously admitted parent.
use super::*;
use gen_crypto::{RecipientPublic, Vault};

pub const PAGE: usize = 2;
pub struct Page {
    pub items: [Option<SignerPackage>; PAGE],
    pub next: Option<[u8; 32]>,
}
enum Proof {
    Device {
        message: Vec<u8>,
        signature: Vec<u8>,
        parent: Vec<u8>,
        approval: Vec<u8>,
    },
    Recovery {
        message: Vec<u8>,
        signature: Vec<u8>,
        approval: Vec<u8>,
        epoch: u32,
    },
}
struct ReceivingProof {
    message: Vec<u8>,
    signature: Vec<u8>,
}
/// Parsed metadata remains a proposal. `admit` verifies historical signatures;
/// its success does not reactivate a device, issue a session or grant a right.
pub struct SignerPackage {
    pub id: [u8; 32],
    pub public: Vec<u8>,
    pub active: bool,
    pub current: bool,
    pub epoch: u64,
    pub label: Text<64>,
    receiving: Option<RecipientPublic>,
    proof: Option<Proof>,
    receiving_proof: Option<ReceivingProof>,
}
fn encoded(value: &Value, name: &str, bytes: usize) -> Result<Vec<u8>, AppError> {
    let text = string(value, name)?;
    if text.len() != bytes.div_ceil(3) * 4 {
        return Err(AppError::Invalid);
    }
    let decoded = Base64::decode_vec(text).map_err(|_| AppError::Invalid)?;
    if decoded.len() != bytes || Base64::encode_string(&decoded) != text {
        return Err(AppError::Invalid);
    }
    Ok(decoded)
}
fn optional<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.get(name).filter(|value| !value.is_null())
}
impl SignerPackage {
    fn parse(value: &Value) -> Result<Self, AppError> {
        let fields = [
            "deviceId",
            "publicKey",
            "receivingPublic",
            "receivingKeyVersion",
            "active",
            "epoch",
            "label",
            "approval",
            "recoveryApproval",
        ];
        let object = value.as_object().ok_or(AppError::Invalid)?;
        if object.keys().any(|key| {
            key != "current" && key != "receivingProof" && !fields.contains(&key.as_str())
        }) || fields.iter().any(|name| !object.contains_key(*name))
        {
            return Err(AppError::Invalid);
        }
        let id = decode_hex(string(value, "deviceId")?)?;
        let public = encoded(value, "publicKey", PUBLIC_KEY_BYTES)?;
        if gen_crypto::digest(&public) != id {
            return Err(AppError::Authentication);
        }
        let epoch = integer(value, "epoch")?;
        let label = Text::new(string(value, "label")?)?;
        if epoch == 0 || label.is_empty() {
            return Err(AppError::Invalid);
        }
        let receiving = if optional(value, "receivingPublic").is_some() {
            let version = integer(value, "receivingKeyVersion")?;
            let receiver = RecipientPublic {
                id,
                key_version: u32::try_from(version).map_err(|_| AppError::Invalid)?,
                public: encoded(value, "receivingPublic", 1184)?,
            };
            receiver.validate()?;
            Some(receiver)
        } else {
            if optional(value, "receivingKeyVersion").is_some() {
                return Err(AppError::Invalid);
            }
            None
        };
        let approval = optional(value, "approval");
        let recovery = optional(value, "recoveryApproval");
        let proof = match (approval, recovery) {
            (Some(value), None) => {
                lifecycle::exact_keys(
                    value,
                    &[
                        "message",
                        "newSignature",
                        "approvingPublic",
                        "approvalSignature",
                    ],
                )?;
                Some(Proof::Device {
                    message: lifecycle::message(value)?.to_vec(),
                    signature: encoded(value, "newSignature", SIGNATURE_BYTES)?,
                    parent: encoded(value, "approvingPublic", PUBLIC_KEY_BYTES)?,
                    approval: encoded(value, "approvalSignature", SIGNATURE_BYTES)?,
                })
            }
            (None, Some(value)) => {
                lifecycle::exact_keys(
                    value,
                    &["message", "deviceSignature", "recoverySignature", "epoch"],
                )?;
                let epoch =
                    u32::try_from(integer(value, "epoch")?).map_err(|_| AppError::Invalid)?;
                if epoch == 0 {
                    return Err(AppError::Invalid);
                }
                Some(Proof::Recovery {
                    message: lifecycle::message(value)?.to_vec(),
                    signature: encoded(value, "deviceSignature", SIGNATURE_BYTES)?,
                    approval: encoded(value, "recoverySignature", SIGNATURE_BYTES)?,
                    epoch,
                })
            }
            (None, None) => None,
            (Some(_), Some(_)) => return Err(AppError::Invalid),
        };
        let receiving_proof = match optional(value, "receivingProof") {
            None => None,
            Some(value) => {
                lifecycle::exact_keys(value, &["message", "signature"])?;
                Some(ReceivingProof {
                    message: lifecycle::message(value)?.to_vec(),
                    signature: encoded(value, "signature", SIGNATURE_BYTES)?,
                })
            }
        };
        Ok(Self {
            id,
            public,
            epoch,
            label,
            receiving,
            proof,
            receiving_proof,
            active: value
                .get("active")
                .and_then(Value::as_bool)
                .ok_or(AppError::Invalid)?,
            current: match value.get("current") {
                Some(v) => v.as_bool().ok_or(AppError::Invalid)?,
                None => false,
            },
        })
    }
    pub fn approving_public(&self) -> Option<&[u8]> {
        match &self.proof {
            Some(Proof::Device { parent, .. }) => Some(parent),
            _ => None,
        }
    }
    /// Public proposed receiver, for fingerprint/review only. An unadmitted
    /// package must never be passed to a portable rewrap operation.
    pub fn recipient(&self) -> Option<&RecipientPublic> {
        self.receiving.as_ref()
    }
    /// Binds the currently advertised receiver to this exact device epoch and
    /// usage. The caller must already have admitted the ML-DSA identity through
    /// a local anchor or `admit`; the network cannot appoint that anchor.
    pub fn verify_receiving_binding(
        &self,
        account: [u8; 32],
        origin: &str,
    ) -> Result<&RecipientPublic, AppError> {
        validate_audience(origin)?;
        nonzero(account)?;
        if !self.active {
            return Err(AppError::Denied);
        }
        let receiver = self.receiving.as_ref().ok_or(AppError::NotFound)?;
        let proof = self.receiving_proof.as_ref().ok_or(AppError::Denied)?;
        let value = lifecycle::transcript(&proof.message, b"OGEN-CLOUD-RECEIVER-1\n")?;
        lifecycle::exact_keys(
            &value,
            &[
                "schema",
                "audience",
                "accountId",
                "deviceId",
                "deviceEpoch",
                "operationId",
                "receivingPublicDigest",
                "receivingKeyVersion",
                "usage",
            ],
        )?;
        if string(&value, "schema")? != "ogen.device.receiver.v1"
            || string(&value, "audience")? != origin
            || decode_hex(string(&value, "accountId")?)? != account
            || decode_hex(string(&value, "deviceId")?)? != self.id
            || integer(&value, "deviceEpoch")? != self.epoch
            || string(&value, "usage")? != "portfolio.receive"
            || decode_hex(string(&value, "receivingPublicDigest")?)?
                != gen_crypto::digest(&receiver.public)
            || integer(&value, "receivingKeyVersion")? != u64::from(receiver.key_version)
            || receiver.key_version != 1
        {
            return Err(AppError::Authentication);
        }
        decode_hex(string(&value, "operationId")?)?;
        if !Vault::verify(
            &self.public,
            &proof.message,
            gen_crypto::CLOUD_DEVICE_CONTEXT,
            &proof.signature,
        )
        .map_err(|_| AppError::Authentication)?
        {
            return Err(AppError::Authentication);
        }
        Ok(receiver)
    }
    /// Validates the entire historical transcript and both signatures against
    /// a parent already bound to this account/origin by the local supervisor.
    /// No expiry check is made against today's clock: this is history, not a
    /// fresh authorization. All transcript timestamps remain bounded integers.
    pub fn admit(
        &self,
        account: [u8; 32],
        origin: &str,
        trusted_parent_public: &[u8],
    ) -> Result<&[u8], AppError> {
        validate_audience(origin)?;
        nonzero(account)?;
        if trusted_parent_public.len() != PUBLIC_KEY_BYTES {
            return Err(AppError::Invalid);
        }
        let (message, signature, approval, parent_context, value) = match &self.proof {
            Some(Proof::Device {
                message,
                signature,
                parent,
                approval,
            }) => {
                if parent != trusted_parent_public {
                    return Err(AppError::Authentication);
                }
                let value = lifecycle::transcript(message, b"OGEN-CLOUD-DEVICE-2\n")?;
                lifecycle::exact_keys(
                    &value,
                    &[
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
                    ],
                )?;
                if string(&value, "schema")? != "ogen.device.enrollment.v2"
                    || decode_hex(string(&value, "approvingDeviceId")?)?
                        != gen_crypto::digest(parent)
                {
                    return Err(AppError::Authentication);
                }
                (
                    message,
                    signature,
                    approval,
                    gen_crypto::CLOUD_DEVICE_CONTEXT,
                    value,
                )
            }
            Some(Proof::Recovery {
                message,
                signature,
                approval,
                epoch,
            }) => {
                let prefix = format!("OGEN-CLOUD-RECOVERY-2\n{origin}\n");
                let value = lifecycle::transcript(message, prefix.as_bytes())?;
                lifecycle::exact_keys(
                    &value,
                    &[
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
                    ],
                )?;
                if string(&value, "schema")? != "ogen.account.recovery.v2"
                    || integer(&value, "recoveryEpoch")? != u64::from(*epoch)
                {
                    return Err(AppError::Authentication);
                }
                decode_hex(string(&value, "kitDigest")?)?;
                (
                    message,
                    signature,
                    approval,
                    gen_crypto::RECOVERY_PROOF_CONTEXT,
                    value,
                )
            }
            None => return Err(AppError::Denied),
        };
        if string(&value, "audience")? != origin
            || decode_hex(string(&value, "accountId")?)? != account
            || decode_hex(string(&value, "deviceId")?)? != self.id
            || decode_hex(string(&value, "publicKeyDigest")?)? != self.id
            || string(&value, "label")? != self.label.as_str()
        {
            return Err(AppError::Authentication);
        }
        for name in ["operationId", "challengeId", "nonce"] {
            decode_hex(string(&value, name)?)?;
        }
        if integer(&value, "expiresAt")? == 0 {
            return Err(AppError::Invalid);
        }
        let receiving_digest = decode_hex(string(&value, "receivingPublicDigest")?)?;
        let receiving_version = integer(&value, "receivingKeyVersion")?;
        if receiving_version == 0 || receiving_version > u64::from(u32::MAX) {
            return Err(AppError::Invalid);
        }
        if self.receiving.as_ref().is_some_and(|r| {
            gen_crypto::digest(&r.public) != receiving_digest
                || u64::from(r.key_version) != receiving_version
        }) {
            return Err(AppError::Authentication);
        }
        if !Vault::verify(
            &self.public,
            message,
            gen_crypto::CLOUD_DEVICE_CONTEXT,
            signature,
        )
        .map_err(|_| AppError::Authentication)?
            || !Vault::verify(trusted_parent_public, message, parent_context, approval)
                .map_err(|_| AppError::Authentication)?
        {
            return Err(AppError::Authentication);
        }
        Ok(&self.public)
    }
    /// Historical signers remain verifiable after revocation, but can never
    /// become current rewrap recipients through this method.
    pub fn admitted_recipient(
        &self,
        account: [u8; 32],
        origin: &str,
        parent: &[u8],
    ) -> Result<Option<&RecipientPublic>, AppError> {
        self.admit(account, origin, parent)?;
        if !self.active || self.receiving.is_none() {
            return Ok(None);
        }
        self.verify_receiving_binding(account, origin).map(Some)
    }
}
pub fn parse(bytes: &[u8]) -> Result<Page, AppError> {
    let value = wallet::response(bytes)?;
    lifecycle::exact_keys(&value, &["items", "next"])?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    let mut page = Page {
        items: core::array::from_fn(|_| None),
        next: None,
    };
    for (i, item) in items.iter().enumerate() {
        let package = SignerPackage::parse(item)?;
        if page.items[..i]
            .iter()
            .flatten()
            .any(|old| old.id >= package.id)
        {
            return Err(AppError::Invalid);
        }
        page.items[i] = Some(package);
    }
    page.next = match optional(&value, "next") {
        Some(value) => {
            let next = decode_hex(value.as_str().ok_or(AppError::Invalid)?)?;
            if items.len() != PAGE || page.items[PAGE - 1].as_ref().is_none_or(|p| p.id != next) {
                return Err(AppError::Invalid);
            }
            Some(next)
        }
        None => None,
    };
    Ok(page)
}
