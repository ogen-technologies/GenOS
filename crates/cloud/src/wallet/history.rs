//! Public metadata pages. Audit history is verified against a retained local
//! pin before publication; version rows never carry sealed material to the UI.
use super::*;
use gen_app_contract::key_portfolio::{AuditEntry, AuditEvent, AuditPage, VersionPage};

pub fn path(after: u64, limit: usize) -> Result<String, AppError> {
    if after > JS_INTEGER_MAX || !(1..=32).contains(&limit) {
        return Err(AppError::Invalid);
    }
    Ok(format!("/wallet/audit?after={after}&limit={limit}"))
}
pub fn backward_path(pin: AuditPin) -> Result<String, AppError> {
    let before = pin
        .sequence
        .checked_add(1)
        .filter(|n| *n <= JS_INTEGER_MAX)
        .ok_or(AppError::Invalid)?;
    Ok(format!("/wallet/history?before={before}&limit={PAGE}"))
}
/// One page is connected directly backwards to its already retained pin.
/// Cost is bounded by PAGE records, independent of total account history.
pub fn backward_page(bytes: &[u8], start: AuditPin) -> Result<(AuditPage, AuditPin), AppError> {
    let value = response(bytes)?;
    crate::lifecycle::exact_keys(&value, &["items", "next"])?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    if items.is_empty() && start.sequence != 0 {
        return Err(AppError::Authentication);
    }
    let mut pin = start;
    let mut entries = [None; PAGE];
    for (index, item) in items.iter().enumerate() {
        let previous = string(item, "previousHash")?;
        let hash = if previous == hex(&[0; 32]) {
            [0; 32]
        } else {
            decode_hex(previous)?
        };
        let earlier = AuditPin {
            sequence: pin.sequence.checked_sub(1).ok_or(AppError::StaleInstance)?,
            revision: pin.revision.checked_sub(1).ok_or(AppError::StaleInstance)?,
            hash,
        };
        if (earlier.sequence == 0) != (hash == [0; 32]) || audit_step(item, earlier)? != pin {
            return Err(AppError::Authentication);
        }
        entries[index] = Some(audit_entry(item)?);
        pin = earlier;
    }
    let expected_next = (pin.sequence > 0).then_some(pin.sequence);
    let actual_next = match value.get("next") {
        Some(Value::Null) => None,
        Some(next) => Some(next.as_u64().ok_or(AppError::Invalid)?),
        None => return Err(AppError::Invalid),
    };
    if expected_next != actual_next {
        return Err(AppError::Authentication);
    }
    let page = AuditPage {
        items: entries,
        next: expected_next,
        verified_to: start,
    };
    Ok((page, pin))
}
pub fn page(bytes: &[u8], start: AuditPin) -> Result<AuditPage, AppError> {
    let end = audit(bytes, start)?;
    let value = response(bytes)?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    let mut out = AuditPage {
        items: [None; PAGE],
        next: audit_next(bytes)?,
        verified_to: end,
    };
    for (index, item) in items.iter().enumerate() {
        out.items[index] = Some(audit_entry(item)?);
    }
    Ok(out)
}
pub fn versions_path(id: [u8; 32], after: u16) -> Result<String, AppError> {
    nonzero(id)?;
    if after > 256 {
        return Err(AppError::Invalid);
    }
    Ok(format!(
        "/wallet/versions?keyId={}&after={after}&limit={PAGE}",
        hex(&id)
    ))
}
pub fn versions(bytes: &[u8], id: [u8; 32], after: u16) -> Result<VersionPage, AppError> {
    nonzero(id)?;
    let value = response(bytes)?;
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE {
        return Err(AppError::Capacity);
    }
    let mut page = VersionPage {
        key: id,
        items: core::array::from_fn(|_| None),
        next: None,
    };
    let mut expected = after;
    for (index, item) in items.iter().enumerate() {
        let row = key(item)?;
        expected = expected.checked_add(1).ok_or(AppError::Invalid)?;
        if row.id != id || row.version != expected {
            return Err(AppError::Authentication);
        }
        page.items[index] = Some(row);
    }
    page.next = match value.get("next") {
        Some(Value::Null) => None,
        Some(next) if !items.is_empty() && next.as_u64() == Some(u64::from(expected)) => {
            Some(expected)
        }
        _ => return Err(AppError::Invalid),
    };
    Ok(page)
}

fn audit_entry(item: &Value) -> Result<AuditEntry, AppError> {
    let event = match string(item, "event")? {
        "key.created" | "key.portable_create" => AuditEvent::Created,
        "key.rotated" | "key.portable_rotate" => AuditEvent::Rotated,
        "key.revoked" => AuditEvent::Revoked,
        "key.rewrapped" | "key.portable_rewrap" => AuditEvent::Rewrapped,
        "key.portable_migrate" => AuditEvent::Migrated,
        "key.envelope_read" | "key.portable_read" => AuditEvent::EnvelopeRead,
        _ => return Err(AppError::Unsupported),
    };
    Ok(AuditEntry {
        sequence: integer(item, "sequence")?,
        revision: integer(item, "revision")?,
        at: integer(item, "at")?,
        event,
        key: match item.get("keyId") {
            Some(Value::Null) => None,
            Some(Value::String(id)) => Some(decode_hex(id)?),
            _ => return Err(AppError::Invalid),
        },
        actor: decode_hex(string(item, "actor")?)?,
        hash: decode_hex(string(item, "hash")?)?,
    })
}
