//! Trusted application registry and lifecycle. It contains no board or UI code.
#![no_std]
#![forbid(unsafe_code)]
pub use gen_app_contract;
use gen_app_contract::*;
use gen_policy::{Policy, Reason};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationKind {
    Native,
    System,
    Unavailable,
}
/// Provenance is assigned by the registry, never by an installable manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplicationOrigin {
    System,
    Bundled,
    Installed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    Stopped,
    /// Resident invocation without a window. Never listed among recent tasks.
    Background,
    Foreground,
    Suspended,
    Faulted,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppRecord {
    pub id: AppId,
    pub manifest: AppManifest,
    pub subject: Option<Subject>,
    pub kind: ApplicationKind,
    pub builtin: bool,
    pub publisher: [u8; 32],
    pub artifact: [u8; 32],
    pub lifecycle: Lifecycle,
    pub instance_generation: u64,
    pub field_grants: u8,
}
impl AppRecord {
    pub fn origin(&self) -> ApplicationOrigin {
        if self.kind == ApplicationKind::System {
            ApplicationOrigin::System
        } else if self.builtin {
            ApplicationOrigin::Bundled
        } else {
            ApplicationOrigin::Installed
        }
    }
    pub fn running(&self) -> bool {
        matches!(self.lifecycle, Lifecycle::Foreground | Lifecycle::Suspended)
    }
    pub fn available(&self) -> bool {
        self.kind != ApplicationKind::Unavailable && self.id != AppId::Assistant
    }
}

