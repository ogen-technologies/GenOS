//! Bounded recovery publication codec. Decryption and secret entry stay in the
//! native vault/host companion; the HTTP body contains ciphertext and proofs.
use super::*;
use gen_app_contract::key_portfolio::{MediaAvailability, RecoveryPage};
pub fn status(bytes: &[u8]) -> Result<RecoveryPage, AppError> {
    let value = response(bytes)?;
    let available = value
        .get("available")
        .and_then(Value::as_bool)
        .ok_or(AppError::Invalid)?;
    let active_keys = integer(&value, "activeKeys")?;
    let covered_keys = integer(&value, "coveredKeys")?;
    let required_keys = integer(&value, "requiredKeys")?;
    let pending_covered = integer(&value, "pendingCoveredKeys")?;
    let pending_epoch =
        u32::try_from(integer(&value, "pendingEpoch")?).map_err(|_| AppError::Invalid)?;
    if active_keys > 128
        || covered_keys > required_keys
        || required_keys > active_keys
        || pending_covered > required_keys
    {
        return Err(AppError::Invalid);
    }
    let pending_digest = if pending_epoch == 0 {
        if string(&value, "pendingDigest")? != hex(&[0; 32]) || pending_covered != 0 {
            return Err(AppError::Invalid);
        }
        [0; 32]
    } else {
        decode_hex(string(&value, "pendingDigest")?)?
    };
    let mut out = RecoveryPage {
        local: None,
        server_epoch: 0,
        server_digest: [0; 32],
        server_anchor: [0; 32],
        server_active: false,
        covered_keys: covered_keys as u32,
        active_keys: active_keys as u32,
        required_keys: required_keys as u32,
        pending_epoch,
        pending_digest,
        pending_covered_keys: pending_covered as u32,
        media: MediaAvailability::Unavailable,
    };
    if available {
        out.server_epoch =
            u32::try_from(integer(&value, "epoch")?).map_err(|_| AppError::Invalid)?;
        out.server_digest = decode_hex(string(&value, "kitDigest")?)?;
        out.server_anchor = decode_hex(string(&value, "ownerAnchor")?)?;
        out.server_active = value
            .get("active")
            .and_then(Value::as_bool)
            .ok_or(AppError::Invalid)?;
        if out.server_epoch == 0
            || !out.server_active && covered_keys != 0
            || pending_epoch != 0 && out.server_epoch.checked_add(1) != Some(pending_epoch)
        {
            return Err(AppError::Invalid);
        }
    } else if covered_keys != 0 || pending_epoch != 0 {
        return Err(AppError::Invalid);
    }
    Ok(out)
}
pub fn activated(bytes: &[u8], epoch: u32, digest: [u8; 32]) -> Result<(), AppError> {
    if !publication_result(bytes, digest)?
        || integer(&response(bytes)?, "epoch")? != u64::from(epoch)
    {
        return Err(AppError::Authentication);
    }
    Ok(())
}
/// Reuse only when this digest already belongs to a locally admitted envelope.
pub fn recipient(
    bytes: &[u8],
    id: [u8; 32],
    version: u32,
) -> Result<gen_crypto::RecipientPublic, AppError> {
    let page = status(bytes)?;
    let value = response(bytes)?;
    let name = if page.server_active && page.server_epoch == version {
        "receivingPublic"
    } else if page.pending_epoch == version {
        "pendingReceivingPublic"
    } else {
        return Err(AppError::Denied);
    };
    let encoded = string(&value, name)?;
    if encoded.len() != 1580 {
        return Err(AppError::Invalid);
    }
    let public = Base64::decode_vec(encoded).map_err(|_| AppError::Invalid)?;
    if public.len() != 1184
        || Base64::encode_string(&public) != encoded
        || gen_crypto::digest(&public) != id
    {
        return Err(AppError::Authentication);
    }
    let recipient = gen_crypto::RecipientPublic {
        id,
        key_version: version,
        public,
    };
    recipient.validate()?;
    Ok(recipient)
}
pub fn revoke(epoch: u32, digest: [u8; 32]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    nonzero(digest)?;
    if epoch == 0 {
        return Err(AppError::Invalid);
    }
    serde_json::to_vec(&json!({"epoch":epoch,"kitDigest":hex(&digest)}))
        .map(Zeroizing::new)
        .map_err(|_| AppError::Invalid)
}
pub fn revoked(bytes: &[u8], epoch: u32, digest: [u8; 32]) -> Result<(), AppError> {
    if publication_result(bytes, digest)?
        || integer(&response(bytes)?, "epoch")? != u64::from(epoch)
    {
        return Err(AppError::Authentication);
    }
    Ok(())
}
pub fn publication(
    kit: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    let parsed = gen_crypto::RecoveryKit::decode(kit)?;
    if signature.len() != 3309 || message.len() > 2048 {
        return Err(AppError::Invalid);
    }
    serde_json::to_vec(&json!({"operationId":hex(&parsed.digest()?),"kit":Base64::encode_string(kit),"verificationMessage":Base64::encode_string(message),"verificationSignature":Base64::encode_string(signature)})).map(Zeroizing::new).map_err(|_|AppError::Invalid)
}
pub fn publication_result(bytes: &[u8], kit_digest: [u8; 32]) -> Result<bool, AppError> {
    let value = response(bytes)?;
    if decode_hex(string(&value, "kitDigest")?)? != kit_digest {
        return Err(AppError::Authentication);
    }
    value
        .get("active")
        .and_then(Value::as_bool)
        .ok_or(AppError::Invalid)
}
