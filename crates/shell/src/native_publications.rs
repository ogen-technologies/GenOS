//! GDS/2 publications: typed manifest field, per-field consent, app identity and
//! version binding. Accessible only to the owner's local widget compositor.
use crate::Shell;
use gen_app_contract::{AppError, AppId, AppInstanceId, Resource, ValueKind};
use gen_desktop::data::{DataError, Field, Kind, Text, Value};
const CAPACITY: usize = 128;
#[derive(Clone, Copy)]
struct Entry {
    owner: AppId,
    artifact: [u8; 32],
    field: u8,
    value: Value,
    published: u64,
    expires: u64,
}
#[derive(Clone)]
pub(super) struct Publications {
    entries: [Option<Entry>; CAPACITY],
    revision: u64,
}
impl Publications {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
            revision: 0,
        }
    }
    pub fn clear(&mut self, owner: Option<AppId>) {
        for entry in &mut self.entries {
            if entry
                .as_ref()
                .is_some_and(|e| owner.is_none_or(|id| e.owner == id))
            {
                if let Some(value) = entry.as_mut() {
                    value.value.clear();
                }
                *entry = None;
            }
        }
        self.revision = self.revision.saturating_add(1);
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
impl Shell {
    pub fn declared_fields(&self) -> impl Iterator<Item = Field> + '_ {
        self.applications.records().flat_map(|r| {
            r.manifest
                .fields
                .iter()
                .enumerate()
                .filter_map(move |(i, f)| {
                    f.map(|f| {
                        Field::Application(
                            r.id,
                            i as u8,
                            match f.kind {
                                ValueKind::Text => Kind::Text,
                                ValueKind::Integer => Kind::Number,
                                ValueKind::Boolean => Kind::Flag,
                            },
                        )
                    })
                })
        })
    }
    pub fn field_name(&self, field: Field) -> &str {
        match field {
            Field::Application(id, index, _) => self
                .applications
                .get(id)
                .and_then(|r| r.manifest.fields.get(index as usize))
                .and_then(Option::as_ref)
                .map_or("Donnée supprimée", |f| f.label.as_str()),
            _ => field.name(),
        }
    }
    pub fn field_owner_name(&self, field: Field) -> &str {
        match field {
            Field::Application(id, _, _) => self
                .applications
                .get(id)
                .map_or("Application supprimée", |r| r.manifest.name.as_str()),
            _ => field.owner().map_or("Système", |s| {
                self.applications
                    .by_subject(s)
                    .map_or("Application", |r| r.manifest.name.as_str())
            }),
        }
    }
    pub fn clear_publications(&mut self, owner: AppId) {
        self.native_publications.clear(Some(owner));
    }
    pub fn clear_native_publications(&mut self) {
        self.native_publications.clear(None);
    }
    pub fn publish_native(
        &mut self,
        caller: AppInstanceId,
        bytes: &[u8],
        now: u64,
    ) -> Result<(), AppError> {
        if bytes.len() < 8 || bytes.len() > 88 || &bytes[..4] != b"GDS\x02" {
            return Err(AppError::Invalid);
        }
        let index = bytes[4] as usize;
        let record = self.applications.validate_instance(caller)?.clone();
        let declaration = record
            .manifest
            .fields
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(AppError::Invalid)?;
        if record.field_grants & (1 << index) == 0 {
            return Err(AppError::Denied);
        }
        let size = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        if size != bytes.len() - 8 || bytes[5] != declaration.kind as u8 {
            return Err(AppError::Invalid);
        }
        let data = &bytes[8..];
        let value = match declaration.kind {
            ValueKind::Text => Value::Text(
                Text::new(core::str::from_utf8(data).map_err(|_| AppError::Invalid)?)
                    .map_err(|_| AppError::Invalid)?,
            ),
            ValueKind::Integer => Value::Number(i64::from_le_bytes(
                data.try_into().map_err(|_| AppError::Invalid)?,
            )),
            ValueKind::Boolean => {
                if !matches!(data, [0] | [1]) {
                    return Err(AppError::Invalid);
                }
                Value::Flag(data == [1])
            }
        };
        let expires = now
            .checked_add(declaration.ttl_seconds as u64)
            .ok_or(AppError::Invalid)?;
        let slot = self
            .native_publications
            .entries
            .iter()
            .position(|e| e.is_some_and(|e| e.owner == record.id && e.field == index as u8))
            .or_else(|| {
                self.native_publications
                    .entries
                    .iter()
                    .position(|e| e.is_none_or(|e| now >= e.expires))
            })
            .ok_or(AppError::Capacity)?;
        let policy = self.applications.trusted_policy_mut();
        let lease = policy
            .open(caller.subject, Resource::DataShare, now)
            .map_err(|_| AppError::Denied)?;
        policy
            .authorize_widget_publication(caller.subject, &lease, now)
            .map_err(|_| AppError::Denied)?;
        if let Some(entry) = self.native_publications.entries[slot].as_mut() {
            entry.value.clear();
        }
        self.native_publications.entries[slot] = Some(Entry {
            owner: record.id,
            artifact: record.artifact,
            field: index as u8,
            value,
            published: now,
            expires,
        });
        self.native_publications.revision = self.native_publications.revision.saturating_add(1);
        Ok(())
    }
    pub(super) fn native_value(
        &self,
        id: AppId,
        index: u8,
        kind: Kind,
        now: u64,
    ) -> Result<Value, DataError> {
        if self.applications.policy().locked() {
            return Err(DataError::Locked);
        }
        let record = self.applications.get(id).ok_or(DataError::Missing)?;
        let declared = record
            .manifest
            .fields
            .get(index as usize)
            .and_then(Option::as_ref)
            .ok_or(DataError::Missing)?;
        if match declared.kind {
            ValueKind::Text => Kind::Text,
            ValueKind::Integer => Kind::Number,
            ValueKind::Boolean => Kind::Flag,
        } != kind
        {
            return Err(DataError::Invalid);
        }
        if record.field_grants & (1 << index) == 0
            || self
                .applications
                .policy()
                .blocked_reason(
                    record.subject.ok_or(DataError::Missing)?,
                    Resource::DataShare,
                    now,
                )
                .is_some()
        {
            return Err(DataError::NotShared);
        }
        let entry = self
            .native_publications
            .entries
            .iter()
            .flatten()
            .find(|e| e.owner == id && e.field == index && e.artifact == record.artifact)
            .ok_or(DataError::Missing)?;
        if now < entry.published {
            return Err(DataError::ClockRollback);
        }
        if now >= entry.expires {
            return Err(DataError::Expired);
        }
        Ok(entry.value)
    }
}
