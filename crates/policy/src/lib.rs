//! Allocation-free reference monitor. Only the trusted supervisor owns `Policy`.
//! Callers and time MUST be supplied by that supervisor, never by an application.
//! Rust types are not a substitute for a hardware privilege boundary.
#![no_std]
#![forbid(unsafe_code)]

mod action_consent;
#[cfg(test)]
mod exhaustion_tests;

pub use gen_app_contract::{Mode, Permissions, RESOURCE_COUNT, Resource, Rule, Subject as App};
pub const APP_COUNT: usize = gen_app_contract::APP_CAPACITY;
pub const AUDIT_CAPACITY: usize = 128;
pub const SHARE_CAPACITY: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    NoGrant,
    Locked,
    KillSwitch,
    Background,
    Expired,
    Revoked,
    WrongSubject,
    ClockRollback,
    Exhausted,
    InvalidExpiry,
    ShareNotGranted,
    SameRecipient,
    ShareTableFull,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventKind {
    RuleChanged(Rule),
    AccessAllowed,
    AccessDenied(Reason),
    Locked,
    Unlocked,
    KillEnabled,
    KillDisabled,
    ForegroundChanged,
    EmergencyStop,
    ShareGranted { expires_at: u64 },
    ShareRevoked,
    ShareAllowed,
    ShareDenied(Reason),
    ClockFault,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataClass {
    Text,
    Photo,
    Location,
    Contact,
    /// Arbitrary app-owned scalar data, not a claim that its contents are public.
    ActionPayload,
}

impl DataClass {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "photo" => Some(Self::Photo),
            "location" => Some(Self::Location),
            "contact" => Some(Self::Contact),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuditEvent {
    pub sequence: u64,
    pub time: u64,
    pub app: Option<App>,
    pub resource: Option<Resource>,
    pub kind: EventKind,
    pub recipient: Option<App>,
    pub data_class: Option<DataClass>,
}

/// No payload, coordinates, image, or microphone data is retained here.
#[derive(Clone)]
pub struct AuditLog {
    entries: [Option<AuditEvent>; AUDIT_CAPACITY],
    next: usize,
    len: usize,
    overwritten: u64,
    sequence: u64,
}

impl AuditLog {
    const fn new() -> Self {
        Self {
            entries: [None; AUDIT_CAPACITY],
            next: 0,
            len: 0,
            overwritten: 0,
            sequence: 0,
        }
    }
    fn push(&mut self, mut event: AuditEvent) {
        self.sequence = self.sequence.saturating_add(1);
        event.sequence = self.sequence;
        self.entries[self.next] = Some(event);
        self.next = (self.next + 1) % AUDIT_CAPACITY;
        if self.len == AUDIT_CAPACITY {
            self.overwritten = self.overwritten.saturating_add(1);
        } else {
            self.len += 1;
        }
    }
    pub const fn len(&self) -> usize {
        self.len
    }
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub const fn overwritten(&self) -> u64 {
        self.overwritten
    }
    pub fn newest(&self, offset: usize) -> Option<&AuditEvent> {
        if offset >= self.len {
            return None;
        }
        self.entries[(self.next + AUDIT_CAPACITY - 1 - offset) % AUDIT_CAPACITY].as_ref()
    }
}

#[derive(Clone, Copy)]
struct Slot {
    rule: Rule,
    generation: u64,
    remaining: Option<u32>,
}
impl Slot {
    const EMPTY: Self = Self {
        rule: Rule::DENY,
        generation: 0,
        remaining: None,
    };
}

/// A supervisor-local handle. Not clonable, constructible, or serializable by apps.
/// Validate it on EVERY operation; holding it is not continuing authorization.
#[derive(Debug)]
pub struct Lease {
    app: App,
    resource: Resource,
    generation: u64,
    epoch: u64,
}
/// Read-only revocation stamp. This grants no access and cannot be manufactured
/// by a caller; a changed rule invalidates reviews even after reauthorization.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthorizationStamp {
    epoch: u64,
    generations: [u64; RESOURCE_COUNT],
}

#[derive(Clone, Copy)]
struct ShareGrant {
    sender: App,
    recipient: App,
    class: DataClass,
    expires_at: u64,
}

#[derive(Clone)]
pub struct Policy {
    identities: [u64; APP_COUNT],
    registered: [bool; APP_COUNT],
    declared: [Permissions; APP_COUNT],
    slots: [[Slot; RESOURCE_COUNT]; APP_COUNT],
    kills: [bool; RESOURCE_COUNT],
    shares: [Option<ShareGrant>; SHARE_CAPACITY],
    locked: bool,
    foreground: Option<App>,
    epoch: u64,
    // Separate access-handle invalidation from retirement of displayed data.
    // Zero is a terminal exhaustion state, never a reusable revision.
    privacy_revision: u64,
    next_expiry: u64,
    // Conservative provenance: a lease or trusted system read may have produced
    // private data. Never cleared on focus changes, kills, or lease exhaustion.
    issued_resources: u32,
    last_time: u64,
    faulted: bool,
    audit: AuditLog,
}

impl Default for Policy {
    fn default() -> Self {
        Self::new()
    }
}

impl Policy {
    /// Trusted action broker only: exact peer/action consent was checked by the
    /// supervisor. This is not the generic sharing API and never grants a rule.
    pub fn authorize_action_transfer(
        &mut self,
        sender: App,
        recipient: App,
        now: u64,
    ) -> Result<(), Reason> {
        let result = (|| {
            if sender == recipient || !self.is_registered(recipient) {
                return Err(Reason::WrongSubject);
            }
            let lease = self.open(sender, Resource::DataShare, now)?;
            self.validate(sender, &lease, now)?;
            self.consume(&lease);
            Ok(())
        })();
        self.share_event(
            now,
            sender,
            recipient,
            DataClass::ActionPayload,
            match result {
                Ok(()) => EventKind::ShareAllowed,
                Err(e) => EventKind::ShareDenied(e),
            },
        );
        result
    }
    pub fn authorization_stamp(&self, app: App) -> Option<AuthorizationStamp> {
        self.is_registered(app).then(|| AuthorizationStamp {
            epoch: self.epoch,
            generations: self.slots[app.index()].map(|s| s.generation),
        })
    }
    pub const fn new() -> Self {
        assert!(RESOURCE_COUNT <= u32::BITS as usize);
        Self {
            identities: {
                let mut v = [0; APP_COUNT];
                v[0] = 1;
                v[1] = 1;
                v[2] = 1;
                v[3] = 1;
                v[4] = 1;
                v[5] = 1;
                v
            },
            registered: {
                let mut v = [false; APP_COUNT];
                v[0] = true;
                v[1] = true;
                v[2] = true;
                v[3] = true;
                v[4] = true;
                v[5] = true;
                v
            },
            declared: {
                let mut v = [Permissions::NONE; APP_COUNT];
                v[0] = Permissions::ALL;
                v[1] = Permissions::ALL;
                v[2] = Permissions::ALL;
                v[3] = App::Phone.builtin_permissions();
                v[4] = App::Contacts.builtin_permissions();
                v[5] = App::Messages.builtin_permissions();
                v
            },
            slots: [[Slot::EMPTY; RESOURCE_COUNT]; APP_COUNT],
            kills: [false; RESOURCE_COUNT],
            shares: [None; SHARE_CAPACITY],
            locked: true,
            foreground: None,
            epoch: 0,
            privacy_revision: 1,
            issued_resources: 0,
            next_expiry: 0,
            last_time: 0,
            faulted: false,
            audit: AuditLog::new(),
        }
    }
    pub fn is_registered(&self, app: App) -> bool {
        self.registered[app.index()] && self.identities[app.index()] == app.generation()
    }
    pub fn declared(&self, app: App) -> Permissions {
        if self.is_registered(app) {
            self.declared[app.index()]
        } else {
            Permissions::NONE
        }
    }
    pub fn register(&mut self, permissions: Permissions, now: u64) -> Result<App, Reason> {
        self.observe_time(now)?;
        let index = (App::BUILTIN.len()..APP_COUNT)
            .find(|i| !self.registered[*i] && self.identities[*i] < u64::MAX)
            .ok_or(Reason::Exhausted)?;
        self.identities[index] += 1;
        self.registered[index] = true;
        self.declared[index] = permissions;
        self.slots[index] = [Slot::EMPTY; RESOURCE_COUNT];
        App::new(index, self.identities[index]).ok_or(Reason::Exhausted)
    }
    pub fn unregister(&mut self, app: App, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        if !self.is_registered(app) || app.index() < App::BUILTIN.len() {
            return Err(Reason::WrongSubject);
        }
        if !self.locked {
            self.revoke_private()?;
        }
        self.registered[app.index()] = false;
        self.declared[app.index()] = Permissions::NONE;
        self.slots[app.index()] = [Slot::EMPTY; RESOURCE_COUNT];
        for grant in &mut self.shares {
            if grant.is_some_and(|g| g.sender == app || g.recipient == app) {
                *grant = None;
            }
        }
        if self.foreground == Some(app) {
            self.foreground = None;
        }
        self.invalidate_all()
    }
    pub fn update_declarations(
        &mut self,
        app: App,
        permissions: Permissions,
        now: u64,
    ) -> Result<(), Reason> {
        self.observe_time(now)?;
        if !self.is_registered(app) {
            return Err(Reason::WrongSubject);
        }
        for resource in Resource::ALL {
            if !permissions.contains(resource) {
                self.set_rule(app, resource, Rule::DENY, now)?;
            }
        }
        self.declared[app.index()] = permissions;
        self.invalidate_all()
    }
    pub const fn locked(&self) -> bool {
        self.locked
    }
    pub const fn faulted(&self) -> bool {
        self.faulted
    }
    pub const fn foreground(&self) -> Option<App> {
        self.foreground
    }
    pub fn killed(&self, resource: Resource) -> bool {
        self.kills[resource.index()]
    }
    pub fn rule(&self, app: App, resource: Resource) -> Rule {
        if self.is_registered(app) {
            self.slots[app.index()][resource.index()].rule
        } else {
            Rule::DENY
        }
    }
    pub const fn audit(&self) -> &AuditLog {
        &self.audit
    }
    /// Revision of previously authorized private content. This is not an access
    /// token or the audit cursor: foreground switches still revoke leases but
    /// do not revoke the trusted compositor's retained application previews.
    /// Locks, administrative revocations, expiry and faults retire old pixels.
    /// Restoring policy while locked does not invalidate the public lock cover.
    pub const fn privacy_revision(&self) -> u64 {
        self.privacy_revision
    }

    /// Whether this policy has ever issued access or recorded a trusted system
    /// read of the resource. False is evidence of absence only when every system
    /// publication uses `note_system_read`; true grants no current access.
    pub fn resource_was_issued(&self, resource: Resource) -> bool {
        self.issued_resources & (1u32 << resource.index()) != 0
    }

    /// Record provenance before a trusted supervisor publishes private system
    /// data (for example, message notifications) without an application lease.
    ///
    /// The supervisor must independently authorize the read, observe time and
    /// check its scope. This is not an application authorization API: it grants
    /// no rule, lease or right, and does not consume an existing grant. Refused
    /// reads leave provenance unchanged. A successful call monotonically marks
    /// the resource, so a later kill retires its previously published pixels
    /// even after focus changes, policy restoration or reauthorization.
    ///
    /// Call before publication under the same ownership as policy mutations;
    /// neither a retained projection nor a successful call survives revocation.
    pub fn note_system_read(&mut self, resource: Resource) -> Result<(), Reason> {
        if self.locked {
            return Err(Reason::Locked);
        }
        if self.killed(resource) {
            return Err(Reason::KillSwitch);
        }
        self.issued_resources |= 1u32 << resource.index();
        Ok(())
    }

    fn revoke_private(&mut self) -> Result<(), Reason> {
        if self.privacy_revision != 0
            && let Some(revision) = self.privacy_revision.checked_add(1)
        {
            self.privacy_revision = revision;
            return Ok(());
        }
        self.privacy_revision = 0;
        self.locked = true;
        self.kills.fill(true);
        self.shares.fill(None);
        Err(Reason::Exhausted)
    }

    fn note_expiry(&mut self, expiry: Option<u64>) {
        if let Some(expiry) = expiry
            && (self.next_expiry == 0 || expiry < self.next_expiry)
        {
            self.next_expiry = expiry;
        }
    }

    // Constant-time until a deadline is due, then one bounded scan of existing
    // policy slots. No per-frame work, allocations or extra expiry queue.
    fn expire_private(&mut self, now: u64) -> Result<(), Reason> {
        if self.next_expiry == 0 || now < self.next_expiry {
            return Ok(());
        }
        let deadlines = self
            .slots
            .iter()
            .flatten()
            .filter(|slot| slot.rule.mode != Mode::Deny)
            .filter_map(|slot| slot.rule.expires_at)
            .chain(self.shares.iter().flatten().map(|grant| grant.expires_at));
        let mut expired = false;
        let mut next = 0;
        for deadline in deadlines {
            expired |= self.last_time < deadline && deadline <= now;
            if deadline > now && (next == 0 || deadline < next) {
                next = deadline;
            }
        }
        self.next_expiry = next;
        if expired && !self.locked {
            self.revoke_private()?;
        }
        Ok(())
    }

    fn event(&mut self, now: u64, app: Option<App>, resource: Option<Resource>, kind: EventKind) {
        self.audit.push(AuditEvent {
            sequence: 0,
            time: now,
            app,
            resource,
            kind,
            recipient: None,
            data_class: None,
        });
    }
    fn share_event(
        &mut self,
        now: u64,
        sender: App,
        recipient: App,
        class: DataClass,
        kind: EventKind,
    ) {
        self.audit.push(AuditEvent {
            sequence: 0,
            time: now,
            app: Some(sender),
            resource: Some(Resource::DataShare),
            kind,
            recipient: Some(recipient),
            data_class: Some(class),
        });
    }
    /// Trusted supervisor clock observation, shared by every timed service.
    /// A rollback permanently closes this monitor, including non-lease services.
    pub fn observe_time(&mut self, now: u64) -> Result<(), Reason> {
        if self.privacy_revision == 0 {
            return Err(Reason::Exhausted);
        }
        if self.faulted {
            return Err(Reason::ClockRollback);
        }
        if now < self.last_time {
            let _ = self.revoke_private();
            self.faulted = true;
            self.locked = true;
            self.kills.fill(true);
            self.shares.fill(None);
            self.event(self.last_time, None, None, EventKind::ClockFault);
            return Err(Reason::ClockRollback);
        }
        self.expire_private(now)?;
        self.last_time = now;
        Ok(())
    }
    /// Read-only views may reject stale time without mutating the monitor.
    pub fn time_valid(&self, now: u64) -> bool {
        self.privacy_revision != 0 && !self.faulted && now >= self.last_time
    }
    fn invalidate_all(&mut self) -> Result<(), Reason> {
        match self.epoch.checked_add(1) {
            Some(epoch) => {
                self.epoch = epoch;
                Ok(())
            }
            None => {
                self.revoke_private()?;
                self.locked = true;
                self.kills.fill(true);
                Err(Reason::Exhausted)
            }
        }
    }
    pub fn set_rule(
        &mut self,
        app: App,
        resource: Resource,
        rule: Rule,
        now: u64,
    ) -> Result<(), Reason> {
        self.observe_time(now)?;
        if !self.is_registered(app) {
            return Err(Reason::WrongSubject);
        }
        if rule.mode != Mode::Deny && !self.declared(app).contains(resource) {
            return Err(Reason::NoGrant);
        }
        if rule.mode != Mode::Deny && rule.expires_at.is_some_and(|deadline| deadline <= now) {
            return Err(Reason::InvalidExpiry);
        }
        if !self.locked {
            self.revoke_private()?;
        }
        let slot = &mut self.slots[app.index()][resource.index()];
        let Some(generation) = slot.generation.checked_add(1) else {
            slot.rule = Rule::DENY;
            slot.remaining = Some(0);
            return Err(Reason::Exhausted);
        };
        *slot = Slot {
            rule: if rule.mode == Mode::Deny {
                Rule::DENY
            } else {
                rule
            },
            generation,
            remaining: if rule.mode == Mode::Once {
                Some(1)
            } else {
                None
            },
        };
        if rule.mode != Mode::Deny {
            self.note_expiry(rule.expires_at);
        }
        self.event(
            now,
            Some(app),
            Some(resource),
            EventKind::RuleChanged(self.rule(app, resource)),
        );
        Ok(())
    }
    pub fn set_locked(&mut self, locked: bool, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        if self.locked != locked {
            if locked {
                self.revoke_private()?;
            }
            self.invalidate_all()?;
            self.locked = locked;
            self.event(
                now,
                None,
                None,
                if locked {
                    EventKind::Locked
                } else {
                    EventKind::Unlocked
                },
            );
        }
        Ok(())
    }
    pub fn set_foreground(&mut self, app: Option<App>, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        if app.is_some_and(|a| !self.is_registered(a)) {
            return Err(Reason::WrongSubject);
        }
        if self.foreground != app {
            // Even switching away and back must not revive old handles.
            self.invalidate_all()?;
            self.foreground = app;
            self.event(now, app, None, EventKind::ForegroundChanged);
        }
        Ok(())
    }
    pub fn set_kill(&mut self, resource: Resource, killed: bool, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        if self.kills[resource.index()] != killed {
            if killed && !self.locked && self.resource_was_issued(resource) {
                self.revoke_private()?;
            }
            self.invalidate_all()?;
            self.kills[resource.index()] = killed;
            self.event(
                now,
                None,
                Some(resource),
                if killed {
                    EventKind::KillEnabled
                } else {
                    EventKind::KillDisabled
                },
            );
        }
        Ok(())
    }
    pub fn emergency_stop(&mut self, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        self.revoke_private()?;
        self.locked = true;
        self.kills.fill(true);
        self.shares.fill(None);
        for app in &mut self.slots {
            for slot in app {
                slot.rule = Rule::DENY;
                slot.remaining = None;
            }
        }
        self.invalidate_all()?;
        self.event(now, None, None, EventKind::EmergencyStop);
        Ok(())
    }

    /// Read-only status for UI. Authorization still uses `observe_time` and a lease.
    pub fn blocked_reason(&self, app: App, resource: Resource, now: u64) -> Option<Reason> {
        if !self.is_registered(app) {
            return Some(Reason::Revoked);
        }
        if !self.declared(app).contains(resource) {
            return Some(Reason::NoGrant);
        }
        if !self.time_valid(now) {
            return Some(Reason::ClockRollback);
        }
        if self.killed(resource) {
            return Some(Reason::KillSwitch);
        }
        if self.locked {
            return Some(Reason::Locked);
        }
        let slot = self.slots[app.index()][resource.index()];
        if slot.rule.mode == Mode::Deny {
            return Some(Reason::NoGrant);
        }
        if slot.rule.expires_at.is_some_and(|deadline| now >= deadline) {
            return Some(Reason::Expired);
        }
        if slot.remaining == Some(0) {
            return Some(Reason::Exhausted);
        }
        if slot.rule.mode == Mode::Foreground && self.foreground != Some(app) {
            return Some(Reason::Background);
        }
        None
    }
    pub fn open(&mut self, app: App, resource: Resource, now: u64) -> Result<Lease, Reason> {
        let result = self
            .observe_time(now)
            .and_then(|()| self.blocked_reason(app, resource, now).map_or(Ok(()), Err));
        if let Err(reason) = result {
            self.event(
                self.last_time,
                Some(app),
                Some(resource),
                EventKind::AccessDenied(reason),
            );
            return Err(reason);
        }
        self.issued_resources |= 1u32 << resource.index();
        Ok(Lease {
            app,
            resource,
            generation: self.slots[app.index()][resource.index()].generation,
            epoch: self.epoch,
        })
    }
    fn validate(&mut self, caller: App, lease: &Lease, now: u64) -> Result<(), Reason> {
        self.observe_time(now)?;
        if caller != lease.app {
            return Err(Reason::WrongSubject);
        }
        if !self.is_registered(caller) {
            return Err(Reason::Revoked);
        }
        if self.epoch != lease.epoch
            || self.slots[caller.index()][lease.resource.index()].generation != lease.generation
        {
            return Err(Reason::Revoked);
        }
        self.blocked_reason(caller, lease.resource, now)
            .map_or(Ok(()), Err)
    }
    fn consume(&mut self, lease: &Lease) {
        if let Some(remaining) =
            &mut self.slots[lease.app.index()][lease.resource.index()].remaining
        {
            *remaining = remaining.saturating_sub(1);
        }
    }
    pub fn authorize(&mut self, caller: App, lease: &Lease, now: u64) -> Result<(), Reason> {
        let result = self.validate(caller, lease, now).and_then(|()| {
            if lease.resource == Resource::DataShare {
                Err(Reason::ShareNotGranted)
            } else {
                Ok(())
            }
        });
        if result.is_ok() {
            self.consume(lease);
        }
        self.event(
            self.last_time,
            Some(caller),
            Some(lease.resource),
            match result {
                Ok(()) => EventKind::AccessAllowed,
                Err(reason) => EventKind::AccessDenied(reason),
            },
        );
        result
    }
    /// Local widget copy boundary, used only by the trusted publication broker
    /// after validating the manifest field and its individual user consent.
    /// This does not authorize an application recipient or a cloud transfer.
    pub fn authorize_widget_publication(
        &mut self,
        caller: App,
        lease: &Lease,
        now: u64,
    ) -> Result<(), Reason> {
        let result = self.validate(caller, lease, now).and_then(|()| {
            if lease.resource == Resource::DataShare {
                Ok(())
            } else {
                Err(Reason::ShareNotGranted)
            }
        });
        if result.is_ok() {
            self.consume(lease);
        }
        self.event(
            self.last_time,
            Some(caller),
            Some(Resource::DataShare),
            match result {
                Ok(()) => EventKind::AccessAllowed,
                Err(reason) => EventKind::AccessDenied(reason),
            },
        );
        result
    }
    pub fn grant_share(
        &mut self,
        sender: App,
        recipient: App,
        class: DataClass,
        expires_at: u64,
        now: u64,
    ) -> Result<(), Reason> {
        self.observe_time(now)?;
        if !self.is_registered(sender) || !self.is_registered(recipient) {
            return Err(Reason::WrongSubject);
        }
        if sender == recipient {
            return Err(Reason::SameRecipient);
        }
        if expires_at <= now {
            return Err(Reason::InvalidExpiry);
        }
        for grant in &mut self.shares {
            if grant.is_some_and(|g| g.expires_at <= now) {
                *grant = None;
            }
        }
        let index = self
            .shares
            .iter()
            .position(|g| {
                g.is_some_and(|g| {
                    g.sender == sender && g.recipient == recipient && g.class == class
                })
            })
            .or_else(|| self.shares.iter().position(Option::is_none))
            .ok_or(Reason::ShareTableFull)?;
        if !self.locked && self.shares[index].is_some_and(|g| expires_at < g.expires_at) {
            self.revoke_private()?;
        }
        self.shares[index] = Some(ShareGrant {
            sender,
            recipient,
            class,
            expires_at,
        });
        self.note_expiry(Some(expires_at));
        self.share_event(
            now,
            sender,
            recipient,
            class,
            EventKind::ShareGranted { expires_at },
        );
        Ok(())
    }
    pub fn revoke_share(
        &mut self,
        sender: App,
        recipient: App,
        class: DataClass,
        now: u64,
    ) -> Result<(), Reason> {
        self.observe_time(now)?;
        if !self.locked {
            self.revoke_private()?;
        }
        for grant in &mut self.shares {
            if grant
                .is_some_and(|g| g.sender == sender && g.recipient == recipient && g.class == class)
            {
                *grant = None;
            }
        }
        self.share_event(now, sender, recipient, class, EventKind::ShareRevoked);
        Ok(())
    }
    fn validate_share(
        &mut self,
        caller: App,
        lease: &Lease,
        recipient: App,
        class: DataClass,
        now: u64,
    ) -> Result<(), Reason> {
        self.validate(caller, lease, now).and_then(|()| {
            if lease.resource != Resource::DataShare {
                return Err(Reason::ShareNotGranted);
            }
            if !self.is_registered(recipient) {
                return Err(Reason::WrongSubject);
            }
            if caller == recipient {
                return Err(Reason::SameRecipient);
            }
            if self.shares.iter().any(|grant| {
                grant.is_some_and(|g| {
                    g.sender == caller
                        && g.recipient == recipient
                        && g.class == class
                        && now < g.expires_at
                })
            }) {
                Ok(())
            } else {
                Err(Reason::ShareNotGranted)
            }
        })
    }
    /// Check the exact destination before exposing mailbox metadata. This does
    /// not consume a one-shot grant; authorize_share remains mandatory at copy.
    pub fn open_share(
        &mut self,
        caller: App,
        recipient: App,
        class: DataClass,
        now: u64,
    ) -> Result<Lease, Reason> {
        let lease = self.open(caller, Resource::DataShare, now)?;
        if let Err(reason) = self.validate_share(caller, &lease, recipient, class, now) {
            self.share_event(
                self.last_time,
                caller,
                recipient,
                class,
                EventKind::ShareDenied(reason),
            );
            return Err(reason);
        }
        Ok(lease)
    }
    /// The broker must call this instead of `authorize` at its data-copy boundary.
    /// Labels originate in the broker, never in a user-supplied payload header.
    pub fn authorize_share(
        &mut self,
        caller: App,
        lease: &Lease,
        recipient: App,
        class: DataClass,
        now: u64,
    ) -> Result<(), Reason> {
        let result = self.validate_share(caller, lease, recipient, class, now);
        if result.is_ok() {
            self.consume(lease);
        }
        self.share_event(
            self.last_time,
            caller,
            recipient,
            class,
            match result {
                Ok(()) => EventKind::ShareAllowed,
                Err(reason) => EventKind::ShareDenied(reason),
            },
        );
        result
    }
}
