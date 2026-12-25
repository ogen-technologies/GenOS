//! One protected UI interaction authorizes exactly one resolved operation.
//! No reusable sudo session. No API in the application SDK can request a grant.
use super::*;
use gen_system::{
    account::DataScope,
    credential::Secret,
    terminal::{Administrative, Ticket},
};

#[derive(PartialEq, Eq, Clone, Copy)]
pub struct Context {
    pub ticket: Ticket,
    pub epoch: u64,
    pub registry_revision: u64,
}
pub struct Challenge {
    request: Administrative,
    context: Context,
    profile: [u8; 16],
    scope: DataScope,
    login: u64,
    deadline: u64,
}
pub struct Permit(Challenge);
impl Challenge {
    fn check<D: BlockDevice>(
        &self,
        runtime: &Runtime<D>,
        context: Context,
        now: u64,
    ) -> Result<(), AppError> {
        runtime.checkpoint()?;
        runtime.key()?;
        if self.login != runtime.execution_session
            || self.context != context
            || now < runtime.last_time
            || now >= self.deadline
            || !runtime.setup_complete()
            || runtime.data_scope() != Some(self.scope)
            || runtime.header.as_ref().map(|h| h.profile) != Some(self.profile)
        {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    pub fn deadline(&self) -> u64 {
        self.deadline
    }
}
impl Permit {
    pub fn consume<D: BlockDevice>(
        self,
        runtime: &Runtime<D>,
        context: Context,
        now: u64,
    ) -> Result<Administrative, AppError> {
        self.0.check(runtime, context, now)?;
        Ok(self.0.request)
    }
}
impl<D: BlockDevice> Runtime<D> {
    pub fn admin_challenge(
        &mut self,
        context: Context,
        request: Administrative,
        now: u64,
    ) -> Result<Challenge, AppError> {
        self.clock(now)?;
        self.key()?;
        let scope = self
            .data_scope()
            .filter(|s| s.persistent())
            .ok_or(AppError::Denied)?;
        if now < self.retry_at {
            return Err(AppError::Busy);
        }
        if !self.setup_complete()
            || context.ticket.session == 0
            || context.ticket.command == 0
            || usize::from(context.ticket.tab) >= gen_system::terminal::TABS
        {
            return Err(AppError::Denied);
        }
        Ok(Challenge {
            request,
            scope,
            context,
            login: self.execution_session,
            profile: self.header.as_ref().ok_or(AppError::Locked)?.profile,
            deadline: now.saturating_add(60),
        })
    }
    /// Validate the local envelope without replacing the open vault, restoring
    /// applications or binding a Cloud identity. Share the durable retry budget.
    pub fn verify_admin(
        &mut self,
        challenge: Challenge,
        context: Context,
        mut secret: Secret,
        now: u64,
    ) -> Result<Permit, AppError> {
        self.clock(now)?;
        challenge.check(self, context, now)?;
        if now < self.retry_at {
            return Err(AppError::Busy);
        }
        let header = self.header.as_ref().ok_or(AppError::Locked)?;
        let verified = LocalVault::unlock(header, secret.as_mut_bytes());
        secret.clear();
        if verified.is_err() {
            self.failed_unlock(now)?;
            return Err(AppError::Authentication);
        }
        drop(verified);
        challenge.check(self, context, now)?;
        self.clear_attempts()?;
        self.failures = 0;
        self.retry_at = 0;
        Ok(Permit(challenge))
    }
}
