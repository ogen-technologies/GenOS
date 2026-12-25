//! Bounded key metadata and mutation protocol, independent of transport/crypto.
//! A lost write reply stays ambiguous. Reconciliation precedes a new mutation.
use super::*;
use gen_app_contract::key_portfolio::AuditPin;
use gen_app_contract::key_portfolio::{Algorithm, Key, KeyPage, PAGE, Page, Projection, State};
pub mod history;
pub mod portable;
pub const RESPONSE_BYTES: usize = 64 * 1024;
pub(super) fn response(bytes: &[u8]) -> Result<Value, AppError> {
    if bytes.len() > RESPONSE_BYTES {
        return Err(AppError::Capacity);
    }
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| AppError::Invalid)?;
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(AppError::Denied);
    }
    if value.get("code").is_some_and(|v| v.as_u64() != Some(200))
        || value
            .get("success")
            .is_some_and(|v| v != &Value::Bool(true))
        || value
            .get("errors")
            .is_some_and(|v| v.as_array().is_none_or(|v| !v.is_empty()))
    {
        return Err(AppError::Denied);
    }
    if let Some(data) = value.get_mut("data") {
        Ok(data.take())
    } else {
        Ok(value)
    }
}
pub(super) fn key(value: &Value) -> Result<Key, AppError> {
    let algorithm = match string(value, "algorithm")? {
        "ML-KEM-768" => Algorithm::MlKem768,
        "ML-DSA-65" => Algorithm::MlDsa65,
        "XGEN-K512" => Algorithm::XgenK512,
        _ => return Err(AppError::Unsupported),
    };
    let state = match string(value, "status")? {
        "active" => State::Active,
        "revoked" => State::Revoked,
        _ => return Err(AppError::Invalid),
    };
    let version = integer(value, "version")?;
    if !(1..=256).contains(&version) {
        return Err(AppError::Invalid);
    }
    let recipients = value
        .get("recipients")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if recipients.is_empty() || recipients.len() > 16 {
        return Err(AppError::Invalid);
    }
    let mut ids = [[0; 32]; 16];
    for (i, r) in recipients.iter().enumerate() {
        ids[i] = decode_hex(string(r, "deviceId")?)?;
        if ids[..i].contains(&ids[i]) {
            return Err(AppError::Invalid);
        }
    }
    let not_before = integer(value, "notBefore")?;
    let expires_at = integer(value, "expiresAt")?;
    if expires_at != 0 && expires_at <= not_before {
        return Err(AppError::Invalid);
    }
    let label = Text::new(string(value, "label")?)?;
    if label.is_empty() {
        return Err(AppError::Invalid);
    }
    Ok(Key {
        id: decode_hex(string(value, "keyId")?)?,
        label,
        fingerprint: decode_hex(string(value, "fingerprint")?)?,
        algorithm,
        state,
        version: version as u16,
        material_version: optional_version(value, "materialVersion", version)?,
        envelope_revision: optional_version(value, "envelopeRevision", 1)?,
        recipients: recipients.len() as u8,
        not_before,
        expires_at,
        exportable: value
            .get("exportable")
            .and_then(Value::as_bool)
            .ok_or(AppError::Invalid)?,
        local: gen_app_contract::key_portfolio::LocalKeyState::Unknown,
        importable: match value.get("importable") {
            Some(value) => value.as_bool().ok_or(AppError::Invalid)?,
            None => false,
        },
    })
}
fn optional_version(value: &Value, name: &str, fallback: u64) -> Result<u16, AppError> {
    let number = match value.get(name) {
        Some(value) => value.as_u64().ok_or(AppError::Invalid)?,
        None => fallback,
    };
    if !(1..=256).contains(&number) {
        return Err(AppError::Invalid);
    }
    Ok(number as u16)
}
pub fn portable_put(
    operation: [u8; 32],
    revision: u64,
    mode: &str,
    encoded: &[u8],
    receiving_public: &[u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    if revision > JS_INTEGER_MAX
        || !matches!(mode, "create" | "rotate" | "rewrap" | "migrate")
        || receiving_public.len() != 1184
    {
        return Err(AppError::Invalid);
    }
    let envelope = gen_crypto::PortableEnvelope::decode(encoded)?;
    envelope.verify(&envelope.signer)?;
    serde_json::to_vec(&json!({"operationId":hex(&operation),"expectedRevision":revision,"mode":mode,"envelope":Base64::encode_string(encoded),"label":format!("Clé {}",envelope.descriptor.algorithm.label()),"notBefore":0,"expiresAt":0,"receivingPublic":Base64::encode_string(receiving_public)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub fn operation_path(operation: [u8; 32]) -> String {
    format!("/wallet/operation?operationId={}", hex(&operation))
}
pub fn operation_result(
    bytes: &[u8],
    operation: [u8; 32],
    expected_digest: [u8; 32],
    expected_revision: u64,
) -> Result<Option<u64>, AppError> {
    let value = response(bytes)?;
    if decode_hex(string(&value, "operationId")?)? != operation {
        return Err(AppError::Authentication);
    }
    match value.get("found").and_then(Value::as_bool) {
        Some(false) => Ok(None),
        Some(true) => {
            if decode_hex(string(&value, "requestDigest")?)? != expected_digest {
                return Err(AppError::Authentication);
            }
            let revision = integer(&value, "revision")?;
            if revision <= expected_revision {
                return Err(AppError::StaleInstance);
            }
            Ok(Some(revision))
        }
        _ => Err(AppError::Invalid),
    }
}
pub fn page(bytes: &[u8], minimum_revision: u64) -> Result<Projection, AppError> {
    let value = response(bytes)?;
    let revision = integer(&value, "revision")?;
    if revision < minimum_revision {
        return Err(AppError::StaleInstance);
    }
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    let mut result = Projection {
        available: true,
        revision,
        ..Projection::default()
    };
    let head = string(&value, "auditHead")?;
    result.audit_head = if head == "0".repeat(64) {
        [0; 32]
    } else {
        decode_hex(head)?
    };
    let mut page = KeyPage::default();
    for (i, item) in items.iter().enumerate() {
        let record = key(item)?;
        if i > 0
            && page.items[i - 1]
                .as_ref()
                .is_some_and(|previous| previous.id >= record.id)
        {
            return Err(AppError::Invalid);
        }
        page.items[i] = Some(record);
    }
    page.next = match value.get("next") {
        Some(Value::Null) => None,
        Some(Value::String(next)) => {
            let next = decode_hex(next)?;
            if page
                .items
                .iter()
                .flatten()
                .last()
                .is_none_or(|last| last.id != next)
            {
                return Err(AppError::Invalid);
            }
            Some(next)
        }
        _ => return Err(AppError::Invalid),
    };
    result.page = Page::Keys(page);
    Ok(result)
}
pub fn list_path(after: Option<[u8; 32]>) -> String {
    match after {
        Some(id) => format!("/wallet/keys?limit={PAGE}&after={}", hex(&id)),
        None => format!("/wallet/keys?limit={PAGE}"),
    }
}
pub fn revoke(
    operation: [u8; 32],
    revision: u64,
    id: [u8; 32],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    nonzero(id)?;
    if revision > JS_INTEGER_MAX {
        return Err(AppError::Invalid);
    }
    serde_json::to_vec(&json!({"operationId":hex(&operation),"expectedRevision":revision,"keyId":hex(&id),"reason":"Révocation explicite depuis OGEN OS"})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub fn put(
    operation: [u8; 32],
    revision: u64,
    id: [u8; 32],
    algorithm: Algorithm,
    fingerprint: [u8; 32],
    device: [u8; 32],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    nonzero(id)?;
    nonzero(fingerprint)?;
    nonzero(device)?;
    if revision > JS_INTEGER_MAX
        || sealed.len() < 32
        || sealed.len() > 65536
        || !sealed.starts_with(b"GCSL")
    {
        return Err(AppError::Invalid);
    }
    let purposes = match algorithm {
        Algorithm::MlDsa65 => json!(["sign", "verify"]),
        Algorithm::MlKem768 => json!(["encrypt", "decrypt", "derive"]),
        Algorithm::XgenK512 => json!(["encrypt", "decrypt"]),
    };
    // Initial policy is local-profile custody: the only recipient is this
    // profile. Cross-device recovery needs a separately admitted wrapping path.
    let sealed = Base64::encode_string(sealed);
    serde_json::to_vec(&json!({"operationId":hex(&operation),"expectedRevision":revision,"key":{
        "keyId":hex(&id),"label":format!("Clé {}",algorithm.label()),"algorithm":algorithm.label(),"purposes":purposes,"fingerprint":hex(&fingerprint),"origin":"generated","sealed":sealed,
        "recipients":[{"deviceId":hex(&device),"wrappedKey":sealed}],"notBefore":0,"expiresAt":0,"exportable":false
    }})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub fn mutation_revision(bytes: &[u8], previous: u64) -> Result<u64, AppError> {
    let value = response(bytes)?;
    let revision = integer(&value, "revision")?;
    if previous.checked_add(1) != Some(revision) {
        return Err(AppError::StaleInstance);
    }
    Ok(revision)
}

/// Verify continuity against a previously retained local pin. This detects
/// forks/rollback relative to that pin, not a malicious first server history.
/// serde_json's default ordered object map yields the v1 ASCII-key canonical
/// order (no preserve_order feature). The interoperable fixture fixes bytes.
pub fn audit(bytes: &[u8], mut pin: AuditPin) -> Result<AuditPin, AppError> {
    let value = response(bytes)?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > 32 {
        return Err(AppError::Capacity);
    }
    for item in items {
        pin = audit_step(item, pin)?;
    }
    match value.get("next") {
        Some(Value::Null) => {}
        Some(next) if !items.is_empty() && next.as_u64() == Some(pin.sequence) => {}
        _ => return Err(AppError::Invalid),
    }
    Ok(pin)
}
pub fn audit_next(bytes: &[u8]) -> Result<Option<u64>, AppError> {
    let value = response(bytes)?;
    match value.get("next") {
        Some(Value::Null) => Ok(None),
        Some(next) => next
            .as_u64()
            .filter(|n| *n > 0 && *n <= JS_INTEGER_MAX)
            .map(Some)
            .ok_or(AppError::Invalid),
        None => Err(AppError::Invalid),
    }
}

pub(super) fn audit_step(item: &Value, mut pin: AuditPin) -> Result<AuditPin, AppError> {
    let mut body = item.as_object().ok_or(AppError::Invalid)?.clone();
    const FIELDS: [&str; 10] = [
        "sequence",
        "event",
        "operationId",
        "actor",
        "at",
        "revision",
        "binding",
        "keyId",
        "previousHash",
        "hash",
    ];
    if body.len() != FIELDS.len() || body.keys().any(|key| !FIELDS.contains(&key.as_str())) {
        return Err(AppError::Invalid);
    }
    let sequence = integer(item, "sequence")?;
    let revision = integer(item, "revision")?;
    if pin.sequence.checked_add(1) != Some(sequence)
        || pin.revision.checked_add(1) != Some(revision)
    {
        return Err(AppError::StaleInstance);
    }
    let previous = string(item, "previousHash")?;
    if previous != hex(&pin.hash) {
        return Err(AppError::Authentication);
    }
    decode_hex(string(item, "operationId")?)?;
    decode_hex(string(item, "actor")?)?;
    decode_hex(string(item, "binding")?)?;
    integer(item, "at")?;
    if !matches!(
        string(item, "event")?,
        "key.created"
            | "key.rotated"
            | "key.revoked"
            | "key.envelope_read"
            | "key.rewrapped"
            | "key.portable_create"
            | "key.portable_rotate"
            | "key.portable_rewrap"
            | "key.portable_migrate"
            | "key.portable_read"
    ) {
        return Err(AppError::Unsupported);
    }
    if item
        .get("keyId")
        .is_none_or(|id| !id.is_null() && id.as_str().is_none_or(|text| decode_hex(text).is_err()))
    {
        return Err(AppError::Invalid);
    }
    let hash = decode_hex(string(item, "hash")?)?;
    body.remove("hash");
    let canonical = serde_json::to_vec(&Value::Object(body)).map_err(|_| AppError::Invalid)?;
    if gen_crypto::digest(&canonical) != hash {
        return Err(AppError::Authentication);
    }
    pin = AuditPin {
        sequence,
        revision,
        hash,
    };

    Ok(pin)
}
