//! Final accepted-state flush. Called on Background before withdrawing a
//! Runtime, account scope, application instance or service operation epoch.
use super::*;
#[cfg(feature = "el0-selftest")]
#[path = "persistence_tests.rs"]
mod tests;
#[cfg(feature = "el0-selftest")]
pub(crate) use tests::run as selftest;

/// Trusted, explicit session-closure intents only. A fault, scope switch or
/// permission revocation never carries this final accepted-state authority.
pub(crate) enum Retirement {
    Lock,
    Power,
}
#[derive(Clone, Copy)]
enum Authority {
    Current(u64),
    Retiring(u64),
}
impl Authority {
    fn current(self) -> bool {
        let active = match self {
            Self::Current(epoch) | Self::Retiring(epoch) => epoch,
        };
        service::operation_current() && service::epoch() == active
    }
    fn owns(self, source_epoch: u64) -> bool {
        self.current()
            && source_epoch > 0
            && match self {
                Self::Current(active) => source_epoch == active,
                Self::Retiring(active) => source_epoch <= active,
            }
    }
}
impl Projects {
    /// This never closes or revives an owner. A failed write leaves its dirty
    /// flag and the last durable snapshot intact; normal Runtime probes remain
    /// active throughout every storage operation.
    pub fn flush(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        only: Option<AppId>,
    ) -> Result<(), AppError> {
        self.flush_with(runtime, shell, only, Authority::Current(service::epoch()))
    }
    /// The service may use this only for an explicit Lock/Power intent, before
    /// withdrawing the same unlocked profile/instances. It executes no VM step
    /// and retains every Runtime checkpoint; a newer intent interrupts it.
    pub fn flush_retiring(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        reason: Retirement,
    ) -> Result<(), AppError> {
        let authority = match reason {
            Retirement::Lock | Retirement::Power => Authority::Retiring(service::epoch()),
        };
        self.flush_with(runtime, shell, None, authority)
    }
    /// Final accepted data for one explicitly reviewed removal. Catalogue and
    /// artifact checks cannot be supplied by the project itself. This grants
    /// neither a VM step nor permission to save another application's values.
    pub fn flush_for_remove(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        application: AppId,
        artifact: [u8; 32],
    ) -> Result<(), AppError> {
        let record = shell
            .applications()
            .get(application)
            .ok_or(AppError::NotFound)?;
        if record.builtin
            || record.manifest.abi != PROJECT_ABI_VERSION
            || artifact == [0; 32]
            || record.artifact != artifact
        {
            return Err(AppError::StaleInstance);
        }
        self.flush_with(
            runtime,
            shell,
            Some(application),
            Authority::Retiring(service::epoch()),
        )
    }
    fn flush_with(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        only: Option<AppId>,
        authority: Authority,
    ) -> Result<(), AppError> {
        if !authority.current() {
            return Err(AppError::StaleInstance);
        }
        if !runtime.unlocked() || shell.policy().locked() {
            return Err(AppError::Locked);
        }
        let mut first = None;
        if only.is_none_or(|id| id == AppId::Studio)
            && let Some(owner) = &mut self.studio
        {
            let result = if !authority.owns(owner.epoch) {
                Err(AppError::StaleInstance)
            } else {
                owner.tool.flush_on_close(runtime, shell).and_then(|()| {
                    authority
                        .current()
                        .then_some(())
                        .ok_or(AppError::StaleInstance)
                })
            };
            if let Err(error) = result {
                first = Some(error);
            }
        }
        for owner in &mut self.sessions {
            if only.is_some_and(|id| id != owner.scope.application) {
                continue;
            }
            self.uncertain_mutation |= owner.collect_accepted(timer::milliseconds());
            if let Err(error) = owner.flush_with(runtime, shell, authority) {
                first.get_or_insert(error);
            }
        }
        first.map_or(Ok(()), Err)
    }
}
impl Hosted {
    /// Drain committed VM value events before Close can overtake the debounce
    /// poll. This does not execute any not-yet-accepted controller step.
    pub(super) fn collect_accepted(&mut self, now: u64) -> bool {
        let mut uncertain = false;
        while let Some(event) = self.session.take_event() {
            uncertain |= matches!(
                event,
                ProjectEvent::Failed {
                    failure: gen_project_runtime::Failure::Indeterminate,
                    ..
                }
            );
            self.dirty |= matches!(event, ProjectEvent::Value { .. } | ProjectEvent::Page(_));
            if let ProjectEvent::Value { id, .. } = event
                && self
                    .session
                    .program()
                    .project()
                    .memories
                    .iter()
                    .any(|memory| memory.id == id && memory.persistent)
            {
                self.data_dirty = true;
                if self.save_at.is_none() {
                    self.save_at = now.checked_add(750);
                }
            }
        }
        uncertain
    }
    fn current_persistence(
        &self,
        runtime: &Runtime,
        shell: &gen_shell::Shell,
        authority: Authority,
    ) -> Result<(), AppError> {
        if !authority.owns(self.scope.epoch) {
            return Err(AppError::StaleInstance);
        }
        if !runtime.unlocked() || shell.policy().locked() {
            return Err(AppError::Locked);
        }
        if runtime.data_scope() != Some(self.data_scope) {
            return Err(AppError::Denied);
        }
        let record = shell
            .applications()
            .validate_instance(self.scope.instance)?;
        let project = self.session.program().project();
        if record.id != self.scope.application
            || project.id != self.scope.project
            || project.revision != self.scope.revision
        {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    pub(super) fn flush_values(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
    ) -> Result<(), AppError> {
        self.flush_with(runtime, shell, Authority::Current(service::epoch()))
    }
    fn flush_with(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        authority: Authority,
    ) -> Result<(), AppError> {
        if !self.data_dirty {
            return Ok(());
        }
        self.current_persistence(runtime, shell, authority)?;
        let values = self.session.persist_values().map_err(map)?;
        runtime.write_project_values(
            shell.applications(),
            self.scope.application,
            self.session.program().project(),
            &values,
        )?;
        self.current_persistence(runtime, shell, authority)?;
        self.data_dirty = false;
        self.save_at = None;
        Ok(())
    }
}
