//! Bounded, session-only storage for embedded apps on a device without a vault.
//! Never used as a fallback for a locked, failed or corrupt persistent store.
use crate::{PRIVATE_BYTES, PRIVATE_SLOTS};
use alloc::vec::Vec;
use gen_app_contract::{AppError, AppId, AppInstanceId};
use gen_apps::ApplicationManager;
use zeroize::Zeroizing;

const OBJECTS: usize = 12;
struct Entry {
    owner: AppId,
    slot: u32,
    bytes: Zeroizing<Vec<u8>>,
}
#[derive(Default)]
pub struct VolatileStorage {
    entries: Vec<Entry>,
}
impl VolatileStorage {
    /// Trusted hub only, for an explicitly diskless session. A persistent
    /// runtime failure must never enter this path. Guest favorites are read-only.
    pub fn communication(
        &self,
        manager: &ApplicationManager,
        command: gen_app_contract::communication::Command,
    ) -> Result<gen_app_contract::communication::Projection, AppError> {
        use gen_app_contract::{
            Resource,
            communication::{Command, PreparedContact, Projection},
            local_data::Record,
        };
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        if matches!(command, Command::Favorite { .. }) {
            return Err(AppError::AccountRequired);
        }
        let record = |owner, kind| {
            self.entries
                .iter()
                .find(|e| e.owner == owner && e.slot == 0)
                .map_or_else(|| Ok(Record::empty()), |e| Record::decode(kind, &e.bytes))
        };
        let mut out = Projection::EMPTY;
        if !manager.policy().killed(Resource::Contacts) {
            let contacts = record(AppId::Contacts, 4)?;
            if let Command::PrepareContact { id, target } = command {
                out.prepared = Some(PreparedContact::from_record(&contacts, id, target)?);
            }
            out.contacts_from(&contacts);
        } else if matches!(command, Command::PrepareContact { .. }) {
            return Err(AppError::Denied);
        } else {
            out.contacts_error = Some(AppError::Denied);
        }
        let messages = record(AppId::Messages, 5)?;
        out.recipient = messages.draft[0];
        out.draft = messages.draft[1];
        out.dial = record(AppId::Phone, 3)?.draft[1];
        out.available = true;
        Ok(out)
    }
    fn owner(
        manager: &ApplicationManager,
        instance: AppInstanceId,
        slot: u32,
    ) -> Result<AppId, AppError> {
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let record = manager.validate_instance(instance)?;
        if !record.builtin || record.id.subject() != Some(instance.subject) {
            return Err(AppError::Denied);
        }
        if slot >= PRIVATE_SLOTS {
            return Err(AppError::Invalid);
        }
        Ok(record.id)
    }
    pub fn read_private(
        &self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        slot: u32,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let owner = Self::owner(manager, instance, slot)?;
        self.entries
            .iter()
            .find(|e| e.owner == owner && e.slot == slot)
            .map(|e| Zeroizing::new(e.bytes.to_vec()))
            .ok_or(AppError::NotFound)
    }
    pub fn write_private(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        slot: u32,
        bytes: &[u8],
    ) -> Result<(), AppError> {
        let owner = Self::owner(manager, instance, slot)?;
        if bytes.len() > PRIVATE_BYTES {
            return Err(AppError::Capacity);
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.owner == owner && e.slot == slot)
        {
            entry.bytes = Zeroizing::new(bytes.to_vec());
        } else {
            if self.entries.len() >= OBJECTS {
                return Err(AppError::Capacity);
            }
            self.entries.push(Entry {
                owner,
                slot,
                bytes: Zeroizing::new(bytes.to_vec()),
            });
        }
        Ok(())
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
