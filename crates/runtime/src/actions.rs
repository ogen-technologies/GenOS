//! Supervisor action catalogue and validation. Execution and consent are owned
//! by the bounded broker, never by an application event or an AI proposal.
use super::*;
use gen_app_contract::actions::{Declaration, Request, Source};
use gen_apps::{AppRecord, ApplicationKind};
mod engine;
pub use engine::{Broker, Execution};
impl<D: BlockDevice> Runtime<D> {
    /// Discovery is for trusted local UI only; exporting descriptions to a cloud
    /// assistant needs a separate data-sharing consent, not this API.
    pub fn discover_actions<'a>(
        &self,
        manager: &'a ApplicationManager,
        id: AppId,
    ) -> Result<&'a [Declaration], AppError> {
        self.key()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let record = manager.get(id).ok_or(AppError::NotFound)?;
        if record.kind != ApplicationKind::Native {
            return Err(AppError::Unsupported);
        }
        if !record.builtin && !self.publisher_trusted(record.publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        Ok(record
            .manifest
            .integration
            .as_ref()
            .map_or(&[], |v| v.actions.as_slice()))
    }
    fn action_source(&self, manager: &ApplicationManager, source: Source) -> Result<(), AppError> {
        if let Source::Shortcut(instance) = source {
            let caller = manager.validate_instance(instance)?;
            if caller.manifest.abi < 3
                || caller.kind != ApplicationKind::Native
                || manager.policy().foreground() != Some(instance.subject)
            {
                return Err(AppError::Denied);
            }
            if !caller.builtin && !self.publisher_trusted(caller.publisher) {
                return Err(AppError::UntrustedPublisher);
            }
        }
        Ok(())
    }
    fn action_target<'a>(
        &self,
        manager: &'a ApplicationManager,
        request: &Request,
        source: Source,
    ) -> Result<(&'a AppRecord, &'a Declaration), AppError> {
        self.key()?;
        if !self.setup_complete || manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let actions = self.discover_actions(manager, request.target)?;
        let action = actions
            .iter()
            .find(|a| a.id == request.invocation.action)
            .ok_or(AppError::NotFound)?;
        request.invocation.validate(action)?;
        if source == Source::Assistant && !action.assistant_allowed {
            return Err(AppError::Denied);
        }
        if action.account_required && matches!(self.session, gen_system::account::Session::Guest) {
            return Err(AppError::AccountRequired);
        }
        Ok((
            manager.get(request.target).ok_or(AppError::NotFound)?,
            action,
        ))
    }
}
