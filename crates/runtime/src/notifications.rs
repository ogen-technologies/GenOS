//! Bounded supervisor-owned notification grouping and persistence. This module
//! does not dispatch an action, open a vault, or grant a resource on activation.
use alloc::vec::Vec;
use gen_app_contract::{AppError, AppId, Text, notifications::*};
use zeroize::Zeroizing;

mod preferences;
pub mod push;
pub(crate) mod requests;

pub const MAX_ENCODED: usize = 12 * 1024;
const _: () = assert!(MAX_ENCODED < gen_crypto::MAX_RECORD);

/// Bounded delivery attempts for one wake/mutation. A suspended schedule never
/// discards the journal fact; a new fact, unlock or explicit refresh wakes it.
pub struct DeliverySchedule {
    deadline: Option<u64>,
    failures: u8,
}
impl Default for DeliverySchedule {
    fn default() -> Self {
        Self {
            deadline: Some(0),
            failures: 0,
        }
    }
}
impl DeliverySchedule {
    pub fn wake(&mut self) {
        if self.deadline.is_none() {
            *self = Self::default();
        }
    }
    pub fn due(&self, now: u64) -> bool {
        self.deadline.is_some_and(|at| now >= at)
    }
    pub fn delay(&self, now: u64) -> Option<u64> {
        self.deadline.map(|at| at.saturating_sub(now))
    }
    pub fn idle(&mut self) {
        self.deadline = None;
        self.failures = 0;
    }
    pub fn completed(&mut self) {
        *self = Self::default();
    }
    pub fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        self.deadline = if self.failures < 6 {
            now.checked_add(1_000_000u64 << (self.failures - 1))
        } else {
            None
        };
    }
}

#[derive(Clone)]
struct Record {
    entry: Entry,
    delivery: u64,
}

