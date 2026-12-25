//! Trusted user administration of the same durable notification center.
use super::*;
use gen_app_contract::notifications::management::{Command, Projection, Request};
type RetiredRecord = Option<(gen_storage::ObjectId, Zeroizing<Vec<u8>>)>;

impl Center {
    /// A bound channel cannot inherit authority from another installation of
    /// the same signed app. The public command wire never supplies this epoch.
    pub(super) fn application_command_installed(
        &mut self,
        owner: AppId,
        installation_epoch: u64,
        command: &application::Command,
        now: u64,
    ) -> Result<bool, AppError> {
        if installation_epoch == 0
            || self
                .channels
                .iter()
                .flatten()
                .any(|c| c.owner == owner && c.installation_epoch != installation_epoch)
        {
            return Err(AppError::StaleInstance);
        }
        let changed = self.application_command(owner, command, now)?;
        for channel in self
            .channels
            .iter_mut()
            .flatten()
            .filter(|c| c.owner == owner)
        {
            channel.installation_epoch = installation_epoch;
        }
        Ok(changed)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn preferences(&self) -> Projection {
        Projection {
            revision: self.revision,
            focus: self.focus,
            push: self.push,
            system_policy: self.system_policy,
            channels: core::array::from_fn(|i| {
                self.channels[i].as_ref().map(|c| management::Channel {
                    key: management::ChannelKey {
                        application: c.owner,
                        channel: c.id,
                        generation: c.generation,
                    },
                    label: c.label,
                    subscribed: c.enabled,
                    sequence: c.sequence,
                    policy: c.policy,
                })
            }),
        }
    }
    pub fn channel_generation(&self, owner: AppId, channel: u16) -> u64 {
        self.channels
            .iter()
            .flatten()
            .find(|c| c.owner == owner && c.id == channel)
            .map_or(0, |c| c.generation)
    }
    pub fn policy(&self, entry: &Entry) -> management::Policy {
        match entry.target {
            Target::Application {
                application,
                channel,
            } => self
                .channels
                .iter()
                .flatten()
                .find(|c| c.owner == application && c.id == channel)
                .map_or(
                    management::Policy {
                        enabled: false,
                        ..management::Policy::DEFAULT
                    },
                    |c| management::Policy {
                        enabled: c.enabled && c.policy.enabled,
                        ..c.policy
                    },
                ),
            _ => self.system_policy,
        }
    }
    pub fn focused(&self) -> bool {
        self.focus
    }
    pub fn push_enabled(&self) -> bool {
        self.push
    }
    pub fn manage(&mut self, request: Request, security_epoch: u64) -> Result<bool, AppError> {
        if request.generation == 0 {
            return Err(AppError::Invalid);
        }
        if request.command == Command::Refresh {
            return Ok(false);
        }
        if request.revision != self.revision {
            return Err(AppError::StaleInstance);
        }
        match request.command {
            Command::Refresh => Ok(false),
            Command::Dismiss(token) => {
                self.dismiss(token, security_epoch)?;
                Ok(true)
            }
            Command::Clear(origin) => {
                let changed = self
                    .entries
                    .iter()
                    .flatten()
                    .any(|r| !r.entry.pinned && r.entry.origin() == origin);
                if changed {
                    let next = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                    for slot in &mut self.entries {
                        if slot
                            .as_ref()
                            .is_some_and(|r| !r.entry.pinned && r.entry.origin() == origin)
                        {
                            *slot = None;
                        }
                    }
                    self.revision = next;
                }
                Ok(changed)
            }
            Command::SetPolicy(key, policy) => {
                let channel = self
                    .channels
                    .iter_mut()
                    .flatten()
                    .find(|c| {
                        c.owner == key.application
                            && c.id == key.channel
                            && c.generation == key.generation
                    })
                    .ok_or(AppError::StaleInstance)?;
                if channel.policy == policy {
                    return Ok(false);
                }
                let next = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                channel.policy = policy;
                self.revision = next;
                Ok(true)
            }
            Command::Focus(enabled) => {
                if self.focus == enabled {
                    return Ok(false);
                }
                self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                self.focus = enabled;
                Ok(true)
            }
            Command::Push(enabled) => {
                if self.push == enabled {
                    return Ok(false);
                }
                self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                self.push = enabled;
                Ok(true)
            }
            Command::SystemPolicy(policy) => {
                if self.system_policy == policy {
                    return Ok(false);
                }
                self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                self.system_policy = policy;
                Ok(true)
            }
        }
    }
    /// Uninstall retires a registered generation; the global allocator is never
    /// reset, so a queued publication cannot target a future registration.
    pub fn forget_application(&mut self, application: AppId) -> Result<bool, AppError> {
        let changed = self
            .channels
            .iter()
            .flatten()
            .any(|c| c.owner == application)
            || self
                .entries
                .iter()
                .flatten()
                .any(|r| r.entry.source == application);
        if !changed {
            return Ok(false);
        }
        let next = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        for slot in &mut self.channels {
            if slot.as_ref().is_some_and(|c| c.owner == application) {
                *slot = None;
            }
        }
        for slot in &mut self.entries {
            if slot.as_ref().is_some_and(|r| r.entry.source == application) {
                *slot = None;
            }
        }
        self.revision = next;
        Ok(true)
    }
}
impl<D: gen_hal::services::BlockDevice> crate::Runtime<D> {
    pub(super) fn notification_installation_epoch(&self, application: AppId) -> Option<u64> {
        // These identities belong to the immutable bundled registry and cannot
        // be installed/uninstalled by a package. Other reserved IDs get no
        // special authority. Installed apps always require their durable key.
        if AppId::ALL.contains(&application) {
            return Some(1);
        }
        self.store
            .object_revision(crate::persistence::key_id(application))
            .ok()
            .filter(|epoch| *epoch != 0)
    }

