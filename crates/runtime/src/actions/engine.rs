//! One supervisor-owned invocation at a time. Confirmation data is inert; an
//! execution capability is single-owner and revalidated at every syscall.
use crate::*;
use gen_app_contract::actions::*;
use gen_policy::AuthorizationStamp;
use gen_system::account::Session;

#[derive(Clone, Copy, Eq, PartialEq)]
struct Grant {
    summary: GrantSummary,
    binding: [u8; 32],
}
struct Pending {
    view: ReviewView,
    caller: AppInstanceId,
    assistant: bool,
    scoped: Option<crate::assistant::Binding>,
    source_stamp: AuthorizationStamp,
    target_stamp: AuthorizationStamp,
    target_generation: u64,
    binding: [u8; 32],
    session: u64,
}
#[derive(Default)]
pub struct Broker {
    next: u32,
    pending: Option<Pending>,
    active: Option<(u32, GrantSummary)>,
    grants: Vec<Grant>,
    revision: u64,
}
impl Broker {
    pub(crate) fn clear(&mut self) {
        self.pending = None;
        self.active = None;
        self.grants.clear();
        self.revision = self.revision.saturating_add(1);
    }
}
pub struct Execution {
    id: u32,
    caller: AppInstanceId,
    assistant: bool,
    scoped: Option<crate::assistant::Binding>,
    instance: AppInstanceId,
    request: Request,
    permissions: Permissions,
    result: Option<ValueKind>,
    binding: [u8; 32],
    session: u64,
    source_stamp: AuthorizationStamp,
    target_stamp: AuthorizationStamp,
    issued: u64,
}
impl Drop for Execution {
    fn drop(&mut self) {
        self.request.invocation.clear();
    }
}
impl Execution {
    pub fn instance(&self) -> AppInstanceId {
        self.instance
    }
    pub fn caller(&self) -> AppInstanceId {
        self.caller
    }
    pub fn id(&self) -> u32 {
        self.id
    }
    pub fn invocation(&self) -> Invocation {
        self.request.invocation
    }
    pub fn permits(&self, r: Resource) -> bool {
        self.permissions.contains(r)
    }
}
fn grants_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.action.consents.v1"))
}
impl<D: BlockDevice> Runtime<D> {
    /// Projection key covers grants, vault/account session and registry changes.
    pub fn action_projection_key(&self, m: &ApplicationManager) -> (u64, u64, u64) {
        (self.actions.revision, self.execution_session, m.revision())
    }
    fn action_binding(
        &self,
        m: &ApplicationManager,
        caller: AppId,
        target: AppId,
    ) -> Result<[u8; 32], AppError> {
        let a = m.get(caller).ok_or(AppError::NotFound)?;
        let b = m.get(target).ok_or(AppError::NotFound)?;
        let mut bytes = [0; 129];
        bytes[..32].copy_from_slice(&a.artifact);
        bytes[32..64].copy_from_slice(&b.artifact);
        bytes[64..96].copy_from_slice(&a.publisher);
        if let Session::Account(id) = self.session {
            bytes[96..128].copy_from_slice(&id.0);
            bytes[128] = 1;
        }
        Ok(gen_crypto::digest(&bytes))
    }
    fn descriptor(
        &self,
        m: &ApplicationManager,
        id: AppId,
        a: &Declaration,
    ) -> Result<Descriptor, AppError> {
        let record = m.get(id).ok_or(AppError::NotFound)?;
        let mut parameters = [None; PARAMETER_CAPACITY];
        for (p, v) in parameters.iter_mut().zip(&a.parameters) {
            *p = Some(*v);
        }
        Ok(Descriptor {
            target: id,
            application: record.manifest.name,
            action: a.id,
            key: a.key,
            title: a.title,
            parameters,
            permissions: a.permissions,
            account_required: a.account_required,
            assistant_allowed: a.assistant_allowed,
            result: a.result,
        })
    }
    /// Cursor is an index into the current verified catalogue, never authority.
    pub fn action_descriptor(
        &self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        index: usize,
        now: u64,
    ) -> Result<Option<Descriptor>, AppError> {
        self.action_source(m, Source::Shortcut(caller))?;
        self.key()?;
        if m.policy()
            .blocked_reason(caller.subject, Resource::DataShare, now)
            .is_some()
        {
            return Err(AppError::Denied);
        }
        let mut at = 0;
        for r in m
            .records()
            .filter(|r| r.manifest.abi >= 3 && r.subject != Some(caller.subject))
        {
            if let Ok(actions) = self.discover_actions(m, r.id) {
                for a in actions {
                    if at == index {
                        return self.descriptor(m, r.id, a).map(Some);
                    }
                    at += 1;
                }
            }
        }
        Ok(None)
    }
    pub fn propose_action(
        &mut self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        request: Request,
        now: u64,
    ) -> Result<ReviewView, AppError> {
        self.propose_owned_action(m, caller, request, false, None, now)
    }
    /// Trusted assistant composition only. Model output cannot choose its
    /// provenance. Each proposal uses the ordinary broker and requires a new
    /// explicit confirmation, even when a shortcut grant exists.
    pub fn propose_assistant_action(
        &mut self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        request: Request,
        now: u64,
    ) -> Result<ReviewView, AppError> {
        self.propose_owned_action(m, caller, request, true, None, now)
    }
    fn propose_owned_action(
        &mut self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        request: Request,
        assistant: bool,
        scoped: Option<crate::assistant::Binding>,
        now: u64,
    ) -> Result<ReviewView, AppError> {
        self.clock(now)?;
        // A stale UI confirmation cannot keep the single slot occupied forever.
        if self.actions.pending.as_ref().is_some_and(|p| {
            self.action_caller(m, p.caller, p.scoped.as_ref(), now)
                .is_err()
        }) {
            self.actions.pending = None;
        }
        if self.actions.pending.is_some() || self.actions.active.is_some() {
            return Err(AppError::Busy);
        }
        self.action_caller(m, caller, scoped.as_ref(), now)?;
        let provenance = if assistant {
            Source::Assistant
        } else {
            Source::Shortcut(caller)
        };
        let (r, a) = self.action_target(m, &request, provenance)?;
        if r.manifest.abi < 3 || r.subject == Some(caller.subject) {
            return Err(AppError::Unsupported);
        }
        if scoped.is_none()
            && m.policy()
                .blocked_reason(caller.subject, Resource::DataShare, now)
                .is_some()
        {
            return Err(AppError::Denied);
        }
        if scoped.is_some() && !r.manifest.permissions.contains(Resource::DataShare) {
            return Err(AppError::Denied);
        }
        let source = m.validate_instance(caller)?;
        let target = r.subject.ok_or(AppError::Unsupported)?;
        let descriptor = self.descriptor(m, request.target, a)?;
        let binding = self.action_binding(m, source.id, request.target)?;
        let summary = GrantSummary {
            caller: source.id,
            target: request.target,
            action: a.id,
        };
        let id = self.actions.next.checked_add(1).ok_or(AppError::Capacity)?;
        let view = ReviewView {
            id,
            caller: source.id,
            caller_name: source.manifest.name,
            descriptor,
            invocation: request.invocation,
            remembered: !assistant
                && self
                    .actions
                    .grants
                    .iter()
                    .any(|g| g.summary == summary && g.binding == binding),
        };
        let p = Pending {
            view: view.clone(),
            caller,
            assistant,
            scoped,
            source_stamp: m
                .policy()
                .authorization_stamp(caller.subject)
                .ok_or(AppError::Denied)?,
            target_stamp: m
                .policy()
                .authorization_stamp(target)
                .ok_or(AppError::Denied)?,
            target_generation: r.instance_generation,
            binding,
            session: self.execution_session,
        };
        self.actions.next = id;
        self.actions.pending = Some(p);
        Ok(view)
    }
    fn action_caller(
        &self,
        m: &ApplicationManager,
        caller: AppInstanceId,
        scoped: Option<&crate::assistant::Binding>,
        now: u64,
    ) -> Result<(), AppError> {
        if let Some(binding) = scoped {
            if binding.caller != caller {
                return Err(AppError::Denied);
            }
            self.validate_assistant_binding(m, binding, binding.stamp.scope().epoch, now)
        } else {
            self.action_source(m, Source::Shortcut(caller))
        }
    }
    pub(crate) fn scoped_assistant_action(
        &mut self,
        m: &mut ApplicationManager,
        caller: AppInstanceId,
        request: Request,
        binding: crate::assistant::Binding,
        now: u64,
    ) -> Result<Execution, AppError> {
        let view = self.propose_owned_action(m, caller, request, true, Some(binding), now)?;
        self.authorize_action(m, view.id, false, false, now)
            .map_err(|failure| match failure {
                Failure::Stale => AppError::StaleInstance,
                Failure::Storage => AppError::Storage,
                Failure::Unsupported => AppError::Unsupported,
                Failure::Invalid => AppError::Invalid,
                _ => AppError::Denied,
            })
    }
    pub fn cancel_owned_action(&mut self, caller: AppInstanceId, id: u32) -> bool {
        if self
            .actions
            .pending
            .as_ref()
            .is_some_and(|p| p.caller == caller && p.view.id == id)
        {
            self.cancel_action(id);
            true
        } else {
            false
        }
    }
    pub fn cancel_action(&mut self, id: u32) -> Option<(AppInstanceId, Completion)> {
        if self
            .actions
            .pending
            .as_ref()
            .is_none_or(|p| p.view.id != id)
        {
            return None;
        }
        let p = self.actions.pending.take()?;
        Some((
            p.caller,
            Completion {
                request: id,
                result: Err(Failure::Cancelled),
            },
        ))
    }
    /// Cancel stale proposals before projecting a changed session/registry.
    pub fn cancel_obsolete_action(
        &mut self,
        m: &ApplicationManager,
    ) -> Option<(AppInstanceId, Completion)> {
        let p = self.actions.pending.as_ref()?;
        let target = m.get(p.view.descriptor.target);
        let stale = self.key().is_err()
            || self
                .action_caller(m, p.caller, p.scoped.as_ref(), self.last_time)
                .is_err()
            || self
                .action_binding(m, p.view.caller, p.view.descriptor.target)
                .ok()
                != Some(p.binding)
            || m.policy().authorization_stamp(p.caller.subject) != Some(p.source_stamp.clone())
            || target.is_none_or(|r| {
                r.instance_generation != p.target_generation
                    || r.subject.and_then(|s| m.policy().authorization_stamp(s))
                        != Some(p.target_stamp.clone())
            });
        if !stale {
            return None;
        }
        let p = self.actions.pending.take()?;
        Some((
            p.caller,
            Completion {
                request: p.view.id,
                result: Err(Failure::Stale),
            },
        ))
    }
    pub fn pending_action_caller(&self, id: u32) -> Option<AppInstanceId> {
        self.actions
            .pending
            .as_ref()
            .filter(|p| p.view.id == id)
            .map(|p| p.caller)
    }
    pub fn pending_action(&self) -> Option<&ReviewView> {
        self.actions.pending.as_ref().map(|p| &p.view)
    }
    /// Only the trusted UI supplies a decision. `remembered` is independently
    /// checked here; the application ABI cannot approve or create a grant.
    pub fn authorize_action(
        &mut self,
        m: &mut ApplicationManager,
        id: u32,
        remember: bool,
        use_remembered: bool,
        now: u64,
    ) -> Result<Execution, Failure> {
        self.clock(now).map_err(Failure::from)?;
        if self.actions.active.is_some()
            || self
                .actions
                .pending
                .as_ref()
                .is_none_or(|p| p.view.id != id)
        {
            return Err(Failure::Stale);
        }
        let p = self.actions.pending.take().ok_or(Failure::Stale)?;
        if p.assistant && (remember || use_remembered) {
            return Err(Failure::Denied);
        }
        let request = Request {
            target: p.view.descriptor.target,
            invocation: p.view.invocation,
        };
        self.action_caller(m, p.caller, p.scoped.as_ref(), now)
            .map_err(Failure::from)?;
        let (r, a) = self
            .action_target(
                m,
                &request,
                if p.assistant {
                    Source::Assistant
                } else {
                    Source::Shortcut(p.caller)
                },
            )
            .map_err(Failure::from)?;
        let target = r.subject.ok_or(Failure::Unsupported)?;
        let permissions = a.permissions;
        let result = a.result;
        if p.session != self.execution_session
            || r.instance_generation != p.target_generation
            || self
                .action_binding(m, p.view.caller, r.id)
                .map_err(Failure::from)?
                != p.binding
            || m.policy().authorization_stamp(target) != Some(p.target_stamp.clone())
            || m.policy().authorization_stamp(p.caller.subject) != Some(p.source_stamp.clone())
        {
            return Err(Failure::Stale);
        }
        let summary = GrantSummary {
            caller: p.view.caller,
            target: r.id,
            action: a.id,
        };
        if use_remembered
            && !self
                .actions
                .grants
                .iter()
                .any(|g| g.summary == summary && g.binding == p.binding)
        {
            return Err(Failure::Denied);
        }
        for resource in Resource::ALL {
            if permissions.contains(resource) {
                if m.policy().rule(target, resource).mode == Mode::Foreground {
                    return Err(Failure::ForegroundRequired);
                }
                if m.policy().blocked_reason(target, resource, now).is_some() {
                    return Err(Failure::Denied);
                }
            }
        }
        if result.is_some() && !permissions.contains(Resource::DataShare) {
            return Err(Failure::Denied);
        }
        if p.scoped.is_none()
            && m.policy()
                .blocked_reason(p.caller.subject, Resource::DataShare, now)
                .is_some()
        {
            return Err(Failure::Denied);
        }
        if remember && !use_remembered {
            self.remember_action(
                m,
                Grant {
                    summary,
                    binding: p.binding,
                },
            )
            .map_err(Failure::from)?;
        }
        self.checkpoint().map_err(Failure::from)?;
        let instance = m.prepare_action(request.target).map_err(Failure::from)?;
        let transfer = if p.scoped.is_some() {
            m.trusted_policy_mut()
                .authorize_reviewed_assistant_transfer(p.caller.subject, instance.subject, now)
        } else {
            m.trusted_policy_mut().authorize_action_transfer(
                p.caller.subject,
                instance.subject,
                now,
            )
        };
        if transfer.is_err() {
            let _ = m.finish_action(instance, now);
            return Err(Failure::Denied);
        }
        self.actions.active = Some((id, summary));
        Ok(Execution {
            id,
            caller: p.caller,
            assistant: p.assistant,
            scoped: p.scoped,
            instance,
            request,
            permissions,
            result,
            binding: p.binding,
            session: p.session,
            source_stamp: p.source_stamp,
            target_stamp: p.target_stamp,
            issued: now,
        })
    }
    pub fn validate_action_execution(
        &self,
        m: &ApplicationManager,
        e: &Execution,
        now: u64,
    ) -> Result<(), AppError> {
        self.key()?;
        self.action_caller(m, e.caller, e.scoped.as_ref(), now)?;
        if e.assistant {
            self.action_target(m, &e.request, Source::Assistant)?;
        }
        let r = m.validate_instance(e.instance)?;
        let source = m.validate_instance(e.caller)?;
        if self.actions.active.map(|(id, _)| id) != Some(e.id)
            || e.session != self.execution_session
            || now < e.issued
            || now - e.issued >= 5
            || self.action_binding(m, source.id, r.id)? != e.binding
            || m.policy().authorization_stamp(e.caller.subject) != Some(e.source_stamp.clone())
            || m.policy().authorization_stamp(e.instance.subject) != Some(e.target_stamp.clone())
        {
            return Err(AppError::StaleInstance);
        }
        if !r.builtin && !self.publisher_trusted(r.publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        Ok(())
    }
    pub fn finish_action_execution(
        &mut self,
        m: &mut ApplicationManager,
        e: Execution,
        mut value: ResultValue,
        now: u64,
    ) -> Completion {
        if self.validate_action_execution(m, &e, now).is_err() {
            if let Ok(Some(v)) = &mut value {
                v.clear();
            }
            value = Err(Failure::Stale);
        }
        let rejection = match &value {
            Ok(v) if v.as_ref().map(|v| v.kind()) != e.result => Some(Failure::Invalid),
            Ok(Some(_))
                if m.trusted_policy_mut()
                    .authorize_action_transfer(e.instance.subject, e.caller.subject, now)
                    .is_err() =>
            {
                Some(Failure::Denied)
            }
            _ => None,
        };
        if let Some(failure) = rejection {
            if let Ok(Some(v)) = &mut value {
                v.clear();
            }
            value = Err(failure);
        }
        self.actions.active = None;
        let _ = m.finish_action(e.instance, now);
        Completion {
            request: e.id,
            result: value,
        }
    }
    fn remember_action(&mut self, m: &ApplicationManager, g: Grant) -> Result<(), AppError> {
        let mut next = self.actions.grants.clone();
        next.retain(|x| {
            x.summary != g.summary
                && self
                    .action_binding(m, x.summary.caller, x.summary.target)
                    .ok()
                    == Some(x.binding)
        });
        if next.len() >= GRANT_CAPACITY {
            return Err(AppError::Capacity);
        }
        next.push(g);
        self.save_action_grants(&next)?;
        self.actions.grants = next;
        self.actions.revision = self
            .actions
            .revision
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        Ok(())
    }
    pub fn action_grants<'a>(
        &'a self,
        m: &'a ApplicationManager,
    ) -> impl Iterator<Item = GrantSummary> + 'a {
        self.actions.grants.iter().filter_map(move |g| {
            (self
                .action_binding(m, g.summary.caller, g.summary.target)
                .ok()
                == Some(g.binding))
            .then_some(g.summary)
        })
    }
    pub fn revoke_action_grant(&mut self, g: GrantSummary) -> Result<(), AppError> {
        self.key()?;
        if self.actions.pending.as_ref().is_some_and(|p| {
            p.view.caller == g.caller
                && p.view.descriptor.target == g.target
                && p.view.descriptor.action == g.action
        }) {
            self.actions.pending = None;
        }
        if self.actions.active.is_some_and(|(_, key)| key == g) {
            self.actions.active = None;
        }
        self.actions.revision = self
            .actions
            .revision
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        self.actions.grants.retain(|v| v.summary != g);
        let grants = self.actions.grants.clone();
        self.save_action_grants(&grants)
    }
    fn save_action_grants(&mut self, grants: &[Grant]) -> Result<(), AppError> {
        let vault = self.vault.as_ref().ok_or(AppError::Locked)?;
        let mut clear = Zeroizing::new(Vec::with_capacity(8 + grants.len() * 98));
        clear.extend_from_slice(b"OGAC\x01");
        clear.push(grants.len() as u8);
        for g in grants {
            clear.extend_from_slice(&g.summary.caller.0);
            clear.extend_from_slice(&g.summary.target.0);
            clear.extend_from_slice(&g.summary.action.to_le_bytes());
            clear.extend_from_slice(&g.binding);
        }
        let id = grants_id();
        let mut tx = self
            .store
            .begin(gen_crypto::MAX_RECORD + 2048)
            .map_err(storage)?;
        let cipher = vault.encrypt_record(None, &id.0, tx.revision(), &clear)?;
        tx.put(id, &cipher).map_err(storage)?;
        tx.commit().map_err(storage)
    }
    pub(crate) fn restore_action_grants(&mut self, vault: &LocalVault) -> Result<(), AppError> {
        self.actions.clear();
        let id = grants_id();
        if !self.store.contains(id) {
            return Ok(());
        }
        let object = self.store.read(id).map_err(storage)?;
        let clear = vault.decrypt_record(None, &id.0, object.revision, &object.bytes)?;
        if clear.len() < 6
            || &clear[..5] != b"OGAC\x01"
            || clear[5] as usize > GRANT_CAPACITY
            || clear.len() != 6 + clear[5] as usize * 98
        {
            return Err(AppError::Storage);
        }
        for b in clear[6..].chunks_exact(98) {
            let g = Grant {
                summary: GrantSummary {
                    caller: AppId(b[..32].try_into().map_err(|_| AppError::Storage)?),
                    target: AppId(b[32..64].try_into().map_err(|_| AppError::Storage)?),
                    action: u16::from_le_bytes(
                        b[64..66].try_into().map_err(|_| AppError::Storage)?,
                    ),
                },
                binding: b[66..98].try_into().map_err(|_| AppError::Storage)?,
            };
            if g.summary.action == 0 || self.actions.grants.iter().any(|v| v.summary == g.summary) {
                return Err(AppError::Storage);
            }
            self.actions.grants.push(g);
        }
        Ok(())
    }
}
