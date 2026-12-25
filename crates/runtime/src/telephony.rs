//! Allocation-free admission queue. Only the service supervisor may drain it;
//! untrusted callers never select their owner or receive a modem capability.
use super::*;
use gen_app_contract::telephony_request::{IntentId, IntentPhase, IntentStatus, Request};
use gen_policy::{AuthorizationStamp, Lease};
use gen_system::account::DataScope;

pub const CAPACITY: usize = 8;
pub struct Submission {
    pub id: u64,
    pub epoch: u64,
    pub owner: AppId,
    pub request: Request,
    pub intent: Option<IntentId>,
    pub admission: Admission,
}
/// Supervisor-local continuation for one already admitted operation. This is
/// not clonable, constructible or serializable by applications. It never grants
/// a new call/SMS and never consumes a Once rule again for later SMS segments.
pub struct Admission {
    instance: AppInstanceId,
    owner: AppId,
    scope: DataScope,
    stamp: AuthorizationStamp,
    epoch: u64,
    issued_at: u64,
    expires_at: Option<u64>,
    foreground: bool,
    resources: &'static [Resource],
}
struct Pending {
    id: u64,
    epoch: u64,
    owner: AppId,
    request: Request,
    intent: Option<IntentId>,
    instance: AppInstanceId,
    scope: DataScope,
    stamp: AuthorizationStamp,
    leases: [Option<Lease>; 3],
}
struct Handoff {
    id: u64,
    owner: AppId,
    scope: DataScope,
    request: Request,
    intent: Option<IntentId>,
}
const _: () = assert!(core::mem::size_of::<Handoff>() * CAPACITY <= 4 * 1024);
struct PreparedIntent {
    owner: AppId,
    intent: IntentId,
    issued: bool,
}
struct IntentLookup {
    owner: AppId,
    intent: IntentId,
    scope: DataScope,
    epoch: u64,
}
pub(super) struct Requests {
    queue: dispatch::Queue<Pending, CAPACITY>,
    len: usize,
    next_id: u64,
    pub(super) cache: Option<communication_store::PendingCache>,
    handoffs: [Option<Handoff>; CAPACITY],
    prepared: [Option<PreparedIntent>; 64],
    lookups: [Option<IntentLookup>; 8],
    pub(super) receiver: Option<communication_store::ReceiverPublic>,
}
impl Default for Requests {
    fn default() -> Self {
        Self {
            queue: dispatch::Queue::new(),
            len: 0,
            next_id: 1,
            cache: None,
            handoffs: [const { None }; CAPACITY],
            prepared: [const { None }; 64],
            lookups: [const { None }; 8],
            receiver: None,
        }
    }
}
impl Requests {
    pub(super) fn idle_for_migration(&self) -> bool {
        self.len == 0 && self.handoffs.iter().all(Option::is_none)
    }
    pub(super) fn clear(&mut self) {
        self.clear_private();
        self.receiver = None;
    }
    pub(super) fn clear_private(&mut self) {
        while self.queue.pop().is_some() {}
        self.len = 0;
        self.cache = None;
        self.handoffs.fill_with(|| None);
        self.prepared.fill_with(|| None);
        self.lookups.fill_with(|| None);
    }
    fn pop(&mut self) -> Option<Pending> {
        let request = self.queue.pop()?;
        self.len -= 1;
        Some(request)
    }
    pub(super) fn committed_intent(&mut self, owner: AppId, scope: DataScope, intent: IntentId) {
        for slot in &mut self.handoffs {
            if slot
                .as_ref()
                .is_some_and(|e| e.owner == owner && e.scope == scope && e.intent == Some(intent))
            {
                *slot = None;
            }
        }
    }
    pub(super) fn committed(&mut self, owner: AppId, scope: DataScope, request: &Request) {
        for handoff in &mut self.handoffs {
            if handoff.as_ref().is_some_and(|entry| {
                entry.owner == owner
                    && entry.scope == scope
                    && entry.intent.is_none()
                    && same_request(&entry.request, request)
            }) {
                *handoff = None;
            }
        }
    }
}
fn required(request: &Request) -> &'static [Resource] {
    match request {
        Request::Dial { .. } => &[Resource::Calls, Resource::Cellular, Resource::Microphone],
        Request::Sms { .. } => &[Resource::MessagesSend, Resource::Cellular],
    }
}
fn owned_request(request: &Request) -> Request {
    match request {
        Request::Dial { number } => Request::Dial { number: *number },
        Request::Sms { number, text } => Request::Sms {
            number: *number,
            text: *text,
        },
    }
}
pub(super) fn same_request(a: &Request, b: &Request) -> bool {
    match (a, b) {
        (Request::Dial { number: a }, Request::Dial { number: b }) => a == b,
        (
            Request::Sms {
                number: a,
                text: at,
            },
            Request::Sms {
                number: b,
                text: bt,
            },
        ) => a == b && at == bt,
        _ => false,
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// Called by the supervisor before EL0. Randomness and journal warmup
    /// happen here, never in mint/query/submit syscalls. 64 reservations total.
    pub fn prepare_telephony_intents(&mut self, owner: AppId) -> Result<(), AppError> {
        self.key()?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        // A valid warm cache already proves the current journal format. Do
        // not reread/decrypt its index for each Calls/Messages event. Legacy
        // caches remain readable but still require the explicit migration.
        if !self
            .telephony
            .cache
            .as_ref()
            .is_some_and(|cache| cache.scope == scope && cache.current_format)
        {
            self.migrate_communication_journal()?;
            self.warm_telephony_requests()?;
        }
        let mut count = self
            .telephony
            .prepared
            .iter()
            .flatten()
            .filter(|p| p.owner == owner && !p.issued)
            .count();
        let mut attempts = 0;
        while count < 8 {
            if self
                .telephony
                .prepared
                .iter()
                .flatten()
                .filter(|p| p.owner == owner)
                .count()
                >= 16
            {
                return Err(AppError::Capacity);
            }
            attempts += 1;
            if attempts > 32 {
                return Err(AppError::Authentication);
            }
            let slot = self
                .telephony
                .prepared
                .iter()
                .position(Option::is_none)
                .ok_or(AppError::Capacity)?;
            let mut bytes = [0; 16];
            gen_crypto::random(&mut bytes)?;
            let intent = IntentId::from_bytes(bytes)?;
            if self
                .telephony
                .prepared
                .iter()
                .flatten()
                .any(|p| p.intent == intent)
            {
                continue;
            }
            self.telephony.prepared[slot] = Some(PreparedIntent {
                owner,
                intent,
                issued: false,
            });
            count += 1;
        }
        Ok(())
    }
    /// One scoped disk lookup per background passage. The syscall only queues
    /// misses; this worker performs AEAD and caches authenticated positive or
    /// negative facts. A failed lookup never becomes a permissive absence.
    pub fn service_telephony_intent_queries(&mut self) -> Result<bool, AppError> {
        let Some(slot) = self.telephony.lookups.iter().position(Option::is_some) else {
            return Ok(false);
        };
        let query = self.telephony.lookups[slot]
            .take()
            .ok_or(AppError::Invalid)?;
        if self.data_scope() != Some(query.scope) || self.execution_session != query.epoch {
            return Ok(true);
        }
        self.key()?;
        self.checkpoint()?;
        let status = self.dynamic_intent_status(query.owner, query.intent)?;
        self.checkpoint()?;
        let cache = self
            .telephony
            .cache
            .as_mut()
            .filter(|c| c.scope == query.scope && c.dynamic)
            .ok_or(AppError::StaleInstance)?;
        cache.remember_lookup(query.owner, query.intent, status)?;
        Ok(true)
    }
    pub fn next_telephony_intent(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        now: u64,
    ) -> Result<IntentId, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        let entry = self
            .telephony
            .prepared
            .iter_mut()
            .flatten()
            .find(|p| p.owner == owner && !p.issued)
            .ok_or(AppError::Busy)?;
        entry.issued = true;
        Ok(entry.intent)
    }
    pub fn telephony_intent_status(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        intent: IntentId,
        now: u64,
    ) -> Result<Option<IntentStatus>, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        let cache = self
            .telephony
            .cache
            .as_ref()
            .filter(|c| c.scope == scope)
            .ok_or(AppError::Busy)?;
        if let Some(status) = cache.status(owner, intent) {
            return Ok(Some(status));
        }
        if self
            .telephony
            .queue
            .iter()
            .any(|e| e.owner == owner && e.scope == scope && e.intent == Some(intent))
            || self
                .telephony
                .handoffs
                .iter()
                .flatten()
                .any(|e| e.owner == owner && e.scope == scope && e.intent == Some(intent))
        {
            return Ok(Some(IntentStatus {
                phase: IntentPhase::Queued,
                journal: None,
            }));
        }
        if self
            .telephony
            .prepared
            .iter()
            .flatten()
            .any(|p| p.owner == owner && p.intent == intent && p.issued)
        {
            Ok(None)
        } else if cache.dynamic && !cache.negative(owner, intent) {
            if !self
                .telephony
                .lookups
                .iter()
                .flatten()
                .any(|q| q.owner == owner && q.scope == scope && q.intent == intent)
            {
                let slot = self
                    .telephony
                    .lookups
                    .iter_mut()
                    .find(|q| q.is_none())
                    .ok_or(AppError::Busy)?;
                *slot = Some(IntentLookup {
                    owner,
                    intent,
                    scope,
                    epoch: self.execution_session,
                });
            }
            Err(AppError::Busy)
        } else {
            Err(AppError::StaleInstance)
        }
    }
    /// Explicit abandonment of an unused intention. A queued or durable intent
    /// is never canceled here and never silently exchanged for a new token.
    pub fn cancel_telephony_intent(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        intent: IntentId,
        now: u64,
    ) -> Result<(), AppError> {
        if self
            .telephony_intent_status(manager, instance, intent, now)?
            .is_some()
        {
            return Err(AppError::Busy);
        }
        let owner = self.caller(manager, instance)?;
        let slot = self
            .telephony
            .prepared
            .iter()
            .position(|p| {
                p.as_ref()
                    .is_some_and(|p| p.owner == owner && p.intent == intent && p.issued)
            })
            .ok_or(AppError::StaleInstance)?;
        self.telephony.prepared[slot] = None;
        Ok(())
    }
    pub fn submit_telephony_intent(
        &mut self,
        manager: &mut ApplicationManager,
        instance: AppInstanceId,
        intent: IntentId,
        request: Request,
        now: u64,
    ) -> Result<u64, AppError> {
        request.validate()?;
        let status = self.telephony_intent_status(manager, instance, intent, now)?;
        if let Some(status) = status {
            // Durable cache deliberately contains identities, not private
            // payloads. A submit cannot claim to have accepted this Request
            // without comparing it: reconcile through status instead. This is
            // memory-only and avoids loading or hashing a journal from SVC.
            if status.journal.is_some() {
                return Err(AppError::Busy);
            }
            let owner = self.caller(manager, instance)?;
            let scope = self.data_scope().ok_or(AppError::Locked)?;
            return self
                .telephony
                .queue
                .iter()
                .find(|e| e.owner == owner && e.scope == scope && e.intent == Some(intent))
                .map(|e| {
                    if same_request(&e.request, &request) {
                        Ok(e.id)
                    } else {
                        Err(AppError::Invalid)
                    }
                })
                .or_else(|| {
                    self.telephony
                        .handoffs
                        .iter()
                        .flatten()
                        .find(|e| e.owner == owner && e.scope == scope && e.intent == Some(intent))
                        .map(|e| {
                            if same_request(&e.request, &request) {
                                Ok(e.id)
                            } else {
                                Err(AppError::Invalid)
                            }
                        })
                })
                .unwrap_or(Err(AppError::Busy));
        }
        let owner = self.caller(manager, instance)?;
        let slot = self
            .telephony
            .prepared
            .iter()
            .position(|p| {
                p.as_ref()
                    .is_some_and(|p| p.owner == owner && p.intent == intent && p.issued)
            })
            .ok_or(AppError::Denied)?;
        let id = self.submit_request(manager, instance, Some(intent), request, now)?;
        self.telephony.prepared[slot] = None;
        Ok(id)
    }
    /// Authenticated, bounded memory-only query. It does not consume Once
    /// permission and does not decrypt journal pages from a syscall handler.
    pub fn telephony_pending_request(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        request: &Request,
        now: u64,
    ) -> Result<bool, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        request.validate()?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        let cache = self
            .telephony
            .cache
            .as_ref()
            .filter(|cache| cache.scope == scope)
            .ok_or(AppError::Busy)?;
        Ok(cache.matches(owner, request)
            || self.telephony.queue.iter().any(|entry| {
                entry.owner == owner
                    && entry.scope == scope
                    && entry.intent.is_none()
                    && same_request(&entry.request, request)
            })
            || self.telephony.handoffs.iter().flatten().any(|entry| {
                entry.owner == owner
                    && entry.scope == scope
                    && entry.intent.is_none()
                    && same_request(&entry.request, request)
            }))
    }
    /// Supervisor acknowledges abandonment before persistence. A successful
    /// intent commit retires the matching guard automatically. Never exposed
    /// to EL0; releasing it is not a modem retry or a journal status change.
    pub fn release_telephony_handoff(&mut self, id: u64) {
        for handoff in &mut self.telephony.handoffs {
            if handoff.as_ref().is_some_and(|entry| entry.id == id) {
                *handoff = None;
            }
        }
    }
    /// Returns a local queue identity, not a modem call/message identity.
    /// This operation copies no user pointers and performs no I/O or crypto.
    pub fn submit_telephony_request(
        &mut self,
        manager: &mut ApplicationManager,
        instance: AppInstanceId,
        request: Request,
        now: u64,
    ) -> Result<u64, AppError> {
        self.submit_request(manager, instance, None, request, now)
    }
    fn submit_request(
        &mut self,
        manager: &mut ApplicationManager,
        instance: AppInstanceId,
        intent: Option<IntentId>,
        request: Request,
        now: u64,
    ) -> Result<u64, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        if !self.setup_complete {
            return Err(AppError::Locked);
        }
        request.validate()?;
        if self.telephony.len == CAPACITY {
            return Err(AppError::Busy);
        }
        let next_id = self
            .telephony
            .next_id
            .checked_add(1)
            .filter(|id| *id <= i64::MAX as u64)
            .ok_or(AppError::Capacity)?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        let mut leases = [const { None }; 3];
        for (slot, resource) in leases.iter_mut().zip(required(&request)) {
            *slot = Some(
                manager
                    .trusted_policy_mut()
                    .open(instance.subject, *resource, now)
                    .map_err(|_| AppError::Denied)?,
            );
        }
        if intent.is_none() && self.telephony_pending_request(manager, instance, &request, now)? {
            return Err(AppError::Busy);
        }
        let stamp = manager
            .policy()
            .authorization_stamp(instance.subject)
            .ok_or(AppError::StaleInstance)?;
        let id = self.telephony.next_id;
        let pending = Pending {
            id,
            epoch: manager.policy().privacy_revision(),
            owner,
            request,
            intent,
            instance,
            scope,
            stamp,
            leases,
        };
        self.telephony
            .queue
            .push(pending)
            .map_err(|_| AppError::Busy)?;
        self.telephony.len += 1;
        self.telephony.next_id = next_id;
        Ok(id)
    }
    /// Consume authorization immediately before handing a request to the
    /// radio actor. Revoked/stopped/switched-scope requests are erased, not run.
    /// The bounded queue limits discarded work to eight entries per call.
    pub fn take_telephony_request(
        &mut self,
        manager: &mut ApplicationManager,
        now: u64,
    ) -> Result<Option<Submission>, AppError> {
        if let Err(error) = self.clock(now).and_then(|()| self.key().map(|_| ())) {
            self.telephony.clear();
            return Err(error);
        }
        if self.telephony.len == 0 {
            return Ok(None);
        }
        let handoff_slot = self
            .telephony
            .handoffs
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Busy)?;
        while let Some(pending) = self.telephony.pop() {
            if self.caller(manager, pending.instance) != Ok(pending.owner)
                || self.data_scope() != Some(pending.scope)
                || manager.policy().privacy_revision() != pending.epoch
                || manager
                    .policy()
                    .authorization_stamp(pending.instance.subject)
                    .as_ref()
                    != Some(&pending.stamp)
                || required(&pending.request).iter().any(|resource| {
                    manager
                        .policy()
                        .blocked_reason(pending.instance.subject, *resource, now)
                        .is_some()
                })
            {
                continue;
            }
            for lease in pending.leases.iter().flatten() {
                manager
                    .trusted_policy_mut()
                    .authorize(pending.instance.subject, lease, now)
                    .map_err(|_| AppError::Denied)?;
            }
            let resources = required(&pending.request);
            let expires_at = resources
                .iter()
                .filter_map(|resource| {
                    manager
                        .policy()
                        .rule(pending.instance.subject, *resource)
                        .expires_at
                })
                .min();
            let foreground = resources.iter().any(|resource| {
                manager
                    .policy()
                    .rule(pending.instance.subject, *resource)
                    .mode
                    == Mode::Foreground
            });
            let admission = Admission {
                instance: pending.instance,
                owner: pending.owner,
                scope: pending.scope,
                stamp: pending.stamp,
                epoch: pending.epoch,
                issued_at: now,
                expires_at,
                foreground,
                resources,
            };
            self.telephony.handoffs[handoff_slot] = Some(Handoff {
                id: pending.id,
                owner: pending.owner,
                scope: pending.scope,
                request: owned_request(&pending.request),
                intent: pending.intent,
            });
            return Ok(Some(Submission {
                id: pending.id,
                epoch: pending.epoch,
                owner: pending.owner,
                request: pending.request,
                intent: pending.intent,
                admission,
            }));
        }
        Ok(None)
    }
    pub fn telephony_pending(&self) -> bool {
        self.telephony.len != 0 || self.telephony.lookups.iter().any(Option::is_some)
    }
    /// Revalidate immediately before every continuation I/O. A service must
    /// discard its operation when false, including any not-yet-sent fragments.
    /// Existing policy epoch semantics are preserved: switching away and back
    /// never revives the previous operation, even for an Always rule.
    pub fn validate_telephony_admission(
        &self,
        admission: &Admission,
        manager: &ApplicationManager,
        now: u64,
    ) -> bool {
        if now < admission.issued_at
            || now < self.last_time
            || admission.expires_at.is_some_and(|deadline| now >= deadline)
            || self.caller(manager, admission.instance) != Ok(admission.owner)
            || self.data_scope() != Some(admission.scope)
            || manager.policy().privacy_revision() != admission.epoch
            || manager
                .policy()
                .authorization_stamp(admission.instance.subject)
                .as_ref()
                != Some(&admission.stamp)
            || (admission.foreground
                && manager.policy().foreground() != Some(admission.instance.subject))
        {
            return false;
        }
        admission.resources.iter().all(|resource| {
            let policy = manager.policy();
            match policy.blocked_reason(admission.instance.subject, *resource, now) {
                None => true,
                // The initial take consumed the grant. This token continues
                // that same operation only; another take remains forbidden.
                Some(gen_policy::Reason::Exhausted) => {
                    policy.rule(admission.instance.subject, *resource).mode == Mode::Once
                }
                _ => false,
            }
        })
    }
}