    /// Memory-only lookup in the mounted store's validated catalogue. Unlike a
    /// package revision, the wrapped-key revision survives an ordinary upgrade.
    /// This can filter an old in-memory center immediately after uninstall.
    pub fn notification_application_current(&self, center: &Center, application: AppId) -> bool {
        self.notification_installation_epoch(application)
            .is_some_and(|epoch| {
                center
                    .channels
                    .iter()
                    .flatten()
                    .any(|c| c.owner == application && c.installation_epoch == epoch)
            })
    }

    pub(super) fn reconcile_notification_installations(
        &mut self,
        center: &mut Center,
    ) -> Result<(), AppError> {
        let mut staged = alloc::boxed::Box::new(center.clone());
        let mut changed = false;
        for index in 0..CHANNELS {
            let Some(channel) = staged.channels[index].as_ref() else {
                continue;
            };
            let owner = channel.owner;
            if channel.installation_epoch == 0
                || self.notification_installation_epoch(owner) != Some(channel.installation_epoch)
            {
                // Legacy formats carry no installation proof. Rebinding them
                // to today's key would revive old authority from another
                // account. Retire them once; a new Register must obtain a new
                // generation through the authenticated Background path.
                changed |= staged.forget_application(owner)?;
            }
        }
        if changed {
            self.save_notifications(&staged)?;
            *center = *staged;
        }
        Ok(())
    }

    pub fn manage_notifications(
        &mut self,
        center: &mut Center,
        request: Request,
        security_epoch: u64,
    ) -> Result<bool, AppError> {
        self.key()?;
        self.checkpoint()?;
        let mut staged = alloc::boxed::Box::new(center.clone());
        let changed = staged.manage(request, security_epoch)?;
        if changed {
            self.save_notifications(&staged)?;
        }
        if changed {
            *center = *staged;
        }
        self.checkpoint()?;
        Ok(changed)
    }

    /// Prepared before the owning uninstall transaction borrows storage. The
    /// caller must put this record in that same transaction; it is not a commit.
    pub(crate) fn prepare_notification_retirement(
        &mut self,
        application: AppId,
    ) -> Result<RetiredRecord, AppError> {
        if self.temporary_data() {
            return Ok(None);
        }
        let mut center = self.load_notifications()?;
        if !center.forget_application(application)? {
            return Ok(None);
        }
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let clear = center.encode()?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &clear)?;
        self.checkpoint()?;
        Ok(Some((id, Zeroizing::new(cipher))))
    }
}