#[derive(Clone)]
pub struct ApplicationManager {
    records: [Option<AppRecord>; APP_CAPACITY],
    policy: Policy,
    revision: u64,
}
impl Default for ApplicationManager {
    fn default() -> Self {
        Self::new()
    }
}
impl ApplicationManager {
    pub fn new() -> Self {
        let mut manager = Self {
            records: [const { None }; APP_CAPACITY],
            policy: Policy::new(),
            revision: 0,
        };
        for (i, id) in AppId::ALL.iter().copied().enumerate() {
            let kind = if id == AppId::Settings {
                ApplicationKind::System
            } else if id.ready() {
                ApplicationKind::Native
            } else {
                ApplicationKind::Unavailable
            };
            manager.records[i] = Some(AppRecord {
                id,
                subject: id.subject(),
                kind,
                builtin: true,
                publisher: [0; 32],
                artifact: [0; 32],
                lifecycle: Lifecycle::Stopped,
                instance_generation: 0,
                field_grants: 0,
                manifest: AppManifest {
                    target: Some(ExecutableTarget {
                        architecture: if cfg!(target_arch = "x86_64") {
                            ExecutableArchitecture::X86_64
                        } else {
                            ExecutableArchitecture::Aarch64
                        },
                        surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
                        viewport: ViewportConstraints {
                            min_width: 320,
                            min_height: 160,
                            max_width: 1600,
                            max_height: 1200,
                        },
                        required_inputs: 0,
                    }),
                    bundle: Text::literal(match id {
                        AppId::Settings => "os.settings",
                        AppId::Atlas => "os.atlas",
                        AppId::Camera => "os.camera",
                        AppId::Notes => "os.notes",
                        AppId::Phone => "os.phone",
                        AppId::Contacts => "os.contacts",
                        _ => "os.messages",
                    }),
                    name: Text::literal(id.name()),
                    description: Text::literal(id.description()),
                    version: 1,
                    abi: ABI_VERSION,
                    permissions: id
                        .subject()
                        .map_or(Permissions::NONE, Subject::builtin_permissions),
                    data_schema: 1,
                    icon_color: id.builtin_icon_color().unwrap_or(0x85cbb5),
                    fields: [None; FIELD_CAPACITY],
                    integration: None,
                },
            });
        }
        manager
    }
    pub const fn policy(&self) -> &Policy {
        &self.policy
    }
    /// Optional bundled service, admitted after legacy/installed principals are
    /// restored. A full registry keeps all existing apps and reports Capacity.
    pub fn admit_studio(&mut self, now: u64) -> Result<Subject, AppError> {
        self.admit_optional_builtin(
            AppId::Studio,
            Permissions::NONE
                .with(Resource::Internet)
                .with(Resource::Notifications),
            now,
        )
    }
    /// A non-visual principal. Admission is not microphone/context consent.
    pub fn admit_assistant(&mut self, now: u64) -> Result<Subject, AppError> {
        self.admit_optional_builtin(
            AppId::Assistant,
            Permissions::NONE
                .with(Resource::DataShare)
                .with(Resource::Microphone)
                .with(Resource::Notifications),
            now,
        )
    }
    fn admit_optional_builtin(
        &mut self,
        id: AppId,
        permissions: Permissions,
        now: u64,
    ) -> Result<Subject, AppError> {
        if let Some(subject) = self.get(id).and_then(|r| r.subject) {
            return Ok(subject);
        }
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let index = self
            .records
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        let mut manifest = self
            .get(AppId::Settings)
            .ok_or(AppError::Invalid)?
            .manifest
            .clone();
        manifest.bundle = Text::literal(if id == AppId::Studio {
            "os.studio"
        } else {
            "os.assistant"
        });
        manifest.name = Text::literal(id.name());
        manifest.description = Text::literal(id.description());
        manifest.permissions = permissions;
        if id == AppId::Studio {
            // The supervised editor publishes segmented scenes and raw Canvas
            // gestures; its contract is ABI6 even though it has no external ELF.
            manifest.abi = gen_app_contract::PROJECT_ABI_VERSION;
        }
        if id == AppId::Studio
            && let Some(target) = &mut manifest.target
        {
            target.viewport.min_width = 320;
            target.viewport.min_height = 320;
        }
        let subject = self
            .policy
            .register(manifest.permissions, now)
            .map_err(|_| AppError::Capacity)?;
        self.records[index] = Some(AppRecord {
            id,
            manifest,
            subject: Some(subject),
            kind: ApplicationKind::Native,
            builtin: true,
            publisher: [0; 32],
            artifact: [0; 32],
            lifecycle: Lifecycle::Stopped,
            instance_generation: 0,
            field_grants: 0,
        });
        self.changed()?;
        Ok(subject)
    }
    /// Only trusted composition code holds mutable manager access.
    pub fn trusted_policy_mut(&mut self) -> &mut Policy {
        &mut self.policy
    }
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub fn records(&self) -> impl Iterator<Item = &AppRecord> {
        self.records.iter().flatten()
    }
    pub fn len(&self) -> usize {
        self.records().count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn get(&self, id: AppId) -> Option<&AppRecord> {
        self.records().find(|r| r.id == id)
    }
    pub fn at(&self, index: usize) -> Option<&AppRecord> {
        self.records().nth(index)
    }
    pub fn by_subject(&self, subject: Subject) -> Option<&AppRecord> {
        self.records().find(|r| r.subject == Some(subject))
    }
    fn index(&self, id: AppId) -> Result<usize, AppError> {
        self.records
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.id == id))
            .ok_or(AppError::NotFound)
    }
    fn changed(&mut self) -> Result<(), AppError> {
        self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        Ok(())
    }
    /// The installer calls this only after signature/trust/storage validation.
    /// Keeping this separate allows transactional adapters to stage before activation.
    pub fn activate_verified(
        &mut self,
        id: AppId,
        publisher: [u8; 32],
        manifest: AppManifest,
        artifact: [u8; 32],
        now: u64,
    ) -> Result<Subject, AppError> {
        manifest.validate()?;
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        if self.policy.locked() {
            return Err(AppError::Locked);
        }
        if id.reserved() || manifest.bundle.as_str().starts_with("os.") {
            return Err(AppError::Denied);
        }
        if let Ok(index) = self.index(id) {
            let previous = self.records[index].clone().ok_or(AppError::NotFound)?;
            if previous.builtin
                || previous.publisher != publisher
                || previous.manifest.bundle != manifest.bundle
            {
                return Err(AppError::Denied);
            }
            if manifest.version <= previous.manifest.version {
                return Err(AppError::Downgrade);
            }
            let subject = previous.subject.ok_or(AppError::Invalid)?;
            let instance_generation = previous
                .instance_generation
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            self.policy
                .update_declarations(subject, manifest.permissions, now)
                .map_err(policy_error)?;
            self.changed()?;
            let mut field_grants = 0;
            for i in 0..FIELD_CAPACITY {
                if manifest.fields[i].is_some() && manifest.fields[i] == previous.manifest.fields[i]
                {
                    field_grants |= previous.field_grants & (1 << i);
                }
            }
            self.records[index] = Some(AppRecord {
                manifest,
                artifact,
                lifecycle: Lifecycle::Stopped,
                instance_generation,
                field_grants,
                ..previous
            });
            return Ok(subject);
        }
        self.insert_verified(id, publisher, manifest, artifact, now)
    }

    /// Restore an absent registry entry from authenticated storage on a staged,
    /// locked manager. The runtime verifies the record and its derived AppId.
    /// This neither updates an existing package nor grants rights or execution;
    /// normal installation still requires `activate_verified` and an unlock.
    pub fn restore_verified(
        &mut self,
        id: AppId,
        publisher: [u8; 32],
        manifest: AppManifest,
        artifact: [u8; 32],
        now: u64,
    ) -> Result<Subject, AppError> {
        manifest.validate()?;
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        if !self.policy.locked()
            || self.get(id).is_some()
            || id.reserved()
            || manifest.bundle.as_str().starts_with("os.")
        {
            return Err(AppError::Denied);
        }
        self.insert_verified(id, publisher, manifest, artifact, now)
    }

    fn insert_verified(
        &mut self,
        id: AppId,
        publisher: [u8; 32],
        manifest: AppManifest,
        artifact: [u8; 32],
        now: u64,
    ) -> Result<Subject, AppError> {
        let index = self
            .records
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        let subject = self
            .policy
            .register(manifest.permissions, now)
            .map_err(policy_error)?;
        self.changed()?;
        self.records[index] = Some(AppRecord {
            id,
            manifest,
            subject: Some(subject),
            kind: ApplicationKind::Native,
            builtin: false,
            publisher,
            artifact,
            lifecycle: Lifecycle::Stopped,
            instance_generation: 0,
            field_grants: 0,
        });
        Ok(subject)
    }
    pub fn uninstall(&mut self, id: AppId, now: u64) -> Result<(), AppError> {
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        if self.policy.locked() {
            return Err(AppError::Locked);
        }
        let index = self.index(id)?;
        let record = self.records[index].clone().ok_or(AppError::NotFound)?;
        if record.builtin {
            return Err(AppError::Denied);
        }
        self.policy
            .unregister(record.subject.ok_or(AppError::Invalid)?, now)
            .map_err(policy_error)?;
        self.changed()?;
        self.records[index] = None;
        Ok(())
    }
    pub fn set_field_consent(
        &mut self,
        id: AppId,
        field: usize,
        enabled: bool,
    ) -> Result<(), AppError> {
        let index = self.index(id)?;
        let record = self.records[index].as_ref().ok_or(AppError::NotFound)?;
        if field >= FIELD_CAPACITY || record.manifest.fields[field].is_none() {
            return Err(AppError::Invalid);
        }
        if enabled && !record.manifest.permissions.contains(Resource::DataShare) {
            return Err(AppError::Denied);
        }
        self.changed()?;
        let record = self.records[index].as_mut().ok_or(AppError::NotFound)?;
        if enabled {
            record.field_grants |= 1 << field;
        } else {
            record.field_grants &= !(1 << field);
        }
        Ok(())
    }
    pub fn revoke_field_consents(&mut self, id: AppId) -> Result<(), AppError> {
        let index = self.index(id)?;
        self.changed()?;
        self.records[index]
            .as_mut()
            .ok_or(AppError::NotFound)?
            .field_grants = 0;
        Ok(())
    }
    pub fn launch(&mut self, id: AppId, now: u64) -> Result<AppInstanceId, AppError> {
        if id == AppId::Assistant {
            return Err(AppError::Unsupported);
        }
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        if self.policy.locked() {
            return Err(AppError::Locked);
        }
        let index = self.index(id)?;
        let mut record = self.records[index].clone().ok_or(AppError::NotFound)?;
        if record.kind != ApplicationKind::Native {
            return Err(AppError::Unsupported);
        }
        let subject = record.subject.ok_or(AppError::Invalid)?;
        record.instance_generation = record
            .instance_generation
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        self.policy
            .set_foreground(Some(subject), now)
            .map_err(policy_error)?;
        for other in self.records.iter_mut().flatten() {
            if other.lifecycle == Lifecycle::Foreground {
                other.lifecycle = Lifecycle::Suspended;
            }
        }
        record.lifecycle = Lifecycle::Foreground;
        let instance = AppInstanceId {
            subject,
            generation: record.instance_generation,
        };
        self.records[index] = Some(record);
        self.changed()?;
        Ok(instance)
    }
    pub fn validate_instance(&self, instance: AppInstanceId) -> Result<&AppRecord, AppError> {
        let r = self
            .by_subject(instance.subject)
            .ok_or(AppError::StaleInstance)?;
        if r.instance_generation != instance.generation
            || !matches!(
                r.lifecycle,
                Lifecycle::Foreground | Lifecycle::Suspended | Lifecycle::Background
            )
        {
            return Err(AppError::StaleInstance);
        }
        Ok(r)
    }
    /// Bring an existing task forward without starting a new instance. Resume
    /// does not restore permissions: foreground policy is evaluated normally.
    pub fn resume(&mut self, id: AppId, now: u64) -> Result<AppInstanceId, AppError> {
        if self.policy.locked() {
            return Err(AppError::Locked);
        }
        let record = self.get(id).ok_or(AppError::NotFound)?.clone();
        let instance = AppInstanceId {
            subject: record.subject.ok_or(AppError::Invalid)?,
            generation: record.instance_generation,
        };
        self.validate_instance(instance)?;
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.policy
            .set_foreground(Some(instance.subject), now)
            .map_err(policy_error)?;
        for r in self.records.iter_mut().flatten() {
            if r.lifecycle == Lifecycle::Foreground {
                r.lifecycle = Lifecycle::Suspended;
            }
            if r.id == id {
                r.lifecycle = Lifecycle::Foreground;
            }
        }
        self.changed()?;
        Ok(instance)
    }
    /// Prepare a bounded action without changing focus or creating a window.
    pub fn prepare_action(&mut self, id: AppId) -> Result<AppInstanceId, AppError> {
        if self.policy.locked() {
            return Err(AppError::Locked);
        }
        let index = self.index(id)?;
        let r = self.records[index].as_ref().ok_or(AppError::NotFound)?;
        if r.kind != ApplicationKind::Native {
            return Err(AppError::Unsupported);
        }
        if matches!(r.lifecycle, Lifecycle::Stopped | Lifecycle::Faulted) {
            let generation = r
                .instance_generation
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            self.changed()?;
            let r = self.records[index].as_mut().ok_or(AppError::NotFound)?;
            r.instance_generation = generation;
            r.lifecycle = Lifecycle::Background;
        }
        let r = self.records[index].as_ref().ok_or(AppError::NotFound)?;
        Ok(AppInstanceId {
            subject: r.subject.ok_or(AppError::Unsupported)?,
            generation: r.instance_generation,
        })
    }
    pub fn finish_action(&mut self, instance: AppInstanceId, now: u64) -> Result<(), AppError> {
        if self.validate_instance(instance)?.lifecycle == Lifecycle::Background {
            self.stop(instance, false, now)?;
        }
        Ok(())
    }
    /// Closing a task leaves its installation, encrypted data and rules intact.
    pub fn close(&mut self, id: AppId, now: u64) -> Result<(), AppError> {
        let record = self.get(id).ok_or(AppError::NotFound)?.clone();
        if !matches!(
            record.lifecycle,
            Lifecycle::Foreground | Lifecycle::Suspended | Lifecycle::Background
        ) {
            return Ok(());
        }
        self.stop(
            AppInstanceId {
                subject: record.subject.ok_or(AppError::Invalid)?,
                generation: record.instance_generation,
            },
            false,
            now,
        )
    }
    pub fn close_all(&mut self, now: u64) -> Result<(), AppError> {
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.policy
            .set_foreground(None, now)
            .map_err(policy_error)?;
        for record in self.records.iter_mut().flatten() {
            if matches!(
                record.lifecycle,
                Lifecycle::Foreground | Lifecycle::Suspended | Lifecycle::Background
            ) {
                record.lifecycle = Lifecycle::Stopped;
            }
        }
        self.changed()
    }
    pub fn leave_foreground(&mut self, now: u64) -> Result<(), AppError> {
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.policy
            .set_foreground(None, now)
            .map_err(policy_error)?;
        for record in self.records.iter_mut().flatten() {
            if record.lifecycle == Lifecycle::Foreground {
                record.lifecycle = Lifecycle::Suspended;
            }
        }
        self.changed()
    }
    pub fn stop(
        &mut self,
        instance: AppInstanceId,
        faulted: bool,
        now: u64,
    ) -> Result<(), AppError> {
        self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let id = self.validate_instance(instance)?.id;
        if self.policy.foreground() == Some(instance.subject) {
            self.policy
                .set_foreground(None, now)
                .map_err(policy_error)?;
        }
        let index = self.index(id)?;
        self.records[index]
            .as_mut()
            .ok_or(AppError::NotFound)?
            .lifecycle = if faulted {
            Lifecycle::Faulted
        } else {
            Lifecycle::Stopped
        };
        self.changed()
    }
}
fn policy_error(error: Reason) -> AppError {
    match error {
        Reason::Locked => AppError::Locked,
        Reason::Exhausted => AppError::Capacity,
        _ => AppError::Denied,
    }
}
