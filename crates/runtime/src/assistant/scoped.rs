//! The background Assistant has no foreground or standing DataShare authority.
//! This module consumes the orchestrator's opaque decision and retains the
//! exact typed command under the current vault, policy and selected project.
use super::*;
use gen_assistant::{
    Stamp,
    tools::{Call, Permit, ToolRequest},
};
use gen_system::{
    account::DataScope,
    assistant::intent::{Source, SourceContextScoped},
};

#[derive(Clone)]
pub(crate) struct Binding {
    pub caller: AppInstanceId,
    pub stamp: Stamp,
    context: SourceContextScoped,
    pub(super) scope: DataScope,
    preferences_revision: u64,
    policy: gen_policy::AuthorizationStamp,
    project_index: Option<(gen_storage::ObjectId, u64)>,
}
/// Non-clonable, supervisor-local authority. JSON, the SDK and the UI contain
/// only inert IDs, never this owner. Its command cannot be replaced after review.
pub struct ToolAuthority {
    pub(crate) binding: Binding,
    call: Call,
    pub(super) journal_attempted: bool,
    pub(super) journaled: bool,
}
/// Trusted owner observations; inert values alone still grant no authority.
pub struct ToolContext {
    pub principal: AppInstanceId,
    pub source: SourceContextScoped,
    pub epoch: u64,
    pub now_seconds: u64,
}
impl ToolAuthority {
    pub fn stamp(&self) -> Stamp {
        self.binding.stamp
    }
    pub fn call(&self) -> &Call {
        &self.call
    }
    pub fn source(&self) -> SourceContextScoped {
        self.binding.context
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// A local generation, not a secret and not an authorization on its own.
    pub fn assistant_session_generation(&self) -> Result<u64, AppError> {
        self.key()?;
        if !self.setup_complete {
            return Err(AppError::Locked);
        }
        Ok(self.execution_session)
    }
    fn assistant_preferences_revision(&self) -> Result<u64, AppError> {
        if self.store.contains(preferences_id()) {
            self.store
                .object_revision(preferences_id())
                .map_err(storage)
        } else {
            Ok(0)
        }
    }
    pub(crate) fn assistant_principal(
        &self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        now: u64,
    ) -> Result<(), AppError> {
        self.key()?;
        let record = m.validate_instance(caller)?;
        if !self.setup_complete || m.policy().locked() {
            return Err(AppError::Locked);
        }
        if record.id != AppId::Assistant
            || !record.builtin
            || record.kind != gen_apps::ApplicationKind::Native
            || record.manifest.abi < 3
            || !record.manifest.permissions.contains(Resource::DataShare)
            || !m.policy().is_registered(caller.subject)
            || !m
                .policy()
                .declared(caller.subject)
                .contains(Resource::DataShare)
            || m.policy().killed(Resource::DataShare)
            || !m.policy().time_valid(now)
        {
            return Err(AppError::Denied);
        }
        Ok(())
    }
    /// `epoch` is supplied by the trusted service owner. The model supplies no
    /// source/principal and cannot manufacture a Permit or approve a mutation.
    pub fn authorize_assistant_tool(
        &mut self,
        m: &ApplicationManager,
        call: Call,
        permit: Permit,
        context: ToolContext,
    ) -> Result<ToolAuthority, AppError> {
        let ToolContext {
            principal: caller,
            source,
            epoch,
            now_seconds: now,
        } = context;
        self.clock(now)?;
        self.assistant_principal(m, caller, now)?;
        source.validate().map_err(|_| AppError::Invalid)?;
        let stamp = permit.stamp();
        let scope = stamp.scope();
        if !permit.permits(&ToolRequest { stamp, call: &call })
            || source.epoch != epoch
            || scope.epoch != epoch
            || source.session != self.execution_session
            || scope.session != self.execution_session
            || source.context_revision != scope.context_revision
            || !self.assistant_preferences()?.enabled
        {
            return Err(AppError::Denied);
        }
        call.tool
            .validate_scope(scope)
            .map_err(|_| AppError::StaleInstance)?;
        if call.tool.kind().mutation() && !gen_assistant::review::describe(&call.tool).complete {
            return Err(AppError::Capacity);
        }
        let project_index = match (source.source, scope.project) {
            (Source::Home, None) => None,
            (Source::Studio { project, revision }, Some(selected))
                if selected.project == project && selected.revision == revision =>
            {
                if !self.projects()?.iter().any(|p| {
                    p.id == project && p.revision == revision && p.digest == selected.source_digest
                }) {
                    return Err(AppError::StaleInstance);
                }
                let (_, root) = self.authoring_scope()?;
                Some((root, self.store.object_revision(root).map_err(storage)?))
            }
            _ => return Err(AppError::StaleInstance),
        };
        let binding = Binding {
            caller,
            stamp,
            context: source,
            scope: self.data_scope().ok_or(AppError::Locked)?,
            preferences_revision: self.assistant_preferences_revision()?,
            policy: m
                .policy()
                .authorization_stamp(caller.subject)
                .ok_or(AppError::Denied)?,
            project_index,
        };
        Ok(ToolAuthority {
            binding,
            call,
            journal_attempted: false,
            journaled: false,
        })
    }
    pub(crate) fn validate_assistant_binding(
        &self,
        m: &ApplicationManager,
        binding: &Binding,
        epoch: u64,
        now: u64,
    ) -> Result<(), AppError> {
        self.assistant_principal(m, binding.caller, now)?;
        if binding.context.epoch != epoch
            || binding.stamp.scope().epoch != epoch
            || binding.context.session != self.execution_session
            || self.data_scope() != Some(binding.scope)
            || self.assistant_preferences_revision()? != binding.preferences_revision
            || m.policy().authorization_stamp(binding.caller.subject)
                != Some(binding.policy.clone())
            || binding
                .project_index
                .is_some_and(|(id, revision)| self.store.object_revision(id).ok() != Some(revision))
        {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    pub fn validate_assistant_tool(
        &self,
        m: &ApplicationManager,
        authority: &ToolAuthority,
        epoch: u64,
        now: u64,
    ) -> Result<(), AppError> {
        self.validate_assistant_binding(m, &authority.binding, epoch, now)
    }
    /// Background execution consumes the already reviewed exact invocation.
    /// The normal target permissions and result transfer still apply. No saved
    /// grant, foreground impersonation or automatic second proposal is created.
    pub fn execute_reviewed_assistant_action(
        &mut self,
        m: &mut ApplicationManager,
        authority: ToolAuthority,
        epoch: u64,
        now: u64,
    ) -> Result<crate::actions::Execution, AppError> {
        self.validate_assistant_tool(m, &authority, epoch, now)?;
        if !authority.journaled {
            return Err(AppError::Denied);
        }
        let gen_assistant::tools::Tool::OsAction(request) = &authority.call.tool else {
            return Err(AppError::Invalid);
        };
        self.scoped_assistant_action(
            m,
            authority.binding.caller,
            *request,
            authority.binding.clone(),
            now,
        )
    }
}
