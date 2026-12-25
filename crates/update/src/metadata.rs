//! TUF 1.x top-level roles, OGEN ML-DSA-65 profile (no delegations).
//! Strict canonical JSON, SHA-256, versioned consistent-snapshot filenames.
use crate::{Error, IMAGE_LIMIT, Release, SIGNING_CONTEXT, hex, sha256, unhex};
use alloc::{
    collections::BTreeSet,
    string::{String, ToString},
    vec::Vec,
};
use gen_crypto::Vault;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const METADATA_LIMIT: usize = 128 * 1024;
const MAX_KEYS: usize = 8;

pub fn canonical(value: &Value) -> Result<Vec<u8>, Error> {
    fn bounded(value: &Value, depth: usize, nodes: &mut usize) -> bool {
        *nodes += 1;
        if depth > 10 || *nodes > 4096 {
            return false;
        }
        match value {
            Value::String(s) => s.len() <= 8192 && s.is_ascii() && !s.bytes().any(|b| b < 32),
            // Preserve exact values in both no_std Rust and the JS publisher.
            Value::Number(n) => n.as_u64().is_some_and(|v| v <= 9_007_199_254_740_991),
            Value::Array(a) => a.len() <= 256 && a.iter().all(|v| bounded(v, depth + 1, nodes)),
            Value::Object(m) => {
                m.len() <= 256
                    && m.iter().all(|(k, v)| {
                        k.len() <= 128
                            && k.is_ascii()
                            && !k.bytes().any(|b| b < 32)
                            && bounded(v, depth + 1, nodes)
                    })
            }
            _ => true,
        }
    }
    if !bounded(value, 0, &mut 0) {
        return Err(Error::Capacity);
    }
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    if bytes.len() > METADATA_LIMIT {
        return Err(Error::Capacity);
    }
    Ok(bytes)
}
fn envelope(bytes: &[u8]) -> Result<Value, Error> {
    if bytes.len() > METADATA_LIMIT {
        return Err(Error::Capacity);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    if canonical(&value)? != bytes
        || value.as_object().is_none_or(|m| m.len() != 2)
        || !value["signed"].is_object()
        || !value["signatures"].is_array()
    {
        return Err(Error::Invalid);
    }
    Ok(value)
}
fn number(value: &Value) -> Result<u64, Error> {
    value.as_u64().filter(|n| *n > 0).ok_or(Error::Invalid)
}
fn text(value: &Value) -> Result<&str, Error> {
    value.as_str().ok_or(Error::Invalid)
}
fn version(value: &Value) -> Result<u64, Error> {
    number(&value["version"])
}
fn kind(value: &Value, role: &str) -> Result<(), Error> {
    if value["_type"] != role || value["spec_version"] != "1.0.37" {
        return Err(Error::Invalid);
    }
    version(value)?;
    expiry(text(&value["expires"])?)?;
    Ok(())
}
/// Strict UTC timestamps. No dependency on a local timezone or wall-clock fallback.
fn expiry(value: &str) -> Result<u64, Error> {
    let b = value.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return Err(Error::Invalid);
    }
    let n = |a: usize, z: usize| -> Result<u64, Error> {
        if !b[a..z].iter().all(u8::is_ascii_digit) {
            return Err(Error::Invalid);
        }
        value[a..z].parse().map_err(|_| Error::Invalid)
    };
    let (year, month, day, hour, minute, second) = (
        n(0, 4)?,
        n(5, 7)?,
        n(8, 10)?,
        n(11, 13)?,
        n(14, 16)?,
        n(17, 19)?,
    );
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(Error::Invalid);
    }
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let months = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day == 0 || day > months[(month - 1) as usize] {
        return Err(Error::Invalid);
    }
    let mut days = 0;
    for y in 1970..year {
        days += if leap(y) { 366 } else { 365 };
    }
    days += months[..(month - 1) as usize].iter().sum::<u64>() + day - 1;
    Ok(days * 86400 + hour * 3600 + minute * 60 + second)
}
fn fresh(value: &Value, now: u64) -> Result<(), Error> {
    if expiry(text(&value["expires"])?)? <= now {
        Err(Error::Expired)
    } else {
        Ok(())
    }
}
fn signatures(envelope: &Value, root: &Value, role: &str) -> Result<(), Error> {
    let keys = root["keys"].as_object().ok_or(Error::Invalid)?;
    let policy = &root["roles"][role];
    let ids = policy["keyids"].as_array().ok_or(Error::Invalid)?;
    let threshold = number(&policy["threshold"])? as usize;
    if keys.len() > MAX_KEYS || ids.is_empty() || ids.len() > MAX_KEYS || threshold > ids.len() {
        return Err(Error::Invalid);
    }
    let signatures = envelope["signatures"].as_array().ok_or(Error::Invalid)?;
    if signatures.len() > MAX_KEYS {
        return Err(Error::Capacity);
    }
    let message = canonical(&envelope["signed"])?;
    let mut accepted = BTreeSet::new();
    for signature in signatures {
        let id = text(&signature["keyid"])?;
        if accepted.contains(id) || !ids.iter().any(|v| v == id) {
            continue;
        }
        let key = keys.get(id).ok_or(Error::Invalid)?;
        if key["keytype"] != "ml-dsa-65"
            || key["scheme"] != "ogen-gen-cypher-7-ml-dsa-65"
            || hex(&sha256(&canonical(key)?)) != id
        {
            return Err(Error::Invalid);
        }
        let public = unhex::<1952>(text(&key["keyval"]["public"])?)?;
        let signed = unhex::<3309>(text(&signature["sig"])?)?;
        if Vault::verify(&public, &message, SIGNING_CONTEXT, &signed)
            .map_err(|_| Error::Signature)?
        {
            accepted.insert(id);
        }
    }
    if accepted.len() < threshold {
        Err(Error::Signature)
    } else {
        Ok(())
    }
}
fn root_policy(root: &Value) -> Result<(), Error> {
    kind(root, "root")?;
    if root["consistent_snapshot"] != true {
        return Err(Error::Invalid);
    }
    let keys = root["keys"].as_object().ok_or(Error::Invalid)?;
    if keys.len() > MAX_KEYS {
        return Err(Error::Capacity);
    }
    let mut groups = Vec::new();
    for role in ["root", "targets", "snapshot", "timestamp"] {
        let policy = &root["roles"][role];
        let ids = policy["keyids"].as_array().ok_or(Error::Invalid)?;
        let threshold = number(&policy["threshold"])?;
        let unique: BTreeSet<_> = ids.iter().map(text).collect::<Result<_, _>>()?;
        if ids.len() != unique.len()
            || ids
                .iter()
                .any(|id| !keys.contains_key(id.as_str().unwrap_or("")))
            || threshold as usize > ids.len()
            || (role == "root" && (threshold != 2 || ids.len() != 3))
        {
            return Err(Error::Invalid);
        }
        groups.push(unique);
    }
    if !groups[0].is_disjoint(&groups[1])
        || !groups[0].is_disjoint(&groups[2])
        || !groups[0].is_disjoint(&groups[3])
        || !groups[1].is_disjoint(&groups[2])
        || !groups[1].is_disjoint(&groups[3])
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub struct TrustedRoot {
    envelope: Value,
}
impl TrustedRoot {
    /// `pinned` must come from provisioning, never from the download being checked.
    pub fn bootstrap(bytes: &[u8], pinned: [u8; 32]) -> Result<Self, Error> {
        if sha256(bytes) != pinned {
            return Err(Error::Signature);
        }
        let value = envelope(bytes)?;
        root_policy(&value["signed"])?;
        signatures(&value, &value["signed"], "root")?;
        Ok(Self { envelope: value })
    }
    pub fn rotate(&mut self, bytes: &[u8], now: u64) -> Result<(), Error> {
        let next = envelope(bytes)?;
        root_policy(&next["signed"])?;
        if Some(version(&next["signed"])?) != version(&self.envelope["signed"])?.checked_add(1) {
            return Err(Error::Rollback);
        }
        signatures(&next, &self.envelope["signed"], "root")?;
        signatures(&next, &next["signed"], "root")?;
        fresh(&next["signed"], now)?;
        self.envelope = next;
        Ok(())
    }
    pub fn version(&self) -> u64 {
        self.envelope["signed"]["version"].as_u64().unwrap_or(0)
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub root: u64,
    pub timestamp: u64,
    pub snapshot: u64,
    pub targets: u64,
    pub observed_time: u64,
    pub timestamp_hash: String,
    pub snapshot_hash: String,
    pub targets_hash: String,
}
/// Private construction: only a verified metadata chain can provide a target.
#[derive(Clone, Debug)]
pub struct Target {
    pub(crate) release: Release,
    pub(crate) length: u64,
    pub(crate) hash: [u8; 32],
    pub(crate) path: String,
}
impl Target {
    pub fn release(&self) -> &Release {
        &self.release
    }
    pub fn length(&self) -> u64 {
        self.length
    }
    pub fn hash(&self) -> [u8; 32] {
        self.hash
    }
    pub fn path(&self) -> &str {
        &self.path
    }
}
fn linked(bytes: &[u8], description: &Value) -> Result<(), Error> {
    if number(&description["length"])? != bytes.len() as u64
        || unhex::<32>(text(&description["hashes"]["sha256"])?)? != sha256(bytes)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
fn rollback(value: &Value, bytes: &[u8], previous: u64, hash: &str) -> Result<(), Error> {
    let current = version(value)?;
    if current < previous || (current == previous && hex(&sha256(bytes)) != hash) {
        Err(Error::Rollback)
    } else {
        Ok(())
    }
}
pub fn verify(
    root: &TrustedRoot,
    timestamp: &[u8],
    snapshot: &[u8],
    targets: &[u8],
    checkpoint: &Checkpoint,
    now: u64,
    target: &str,
) -> Result<(Target, Checkpoint), Error> {
    if now < checkpoint.observed_time || root.version() < checkpoint.root {
        return Err(Error::Rollback);
    }
    let policy = &root.envelope["signed"];
    fresh(policy, now)?;
    let ts = envelope(timestamp)?;
    let sn = envelope(snapshot)?;
    let tg = envelope(targets)?;
    for (value, role) in [(&ts, "timestamp"), (&sn, "snapshot"), (&tg, "targets")] {
        kind(&value["signed"], role)?;
        fresh(&value["signed"], now)?;
        signatures(value, policy, role)?;
    }
    rollback(
        &ts["signed"],
        timestamp,
        checkpoint.timestamp,
        &checkpoint.timestamp_hash,
    )?;
    rollback(
        &sn["signed"],
        snapshot,
        checkpoint.snapshot,
        &checkpoint.snapshot_hash,
    )?;
    rollback(
        &tg["signed"],
        targets,
        checkpoint.targets,
        &checkpoint.targets_hash,
    )?;
    linked(snapshot, &ts["signed"]["meta"]["snapshot.json"])?;
    linked(targets, &sn["signed"]["meta"]["targets.json"])?;
    if version(&sn["signed"])? != number(&ts["signed"]["meta"]["snapshot.json"]["version"])?
        || version(&tg["signed"])? != number(&sn["signed"]["meta"]["targets.json"]["version"])?
        || tg["signed"].get("delegations").is_some()
    {
        return Err(Error::Invalid);
    }
    if target.len() > 128 || !target.split('/').all(crate::identifier) {
        return Err(Error::Invalid);
    }
    let record = &tg["signed"]["targets"][target];
    let length = number(&record["length"])?;
    if length > IMAGE_LIMIT {
        return Err(Error::Capacity);
    }
    let hash = unhex::<32>(text(&record["hashes"]["sha256"])?)?;
    let release: Release =
        serde_json::from_value(record["custom"]["ogen"].clone()).map_err(|_| Error::Invalid)?;
    release.validate()?;
    let next = Checkpoint {
        root: root.version(),
        timestamp: version(&ts["signed"])?,
        snapshot: version(&sn["signed"])?,
        targets: version(&tg["signed"])?,
        observed_time: now,
        timestamp_hash: hex(&sha256(timestamp)),
        snapshot_hash: hex(&sha256(snapshot)),
        targets_hash: hex(&sha256(targets)),
    };
    Ok((
        Target {
            release,
            length,
            hash,
            path: target.to_string(),
        },
        next,
    ))
}
