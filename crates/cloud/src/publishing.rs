//! Publisher protocol only. Login, private signing handles, TLS and exact
//! mutation journaling remain in the supervisor/closed-profile companion.
use super::*;
use gen_app_contract::authoring::ports::{
    ProjectRevision, PublicationReceipt, PublicationState, PublisherGrantRef,
};
use gen_app_contract::authoring::publication::{
    PUBLISHER_PROOF_BYTES, PublisherProof, PublisherProofFields,
};
use serde::{Serialize, ser::SerializeStruct};
pub const CONTEXT: &[u8] = b"ogen.store.publisher.proof.v1";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Enroll,
    Stage,
    Submit,
    Reconcile,
    Withdraw,
}
impl Operation {
    pub const ALL: [Self; 5] = [
        Self::Enroll,
        Self::Stage,
        Self::Submit,
        Self::Reconcile,
        Self::Withdraw,
    ];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enroll => "enroll",
            Self::Stage => "stage",
            Self::Submit => "submit",
            Self::Reconcile => "reconcile",
            Self::Withdraw => "withdraw",
        }
    }
    const fn bit(self) -> u8 {
        1 << match self {
            Self::Enroll => 0,
            Self::Stage => 1,
            Self::Submit => 2,
            Self::Reconcile => 3,
            Self::Withdraw => 4,
        }
    }
}
pub struct PublisherKey {
    pub account: [u8; 32],
    pub device: [u8; 32],
    pub key_id: [u8; 32],
    pub key_version: u16,
    pub public: Vec<u8>,
    pub label: Text<64>,
    pub operation: [u8; 32],
}
impl PublisherKey {
    pub fn request(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        nonzero(self.account)?;
        nonzero(self.device)?;
        nonzero(self.key_id)?;
        nonzero(self.operation)?;
        if !(1..=256).contains(&self.key_version)
            || self.public.len() != PUBLIC_KEY_BYTES
            || self.label.is_empty()
        {
            return Err(AppError::Invalid);
        }
        encode(
            &json!({"keyId":hex(&self.key_id),"keyVersion":self.key_version,"publicKey":Base64::encode_string(&self.public),"label":self.label.as_str(),"operationId":hex(&self.operation)}),
        )
    }
    pub fn challenge(
        &self,
        bytes: &[u8],
        audience: &str,
        now: u64,
    ) -> Result<PublisherChallenge, AppError> {
        self.request()?;
        validate_audience(audience)?;
        if bytes.len() > 8192 {
            return Err(AppError::Capacity);
        }
        let value = response(bytes)?;
        let message =
            Base64::decode_vec(string(&value, "message")?).map_err(|_| AppError::Invalid)?;
        if message.len() > 4096 {
            return Err(AppError::Capacity);
        }
        let transcript = message
            .strip_prefix(b"OGEN-STORE-PUBLISHER-1\n")
            .ok_or(AppError::Invalid)?;
        let p: Value = serde_json::from_slice(transcript).map_err(|_| AppError::Invalid)?;
        let keys = [
            "schema",
            "audience",
            "account",
            "device",
            "keyId",
            "keyVersion",
            "publisher",
            "label",
            "operationId",
            "challengeId",
            "nonce",
            "expiresAt",
        ];
        if p.as_object()
            .is_none_or(|o| o.len() != keys.len() || o.keys().any(|k| !keys.contains(&k.as_str())))
            || serde_json::to_vec(&p).map_err(|_| AppError::Invalid)? != transcript
        {
            return Err(AppError::Invalid);
        }
        let publisher = gen_crypto::digest(&self.public);
        let expires = integer(&p, "expiresAt")?;
        if string(&p, "schema")? != "ogen.store.publisher-proof.v1"
            || string(&p, "audience")? != audience
            || decode_hex(string(&p, "account")?)? != self.account
            || decode_hex(string(&p, "device")?)? != self.device
            || decode_hex(string(&p, "keyId")?)? != self.key_id
            || integer(&p, "keyVersion")? != u64::from(self.key_version)
            || decode_hex(string(&p, "publisher")?)? != publisher
            || string(&p, "label")? != self.label.as_str()
            || decode_hex(string(&p, "operationId")?)? != self.operation
            || string(&value, "audience")? != audience
            || decode_hex(string(&value, "publisher")?)? != publisher
            || string(&value, "challengeId")? != string(&p, "challengeId")?
            || integer(&value, "expiresAt")? != expires
            || expires <= now
            || expires > now.saturating_add(120)
        {
            return Err(AppError::Authentication);
        }
        nonzero(decode_hex(string(&p, "nonce")?)?)?;
        let proof = PublisherProof::new(PublisherProofFields {
            account: self.account,
            device: self.device,
            key_id: self.key_id,
            key_version: self.key_version,
            publisher,
            operation: self.operation,
            challenge: decode_hex(string(&p, "challengeId")?)?,
            nonce: decode_hex(string(&p, "nonce")?)?,
            audience: Text::new(audience)?,
            label: self.label,
            expires,
        })?;
        let mut reconstructed = [0u8; PUBLISHER_PROOF_BYTES];
        let length = proof.encode(&mut reconstructed, now)?;
        if reconstructed[..length] != message {
            return Err(AppError::Authentication);
        }
        Ok(PublisherChallenge {
            account: self.account,
            device: self.device,
            key_id: self.key_id,
            key_version: self.key_version,
            publisher,
            challenge: decode_hex(string(&p, "challengeId")?)?,
            expires,
            message,
            proof,
        })
    }
}
pub struct PublisherChallenge {
    account: [u8; 32],
    device: [u8; 32],
    key_id: [u8; 32],
    key_version: u16,
    publisher: [u8; 32],
    challenge: [u8; 32],
    expires: u64,
    message: Vec<u8>,
    proof: PublisherProof,
}
impl PublisherChallenge {
    pub fn proof(&self) -> &PublisherProof {
        &self.proof
    }
    pub const fn account(&self) -> [u8; 32] {
        self.account
    }
    pub const fn device(&self) -> [u8; 32] {
        self.device
    }
    pub const fn key_id(&self) -> [u8; 32] {
        self.key_id
    }
    pub const fn key_version(&self) -> u16 {
        self.key_version
    }
    pub const fn publisher(&self) -> [u8; 32] {
        self.publisher
    }
    pub fn message(&self, now: u64) -> Result<&[u8], AppError> {
        if now >= self.expires {
            return Err(AppError::StaleInstance);
        }
        Ok(&self.message)
    }
    pub fn complete(&self, signature: &mut [u8], now: u64) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let result = (|| {
            self.message(now)?;
            if signature.len() != SIGNATURE_BYTES {
                return Err(AppError::Invalid);
            }
            encode(
                &json!({"challengeId":hex(&self.challenge),"signature":Base64::encode_string(signature)}),
            )
        })();
        signature.zeroize();
        result
    }
}
pub struct GrantToken(Zeroizing<[u8; 32]>);
impl GrantToken {
    pub fn new(bytes: [u8; 32]) -> Result<Self, AppError> {
        Ok(Self(Zeroizing::new(nonzero(bytes)?)))
    }
    pub fn from_hex(value: &str) -> Result<Self, AppError> {
        Self::new(decode_hex(value)?)
    }
    pub fn bearer(&self) -> Zeroizing<String> {
        Zeroizing::new(hex(&self.0))
    }
    pub fn id(&self) -> [u8; 32] {
        gen_crypto::digest(self.0.as_ref())
    }
}
pub fn grant_request(
    token: &GrantToken,
    publisher: [u8; 32],
    key_version: u16,
    expires: u64,
    operations: &[Operation],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(publisher)?;
    if key_version == 0
        || key_version > 256
        || expires == 0
        || expires > JS_INTEGER_MAX
        || operations.is_empty()
        || operations.len() > 5
        || operations
            .iter()
            .enumerate()
            .any(|(i, op)| operations[..i].contains(op))
    {
        return Err(AppError::Invalid);
    }
    struct Body<'a> {
        token: &'a str,
        publisher: String,
        key_version: u16,
        expires: u64,
        operations: Vec<&'static str>,
    }
    impl Serialize for Body<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut state = serializer.serialize_struct("PublisherGrant", 5)?;
            state.serialize_field("token", self.token)?;
            state.serialize_field("publisher", &self.publisher)?;
            state.serialize_field("keyVersion", &self.key_version)?;
            state.serialize_field("expiresAt", &self.expires)?;
            state.serialize_field("operations", &self.operations)?;
            state.end()
        }
    }
    let secret = token.bearer();
    serde_json::to_vec(&Body {
        token: secret.as_str(),
        publisher: hex(&publisher),
        key_version,
        expires,
        operations: operations.iter().map(|op| op.as_str()).collect(),
    })
    .map(Zeroizing::new)
    .map_err(|_| AppError::Invalid)
}
pub struct Grant {
    pub reference: PublisherGrantRef,
    pub account: [u8; 32],
    pub device: [u8; 32],
    pub key_id: [u8; 32],
    pub expires: u64,
    operations: u8,
}
impl Grant {
    pub fn parse(
        bytes: &[u8],
        token: &GrantToken,
        audience: &str,
        key: &PublisherKey,
        now: u64,
    ) -> Result<Self, AppError> {
        let p = response(bytes)?;
        validate_audience(audience)?;
        let grant = PublisherGrantRef {
            grant: decode_hex(string(&p, "grantId")?)?,
            epoch: integer(&p, "epoch")?,
            publisher: decode_hex(string(&p, "publisher")?)?,
            key_version: integer(&p, "keyVersion")?,
        };
        grant.validate()?;
        let expires = integer(&p, "expiresAt")?;
        let public = Base64::decode_vec(string(&p, "publicKey")?).map_err(|_| AppError::Invalid)?;
        if string(&p, "schema")? != "ogen.store.publisher-grant.v1"
            || string(&p, "audience")? != audience
            || grant.grant != token.id()
            || grant.publisher != gen_crypto::digest(&key.public)
            || public != key.public
            || grant.key_version != u64::from(key.key_version)
            || decode_hex(string(&p, "keyId")?)? != key.key_id
            || decode_hex(string(&p, "account")?)? != key.account
            || decode_hex(string(&p, "device")?)? != key.device
            || expires <= now
            || expires > now.saturating_add(900)
        {
            return Err(AppError::Authentication);
        }
        let values = p
            .get("operations")
            .and_then(Value::as_array)
            .ok_or(AppError::Invalid)?;
        if values.is_empty() || values.len() > 5 {
            return Err(AppError::Invalid);
        }
        let mut operations = 0;
        for v in values {
            let op = Operation::ALL
                .into_iter()
                .find(|o| v.as_str() == Some(o.as_str()))
                .ok_or(AppError::Invalid)?;
            if operations & op.bit() != 0 {
                return Err(AppError::Invalid);
            }
            operations |= op.bit();
        }
        Ok(Self {
            reference: grant,
            account: key.account,
            device: key.device,
            key_id: key.key_id,
            expires,
            operations,
        })
    }
    pub fn permits(&self, op: Operation, now: u64) -> bool {
        now < self.expires && self.operations & op.bit() != 0
    }
}
pub fn encode(value: &Value) -> Result<Zeroizing<Vec<u8>>, AppError> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn stage(operation: [u8; 32], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    if bytes.is_empty() || bytes.len() > gen_app_contract::PACKAGE_LIMIT {
        return Err(AppError::Capacity);
    }
    encode(&json!({"operationId":hex(&operation),"package":Base64::encode_string(bytes)}))
}
pub fn submit(operation: [u8; 32], artifacts: &[[u8; 32]]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    if artifacts.is_empty()
        || artifacts.len() > 2
        || artifacts.contains(&[0; 32])
        || artifacts.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(AppError::Invalid);
    }
    encode(
        &json!({"operationId":hex(&operation),"artifacts":artifacts.iter().map(hex).collect::<Vec<_>>()}),
    )
}
pub fn reconcile(artifact: [u8; 32]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(artifact)?;
    encode(&json!({"artifact":hex(&artifact)}))
}
pub fn receipt(
    bytes: &[u8],
    project: ProjectRevision,
    artifact: [u8; 32],
    set_digest: [u8; 32],
) -> Result<PublicationReceipt, AppError> {
    project.validate()?;
    nonzero(artifact)?;
    nonzero(set_digest)?;
    let p = response(bytes)?;
    let result = PublicationReceipt {
        project,
        artifact,
        family: decode_hex(string(&p, "family")?)?,
        set_digest: decode_hex(string(&p, "setDigest")?)?,
        review_revision: integer(&p, "revision")?,
        state: match string(&p, "state")? {
            "pending" => PublicationState::Pending,
            "approved" => PublicationState::Approved,
            "rejected" => PublicationState::Rejected,
            "withdrawn" => PublicationState::Withdrawn,
            _ => return Err(AppError::Invalid),
        },
    };
    let artifacts = p
        .get("artifacts")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    let mut encoded = Vec::new();
    for a in artifacts {
        encoded.push(decode_hex(string(a, "artifact")?)?);
    }
    if encoded.is_empty()
        || encoded.len() > 2
        || encoded.windows(2).any(|w| w[0] >= w[1])
        || !encoded.contains(&artifact)
        || result.set_digest != set_digest
        || result.review_revision == 0
    {
        return Err(AppError::Authentication);
    }
    let names: Vec<String> = encoded.iter().map(hex).collect();
    if gen_crypto::digest(&serde_json::to_vec(&names).map_err(|_| AppError::Invalid)?) != set_digest
    {
        return Err(AppError::Authentication);
    }
    Ok(result)
}
