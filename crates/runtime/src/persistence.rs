use crate::storage;
use alloc::vec::Vec;
use gen_app_contract::*;
use gen_apps::ApplicationManager;
use gen_crypto::{LocalVault, digest};
use gen_hal::services::BlockDevice;
use gen_storage::{ObjectId, Transaction};
use zeroize::Zeroizing;
pub const PUBLISHER_CAPACITY: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Publisher {
    pub fingerprint: [u8; 32],
    pub label: Text<64>,
}
fn object(purpose: &[u8], owner: &[u8]) -> ObjectId {
    let mut data = Vec::new();
    data.extend_from_slice(b"ogen.object.v1\0");
    data.extend_from_slice(purpose);
    data.push(0);
    data.extend_from_slice(owner);
    ObjectId(digest(&data))
}
pub fn boot_id() -> ObjectId {
    object(b"boot", &[])
}
pub fn index_id() -> ObjectId {
    object(b"registry", &[])
}
pub fn preferences_id() -> ObjectId {
    object(b"desktop-preferences", &[])
}
pub fn record_id(id: AppId) -> ObjectId {
    object(b"manifest", &id.0)
}
pub fn package_id(id: AppId) -> ObjectId {
    object(b"executable", &id.0)
}
pub fn key_id(id: AppId) -> ObjectId {
    object(b"wrapped-key", &id.0)
}
pub fn private_id(id: AppId, slot: u32) -> ObjectId {
    let mut owner = [0; 36];
    owner[..32].copy_from_slice(&id.0);
    owner[32..].copy_from_slice(&slot.to_le_bytes());
    object(b"private", &owner)
}
fn persistent_mode(rule: Rule) -> u8 {
    if rule.expires_at.is_some() {
        return 0;
    }
    match rule.mode {
        Mode::Always => 3,
        Mode::Foreground => 2,
        _ => 0,
    }
}
fn mode(byte: u8) -> Result<Mode, AppError> {
    match byte {
        0 => Ok(Mode::Deny),
        2 => Ok(Mode::Foreground),
        3 => Ok(Mode::Always),
        _ => Err(AppError::Invalid),
    }
}
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    fn take(&mut self, size: usize) -> Result<&'a [u8], AppError> {
        let end = self.at.checked_add(size).ok_or(AppError::Invalid)?;
        let bytes = self.data.get(self.at..end).ok_or(AppError::Invalid)?;
        self.at = end;
        Ok(bytes)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    fn done(self) -> Result<(), AppError> {
        if self.at == self.data.len() {
            Ok(())
        } else {
            Err(AppError::Invalid)
        }
    }
}
pub struct Index {
    pub ids: Vec<AppId>,
    pub publishers: [Option<Publisher>; PUBLISHER_CAPACITY],
    pub builtin_rules: [[Mode; RESOURCE_COUNT]; Subject::BUILTIN.len()],
    pub kills: u32,
}
pub fn persist_index<D: BlockDevice>(
    tx: &mut Transaction<'_, D>,
    vault: &LocalVault,
    manager: &ApplicationManager,
    publishers: &[Option<Publisher>; PUBLISHER_CAPACITY],
) -> Result<(), AppError> {
    let mut clear = Zeroizing::new(Vec::new());
    clear.extend_from_slice(b"OGIX\x03");
    clear.push(RESOURCE_COUNT as u8);
    clear.push(Subject::BUILTIN.len() as u8);
    clear.push(manager.records().filter(|r| !r.builtin).count() as u8);
    for record in manager.records().filter(|r| !r.builtin) {
        clear.extend_from_slice(&record.id.0);
    }
    clear.push(publishers.iter().flatten().count() as u8);
    for publisher in publishers.iter().flatten() {
        clear.extend_from_slice(&publisher.fingerprint);
        clear.push(publisher.label.as_str().len() as u8);
        clear.extend_from_slice(publisher.label.as_str().as_bytes());
    }
    for subject in Subject::BUILTIN {
        for resource in Resource::ALL {
            clear.push(persistent_mode(manager.policy().rule(subject, resource)));
        }
    }
    let mut kills = 0u32;
    for resource in Resource::ALL {
        if manager.policy().killed(resource) {
            kills |= 1 << resource.index();
        }
    }
    clear.extend_from_slice(&kills.to_le_bytes());
    let encrypted = vault.encrypt_record(None, &index_id().0, tx.revision(), &clear)?;
    tx.put(index_id(), &encrypted).map_err(storage)
}
pub fn decode_index(bytes: &[u8]) -> Result<Index, AppError> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"OGIX" {
        return Err(AppError::Invalid);
    }
    let (columns, rows) = match r.byte()? {
        1 => (LEGACY_RESOURCE_COUNT, Subject::ALL.len()),
        2 => (LEGACY_RESOURCE_COUNT, Subject::BUILTIN.len()),
        3 => {
            let columns = r.byte()? as usize;
            let rows = r.byte()? as usize;
            if !(LEGACY_RESOURCE_COUNT..=RESOURCE_COUNT).contains(&columns)
                || !(Subject::ALL.len()..=Subject::BUILTIN.len()).contains(&rows)
            {
                return Err(AppError::Invalid);
            }
            (columns, rows)
        }
        _ => return Err(AppError::Invalid),
    };
    let count = r.byte()? as usize;
    if count > APP_CAPACITY - AppId::ALL.len() {
        return Err(AppError::Capacity);
    }
    let mut ids = Vec::new();
    for _ in 0..count {
        let id = AppId(r.array()?);
        if id.reserved() || ids.contains(&id) {
            return Err(AppError::Invalid);
        }
        ids.push(id);
    }
    let count = r.byte()? as usize;
    if count > PUBLISHER_CAPACITY {
        return Err(AppError::Capacity);
    }
    let mut publishers: [Option<Publisher>; PUBLISHER_CAPACITY] = [None; PUBLISHER_CAPACITY];
    for i in 0..count {
        let fingerprint = r.array()?;
        let len = r.byte()? as usize;
        let label = Text::new(core::str::from_utf8(r.take(len)?).map_err(|_| AppError::Invalid)?)?;
        if publishers[..i]
            .iter()
            .flatten()
            .any(|p| p.fingerprint == fingerprint)
        {
            return Err(AppError::Invalid);
        }
        publishers[i] = Some(Publisher { fingerprint, label });
    }
    let mut builtin_rules = [[Mode::Deny; RESOURCE_COUNT]; Subject::BUILTIN.len()];
    for row in &mut builtin_rules[..rows] {
        for m in &mut row[..columns] {
            *m = mode(r.byte()?)?;
        }
    }
    let kills = u32::from_le_bytes(r.array()?);
    Permissions::from_bits(kills).ok_or(AppError::Invalid)?;
    if kills >> columns != 0 {
        return Err(AppError::Invalid);
    }
    r.done()?;
    Ok(Index {
        ids,
        publishers,
        builtin_rules,
        kills,
    })
}
pub struct StoredRecord {
    pub publisher: [u8; 32],
    pub artifact: [u8; 32],
    pub manifest: AppManifest,
    pub rules: [Mode; RESOURCE_COUNT],
    pub field_grants: u8,
}
pub fn persist_record<D: BlockDevice>(
    tx: &mut Transaction<'_, D>,
    vault: &LocalVault,
    manager: &ApplicationManager,
    id: AppId,
) -> Result<(), AppError> {
    let record = manager.get(id).ok_or(AppError::NotFound)?;
    let subject = record.subject.ok_or(AppError::Invalid)?;
    let manifest = gen_package::encode_manifest(&record.manifest)?;
    let mut clear = Zeroizing::new(Vec::new());
    clear.extend_from_slice(b"OGAR\x03");
    clear.push(RESOURCE_COUNT as u8);
    clear.extend_from_slice(&record.publisher);
    clear.extend_from_slice(&record.artifact);
    clear.extend_from_slice(&(manifest.len() as u16).to_le_bytes());
    clear.extend_from_slice(&manifest);
    for resource in Resource::ALL {
        clear.push(persistent_mode(manager.policy().rule(subject, resource)));
    }
    clear.push(record.field_grants);
    let encrypted = vault.encrypt_record(None, &record_id(id).0, tx.revision(), &clear)?;
    tx.put(record_id(id), &encrypted).map_err(storage)
}
pub fn decode_record(bytes: &[u8]) -> Result<StoredRecord, AppError> {
    let mut r = Reader::new(bytes);
    if r.take(4)? != b"OGAR" {
        return Err(AppError::Invalid);
    }
    let version = r.byte()?;
    if !(1..=3).contains(&version) {
        return Err(AppError::Invalid);
    }
    let columns = if version == 3 {
        let count = r.byte()? as usize;
        if !(LEGACY_RESOURCE_COUNT..=RESOURCE_COUNT).contains(&count) {
            return Err(AppError::Invalid);
        }
        count
    } else {
        LEGACY_RESOURCE_COUNT
    };
    let publisher = r.array()?;
    let artifact = r.array()?;
    let length = u16::from_le_bytes(r.array()?) as usize;
    let manifest = gen_package::decode_manifest(r.take(length)?)?;
    let mut rules = [Mode::Deny; RESOURCE_COUNT];
    for rule in &mut rules[..columns] {
        *rule = mode(r.byte()?)?;
    }
    let field_grants = if version >= 2 { r.byte()? } else { 0 };
    r.done()?;
    if manifest
        .fields
        .iter()
        .enumerate()
        .any(|(i, field)| field.is_none() && field_grants & (1 << i) != 0)
    {
        return Err(AppError::Invalid);
    }
    Ok(StoredRecord {
        publisher,
        artifact,
        manifest,
        rules,
        field_grants,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_registry_migrates_without_granting_new_builtin_permissions() {
        let mut bytes = Vec::from(&b"OGIX\x01\x00\x00"[..]);
        bytes.extend_from_slice(&[0; 3 * LEGACY_RESOURCE_COUNT]);
        bytes[7] = 3;
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let index = decode_index(&bytes).unwrap();
        assert_eq!(index.builtin_rules[0][0], Mode::Always);
        assert!(index.builtin_rules.iter().all(|row| {
            row[LEGACY_RESOURCE_COUNT..]
                .iter()
                .all(|rule| *rule == Mode::Deny)
        }));
        assert!(
            index.builtin_rules[3..]
                .iter()
                .flatten()
                .all(|r| *r == Mode::Deny)
        );
        bytes[4] = 2;
        assert!(
            decode_index(&bytes).is_err(),
            "truncated v2 must not look like v1"
        );
    }

    #[test]
    fn v2_permissions_keep_their_positions_and_deny_telephony_additions() {
        let mut bytes = Vec::from(&b"OGIX\x02\x00\x00"[..]);
        bytes.extend_from_slice(&[3; 6 * LEGACY_RESOURCE_COUNT]);
        bytes.extend_from_slice(&(1u32 << Resource::Internet.index()).to_le_bytes());
        let index = decode_index(&bytes).unwrap();
        for row in index.builtin_rules {
            assert!(
                row[..LEGACY_RESOURCE_COUNT]
                    .iter()
                    .all(|r| *r == Mode::Always)
            );
            assert!(
                row[LEGACY_RESOURCE_COUNT..]
                    .iter()
                    .all(|r| *r == Mode::Deny)
            );
        }
        let n = bytes.len();
        bytes[n - 4..].copy_from_slice(&(1u32 << Resource::Calls.index()).to_le_bytes());
        assert!(
            decode_index(&bytes).is_err(),
            "legacy format cannot assert a new resource"
        );
    }

    #[test]
    fn v3_is_self_describing_and_rejects_unknown_columns_or_trailing_data() {
        let mut bytes = Vec::from(&b"OGIX\x03"[..]);
        bytes.extend_from_slice(&[RESOURCE_COUNT as u8, Subject::BUILTIN.len() as u8, 0, 0]);
        bytes.extend_from_slice(&[0; Subject::BUILTIN.len() * RESOURCE_COUNT]);
        bytes[9 + Subject::Phone.index() * RESOURCE_COUNT + Resource::Calls.index()] = 2;
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let index = decode_index(&bytes).unwrap();
        assert_eq!(
            index.builtin_rules[Subject::Phone.index()][Resource::Calls.index()],
            Mode::Foreground
        );
        bytes.push(0);
        assert!(decode_index(&bytes).is_err());
        bytes.pop();
        bytes[5] = 32;
        assert!(decode_index(&bytes).is_err());
    }
}
