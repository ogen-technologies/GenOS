//! Privileged application composition. Hardware, transport, apps and UI depend on
//! contracts; none can acquire this supervisor through the untrusted application ABI.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod actions;
pub mod assistant;
pub mod authoring;
pub mod authorization;
pub mod blob_store;
pub mod cloud;
mod communication;
pub mod communication_store;
pub mod connectivity_profiles;
mod conversation_index;
pub mod filesystem;
pub use conversation_index::CommunicationWork;
pub mod delivery_store;
mod executable;
mod execution_target;
pub mod message_assembly;
pub mod mms_store;
pub mod mms_transport;
pub mod notifications;
mod private_collection;
pub mod radio_preferences;
pub mod telephony;
pub mod wap_push_store;
pub use executable::ExecutableReceipt;
pub use execution_target::ExecutionTarget;
pub mod dispatch;
mod persistence;
pub mod presentation;
pub mod project_credentials;
pub mod project_data;
mod session;
mod system;
pub mod volatile;
use alloc::{boxed::Box, vec::Vec};
use gen_app_contract::*;
use gen_apps::ApplicationManager;
pub use gen_apps::Lifecycle;
use gen_crypto::{LocalVault, RecoveryKey, VaultHeader};
use gen_hal::services::BlockDevice;
use gen_package::VerifiedPackage;
use gen_storage::{ObjectStore, StoreError};
use persistence::*;
pub use persistence::{PUBLISHER_CAPACITY, Publisher};
use zeroize::{Zeroize, Zeroizing};