// Reserved supervisor identity: it cannot be installed as an application and
// therefore cannot be reached through PRIVATE_READ/WRITE by any app instance.
const OWNER: AppId = {
    let mut bytes = [0; 32];
    bytes[31] = 253;
    AppId(bytes)
};
impl<D: gen_hal::services::BlockDevice> crate::Runtime<D> {
    /// Service-owned native publishers share the durable broker sequence. This
    /// is metadata only, and never authorizes a publication or resets a channel.
    pub fn next_notification_sequence(
        &mut self,
        manager: &gen_apps::ApplicationManager,
        instance: gen_app_contract::AppInstanceId,
        channel: u16,
        now: u64,
    ) -> Result<u64, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        self.key()?;
        self.load_notifications()?
            .next_application_sequence(owner, channel)
    }
    pub fn load_notifications(&mut self) -> Result<Center, AppError> {
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let clear = if self.temporary_data() {
            self.guest
                .read(self.vault.as_mut().ok_or(AppError::Locked)?, scope, id)
        } else {
            match self.store.read(id).map_err(crate::storage) {
                Ok(record) => self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
                    &scope,
                    &id.0,
                    record.revision,
                    &record.bytes,
                ),
                Err(error) => Err(error),
            }
        };
        let mut center = match clear {
            Ok(bytes) => Center::decode(&bytes)?,
            Err(AppError::NotFound) => Center::default(),
            Err(error) => return Err(error),
        };
        self.checkpoint()?;
        self.reconcile_notification_installations(&mut center)?;
        Ok(center)
    }

    pub fn save_notifications(&mut self, center: &Center) -> Result<(), AppError> {
        let (scope, id) = self.private_scope(OWNER, 0)?;
        let clear = center.encode()?;
        let temporary = self.temporary_data();
        if temporary {
            return self.guest.write(
                self.vault.as_mut().ok_or(AppError::Locked)?,
                scope,
                id,
                &clear,
            );
        }
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &clear)?;
        self.checkpoint()?;
        let mut plan = gen_storage::WritePlan::new();
        plan.reserve(id, cipher.len()).map_err(crate::storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(crate::storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put(id, &cipher).map_err(crate::storage)?;
            tx.commit().map_err(crate::storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }

    /// Production delivery boundary: a centre commit precedes its durable
    /// journal ACK. Retry after a crash uses the same journal identity and
    /// cannot increment the count or recreate an already handled notification.
    /// `center` must be reloaded from disk after any error.
    pub fn deliver_communication_notification(
        &mut self,
        id: crate::communication_store::JournalId,
        center: &mut Center,
        messages_allowed: bool,
        calls_allowed: bool,
    ) -> Result<bool, AppError> {
        use crate::communication_store::Kind;
        let record = self.read_communication_record(id)?;
        let allowed = match record.kind {
            Kind::IncomingSms | Kind::OutgoingSms | Kind::IncomingMms | Kind::OutgoingMms => {
                messages_allowed
            }
            Kind::IncomingCall | Kind::OutgoingCall => calls_allowed,
        };
        let changed = allowed && center.publish_communication(&record)?;
        if changed {
            self.save_notifications(center)?;
        }
        self.ack_communication_notification(id)?;
        Ok(changed)
    }
}

#[derive(Clone)]
struct Channel {
    owner: AppId,
    id: u16,
    enabled: bool,
    sequence: u64,
    generation: u64,
    // Revision of the wrapped application key: stable across upgrades, removed
    // at uninstall, and never reused by a later installation or after remount.
    installation_epoch: u64,
    label: Text<48>,
    policy: management::Policy,
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.label.clear();
    }
}
const CHANNELS: usize = 16;
#[derive(Clone)]
pub struct Center {
    channels: [Option<Channel>; CHANNELS],
    entries: [Option<Record>; CAPACITY],
    next_id: u64,
    revision: u64,
    next_generation: u64,
    focus: bool,
    push: bool,
    system_policy: management::Policy,
}
impl Default for Center {
    fn default() -> Self {
        Self {
            entries: core::array::from_fn(|_| None),
            channels: core::array::from_fn(|_| None),
            next_id: 1,
            revision: 0,
            next_generation: 1,
            focus: false,
            push: false,
            system_policy: management::Policy::DEFAULT,
        }
    }
}
impl Center {
    pub fn next_application_sequence(&self, owner: AppId, channel: u16) -> Result<u64, AppError> {
        if channel == 0 {
            return Err(AppError::Invalid);
        }
        self.channels
            .iter()
            .flatten()
            .find(|c| c.owner == owner && c.id == channel)
            .ok_or(AppError::NotFound)?
            .sequence
            .checked_add(1)
            .ok_or(AppError::Capacity)
    }
    pub fn publish_system(
        &mut self,
        code: u16,
        title: &str,
        body: &str,
        at: u64,
    ) -> Result<bool, AppError> {
        if code == 0 {
            return Err(AppError::Invalid);
        }
        let sequence = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.publish(
            Entry {
                token: Token {
                    id: 0,
                    revision: 0,
                    security_epoch: 0,
                },
                source: AppId::Settings,
                target: Target::System { code },
                count: 1,
                at,
                pinned: false,
                private: true,
                title: Text::new(title)?,
                body: Text::new(body)?,
            },
            sequence,
        )
    }
    /// Only a committed journal record may create a communication notification.
    /// No message body is copied here: previews remain in the authenticated
    /// Communication view. Durable call IDs are distinct from live call IDs.
    pub fn publish_communication(
        &mut self,
        record: &crate::communication_store::JournalRecord,
    ) -> Result<bool, AppError> {
        use crate::communication_store::{Kind, State};
        let (source, target, title, body) = match (record.kind, record.state) {
            (Kind::IncomingSms, State::Received) => (
                AppId::Messages,
                Target::Conversation {
                    subscription: record.subscription,
                    conversation: record.id.value(),
                },
                "Nouveau message",
                "Un message est disponible dans Communication.",
            ),
            (Kind::IncomingMms, State::PendingDownload | State::Received) => (
                AppId::Messages,
                Target::Conversation {
                    subscription: record.subscription,
                    conversation: record.id.value(),
                },
                "Message multimédia",
                "Consultez ce message dans Communication.",
            ),
            (Kind::IncomingCall, State::Missed) => (
                AppId::Phone,
                Target::CallHistory {
                    subscription: record.subscription,
                    entry: record.id.value(),
                },
                "Appel manqué",
                "Consultez l’historique dans Communication.",
            ),
            (Kind::OutgoingSms | Kind::OutgoingMms, State::Failed | State::Unknown) => (
                AppId::Messages,
                Target::Conversation {
                    subscription: record.subscription,
                    conversation: record.id.value(),
                },
                "Envoi à vérifier",
                "Consultez son état avant de renouveler l’envoi.",
            ),
            _ => return Ok(false),
        };
        self.publish(
            Entry {
                token: Token {
                    id: 0,
                    revision: 0,
                    security_epoch: 0,
                },
                source,
                target,
                count: 1,
                at: record.at,
                pinned: false,
                private: true,
                title: Text::literal(title),
                body: Text::literal(body),
            },
            record.id.value(),
        )
    }
    /// Idempotence is per source and target. Delivery is the durable monotonic
    /// event sequence supplied by that service, never a UI-generated timestamp.
    pub fn publish(&mut self, mut entry: Entry, delivery: u64) -> Result<bool, AppError> {
        if !entry.target.valid() || delivery == 0 {
            return Err(AppError::Invalid);
        }
        let previous = self.entries.iter().position(|r| {
            r.as_ref()
                .is_some_and(|r| r.entry.source == entry.source && r.entry.target == entry.target)
        });
        if let Some(i) = previous {
            let old = self.entries[i].as_ref().ok_or(AppError::Invalid)?;
            if delivery <= old.delivery {
                return Ok(false);
            }
            entry.token.id = old.entry.token.id;
            entry.count = old.entry.count.saturating_add(1);
        } else {
            entry.token.id = self.next_id;
            entry.count = 1;
        }
        let slot = previous
            .or_else(|| self.entries.iter().position(Option::is_none))
            .or_else(|| {
                self.entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| {
                        r.as_ref()
                            .filter(|r| !r.entry.pinned)
                            .map(|r| (i, r.entry.token.revision))
                    })
                    .min_by_key(|(_, revision)| *revision)
                    .map(|(i, _)| i)
            })
            .ok_or(AppError::Capacity)?;
        let revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let next_id = if previous.is_none() {
            self.next_id.checked_add(1).ok_or(AppError::Capacity)?
        } else {
            self.next_id
        };
        entry.token.revision = revision;
        entry.token.security_epoch = 0;
        entry.private = true;
        self.entries[slot] = Some(Record { entry, delivery });
        self.next_id = next_id;
        self.revision = revision;
        Ok(true)
    }

    pub fn project(&self, unlocked: bool, security_epoch: u64) -> Projection {
        self.project_allowed(unlocked, security_epoch, true, true)
    }

    /// System privacy switches apply even to a center loaded before the switch.
    /// Omitted entries are not copied into the UI projection at all.
    pub fn project_allowed(
        &self,
        unlocked: bool,
        security_epoch: u64,
        messages: bool,
        calls: bool,
    ) -> Projection {
        self.project_filtered(unlocked, security_epoch, messages, calls, |_| true)
    }
    pub fn project_filtered(
        &self,
        unlocked: bool,
        security_epoch: u64,
        messages: bool,
        calls: bool,
        application_allowed: impl Fn(AppId) -> bool,
    ) -> Projection {
        let mut projection = Projection {
            revision: self.revision,
            ..Projection::default()
        };
        for (out, record) in projection.entries.iter_mut().zip(&self.entries) {
            if let Some(record) = record {
                let allowed = match record.entry.target {
                    Target::Conversation { .. } => {
                        messages
                            && self.system_policy.enabled
                            && (unlocked || self.system_policy.on_lock)
                    }
                    Target::Call { .. } | Target::CallHistory { .. } => {
                        calls
                            && self.system_policy.enabled
                            && (unlocked || self.system_policy.on_lock)
                    }
                    Target::System { .. } => {
                        self.system_policy.enabled && (unlocked || self.system_policy.on_lock)
                    }
                    Target::Application {
                        application,
                        channel,
                    } => {
                        application_allowed(application)
                            && self.channels.iter().flatten().any(|c| {
                                c.owner == application
                                    && c.id == channel
                                    && c.enabled
                                    && c.policy.enabled
                                    && (unlocked || c.policy.on_lock)
                            })
                    }
                    Target::Summary {
                        origin: Origin::System,
                    } => true,
                    Target::Summary {
                        origin: Origin::Application,
                    } => application_allowed(record.entry.source),
                };
                if !allowed {
                    continue;
                }
                let mut entry = record.entry.clone();
                entry.token.security_epoch = security_epoch;
                let policy = self.policy(&entry);
                if entry.private && entry.token.revision == self.revision && !self.focus {
                    projection.alert = Some(Alert {
                        token: entry.token,
                        banner: policy.banner,
                        sound: policy.sound,
                        vibration: policy.vibration,
                    });
                }
                if !unlocked || !entry.private {
                    entry.redact();
                }
                *out = Some(entry);
            }
        }
        projection.entries.sort_unstable_by(|a, b| {
            let rank = |e: &Option<Entry>| {
                e.as_ref()
                    .map_or((false, 0), |e| (e.pinned, e.token.revision))
            };
            rank(b).cmp(&rank(a))
        });
        projection
    }

    fn find(&self, token: Token, security_epoch: u64) -> Result<usize, AppError> {
        if security_epoch == 0 || token.security_epoch != security_epoch {
            return Err(AppError::StaleInstance);
        }
        self.entries
            .iter()
            .position(|r| {
                r.as_ref().is_some_and(|r| {
                    r.entry.token.id == token.id && r.entry.token.revision == token.revision
                })
            })
            .ok_or(AppError::StaleInstance)
    }

    pub fn activate(
        &self,
        token: Token,
        security_epoch: u64,
        unlocked: bool,
    ) -> Result<Activation, AppError> {
        let index = self.find(token, security_epoch)?;
        let entry = &self.entries[index]
            .as_ref()
            .ok_or(AppError::NotFound)?
            .entry;
        // A redacted owner has lost its private route. Authentication alone
        // cannot reinterpret its public summary as an application launch; only
        // a fresh authorized load can restore an actionable entry.
        if !entry.private || !entry.target.valid() {
            return Err(AppError::Locked);
        }
        let policy = self.policy(entry);
        if !policy.enabled || !unlocked && !policy.on_lock {
            return Err(AppError::Denied);
        }
        Ok(if unlocked {
            Activation::Open(entry.target)
        } else {
            match entry.target {
                Target::Call { subscription, call } if entry.pinned => {
                    Activation::PublicCall { subscription, call }
                }
                target => Activation::Authenticate(target),
            }
        })
    }

    pub fn dismiss(&mut self, token: Token, security_epoch: u64) -> Result<(), AppError> {
        let index = self.find(token, security_epoch)?;
        if self.entries[index].as_ref().is_some_and(|r| r.entry.pinned) {
            return Err(AppError::Denied);
        }
        let revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.entries[index] = None;
        self.revision = revision;
        Ok(())
    }

    /// Erase private pixels' source data at the same boundary as vault closure.
    /// Durable data can be reloaded only after the next authenticated unlock.
    pub fn redact(&mut self) {
        for r in self.entries.iter_mut().flatten() {
            r.entry.redact();
        }
    }

    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_ENCODED));
        bytes.extend_from_slice(b"OGNC\x04");
        bytes.extend_from_slice(&self.next_id.to_le_bytes());
        bytes.extend_from_slice(&self.revision.to_le_bytes());
        bytes.push(self.entries.iter().flatten().count() as u8);
        for r in self.entries.iter().flatten() {
            let e = &r.entry;
            if !e.private {
                return Err(AppError::Locked);
            }
            for v in [e.token.id, e.token.revision, r.delivery, e.at] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&e.source.0);
            let (tag, first, second) = match e.target {
                Target::Conversation {
                    subscription,
                    conversation,
                } => (1, subscription, conversation),
                Target::Call { subscription, call } => (2, subscription, call),
                Target::CallHistory {
                    subscription,
                    entry,
                } => (4, subscription, entry),
                Target::System { code } => (3, u64::from(code), 0),
                Target::Application {
                    application,
                    channel,
                } if application == e.source => (5, u64::from(channel), 0),
                Target::Application { .. } => return Err(AppError::Invalid),
                Target::Summary { .. } => return Err(AppError::Locked),
            };
            bytes.push(tag);
            bytes.extend_from_slice(&first.to_le_bytes());
            bytes.extend_from_slice(&second.to_le_bytes());
            bytes.extend_from_slice(&e.count.to_le_bytes());
            bytes.push(u8::from(e.pinned));
            for text in [e.title.as_str(), e.body.as_str()] {
                bytes.push(text.len() as u8);
                bytes.extend_from_slice(text.as_bytes());
            }
        }
        bytes.push(self.channels.iter().flatten().count() as u8);
        for channel in self.channels.iter().flatten() {
            bytes.extend_from_slice(&channel.owner.0);
            bytes.extend_from_slice(&channel.id.to_le_bytes());
            bytes.push(u8::from(channel.enabled));
            bytes.extend_from_slice(&channel.sequence.to_le_bytes());
            bytes.extend_from_slice(&channel.generation.to_le_bytes());
            bytes.extend_from_slice(&channel.installation_epoch.to_le_bytes());
            bytes.push(channel.policy.bits());
            bytes.push(channel.label.as_str().len() as u8);
            bytes.extend_from_slice(channel.label.as_str().as_bytes());
        }
        bytes.push(u8::from(self.focus));
        bytes.push(u8::from(self.push));
        bytes.push(self.system_policy.bits());
        bytes.extend_from_slice(&self.next_generation.to_le_bytes());
        if bytes.len() > MAX_ENCODED {
            return Err(AppError::Capacity);
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > MAX_ENCODED {
            return Err(AppError::Capacity);
        }
        struct Reader<'a>(&'a [u8]);
        impl Reader<'_> {
            fn take(&mut self, count: usize) -> Result<&[u8], AppError> {
                if count > self.0.len() {
                    return Err(AppError::Invalid);
                }
                let (a, b) = self.0.split_at(count);
                self.0 = b;
                Ok(a)
            }
            fn byte(&mut self) -> Result<u8, AppError> {
                Ok(self.take(1)?[0])
            }
            fn u64(&mut self) -> Result<u64, AppError> {
                Ok(u64::from_le_bytes(
                    self.take(8)?.try_into().map_err(|_| AppError::Invalid)?,
                ))
            }
            fn text<const N: usize>(&mut self) -> Result<Text<N>, AppError> {
                let n = usize::from(self.byte()?);
                Text::new(core::str::from_utf8(self.take(n)?).map_err(|_| AppError::Invalid)?)
            }
        }
        let mut r = Reader(bytes);
        let header = r.take(5)?;
        if &header[..4] != b"OGNC" || !matches!(header[4], 1..=4) {
            return Err(AppError::Invalid);
        }
        let version = header[4];
        let channels = version >= 2;
        let next_id = r.u64()?;
        let revision = r.u64()?;
        let count = usize::from(r.byte()?);
        if next_id == 0 || count > CAPACITY {
            return Err(AppError::Invalid);
        }
        let mut center = Self {
            next_id,
            revision,
            ..Self::default()
        };
        for index in 0..count {
            let id = r.u64()?;
            let item_revision = r.u64()?;
            let delivery = r.u64()?;
            let at = r.u64()?;
            let source = AppId(r.take(32)?.try_into().map_err(|_| AppError::Invalid)?);
            let tag = r.byte()?;
            let first = r.u64()?;
            let second = r.u64()?;
            let target = match tag {
                1 => Target::Conversation {
                    subscription: first,
                    conversation: second,
                },
                2 => Target::Call {
                    subscription: first,
                    call: second,
                },
                4 => Target::CallHistory {
                    subscription: first,
                    entry: second,
                },
                3 if second == 0 => Target::System {
                    code: u16::try_from(first).map_err(|_| AppError::Invalid)?,
                },
                5 if channels && second == 0 => Target::Application {
                    application: source,
                    channel: u16::try_from(first).map_err(|_| AppError::Invalid)?,
                },
                _ => return Err(AppError::Invalid),
            };
            let count = u16::from_le_bytes(r.take(2)?.try_into().map_err(|_| AppError::Invalid)?);
            let pinned = match r.byte()? {
                0 => false,
                1 => true,
                _ => return Err(AppError::Invalid),
            };
            if !target.valid()
                || id == 0
                || id >= next_id
                || item_revision == 0
                || item_revision > revision
                || delivery == 0
                || count == 0
                || center.entries[..index].iter().flatten().any(|old| {
                    old.entry.token.id == id
                        || old.entry.token.revision == item_revision
                        || (old.entry.source == source && old.entry.target == target)
                })
            {
                return Err(AppError::Invalid);
            }
            let mut entry = Entry {
                token: Token {
                    id,
                    revision: item_revision,
                    security_epoch: 0,
                },
                source,
                target,
                count,
                at,
                pinned,
                private: true,
                title: Text::EMPTY,
                body: Text::EMPTY,
            };
            // Install an erasing owner before decoding either private field,
            // including the path where the second field is malformed.
            entry.title = r.text()?;
            entry.body = r.text()?;
            center.entries[index] = Some(Record { delivery, entry });
        }
        if channels {
            let n = usize::from(r.byte()?);
            if n > CHANNELS {
                return Err(AppError::Capacity);
            }
            for i in 0..n {
                let owner = AppId(r.take(32)?.try_into().map_err(|_| AppError::Invalid)?);
                let id = u16::from_le_bytes(r.take(2)?.try_into().map_err(|_| AppError::Invalid)?);
                let enabled = match r.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(AppError::Invalid),
                };
                let sequence = r.u64()?;
                let (generation, installation_epoch, policy, label) = if version >= 3 {
                    let generation = r.u64()?;
                    let installation_epoch = if version >= 4 { r.u64()? } else { 0 };
                    let policy =
                        management::Policy::from_bits(r.byte()?).ok_or(AppError::Invalid)?;
                    let label = r.text()?;
                    if generation == 0 || generation > management::MAX_GENERATION {
                        return Err(AppError::Invalid);
                    }
                    (generation, installation_epoch, policy, label)
                } else {
                    (
                        i as u64 + 1,
                        0,
                        management::Policy::DEFAULT,
                        Text::literal("Notifications"),
                    )
                };
                if id == 0
                    || center.channels[..i]
                        .iter()
                        .flatten()
                        .any(|c| c.owner == owner && c.id == id)
                    || center.channels[..i]
                        .iter()
                        .flatten()
                        .filter(|c| c.owner == owner)
                        .count()
                        >= 4
                {
                    return Err(AppError::Invalid);
                }
                center.channels[i] = Some(Channel {
                    owner,
                    id,
                    enabled,
                    sequence,
                    generation,
                    installation_epoch,
                    policy,
                    label,
                });
            }
            if center
                .entries
                .iter()
                .flatten()
                .any(|r| match r.entry.target {
                    Target::Application {
                        application,
                        channel,
                    } => !center.channels.iter().flatten().any(|c| {
                        c.owner == application
                            && c.id == channel
                            && c.enabled
                            && r.delivery <= c.sequence
                    }),
                    _ => false,
                })
            {
                return Err(AppError::Invalid);
            }
        }
        if version >= 3 {
            center.focus = match r.byte()? {
                0 => false,
                1 => true,
                _ => return Err(AppError::Invalid),
            };
            center.push = match r.byte()? {
                0 => false,
                1 => true,
                _ => return Err(AppError::Invalid),
            };
            center.system_policy =
                management::Policy::from_bits(r.byte()?).ok_or(AppError::Invalid)?;
            center.next_generation = r.u64()?;
            if center.next_generation == 0
                || center.next_generation > management::MAX_GENERATION
                || center
                    .channels
                    .iter()
                    .flatten()
                    .any(|c| c.generation >= center.next_generation)
            {
                return Err(AppError::Invalid);
            }
        } else {
            center.next_generation = center
                .channels
                .iter()
                .flatten()
                .map(|c| c.generation)
                .max()
                .unwrap_or(0)
                + 1;
        }
        if !r.0.is_empty() {
            return Err(AppError::Invalid);
        }
        Ok(center)
    }
}

