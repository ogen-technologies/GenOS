//! Audited ciphertext reads and metadata-preserving explicit rewrap requests.
use super::*;
use gen_crypto::PortableEnvelope;
pub fn read(
    operation: [u8; 32],
    revision: u64,
    id: [u8; 32],
    version: u16,
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(operation)?;
    nonzero(id)?;
    if revision > JS_INTEGER_MAX || !(1..=256).contains(&version) {
        return Err(AppError::Invalid);
    }
    serde_json::to_vec(&json!({"operationId":hex(&operation),"expectedRevision":revision,"keyId":hex(&id),"version":version})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub fn read_identity(body: &[u8]) -> Result<([u8; 32], u16), AppError> {
    let value = response(body)?;
    crate::lifecycle::exact_keys(
        &value,
        &["operationId", "expectedRevision", "keyId", "version"],
    )?;
    decode_hex(string(&value, "operationId")?)?;
    integer(&value, "expectedRevision")?;
    let version = u16::try_from(integer(&value, "version")?).map_err(|_| AppError::Invalid)?;
    if !(1..=256).contains(&version) {
        return Err(AppError::Invalid);
    }
    Ok((decode_hex(string(&value, "keyId")?)?, version))
}
fn envelope(value: &Value) -> Result<PortableEnvelope, AppError> {
    let encoded = string(value, "envelope")?;
    if encoded.len() > 43692 {
        return Err(AppError::Capacity);
    }
    let bytes = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
    if Base64::encode_string(&bytes) != encoded {
        return Err(AppError::Invalid);
    }
    PortableEnvelope::decode(&bytes)
}
pub struct Downloaded {
    pub key: Key,
    pub envelope: PortableEnvelope,
}
pub fn downloaded(
    bytes: &[u8],
    account: [u8; 32],
    id: [u8; 32],
    version: u16,
) -> Result<Downloaded, AppError> {
    let value = response(bytes)?;
    let key = key(value.get("key").ok_or(AppError::Invalid)?)?;
    let envelope = envelope(&value)?;
    if key.id != id
        || key.version != version
        || key.state != State::Active
        || envelope.descriptor.account != account
        || envelope.descriptor.key != id
        || envelope.descriptor.fingerprint != key.fingerprint
        || envelope.descriptor.material_version != u32::from(key.material_version)
        || envelope.envelope_revision != u32::from(key.envelope_revision)
        || envelope.descriptor.algorithm != key.algorithm
    {
        return Err(AppError::Authentication);
    }
    Ok(Downloaded { key, envelope })
}
pub fn staged(body: &[u8]) -> Result<PortableEnvelope, AppError> {
    envelope(&response(body)?)
}
pub fn rewrap(
    operation: [u8; 32],
    revision: u64,
    key: &Key,
    envelope: &PortableEnvelope,
    receiving: &[u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    if key.id != envelope.descriptor.key
        || key.fingerprint != envelope.descriptor.fingerprint
        || u32::from(key.material_version) != envelope.descriptor.material_version
        || u32::from(key.envelope_revision).checked_add(1) != Some(envelope.envelope_revision)
    {
        return Err(AppError::Authentication);
    }
    let mut value: Value = serde_json::from_slice(&portable_put(
        operation,
        revision,
        "rewrap",
        &envelope.encode()?,
        receiving,
    )?)
    .map_err(|_| AppError::Invalid)?;
    value["label"] = json!(key.label.as_str());
    value["notBefore"] = json!(key.not_before);
    value["expiresAt"] = json!(key.expires_at);
    serde_json::to_vec(&value)
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
