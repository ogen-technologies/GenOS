//! Assistant intent is authenticated private configuration, never microphone
//! authority or evidence that an inference executor exists.
use super::*;
use gen_system::assistant::Preferences;
mod journal;
mod scoped;
pub use journal::{Mutation, MutationOutcome, MutationTicket};
pub(crate) use scoped::Binding;
pub use scoped::{ToolAuthority, ToolContext};

fn preferences_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.assistant-preferences.v1"))
}
impl<D: BlockDevice> Runtime<D> {
    pub fn assistant_preferences_persistent(&self) -> bool {
        self.unlocked() && self.setup_complete && !self.temporary_data()
    }
    pub fn assistant_preferences(&mut self) -> Result<Preferences, AppError> {
        self.key()?;
        if !self.setup_complete || self.temporary_data() {
            return Err(AppError::Denied);
        }
        let id = preferences_id();
        if !self.store.contains(id) {
            return Ok(Preferences::default());
        }
        let record = self.store.read(id).map_err(storage)?;
        let clear = self
            .key()?
            .decrypt_record(None, &id.0, record.revision, &record.bytes)?;
        Preferences::decode(&clear).map_err(|_| AppError::Storage)
    }
    pub fn save_assistant_preferences(&mut self, preferences: Preferences) -> Result<(), AppError> {
        self.key()?;
        if !self.setup_complete || self.temporary_data() {
            return Err(AppError::Denied);
        }
        let id = preferences_id();
        let mut transaction = self.store.begin(512).map_err(storage)?;
        let cipher = self
            .vault
            .as_ref()
            .ok_or(AppError::Locked)?
            .encrypt_record(None, &id.0, transaction.revision(), &preferences.encode())?;
        transaction.put(id, &cipher).map_err(storage)?;
        transaction.commit().map_err(storage)?;
        self.checkpoint()
    }
}