impl Center {
    /// Called after admission by Background; an app cannot claim a system source,
    /// another app, a live call, a pinned entry or a private journal route.
    pub fn application_command(
        &mut self,
        owner: AppId,
        command: &application::Command,
        now: u64,
    ) -> Result<bool, AppError> {
        let channel = command.channel();
        if channel == 0 {
            return Err(AppError::Invalid);
        }
        let slot = self.channels.iter().position(|c| {
            c.as_ref()
                .is_some_and(|c| c.owner == owner && c.id == channel)
        });
        match command {
            application::Command::Status { .. } => Err(AppError::Invalid),
            application::Command::Register { label, .. } => {
                if label.is_empty() {
                    return Err(AppError::Invalid);
                }
                if let Some(slot) = slot {
                    let channel = self.channels[slot].as_mut().ok_or(AppError::NotFound)?;
                    if channel.label == *label {
                        return Ok(false);
                    }
                    channel.label = *label;
                    self.revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                    return Ok(true);
                }
                let changed = self.application_command(
                    owner,
                    &application::Command::Subscribe {
                        channel,
                        enabled: true,
                    },
                    now,
                )?;
                let slot = self
                    .channels
                    .iter_mut()
                    .flatten()
                    .find(|c| c.owner == owner && c.id == channel)
                    .ok_or(AppError::NotFound)?;
                slot.label = *label;
                Ok(changed)
            }
            application::Command::Subscribe { enabled, .. } => {
                let slot = if let Some(slot) = slot {
                    slot
                } else {
                    if !enabled {
                        return Ok(false);
                    }
                    if self
                        .channels
                        .iter()
                        .flatten()
                        .filter(|c| c.owner == owner)
                        .count()
                        >= 4
                    {
                        return Err(AppError::Capacity);
                    }
                    self.channels
                        .iter()
                        .position(Option::is_none)
                        .ok_or(AppError::Capacity)?
                };
                if self.channels[slot]
                    .as_ref()
                    .is_some_and(|c| c.enabled == *enabled)
                {
                    return Ok(false);
                }
                let revision = self.revision.checked_add(1).ok_or(AppError::Capacity)?;
                let sequence = self.channels[slot].as_ref().map_or(0, |c| c.sequence);
                let generation = if let Some(c) = &self.channels[slot] {
                    c.generation
                } else {
                    let next = self
                        .next_generation
                        .checked_add(1)
                        .filter(|n| *n <= management::MAX_GENERATION)
                        .ok_or(AppError::Capacity)?;
                    let generation = self.next_generation;
                    self.next_generation = next;
                    generation
                };
                let policy = self.channels[slot]
                    .as_ref()
                    .map_or(management::Policy::DEFAULT, |c| c.policy);
                let installation_epoch = self.channels[slot]
                    .as_ref()
                    .map_or(0, |c| c.installation_epoch);
                let label = self.channels[slot]
                    .as_ref()
                    .map_or(Text::literal("Notifications"), |c| c.label);
                self.channels[slot] = Some(Channel {
                    owner,
                    id: channel,
                    enabled: *enabled,
                    sequence,
                    generation,
                    installation_epoch,
                    policy,
                    label,
                });
                if !enabled {
                    for entry in &mut self.entries {
                        if entry.as_ref().is_some_and(|r| {
                            r.entry.target
                                == Target::Application {
                                    application: owner,
                                    channel,
                                }
                        }) {
                            *entry = None;
                        }
                    }
                }
                self.revision = revision;
                Ok(true)
            }
            application::Command::Publish {
                sequence,
                title,
                body,
                ..
            }
            | application::Command::PublishRegistered {
                sequence,
                title,
                body,
                ..
            } => {
                let slot = slot.ok_or(AppError::Denied)?;
                let record = self.channels[slot].as_ref().ok_or(AppError::Denied)?;
                if !record.enabled || !record.policy.enabled {
                    return Err(AppError::Denied);
                }
                if let application::Command::PublishRegistered { generation, .. } = command
                    && *generation != record.generation
                {
                    return Err(AppError::StaleInstance);
                }
                if *sequence <= record.sequence {
                    return Ok(false);
                }
                if *sequence == 0 || title.is_empty() {
                    return Err(AppError::Invalid);
                }
                // Per-app retention prevents one publisher evicting the entire center.
                if !self.entries.iter().flatten().any(|r| {
                    r.entry.source == owner
                        && r.entry.target
                            == Target::Application {
                                application: owner,
                                channel,
                            }
                }) && self
                    .entries
                    .iter()
                    .flatten()
                    .filter(|r| r.entry.source == owner)
                    .count()
                    >= 4
                {
                    return Err(AppError::Capacity);
                }
                let changed = self.publish(
                    Entry {
                        token: Token {
                            id: 0,
                            revision: 0,
                            security_epoch: 0,
                        },
                        source: owner,
                        target: Target::Application {
                            application: owner,
                            channel,
                        },
                        count: 1,
                        at: now,
                        pinned: false,
                        private: true,
                        title: *title,
                        body: *body,
                    },
                    *sequence,
                )?;
                self.channels[slot]
                    .as_mut()
                    .ok_or(AppError::Invalid)?
                    .sequence = *sequence;
                Ok(changed)
            }
        }
    }
}
