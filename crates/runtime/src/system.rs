//! Supervisor-owned installation transactions. Opening a vault during setup
//! does not authorize app execution. Durable acknowledgement precedes release.
use super::*;
use gen_system::{
    credential::Method,
    setup::{BootPhase, Projection, Settings},
};

pub(super) fn settings_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.settings.v1"))
}
fn recovery_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.setup-recovery.v1"))
}
fn hints_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.public-hints.v1"))
}
fn graphics_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.graphics.v1"))
}
fn graphics_hint_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.graphics-hint.v1"))
}
fn energy_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.energy.v1"))
}
fn energy_hint_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.energy-hint.v1"))
}
fn attempts_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.attempts.v1"))
}
pub(super) fn read_hints<D: BlockDevice>(store: &mut ObjectStore<D>) -> Settings {
    let mut settings = store
        .read(hints_id())
        .ok()
        .and_then(|o| Settings::decode(&o.bytes).ok())
        .unwrap_or_default();
    if let Ok(object) = store.read(graphics_hint_id())
        && let Some(mode) = gen_system::graphics::Mode::decode_record(&object.bytes)
    {
        settings.graphics = mode;
    }
    if let Ok(object) = store.read(energy_hint_id())
        && let Some(enabled) = gen_system::energy::decode_record(&object.bytes)
    {
        settings.energy_saver = enabled;
    }
    settings
}
fn encoded(settings: Settings, complete: bool) -> [u8; 65] {
    let mut out = [0; 65];
    out[..64].copy_from_slice(&settings.encode_legacy());
    out[64] = u8::from(complete);
    out
}
pub(super) fn persist_settings<D: BlockDevice>(
    tx: &mut gen_storage::Transaction<'_, D>,
    vault: &LocalVault,
    settings: Settings,
    complete: bool,
) -> Result<(), AppError> {
    let id = settings_id();
    let cipher = vault.encrypt_record(None, &id.0, tx.revision(), &encoded(settings, complete))?;
    tx.put(id, &cipher).map_err(storage)?;
    tx.put(hints_id(), &settings.encode_legacy())
        .map_err(storage)?;
    let id = graphics_id();
    let bytes = settings.graphics.encode_record();
    let cipher = vault.encrypt_record(None, &id.0, tx.revision(), &bytes)?;
    tx.put(id, &cipher).map_err(storage)?;
    tx.put(graphics_hint_id(), &bytes).map_err(storage)?;
    let id = energy_id();
    let bytes = gen_system::energy::encode_record(settings.energy_saver);
    let cipher = vault.encrypt_record(None, &id.0, tx.revision(), &bytes)?;
    tx.put(id, &cipher).map_err(storage)?;
    tx.put(energy_hint_id(), &bytes).map_err(storage)
}
impl<D: BlockDevice> Runtime<D> {
    pub fn projection(&self) -> Projection {
        Projection {
            cloud_available: false,
            retry_after_seconds: self.retry_at.saturating_sub(self.last_time).min(64) as u8,
            session: self.session,
            settings: self.settings,
            method: self.header.as_ref().map_or(Method::Pattern, |h| h.method),
            phase: if !self.provisioned() {
                BootPhase::FirstRun
            } else if !self.unlocked() {
                BootPhase::Locked
            } else if !self.setup_complete {
                BootPhase::Resume
            } else {
                BootPhase::Ready
            },
        }
    }
    pub fn setup_complete(&self) -> bool {
        self.setup_complete
    }
    pub fn system_settings(&self) -> Settings {
        self.settings
    }
    pub fn provision_device(
        &mut self,
        manager: &mut ApplicationManager,
        method: Method,
        secret: &mut [u8],
        settings: Settings,
        now: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            self.clock(now)?;
            if self.header.is_some() || self.store.keys().next().is_some() {
                return Err(AppError::Busy);
            }
            let (vault, header, recovery) = LocalVault::create_with_method(method, secret)?;
            self.checkpoint()?;
            let mut staged = Box::new(manager.clone());
            staged
                .trusted_policy_mut()
                .set_locked(true, now)
                .map_err(|_| AppError::Denied)?;
            let mut tx = self.store.begin(32768).map_err(storage)?;
            tx.put(boot_id(), &header.encode()).map_err(storage)?;
            persist_index(&mut tx, &vault, &staged, &self.publishers)?;
            persist_settings(&mut tx, &vault, settings, false)?;
            let id = recovery_id();
            let cipher =
                vault.encrypt_record(None, &id.0, tx.revision(), &recovery.display_code()[..])?;
            tx.put(id, &cipher).map_err(storage)?;
            tx.commit().map_err(storage)?;
            self.header = Some(header);
            self.vault = Some(vault);
            self.settings = settings;
            self.setup_complete = false;
            *manager = *staged;
            Ok(())
        })();
        secret.zeroize();
        result
    }
    pub fn pending_recovery(&mut self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        self.key()?;
        if self.setup_complete {
            return Err(AppError::Denied);
        }
        let id = recovery_id();
        let object = self.store.read(id).map_err(storage)?;
        self.key()?
            .decrypt_record(None, &id.0, object.revision, &object.bytes)
    }
    pub fn complete_setup(
        &mut self,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        if self.setup_complete {
            return Err(AppError::Busy);
        }
        self.key()?;
        let mut tx = self.store.begin(4096).map_err(storage)?;
        persist_settings(
            &mut tx,
            self.vault.as_ref().ok_or(AppError::Locked)?,
            self.settings,
            true,
        )?;
        tx.remove(recovery_id());
        tx.commit().map_err(storage)?;
        self.checkpoint()?;
        manager
            .trusted_policy_mut()
            .set_locked(false, now)
            .map_err(|_| AppError::Denied)?;
        self.setup_complete = true;
        Ok(())
    }
    pub fn save_system_settings(&mut self, settings: Settings) -> Result<(), AppError> {
        self.key()?;
        if !self.setup_complete {
            return Err(AppError::Denied);
        }
        let mut tx = self.store.begin(4096).map_err(storage)?;
        persist_settings(
            &mut tx,
            self.vault.as_ref().ok_or(AppError::Locked)?,
            settings,
            true,
        )?;
        tx.commit().map_err(storage)?;
        self.settings = settings;
        Ok(())
    }
    pub(super) fn restore_system(
        &mut self,
        vault: &LocalVault,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<(), AppError> {
        let id = settings_id();
        if self.store.contains(id) {
            let object = self.store.read(id).map_err(storage)?;
            let bytes = vault.decrypt_record(None, &id.0, object.revision, &object.bytes)?;
            if bytes.len() != 65 || bytes[64] > 1 {
                return Err(AppError::Storage);
            }
            self.settings = Settings::decode(&bytes[..64]).map_err(|_| AppError::Storage)?;
            if self.store.contains(graphics_id()) {
                let id = graphics_id();
                let object = self.store.read(id).map_err(storage)?;
                let bytes = vault.decrypt_record(None, &id.0, object.revision, &object.bytes)?;
                self.settings.graphics =
                    gen_system::graphics::Mode::decode_record(&bytes).ok_or(AppError::Storage)?;
            }
            self.setup_complete = bytes[64] == 1;
            if self.store.contains(energy_id()) {
                let id = energy_id();
                let object = self.store.read(id).map_err(storage)?;
                let bytes = vault.decrypt_record(None, &id.0, object.revision, &object.bytes)?;
                self.settings.energy_saver =
                    gen_system::energy::decode_record(&bytes).ok_or(AppError::Storage)?;
            }
        } else {
            if self
                .header
                .as_ref()
                .is_some_and(VaultHeader::requires_system_settings)
            {
                return Err(AppError::Storage);
            }
            self.setup_complete = true;
        }
        if self.setup_complete == self.store.contains(recovery_id()) {
            return Err(AppError::Storage);
        }
        if !self.setup_complete {
            manager
                .trusted_policy_mut()
                .set_locked(true, now)
                .map_err(|_| AppError::Denied)?;
        }
        self.restore_account(vault)?;
        self.clear_attempts()?;
        Ok(())
    }
    pub(super) fn persist_attempt(&mut self) -> Result<(), AppError> {
        let mut tx = self.store.begin(1024).map_err(storage)?;
        tx.put(attempts_id(), &[1, self.failures])
            .map_err(storage)?;
        tx.commit().map_err(storage)
    }
    pub(super) fn load_attempts(&mut self) -> Result<(), AppError> {
        if self.store.contains(attempts_id()) {
            let bytes = self.store.read(attempts_id()).map_err(storage)?.bytes;
            if bytes.len() != 2 || bytes[0] != 1 {
                return Err(AppError::Storage);
            }
            self.failures = bytes[1];
            self.retry_at = 1u64 << self.failures.min(6);
        }
        Ok(())
    }
    pub(super) fn clear_attempts(&mut self) -> Result<(), AppError> {
        if self.store.contains(attempts_id()) {
            let mut tx = self.store.begin(512).map_err(storage)?;
            tx.remove(attempts_id());
            tx.commit().map_err(storage)?;
        }
        Ok(())
    }
    pub fn change_credential(
        &mut self,
        method: Method,
        current: &mut [u8],
        next: &mut [u8],
        now: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            self.clock(now)?;
            if now < self.retry_at {
                return Err(AppError::Busy);
            }
            self.key()?;
            let header = self.header.as_ref().ok_or(AppError::Locked)?;
            let mut verified = match LocalVault::unlock(header, current) {
                Ok(v) => v,
                Err(error) => {
                    self.failed_unlock(now)?;
                    return Err(error);
                }
            };
            let next_header = verified.change_credential(header, next, method)?;
            self.checkpoint()?;
            let mut tx = self.store.begin(4096).map_err(storage)?;
            tx.put(boot_id(), &next_header.encode()).map_err(storage)?;
            // Keep the authenticated configuration and credential envelope in
            // the same durable generation, including tool-provisioned vaults.
            persist_settings(&mut tx, &verified, self.settings, self.setup_complete)?;
            tx.remove(attempts_id());
            tx.commit().map_err(storage)?;
            self.header = Some(next_header);
            self.failures = 0;
            self.retry_at = 0;
            Ok(())
        })();
        current.zeroize();
        next.zeroize();
        result
    }
    pub fn recover_credential(
        &mut self,
        manager: &mut ApplicationManager,
        code: &mut [u8],
        method: Method,
        secret: &mut [u8],
        now: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            self.clock(now)?;
            if now < self.retry_at || self.unlocked() {
                return Err(AppError::Busy);
            }
            let recovery = RecoveryKey::parse(code)?;
            let header = self.header.as_ref().ok_or(AppError::NotFound)?;
            let mut vault = match LocalVault::recover(header, &recovery) {
                Ok(v) => v,
                Err(e) => {
                    self.failed_unlock(now)?;
                    return Err(e);
                }
            };
            let next = vault.change_credential(header, secret, method)?;
            self.restore(manager, vault, now)?;
            let mut tx = self.store.begin(4096).map_err(storage)?;
            tx.put(boot_id(), &next.encode()).map_err(storage)?;
            persist_settings(
                &mut tx,
                self.vault.as_ref().ok_or(AppError::Locked)?,
                self.settings,
                self.setup_complete,
            )?;
            tx.commit().map_err(storage)?;
            self.header = Some(next);
            Ok(())
        })();
        code.zeroize();
        secret.zeroize();
        if result.is_err() {
            let _ = self.lock(manager, now);
        }
        result
    }
}
