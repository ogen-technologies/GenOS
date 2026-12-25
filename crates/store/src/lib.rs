//! Untrusted store metadata is presentation only. Package signatures and user
//! approval are validated separately by gen-runtime before installation.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod authoring;
pub mod compatibility;
use alloc::string::String;
use gen_app_contract::{
    AppError, AppId, PACKAGE_LIMIT, Text,
    store::{Catalogue, Listing, PAGE_CAPACITY},
};
use serde_json::Value;
pub fn hex(bytes: &[u8; 32]) -> String {
    use core::fmt::Write;
    let mut text = String::with_capacity(64);
    for b in bytes {
        let _ = write!(text, "{b:02x}");
    }
    text
}
fn digest(text: &str) -> Result<[u8; 32], AppError> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AppError::Invalid);
    }
    let mut result = [0; 32];
    for (i, bytes) in text.as_bytes().chunks_exact(2).enumerate() {
        fn digit(b: u8) -> u8 {
            if b <= b'9' { b - b'0' } else { b - b'a' + 10 }
        }
        result[i] = digit(bytes[0]) * 16 + digit(bytes[1]);
    }
    Ok(result)
}
fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, AppError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(AppError::Invalid)
}
pub fn catalogue(bytes: &[u8]) -> Result<Catalogue, AppError> {
    catalogue_for(bytes, compatibility::Target::default())
}
pub fn catalogue_for(bytes: &[u8], target: compatibility::Target) -> Result<Catalogue, AppError> {
    target.validate()?;
    if bytes.len() > 65536 {
        return Err(AppError::Capacity);
    }
    let envelope: Value = serde_json::from_slice(bytes).map_err(|_| AppError::Invalid)?;
    let value = envelope.get("data").unwrap_or(&envelope);
    if value.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(AppError::Unsupported);
    }
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or(AppError::Invalid)?;
    if items.len() > PAGE_CAPACITY {
        return Err(AppError::Capacity);
    }
    let mut page = Catalogue::default();
    let mut previous = None;
    let mut accepted = 0;
    for item in items {
        let id = AppId(digest(text(item, "id")?)?);
        if id.reserved() || previous.is_some_and(|p| p >= id) {
            return Err(AppError::Invalid);
        }
        previous = Some(id);
        let version = text(item, "version")?
            .parse::<u64>()
            .map_err(|_| AppError::Invalid)?;
        let size = item
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or(AppError::Invalid)?;
        let name = Text::new(text(item, "name")?)?;
        if name.is_empty() || version == 0 || size == 0 || size > PACKAGE_LIMIT as u64 {
            return Err(AppError::Invalid);
        }
        let listing = Listing {
            id,
            artifact: digest(text(item, "artifact")?)?,
            publisher: digest(text(item, "publisher")?)?,
            name,
            description: match item.get("description") {
                None => Text::EMPTY,
                Some(Value::String(description)) => Text::new(description)?,
                _ => return Err(AppError::Invalid),
            },
            version,
            bytes: size as u32,
        };
        if target.accepts(item)? {
            page.items[accepted] = Some(listing);
            accepted += 1;
        }
    }
    page.next = match value.get("next") {
        Some(Value::Null) => None,
        Some(Value::String(next)) => {
            let id = AppId(digest(next)?);
            if previous.is_some_and(|p| id < p) {
                return Err(AppError::Invalid);
            }
            Some(id)
        }
        _ => return Err(AppError::Invalid),
    };
    Ok(page)
}
