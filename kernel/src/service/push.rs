//! Background-only Cloud inbox. A receive-only capability and MAC writer may
//! survive ordinary vault lock; full Cloud sessions and reading keys may not.
use super::*;
use gen_cloud::push::{self as protocol, Credential, Delivery, Frame};
use gen_hal::Platform;
use gen_runtime::notifications::push::{Descriptor, Metadata, Receipt};
use gen_system::account::DataScope;
struct Registration {
    job: gen_network::json::Job,
    scope: DataScope,
    epoch: u64,
    key: [u8; 32],
    deadline: u64,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct PublicState {
    enabled: bool,
    capability: bool,
    ready: bool,
    unlocked: bool,
    sealed: usize,
    public: u8,
    imported: u64,
}
pub(super) struct Push {
    binding: Option<(DataScope, Descriptor)>,
    registration: Option<Registration>,
    capability: Option<Credential>,
    socket: Option<gen_network::websocket::Task>,
    incoming: Option<Delivery>,
    acknowledgement: Option<Receipt>,
    scratch: Zeroizing<Vec<u8>>,
    subscription_digest: Option<[u8; 32]>,
    observed_revision: Option<u64>,
    reconnect: u64,
    attempts: u8,
    denied: bool,
    hello: bool,
    renewing: Option<u64>,
    count: u8,
    enabled: bool,
    flow_paused: bool,
    ready: bool,
    imported: u64,
    observed: Option<PublicState>,
}
impl Push {
    pub fn new() -> Self {
        Self {
            binding: None,
            registration: None,
            capability: None,
            socket: None,
            incoming: None,
            acknowledgement: None,
            scratch: Zeroizing::new(Vec::new()),
            subscription_digest: None,
            observed_revision: None,
            reconnect: 0,
            attempts: 0,
            denied: false,
            hello: false,
            renewing: None,
            count: 0,
            enabled: false,
            flow_paused: false,
            ready: false,
            imported: 0,
            observed: None,
        }
    }
    /// Explicit new login/consent may retry an authentication denial. Network
    /// timers cannot resurrect a revoked capability.
    pub fn refresh(&mut self) {
        self.denied = false;
        self.observed_revision = None;
    }
    pub fn cancel(&mut self) {
        self.binding = None;
        self.registration = None;
        self.capability = None;
        self.socket = None;
        self.incoming = None;
        self.acknowledgement = None;
        self.scratch.zeroize();
        self.subscription_digest = None;
        self.observed_revision = None;
        self.denied = false;
        self.hello = false;
        self.renewing = None;
        self.enabled = false;
        self.count = 0;
        self.flow_paused = false;
        self.ready = false;
    }
    fn retry(&mut self) {
        self.socket = None;
        self.incoming = None;
        self.acknowledgement = None;
        self.hello = false;
        self.renewing = None;
        self.flow_paused = false;
        self.ready = false;
        let mut random = [0; 2];
        let _ = gen_crypto::random(&mut random);
        let maximum = (1000u64 << self.attempts.min(6)).min(60000);
        self.reconnect = timer::milliseconds()
            .saturating_add(1 + u64::from(u16::from_le_bytes(random)) * maximum / 65536);
        self.attempts = self.attempts.saturating_add(1);
    }
    fn utc() -> Option<u64> {
        platform::Active::status()
            .utc_seconds
            .filter(|now| *now >= 1_700_000_000)
    }
    fn register(
        &mut self,
        runtime: &mut Runtime,
        center: &gen_runtime::notifications::Center,
        cloud: &mut cloud::Cloud,
        shell: &Shell,
        network: &mut network::Network,
        utc: u64,
    ) -> Result<bool, AppError> {
        if self.denied
            || self.registration.is_some()
            || !runtime.unlocked()
            || !cloud.session_current(runtime, shell)
        {
            return Ok(false);
        }
        let scope = runtime.data_scope().ok_or(AppError::Locked)?;
        if self.binding.as_ref().is_none_or(|(s, _)| *s != scope) {
            self.binding = Some((scope, runtime.prepare_push_reception()?));
            self.subscription_digest = None;
        }
        runtime.configure_push_projection(&center.preferences())?;
        let descriptor = &self.binding.as_ref().ok_or(AppError::Locked)?.1;
        let body = protocol::registration(
            descriptor.scope,
            descriptor.key_id,
            &descriptor.public,
            &center.preferences(),
        )?;
        let digest = gen_crypto::digest(&body);
        if self.capability.is_some() && self.subscription_digest == Some(digest) {
            return Ok(true);
        }
        let bearer = cloud.bearer(runtime, shell)?;
        let stream = network.application_stream(cloud::endpoint::IP, cloud::endpoint::PORT)?;
        let mut seed = Zeroizing::new([0; 32]);
        gen_crypto::random(&mut *seed)?;
        let job = gen_network::json::Job::tls_application(
            stream,
            gen_network::json::Endpoint {
                host: cloud::endpoint::HOST,
                port: cloud::endpoint::PORT,
                path: "/push/receivers",
                root: cloud::endpoint::ROOT,
                utc,
                method: gen_network::http_stream::Method::Post,
                bearer: Some(&bearer),
                max_response_bytes: 2048,
            },
            gen_network::http::BrowserContext {
                origin: cloud::endpoint::AUDIENCE,
                application: "ogen-os-cloud-v1",
            },
            body,
            &mut seed,
        )
        .map_err(|_| AppError::Unsupported)?;
        self.subscription_digest = Some(digest);
        self.registration = Some(Registration {
            job,
            scope,
            epoch: epoch(),
            key: descriptor.key_id,
            deadline: timer::milliseconds().saturating_add(30000),
        });
        Ok(true)
    }
    fn connect(&mut self, network: &mut network::Network, utc: u64) -> Result<(), AppError> {
        if self.socket.is_some() || self.denied || timer::milliseconds() < self.reconnect {
            return Ok(());
        }
        let cap = self.capability.as_ref().ok_or(AppError::Locked)?;
        let bearer = cap.bearer(utc)?;
        let expiry = timer::milliseconds()
            .checked_add(cap.expires().saturating_sub(utc) * 1000)
            .ok_or(AppError::Capacity)?;
        let stream = network.system_stream(cloud::endpoint::IP, cloud::endpoint::PORT, expiry)?;
        let mut seed = Zeroizing::new([0; 32]);
        gen_crypto::random(&mut *seed)?;
        self.socket = Some(
            gen_network::websocket::Task::tls(
                stream,
                gen_network::websocket::Endpoint {
                    host: cloud::endpoint::HOST,
                    port: cloud::endpoint::PORT,
                    origin: protocol::ORIGIN,
                    root: cloud::endpoint::ROOT,
                    utc,
                    bearer: &bearer,
                },
                &mut seed,
            )
            .map_err(|_| AppError::Unsupported)?,
        );
        if self.scratch.len() != protocol::MAX_MESSAGE {
            self.scratch.resize(protocol::MAX_MESSAGE, 0);
        }
        self.hello = false;
        Ok(())
    }
    /// Returns (Center changed, public pending-count changed). Each pass accepts
    /// at most one network message, one durable capsule and one unlocked import.
    pub fn poll(
        &mut self,
        runtime: Option<&mut Runtime>,
        shell: &Shell,
        center: &mut Option<Box<gen_runtime::notifications::Center>>,
        cloud: &mut cloud::Cloud,
        network: &mut network::Network,
    ) -> (bool, Option<u8>) {
        let previous = self.count;
        let mut changed = false;
        let Some(runtime) = runtime else {
            self.cancel();
            return (false, (previous != 0).then_some(0));
        };
        if !operation_current()
            || shell.policy().faulted()
            || shell.policy().killed(Resource::Internet)
            || !cloud::Cloud::configured()
        {
            self.cancel();
            runtime.revoke_push_reception();
            return (false, (previous != 0).then_some(0));
        }
        let Some(utc) = Self::utc() else {
            self.cancel();
            runtime.revoke_push_reception();
            return (false, (previous != 0).then_some(0));
        };
        if runtime.unlocked() {
            if center.is_none()
                && let Ok(value) = runtime.load_notifications()
            {
                *center = Some(Box::new(value));
            }
            if let Some(c) = center.as_deref() {
                self.enabled = c.push_enabled();
                if !self.enabled {
                    self.cancel();
                    runtime.revoke_push_reception();
                    return (false, (previous != 0).then_some(0));
                }
                if self
                    .binding
                    .as_ref()
                    .is_some_and(|(scope, _)| runtime.data_scope() != Some(*scope))
                {
                    self.cancel();
                    self.enabled = true;
                }
                if self.observed_revision != Some(c.revision()) || self.capability.is_none() {
                    let _ = runtime.configure_push_projection(&c.preferences());
                    if self
                        .register(runtime, c, cloud, shell, network, utc)
                        .is_ok_and(|current| current)
                    {
                        self.observed_revision = Some(c.revision());
                    }
                }
            }
        }
        if !self.enabled {
            return (false, None);
        }
        if let Some(pending) = self.registration.as_mut() {
            if !runtime.unlocked()
                || runtime.data_scope() != Some(pending.scope)
                || pending.epoch != epoch()
                || timer::milliseconds() >= pending.deadline
            {
                self.registration = None;
            } else if let Some(result) = pending.job.poll() {
                let key = pending.key;
                self.registration = None;
                match result
                    .map_err(|_| AppError::Unsupported)
                    .and_then(|bytes| Credential::registration(&bytes, key, utc))
                {
                    Ok(cap) => {
                        self.socket = None;
                        self.ready = false;
                        self.capability = Some(cap);
                        self.hello = false;
                        self.reconnect = 0;
                        self.attempts = 0;
                    }
                    Err(_) => {
                        self.denied = true;
                        self.capability = None;
                    }
                }
            }
        }
        if self.capability.as_ref().is_some_and(|c| !c.valid(utc)) {
            self.capability = None;
            self.socket = None;
            self.denied = true;
        }
        if self.capability.is_some() && self.connect(network, utc).is_err() {
            self.retry();
        }
        if let Some(result) = self.socket.as_mut().and_then(|s| s.poll()) {
            let denied = matches!(
                result,
                Ok(gen_network::websocket::Close { code: Some(4003) })
            );
            self.retry();
            if denied {
                self.denied = true;
                self.capability = None;
                runtime.revoke_push_reception();
            }
        }
        if let Some(socket) = self.socket.as_mut() {
            if socket.connected()
                && !self.hello
                && let Some(cap) = self.capability.as_ref()
            {
                let cursor = runtime.push_cursor().map_or(0, |r| r.sequence);
                if cap
                    .hello(cursor, runtime.push_credit())
                    .is_ok_and(|message| socket.send(&message).is_ok())
                {
                    self.hello = true;
                    self.attempts = 0;
                }
            }
            if self.incoming.is_none() {
                match socket.receive(&mut self.scratch) {
                    Ok(Some(n)) => {
                        let frame = self
                            .capability
                            .as_mut()
                            .ok_or(AppError::Locked)
                            .and_then(|cap| cap.frame(&self.scratch[..n], utc));
                        self.scratch[..n].zeroize();
                        match frame {
                            Ok(Frame::Event(delivery)) if self.ready => {
                                self.incoming = Some(delivery)
                            }
                            Ok(Frame::Renewed) if self.renewing.is_some() => self.renewing = None,
                            Ok(Frame::Ready { .. }) if self.hello => {
                                self.ready = true;
                            }
                            Ok(_) => self.denied = true,
                            Err(_) => {
                                self.denied = true;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {}
                }
            }
        }
        if self.denied {
            self.socket = None;
            self.ready = false;
            self.capability = None;
            self.binding = None;
            self.registration = None;
            self.scratch.zeroize();
            self.incoming = None;
            self.acknowledgement = None;
            runtime.revoke_push_reception();
        }
        if let Some(delivery) = self.incoming.as_ref() {
            let metadata = Metadata {
                delivery: delivery.delivery,
                sequence: delivery.sequence,
                publisher_sequence: delivery.publisher_sequence,
                application: delivery.application,
                channel: delivery.channel,
                generation: delivery.generation,
                expires: delivery.expires,
                key_id: delivery.key_id,
                digest: delivery.digest,
            };
            match runtime.save_sealed_push(metadata, &delivery.sealed, utc) {
                Ok(receipt) => {
                    self.acknowledgement = Some(receipt);
                    self.incoming = None;
                    self.flow_paused = false;
                }
                Err(AppError::Capacity) => {
                    if !self.flow_paused
                        && let Some(socket) = self.socket.as_mut()
                    {
                        self.flow_paused =
                            protocol::flow(false).is_ok_and(|m| socket.send(&m).is_ok());
                    }
                }
                Err(_) => {
                    self.retry();
                }
            }
        }
        if let Some(receipt) = self.acknowledgement
            && let Some(socket) = self.socket.as_mut()
            && protocol::ack(receipt.delivery, receipt.sequence, receipt.digest)
                .is_ok_and(|m| socket.send(&m).is_ok())
        {
            self.acknowledgement = None;
            let _ = writeln!(
                Console,
                "PUSH_COMMIT pending={}",
                runtime.push_spool_count()
            );
        }
        if runtime.unlocked()
            && runtime.push_spool_count() > 0
            && let Some(c) = center.as_deref_mut()
        {
            let revision = c.revision();
            if runtime
                .import_sealed_push(shell.applications(), c, utc, timer::seconds())
                .is_ok()
            {
                changed = c.revision() != revision;
                if changed {
                    self.imported = self.imported.saturating_add(1);
                }
            }
        }
        if let Some(cap) = self.capability.as_ref()
            && utc >= cap.renew_at()
            && self.renewing.is_none()
            && let Some(socket) = self.socket.as_mut()
            && protocol::renew().is_ok_and(|m| socket.send(&m).is_ok())
        {
            self.renewing = Some(timer::milliseconds().saturating_add(30000));
        }
        if self.renewing.is_some_and(|d| timer::milliseconds() >= d) {
            self.retry();
        }
        self.count = runtime.push_public_pending_count();
        (changed, (previous != self.count).then_some(self.count))
    }
    pub(super) fn take_public_state(&mut self, runtime: Option<&Runtime>) -> Option<PublicState> {
        let state = PublicState {
            enabled: self.enabled,
            capability: self.capability.is_some(),
            ready: self.ready,
            unlocked: runtime.is_some_and(|r| r.unlocked()),
            sealed: runtime.map_or(0, |r| r.push_spool_count()),
            public: runtime.map_or(0, |r| r.push_public_pending_count()),
            imported: self.imported,
        };
        if self.observed == Some(state) {
            return None;
        }
        self.observed = Some(state);
        Some(state)
    }
    pub fn delay_us(&self) -> Option<u64> {
        let now = timer::milliseconds();
        let socket = self
            .socket
            .as_ref()
            .and_then(|s| s.next_deadline_ms().ok().flatten());
        let renewal = self
            .capability
            .as_ref()
            .filter(|_| self.renewing.is_none() && !self.denied && self.socket.is_some())
            .and_then(|c| {
                Self::utc().map(|utc| now.saturating_add(c.renew_at().saturating_sub(utc) * 1000))
            });
        [
            socket,
            renewal,
            self.renewing,
            (self.capability.is_some() && self.socket.is_none() && !self.denied)
                .then_some(self.reconnect),
            self.registration
                .as_ref()
                .map(|r| r.deadline.min(now.saturating_add(5))),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|d| d.saturating_sub(now) * 1000)
    }
}
impl Service {
    pub(super) fn poll_push(&mut self) {
        let (changed, pending) = self.push.poll(
            self.runtime.as_deref_mut(),
            &self.shell,
            &mut self.notifications,
            &mut self.cloud,
            &mut self.network,
        );
        if changed {
            self.publish_notifications();
        }
        if let Some(count) = pending {
            self.port.send(Event::PushPending(count));
        }
        if let Some(state) = self.push.take_public_state(self.runtime.as_deref()) {
            let _ = writeln!(
                Console,
                "PUSH_STATE enabled={} capability={} ready={} unlocked={} sealed={} public={} imported={}",
                state.enabled,
                state.capability,
                state.ready,
                state.unlocked,
                state.sealed,
                state.public,
                state.imported
            );
        }
    }
}