pub const PRIVATE_SLOTS: u32 = 32;
pub const PRIVATE_BYTES: usize = 4096;
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallReview {
    pub id: AppId,
    pub manifest: AppManifest,
    pub publisher: [u8; 32],
    pub artifact: [u8; 32],
    pub trusted: bool,
    pub previous_version: Option<u64>,
    pub additional_permissions: Permissions,
    pub registry_revision: u64,
}
pub struct Runtime<D: BlockDevice> {
    actions: actions::Broker,
    telephony: telephony::Requests,
    shared_document: Option<filesystem::Document>,
    notification_requests: notifications::requests::Requests,
    push_receiver: Option<notifications::push::Receiver>,
    conversations: Option<Box<conversation_index::Index>>,
    assembled_sms: Option<Box<message_assembly::Cache>>,
    delivery: Option<Box<delivery_store::Cache>>,
    settings: gen_system::setup::Settings,
    setup_complete: bool,
    session: gen_system::account::Session,
    accounts: Vec<gen_system::account::AccountId>,
    guest: session::GuestRecords,
    store: ObjectStore<D>,
    vault: Option<LocalVault>,
    header: Option<VaultHeader>,
    publishers: [Option<Publisher>; PUBLISHER_CAPACITY],
    failures: u8,
    retry_at: u64,
    last_time: u64,
    emergency_pending: bool,
    operation_probe: Option<fn() -> bool>,
    execution_session: u64,
    execution_target: ExecutionTarget,
}
fn storage(error: StoreError) -> AppError {
    match error {
        StoreError::Capacity => AppError::Capacity,
        StoreError::NotFound => AppError::NotFound,
        StoreError::Busy => AppError::Busy,
        _ => AppError::Storage,
    }
}
impl<D: BlockDevice> Runtime<D> {
    pub fn mount(device: D) -> Result<Self, AppError> {
        Self::mount_for(device, ExecutionTarget::LEGACY)
    }
    pub fn mount_for(device: D, target: ExecutionTarget) -> Result<Self, AppError> {
        let target = target.validate()?;
        Self::from_store(ObjectStore::mount(device).map_err(storage)?, target)
    }
    /// Explicit user provisioning of a blank device only.
    pub fn format(device: D) -> Result<Self, AppError> {
        Self::format_for(device, ExecutionTarget::LEGACY)
    }
    pub fn format_for(device: D, target: ExecutionTarget) -> Result<Self, AppError> {
        let target = target.validate()?;
        Self::from_store(ObjectStore::format(device).map_err(storage)?, target)
    }
    fn from_store(mut store: ObjectStore<D>, target: ExecutionTarget) -> Result<Self, AppError> {
        let header = if store.contains(boot_id()) {
            Some(VaultHeader::decode(
                &store.read(boot_id()).map_err(storage)?.bytes,
            )?)
        } else {
            None
        };
        if header.is_some() != store.contains(index_id())
            || (header.is_none() && store.keys().next().is_some())
        {
            // An incomplete/foreign registry is not a fresh installation.
            // Only an empty formatted directory may resume provisioning.
            return Err(AppError::Storage);
        }
        let mut runtime = Self {
            actions: actions::Broker::default(),
            telephony: telephony::Requests::default(),
            shared_document: None,
            notification_requests: Default::default(),
            push_receiver: None,
            conversations: None,
            assembled_sms: None,
            delivery: None,
            settings: system::read_hints(&mut store),
            setup_complete: header.is_some() && !store.contains(system::settings_id()),
            session: gen_system::account::Session::Guest,
            accounts: Vec::new(),
            guest: session::GuestRecords::default(),
            store,
            header,
            vault: None,
            publishers: [None; PUBLISHER_CAPACITY],
            failures: 0,
            retry_at: 0,
            last_time: 0,
            emergency_pending: false,
            operation_probe: None,
            execution_session: executable::next_session()?,
            execution_target: target,
        };
        runtime.load_attempts()?;
        Ok(runtime)
    }
    /// Trusted scheduler cancellation boundary; never set by applications.
    pub fn set_operation_probe(&mut self, probe: fn() -> bool) {
        self.operation_probe = Some(probe);
    }
    fn checkpoint(&self) -> Result<(), AppError> {
        if self.operation_probe.is_some_and(|probe| !probe()) {
            Err(AppError::StaleInstance)
        } else {
            Ok(())
        }
    }
    pub fn into_device(self) -> D {
        self.store.into_device()
    }
    pub const fn execution_target(&self) -> ExecutionTarget {
        self.execution_target
    }
    pub fn provisioned(&self) -> bool {
        self.header.is_some()
    }
    pub fn unlocked(&self) -> bool {
        self.vault.is_some()
    }
    /// Supervisor-only preferences; never reachable through the application ABI.
    pub fn read_preferences(&mut self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        self.key()?;
        let id = preferences_id();
        let object = self.store.read(id).map_err(storage)?;
        self.key()?
            .decrypt_record(None, &id.0, object.revision, &object.bytes)
    }
    pub fn write_preferences(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.write_preferences_with_accessibility(
            bytes,
            self.settings.reduced_motion,
            self.settings.high_contrast,
        )
    }
    /// The composition layer decodes desktop preferences; this layer owns their
    /// atomic commit with the canonical encrypted system accessibility settings.
    pub fn write_preferences_with_accessibility(
        &mut self,
        bytes: &[u8],
        reduced_motion: bool,
        high_contrast: bool,
    ) -> Result<(), AppError> {
        self.checkpoint()?;
        if !self.setup_complete {
            return Err(AppError::Locked);
        }
        let settings = gen_system::setup::Settings {
            reduced_motion,
            high_contrast,
            ..self.settings
        };
        if bytes.len() > gen_app_contract::DESKTOP_PREFERENCES_MAX_BYTES {
            return Err(AppError::Capacity);
        }
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let id = preferences_id();
        let mut tx = self
            .store
            .begin(gen_app_contract::DESKTOP_PREFERENCES_MAX_BYTES + 4096)
            .map_err(storage)?;
        let encrypted = vault.encrypt_record(None, &id.0, tx.revision(), bytes)?;
        tx.put(id, &encrypted).map_err(storage)?;
        system::persist_settings(&mut tx, vault, settings, true)?;
        tx.commit().map_err(storage)?;
        self.settings = settings;
        Ok(())
    }
    pub fn publishers(&self) -> impl Iterator<Item = &Publisher> {
        self.publishers.iter().flatten()
    }
    /// A storage fault or trust failure revokes all in-memory communication
    /// authority, including the write-only receiver retained by a normal lock.
    /// This performs no I/O; the supervisor separately clears private pixels
    /// and stops application execution before accepting more input.
    pub(crate) fn invalidate_private_state(&mut self) {
        self.actions.clear();
        self.telephony.clear();
        self.shared_document = None;
        self.notification_requests.clear();
        self.push_receiver = None;
        self.conversations = None;
        self.assembled_sms = None;
        self.delivery = None;
        self.vault = None;
        self.publishers.fill(None);
    }
    pub fn publisher_trusted(&self, fingerprint: [u8; 32]) -> bool {
        self.unlocked() && self.publishers().any(|p| p.fingerprint == fingerprint)
    }
    fn clock(&mut self, now: u64) -> Result<(), AppError> {
        self.checkpoint()?;
        if now < self.last_time {
            self.invalidate_private_state();
            return Err(AppError::Locked);
        }
        self.last_time = now;
        Ok(())
    }
    fn key(&self) -> Result<&LocalVault, AppError> {
        self.checkpoint()?;
        self.vault.as_ref().ok_or(AppError::Locked)
    }
    pub fn provision(
        &mut self,
        manager: &mut ApplicationManager,
        password: &mut [u8],
        now: u64,
    ) -> Result<RecoveryKey, AppError> {
        let result = (|| {
            self.clock(now)?;
            if self.header.is_some() || self.store.keys().next().is_some() {
                return Err(AppError::Busy);
            }
            let (vault, header, recovery) = LocalVault::create(password)?;
            let mut staged = Box::new(manager.clone());
            staged
                .trusted_policy_mut()
                .set_locked(false, now)
                .map_err(|_| AppError::Denied)?;
            let mut tx = self.store.begin(32768).map_err(storage)?;
            tx.put(boot_id(), &header.encode()).map_err(storage)?;
            persist_index(&mut tx, &vault, &staged, &self.publishers)?;
            system::persist_settings(&mut tx, &vault, self.settings, true)?;
            tx.commit().map_err(storage)?;
            self.execution_session = executable::next_session()?;
            self.header = Some(header);
            self.vault = Some(vault);
            self.setup_complete = true;
            *manager = *staged;
            Ok(recovery)
        })();
        password.zeroize();
        result
    }
    /// Lock tears down all in-memory keys. The caller also stops app execution
    /// and clears rendered private scenes before accepting another input event.
    pub fn lock(&mut self, manager: &mut ApplicationManager, now: u64) -> Result<(), AppError> {
        self.actions.clear();
        self.telephony.clear_private();
        self.shared_document = None;
        self.notification_requests.clear();
        self.conversations = None;
        self.assembled_sms = None;
        self.delivery = None;
        self.vault = None;
        self.publishers.fill(None);
        manager
            .trusted_policy_mut()
            .set_locked(true, now)
            .map_err(|_| AppError::Denied)?;
        for id in manager
            .records()
            .filter_map(|r| {
                r.subject.map(|s| AppInstanceId {
                    subject: s,
                    generation: r.instance_generation,
                })
            })
            .collect::<Vec<_>>()
        {
            let _ = manager.stop(id, false, now);
        }
        self.clock(now)
    }
    /// Close all application access and erase keys even if storage fails.
    /// Success is the required durability barrier before reset/power removal.
    pub fn prepare_power(
        &mut self,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<(), AppError> {
        let locked = self.lock(manager, now);
        self.end_guest_session();
        let synchronized = self.store.synchronize().map_err(storage);
        locked.and(synchronized)
    }
    /// Restrictions take effect even when durable storage fails. If already
    /// locked, defer the encrypted commit until the next successful unlock.
    pub fn emergency_stop(
        &mut self,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<(), AppError> {
        self.emergency_pending = true;
        let restricted = manager
            .trusted_policy_mut()
            .emergency_stop(now)
            .map_err(|_| AppError::Denied);
        let ids = manager
            .records()
            .filter(|r| !r.builtin)
            .map(|r| r.id)
            .collect::<Vec<_>>();
        for id in ids {
            let _ = manager.revoke_field_consents(id);
        }
        let persisted = (|| {
            restricted?;
            if let Some(vault) = self.vault.as_ref() {
                let mut tx = self.store.begin(128 * 1024).map_err(storage)?;
                persist_index(&mut tx, vault, manager, &self.publishers)?;
                for record in manager.records().filter(|r| !r.builtin) {
                    persist_record(&mut tx, vault, manager, record.id)?;
                }
                tx.commit().map_err(storage)?;
                self.emergency_pending = false;
            }
            Ok(())
        })();
        let locked = self.lock(manager, now);
        persisted.and(locked)
    }
    pub fn unlock(
        &mut self,
        manager: &mut ApplicationManager,
        password: &mut [u8],
        now: u64,
    ) -> Result<(), AppError> {
        let result = (|| {
            self.clock(now)?;
            if now < self.retry_at {
                return Err(AppError::Busy);
            }
            if self.unlocked() {
                return Err(AppError::Busy);
            }
            let vault =
                LocalVault::unlock(self.header.as_ref().ok_or(AppError::NotFound)?, password);
            self.checkpoint()?;
            match vault {
                Ok(vault) => self.restore(manager, vault, now),
                Err(error) => {
                    self.failed_unlock(now)?;
                    Err(error)
                }
            }
        })();
        password.zeroize();
        result
    }
    fn failed_unlock(&mut self, now: u64) -> Result<(), AppError> {
        self.failures = self.failures.saturating_add(1);
        self.retry_at = now.saturating_add(1u64 << self.failures.min(6));
        self.persist_attempt()
    }
    pub fn recover(
        &mut self,
        manager: &mut ApplicationManager,
        code: &mut [u8],
        password: &mut [u8],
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
            let next = vault.change_password(header, password)?;
            // Validate the complete registry before changing the durable unlock material.
            self.restore(manager, vault, now)?;
            let result = (|| {
                let mut tx = self.store.begin(512).map_err(storage)?;
                tx.put(boot_id(), &next.encode()).map_err(storage)?;
                tx.commit().map_err(storage)
            })();
            if let Err(error) = result {
                let _ = self.lock(manager, now);
                return Err(error);
            }
            self.header = Some(next);
            Ok(())
        })();
        code.zeroize();
        password.zeroize();
        result
    }
    fn restore(
        &mut self,
        manager: &mut ApplicationManager,
        mut vault: LocalVault,
        now: u64,
    ) -> Result<(), AppError> {
        let object = self.store.read(index_id()).map_err(storage)?;
        let clear = vault.decrypt_record(None, &index_id().0, object.revision, &object.bytes)?;
        let Index {
            ids,
            publishers,
            builtin_rules,
            kills,
        } = decode_index(&clear)?;
        let mut staged = Box::new(manager.clone());
        staged
            .trusted_policy_mut()
            .set_locked(true, now)
            .map_err(|_| AppError::Denied)?;
        for (i, subject) in Subject::BUILTIN.into_iter().enumerate() {
            for (j, resource) in Resource::ALL.into_iter().enumerate() {
                staged
                    .trusted_policy_mut()
                    .set_rule(subject, resource, Rule::new(builtin_rules[i][j], None), now)
                    .map_err(|_| AppError::Denied)?;
            }
        }
        for resource in Resource::ALL {
            staged
                .trusted_policy_mut()
                .set_kill(resource, kills & (1 << resource.index()) != 0, now)
                .map_err(|_| AppError::Denied)?;
        }
        // A live registry may not silently gain or lose entries during unlock.
        if staged.records().any(|r| !r.builtin && !ids.contains(&r.id)) {
            return Err(AppError::Storage);
        }
        for id in ids {
            let object = self.store.read(record_id(id)).map_err(storage)?;
            let clear =
                vault.decrypt_record(None, &record_id(id).0, object.revision, &object.bytes)?;
            let record = decode_record(&clear)?;
            if gen_package::application_id(record.publisher, record.manifest.bundle.as_str()) != id
            {
                return Err(AppError::Authentication);
            }
            let subject = if let Some(existing) = staged.get(id) {
                if existing.artifact != record.artifact
                    || existing.manifest != record.manifest
                    || existing.publisher != record.publisher
                {
                    return Err(AppError::Storage);
                }
                existing.subject.ok_or(AppError::Invalid)?
            } else {
                staged.restore_verified(
                    id,
                    record.publisher,
                    record.manifest.clone(),
                    record.artifact,
                    now,
                )?
            };
            for (i, resource) in Resource::ALL.iter().enumerate() {
                staged
                    .trusted_policy_mut()
                    .set_rule(subject, *resource, Rule::new(record.rules[i], None), now)
                    .map_err(|_| AppError::Denied)?;
            }
            let wrapped = self.store.read(key_id(id)).map_err(storage)?;
            vault.load_application_key(id, &wrapped.bytes)?;
            for i in 0..FIELD_CAPACITY {
                if record.manifest.fields[i].is_some() {
                    staged.set_field_consent(id, i, record.field_grants & (1 << i) != 0)?;
                }
            }
        }
        if self.emergency_pending {
            staged
                .trusted_policy_mut()
                .emergency_stop(now)
                .map_err(|_| AppError::Denied)?;
            let ids = staged
                .records()
                .filter(|r| !r.builtin)
                .map(|r| r.id)
                .collect::<Vec<_>>();
            for id in ids {
                staged.revoke_field_consents(id)?;
            }
            let mut tx = self.store.begin(128 * 1024).map_err(storage)?;
            persist_index(&mut tx, &vault, &staged, &publishers)?;
            for record in staged.records().filter(|r| !r.builtin) {
                persist_record(&mut tx, &vault, &staged, record.id)?;
            }
            tx.commit().map_err(storage)?;
            self.emergency_pending = false;
        }
        self.restore_system(&vault, &mut staged, now)?;
        self.restore_action_grants(&vault)?;
        // Publish an unlocked policy only after its complete authenticated
        // restoration. The public lock cover remains valid during this work;
        // lease generations still change for every restored rule.
        if self.setup_complete {
            staged
                .trusted_policy_mut()
                .set_locked(false, now)
                .map_err(|_| AppError::Denied)?;
        }
        self.execution_session = executable::next_session()?;
        self.vault = Some(vault);
        self.publishers = publishers;
        self.failures = 0;
        self.retry_at = 0;
        *manager = *staged;
        Ok(())
    }
    pub fn review(
        &mut self,
        manager: &ApplicationManager,
        bytes: &[u8],
    ) -> Result<InstallReview, AppError> {
        self.key()?;
        let package = VerifiedPackage::verify(bytes)?;
        self.review_verified(manager, &package)
    }
    fn review_verified(
        &mut self,
        manager: &ApplicationManager,
        package: &VerifiedPackage<'_>,
    ) -> Result<InstallReview, AppError> {
        if !self.execution_target.accepts(package.manifest()) {
            return Err(AppError::Unsupported);
        }
        if package.manifest().bundle.as_str().starts_with("os.") {
            return Err(AppError::Denied);
        }
        let previous = manager.get(package.id());
        if previous.is_some_and(|r| r.manifest.version >= package.manifest().version) {
            return Err(AppError::Downgrade);
        }
        let old = previous.map_or(0, |r| r.manifest.permissions.bits());
        let retained = if previous.is_none() {
            self.retained_review(
                package.id(),
                package.manifest(),
                package.publisher(),
                package.artifact(),
            )?
        } else {
            None
        };
        Ok(InstallReview {
            id: package.id(),
            manifest: package.manifest().clone(),
            publisher: package.publisher(),
            artifact: package.artifact(),
            trusted: self.publisher_trusted(package.publisher()),
            previous_version: previous.map(|r| r.manifest.version).or(retained),
            additional_permissions: Permissions::from_bits(
                package.manifest().permissions.bits() & !old,
            )
            .ok_or(AppError::Invalid)?,
            registry_revision: manager.revision(),
        })
    }
    /// Trusted Settings action. Signature validity alone never calls this method.
    pub fn approve_publisher(
        &mut self,
        manager: &ApplicationManager,
        publisher: Publisher,
    ) -> Result<(), AppError> {
        self.key()?;
        if self.publisher_trusted(publisher.fingerprint) {
            return Ok(());
        }
        let mut next = self.publishers;
        let index = next
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        next[index] = Some(publisher);
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin(32768).map_err(storage)?;
        persist_index(&mut tx, vault, manager, &next)?;
        tx.commit().map_err(storage)?;
        self.publishers = next;
        Ok(())
    }
    pub fn revoke_publisher(
        &mut self,
        manager: &mut ApplicationManager,
        fingerprint: [u8; 32],
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        self.key()?;
        let mut next = self.publishers;
        for item in &mut next {
            if item.is_some_and(|p| p.fingerprint == fingerprint) {
                *item = None;
            }
        }
        let mut staged = Box::new(manager.clone());
        let affected = staged
            .records()
            .filter(|r| r.publisher == fingerprint)
            .filter_map(|r| r.subject)
            .collect::<Vec<_>>();
        for subject in affected {
            for resource in Resource::ALL {
                staged
                    .trusted_policy_mut()
                    .set_rule(subject, resource, Rule::DENY, now)
                    .map_err(|_| AppError::Denied)?;
            }
            if let Some(record) = staged.by_subject(subject) {
                let instance = AppInstanceId {
                    subject,
                    generation: record.instance_generation,
                };
                let _ = staged.stop(instance, true, now);
            }
            if let Some(id) = staged.by_subject(subject).map(|r| r.id) {
                staged.revoke_field_consents(id)?;
            }
        }
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin(32768).map_err(storage)?;
        persist_index(&mut tx, vault, &staged, &next)?;
        for record in staged.records().filter(|r| r.publisher == fingerprint) {
            persist_record(&mut tx, vault, &staged, record.id)?;
        }
        tx.commit().map_err(storage)?;
        self.publishers = next;
        *manager = *staged;
        Ok(())
    }
    pub fn install(
        &mut self,
        manager: &mut ApplicationManager,
        bytes: &[u8],
        approved: &InstallReview,
        now: u64,
    ) -> Result<AppId, AppError> {
        self.clock(now)?;
        self.key()?;
        let package = VerifiedPackage::verify(bytes)?;
        let review = self.review_verified(manager, &package)?;
        self.checkpoint()?;
        if review != *approved {
            return Err(AppError::StaleInstance);
        }
        if !review.trusted {
            return Err(AppError::UntrustedPublisher);
        }
        if manager
            .get(review.id)
            .is_some_and(|r| r.manifest.data_schema != review.manifest.data_schema)
        {
            return Err(AppError::Unsupported);
        }
        let mut staged = Box::new(manager.clone());
        staged.activate_verified(
            review.id,
            review.publisher,
            review.manifest.clone(),
            review.artifact,
            now,
        )?;
        let is_new = manager.get(review.id).is_none();
        // Reuse the verified package from review; do not run an extra signature
        // verification to locate the signed Program's connection declarations.
        let program = if review.manifest.abi == PROJECT_ABI_VERSION {
            Some(
                gen_studio::compile::Program::decode(package.program().ok_or(AppError::Invalid)?)
                    .map_err(|error| {
                    if error == gen_studio::Error::Capacity {
                        AppError::Capacity
                    } else {
                        AppError::Invalid
                    }
                })?,
            )
        } else {
            None
        };
        let credential_prunes = self.prepare_installed_credential_prune(
            review.id,
            program.as_ref().map(|program| program.project()),
        )?;
        let reinstallation = self.prepare_project_reinstallation(&review, is_new)?;
        let (restored_key, retention_index) = (reinstallation.key, reinstallation.index);
        let probe = self.operation_probe;
        let check = || {
            if probe.is_some_and(|f| !f()) {
                Err(AppError::StaleInstance)
            } else {
                Ok(())
            }
        };
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let wrapped = if is_new {
            Some(if let Some(key) = restored_key {
                key
            } else {
                Zeroizing::new(vault.create_application_key(review.id)?)
            })
        } else {
            None
        };
        let result = (|| {
            check()?;
            let credential_budget = credential_prunes
                .len()
                .checked_mul(vault.record_ciphertext_limit()?)
                .ok_or(AppError::Capacity)?;
            let reserve = bytes
                .len()
                .checked_add(65536)
                .and_then(|n| n.checked_add(credential_budget))
                .ok_or(AppError::Capacity)?;
            let mut tx = self.store.begin(reserve).map_err(storage)?;
            tx.put(package_id(review.id), bytes).map_err(storage)?;
            if let Some(wrapped) = &wrapped {
                tx.put(key_id(review.id), wrapped).map_err(storage)?;
            }
            if let Some(index) = &retention_index {
                let id = project_data::retained_index_id();
                let encrypted =
                    Zeroizing::new(vault.encrypt_record(None, &id.0, tx.revision(), index)?);
                tx.put(id, &encrypted).map_err(storage)?;
            }
            for prune in &credential_prunes {
                check()?;
                let encrypted = Zeroizing::new(vault.encrypt_scoped(
                    &prune.scope,
                    &prune.root.0,
                    tx.revision(),
                    &prune.clear,
                )?);
                tx.put(prune.root, &encrypted).map_err(storage)?;
                for object in &prune.remove {
                    tx.remove(*object);
                }
            }
            persist_record(&mut tx, vault, &staged, review.id)?;
            persist_index(&mut tx, vault, &staged, &self.publishers)?;
            check()?;
            tx.commit().map_err(storage)
        })();
        if let Err(error) = result {
            if is_new {
                vault.forget_application(review.id);
            }
            if matches!(error, AppError::Storage | AppError::Authentication) {
                self.invalidate_private_state();
            }
            return Err(error);
        }
        *manager = *staged;
        Ok(review.id)
    }
    pub fn uninstall(
        &mut self,
        manager: &mut ApplicationManager,
        id: AppId,
        now: u64,
    ) -> Result<(), AppError> {
        if manager
            .get(id)
            .is_some_and(|r| r.manifest.abi == PROJECT_ABI_VERSION)
        {
            return self.uninstall_project(manager, id, false, now);
        }
        self.clock(now)?;
        self.key()?;
        let mut staged = Box::new(manager.clone());
        staged.uninstall(id, now)?;
        let scoped_objects = self.scoped_objects_for(id);
        let notifications = self.prepare_notification_retirement(id)?;
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin(32768).map_err(storage)?;
        for object in [package_id(id), record_id(id), key_id(id)] {
            tx.remove(object);
        }
        for slot in 0..PRIVATE_SLOTS {
            tx.remove(private_id(id, slot));
        }
        for object in scoped_objects {
            tx.remove(object);
        }
        if let Some((object, cipher)) = notifications.as_ref() {
            tx.put(*object, cipher).map_err(storage)?;
        }
        persist_index(&mut tx, vault, &staged, &self.publishers)?;
        tx.commit().map_err(storage)?;
        vault.forget_application(id);
        self.purge_guest_app(id);
        *manager = *staged;
        Ok(())
    }
    pub fn set_permission(
        &mut self,
        manager: &mut ApplicationManager,
        id: AppId,
        resource: Resource,
        rule: Rule,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        self.key()?;
        let mut staged = Box::new(manager.clone());
        let record = staged.get(id).ok_or(AppError::NotFound)?.clone();
        let subject = record.subject.ok_or(AppError::Unsupported)?;
        staged
            .trusted_policy_mut()
            .set_rule(subject, resource, rule, now)
            .map_err(|_| AppError::Denied)?;
        {
            let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
            let mut tx = self.store.begin(32768).map_err(storage)?;
            if record.builtin {
                persist_index(&mut tx, vault, &staged, &self.publishers)?;
            } else {
                persist_record(&mut tx, vault, &staged, id)?;
            }
            tx.commit().map_err(storage)?;
        }
        *manager = *staged;
        Ok(())
    }
    pub fn load_executable(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
    ) -> Result<Vec<u8>, AppError> {
        self.read_image(manager, id).map(|(_, bytes, _)| bytes)
    }
    fn read_image(
        &mut self,
        manager: &ApplicationManager,
        id: AppId,
    ) -> Result<(u64, Vec<u8>, gen_app_contract::vector::Assets), AppError> {
        self.key()?;
        let record = manager.get(id).ok_or(AppError::NotFound)?;
        if !self.publisher_trusted(record.publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        let object = self.store.read(package_id(id)).map_err(storage)?;
        let verified = VerifiedPackage::verify(&object.bytes)?;
        if !self.execution_target.accepts(verified.manifest()) {
            return Err(AppError::Unsupported);
        }
        if verified.id() != id
            || verified.artifact() != record.artifact
            || verified.publisher() != record.publisher
            || *verified.manifest() != record.manifest
        {
            return Err(AppError::Authentication);
        }
        // Verification may have been preempted by a restrictive UI intent.
        self.key()?;
        Ok((
            object.revision,
            verified.elf().to_vec(),
            verified.resources().load()?,
        ))
    }
    pub fn set_field_consent(
        &mut self,
        manager: &mut ApplicationManager,
        id: AppId,
        field: usize,
        enabled: bool,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        self.key()?;
        let mut staged = Box::new(manager.clone());
        staged.set_field_consent(id, field, enabled)?;
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin(16384).map_err(storage)?;
        persist_record(&mut tx, vault, &staged, id)?;
        tx.commit().map_err(storage)?;
        *manager = *staged;
        Ok(())
    }
    pub fn set_kill(
        &mut self,
        manager: &mut ApplicationManager,
        resource: Resource,
        enabled: bool,
        now: u64,
    ) -> Result<(), AppError> {
        self.clock(now)?;
        if enabled && matches!(resource, Resource::MessagesRead | Resource::Cellular) {
            self.conversations = None;
            self.assembled_sms = None;
            self.delivery = None;
        }
        self.key()?;
        let mut staged = Box::new(manager.clone());
        staged
            .trusted_policy_mut()
            .set_kill(resource, enabled, now)
            .map_err(|_| AppError::Denied)?;
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let mut tx = self.store.begin(32768).map_err(storage)?;
        persist_index(&mut tx, vault, &staged, &self.publishers)?;
        tx.commit().map_err(storage)?;
        *manager = *staged;
        Ok(())
    }
    fn caller(
        &self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
    ) -> Result<AppId, AppError> {
        self.key()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let record = manager.validate_instance(instance)?;
        if !record.builtin && !self.publisher_trusted(record.publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        Ok(record.id)
    }
    pub fn write_private(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        slot: u32,
        plaintext: &[u8],
    ) -> Result<(), AppError> {
        let owner = self.caller(manager, instance)?;
        self.write_owned(owner, slot, plaintext)
    }
    fn write_owned(&mut self, owner: AppId, slot: u32, plaintext: &[u8]) -> Result<(), AppError> {
        if slot >= PRIVATE_SLOTS || plaintext.len() > PRIVATE_BYTES {
            return Err(AppError::Capacity);
        }
        let (scope, id) = self.private_scope(owner, slot)?;
        let temporary = self.temporary_data();
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        if temporary {
            return self.guest.write(vault, scope, id, plaintext);
        }
        let mut tx = self.store.begin(PRIVATE_BYTES + 2048).map_err(storage)?;
        let cipher = vault.encrypt_scoped(&scope, &id.0, tx.revision(), plaintext)?;
        tx.put(id, &cipher).map_err(storage)?;
        tx.commit().map_err(storage)
    }
    pub fn read_private(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        slot: u32,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let owner = self.caller(manager, instance)?;
        self.read_owned(owner, slot)
    }
    fn read_owned(&mut self, owner: AppId, slot: u32) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if slot >= PRIVATE_SLOTS {
            return Err(AppError::Invalid);
        }
        let (scope, id) = self.private_scope(owner, slot)?;
        if self.temporary_data() {
            return self
                .guest
                .read(self.vault.as_mut().ok_or(AppError::Locked)?, scope, id);
        }
        let object = self.store.read(id).map_err(storage)?;
        self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
            &scope,
            &id.0,
            object.revision,
            &object.bytes,
        )
    }
}
