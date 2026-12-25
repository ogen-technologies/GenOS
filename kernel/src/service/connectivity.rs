//! Transport owners run outside the UI. Projection and backend generations are
//! independent: a late completion cannot reopen a revoked private settings view.
use super::{Event, Port, Runtime, platform};
use alloc::boxed::Box;
use gen_app_contract::Resource;
use gen_app_contract::connectivity::{
    Command, DefaultService, Operation, OperationEvent, Request, SecretInput,
};
use gen_connectivity::coordination::{Coordinator, Domain};
use gen_hal::{
    ConnectivityPlatform,
    connectivity::{self as hal, Failure},
};
use gen_telephony::{Backend, Platform, Telephony};
use zeroize::Zeroize;
mod delivery;
mod journal;
pub mod mms;
mod profiles;

struct ServiceClock;
impl gen_connectivity::coordination::Clock for ServiceClock {
    fn now_us(&self) -> u64 {
        super::timer::microseconds()
    }
}
struct Permit {
    epoch: u64,
    unlocked: bool,
    allowed: [bool; 4],
}
struct WapPermit {
    epoch: u64,
    unlocked: bool,
    admitted: bool,
    allowed: bool,
    modem_epoch: u64,
}
impl mms::Authority for WapPermit {
    fn current(&self) -> bool {
        super::operation_current() && self.epoch == super::epoch()
    }
    fn first_unlock_done(&self) -> bool {
        self.admitted
    }
    fn unlocked(&self) -> bool {
        self.unlocked
    }
    fn allowed(&self) -> bool {
        self.allowed
    }
    fn modem_epoch(&self) -> u64 {
        self.modem_epoch
    }
}
impl gen_connectivity::coordination::Authority for Permit {
    fn epoch(&self) -> u64 {
        self.epoch
    }
    fn unlocked(&self) -> bool {
        self.unlocked
    }
    fn current(&self) -> bool {
        super::operation_current() && self.epoch == super::epoch()
    }
    fn allowed(&self, domain: Domain) -> bool {
        match domain {
            Domain::Wifi => self.allowed[0],
            Domain::Bluetooth => self.allowed[1],
            Domain::Usb => self.allowed[2],
            Domain::Cellular => self.allowed[3],
            Domain::Local => true,
        }
    }
}

pub(crate) struct Projection {
    pub epoch: u64,
    pub wifi: hal::WifiSnapshot,
    pub bluetooth: hal::BluetoothSnapshot,
    pub usb: hal::UsbSnapshot,
    pub cellular: gen_app_contract::telephony::Snapshot,
}
impl Drop for Projection {
    fn drop(&mut self) {
        self.wifi.clear_private();
        self.bluetooth.clear_private();
    }
}
pub(super) struct Connections {
    links: Coordinator<platform::Wifi, platform::Bluetooth, platform::Usb>,
    permitted: [bool; 4],
    default_sim: [[u8; 32]; 3],
    defaults_loaded: bool,
    cellular_operations: [Option<(Request, gen_telephony::Ticket)>; 4],
    queries: [Option<gen_telephony::Ticket>; gen_telephony::MAX_SUBSCRIPTIONS],
    recovering: Option<(Request, gen_telephony::RecoveryTicket)>,
    cellular: Telephony,
    outbox: gen_telephony::outbox::TextOutbox,
    admissions: [Option<(gen_telephony::MessageId, gen_runtime::telephony::Admission)>;
        gen_telephony::outbox::CAPACITY],
    modem: Option<platform::Modem>,
    unlocked: bool,
    admitted: bool,
    view_epoch: Option<u64>,
    published: Option<[u64; 4]>,
    public_revision: Option<u64>,
    query_cursor: usize,
    journal: journal::Journal,
    delivery: delivery::Worker,
    wap: mms::WapWorker,
    voice_allowed: bool,
    receive_allowed: bool,
    receive_policy: bool,
    sealed_ready: bool,
    seal_attempted: bool,
    spool_import: Option<u64>,
    spool_errors: u8,
}
impl Connections {
    #[inline(never)]
    pub fn new() -> Box<Self> {
        let mut cellular = Telephony::new();
        let mut modem = platform::Active::init_modem().ok();
        if let Some(modem) = &mut modem {
            let _ = cellular.discover_backend(modem);
        }
        Box::new(Self {
            links: Coordinator::new(
                platform::Active::init_wifi().ok(),
                platform::Active::init_bluetooth().ok(),
                platform::Active::init_usb().ok(),
            ),
            permitted: [false; 4],
            default_sim: [[0; 32]; 3],
            defaults_loaded: false,
            cellular_operations: [None; 4],
            queries: [None; gen_telephony::MAX_SUBSCRIPTIONS],
            recovering: None,
            modem,
            cellular,
            outbox: gen_telephony::outbox::TextOutbox::new(),
            admissions: core::array::from_fn(|_| None),
            unlocked: false,
            admitted: false,
            view_epoch: None,
            published: None,
            public_revision: None,
            query_cursor: 0,
            journal: journal::Journal::new(),
            delivery: delivery::Worker::new(),
            wap: mms::WapWorker::new(),
            voice_allowed: false,
            receive_allowed: false,
            receive_policy: false,
            sealed_ready: false,
            seal_attempted: false,
            spool_import: None,
            spool_errors: 0,
        })
    }
    pub fn lock(&mut self, shutdown: bool) {
        if let Some((_, ticket)) = self.recovering.take()
            && let Some(modem) = &mut self.modem
        {
            let _ = self.cellular.cancel_recovery(modem, ticket);
        }
        self.spool_import = None;
        self.default_sim.zeroize();
        self.defaults_loaded = false;
        self.journal.lock(shutdown);
        self.delivery.lock();
        self.wap.lock();
        self.receive_allowed = false;
        if let Some(modem) = &mut self.modem {
            modem.set_private_reception(false);
            modem.set_wap_reception(false);
        }
        self.unlocked = false;
        self.view_epoch = None;
        self.published = None;
        self.links.lock(shutdown);
        self.cellular.lock();
        self.outbox.clear(&mut self.cellular);
        self.admissions.fill_with(|| None);
        if shutdown {
            self.sealed_ready = false;
            self.seal_attempted = false;
            self.admitted = false;
            if let Some(modem) = &mut self.modem {
                let _ = self.cellular.revoke_backend(modem);
            }
        }
    }
    pub fn synchronize(&mut self, unlocked: bool, shell: &gen_shell::Shell) {
        if self.unlocked && !unlocked {
            self.lock(false);
        }
        if !self.unlocked && unlocked {
            self.unlocked = true;
            self.admitted = true;
            self.cellular.unlock();
            self.journal.unlock();
            self.delivery.unlock();
            self.wap.unlock();
            self.seal_attempted = false;
            self.spool_import = Some(0);
            self.spool_errors = 0;
            self.query_cursor = 0;
        }
        let allowed = |resource| self.admitted && !shell.policy().killed(resource);
        self.permitted = [
            allowed(Resource::Wifi),
            allowed(Resource::Bluetooth),
            allowed(Resource::Usb),
            allowed(Resource::Cellular),
        ];
        self.links.synchronize(&self.authority());
        let cellular_policy_allowed = allowed(Resource::Cellular);
        let voice_allowed =
            cellular_policy_allowed && allowed(Resource::Calls) && allowed(Resource::Microphone);
        if self.voice_allowed
            && !voice_allowed
            && let Some(modem) = &mut self.modem
        {
            let _ = self.cellular.revoke_voice(modem);
        }
        let cellular_allowed = cellular_policy_allowed
            && self.modem.is_some()
            && !self.cellular.modem_reinit_required();
        if self.cellular.snapshot().allowed != cellular_allowed {
            if cellular_allowed {
                self.cellular.set_allowed(true);
            } else if let Some(modem) = &mut self.modem {
                let _ = self.cellular.revoke_backend(modem);
            } else {
                self.cellular.revoke();
            }
        }
        if self.cellular.modem_reinit_required() {
            self.quarantine_modem();
            return;
        }
        self.voice_allowed = voice_allowed && self.cellular.snapshot().allowed;
        self.receive_policy = self.cellular.snapshot().allowed && allowed(Resource::MessagesRead);
        self.receive_allowed = (unlocked || self.sealed_ready) && self.receive_policy;
        if !self.receive_allowed {
            self.journal.clear_receipt();
        }
        if !unlocked || !self.receive_policy {
            self.wap.lock();
        }
        if let Some(modem) = &mut self.modem {
            modem.set_private_reception(self.receive_allowed);
            // The SMS sealed writer is not an admission for binary WAP data.
            modem.set_wap_reception(unlocked && self.receive_policy);
        }
    }
    fn quarantine_modem(&mut self) {
        self.voice_allowed = false;
        self.receive_policy = false;
        self.receive_allowed = false;
        // Erase unsent private segments now; a quarantined transport no longer
        // progresses the queue. abort_text preserves already Unknown outcomes.
        self.outbox.clear(&mut self.cellular);
        self.admissions.fill_with(|| None);
        self.journal.clear_receipt();
        self.wap.lock();
        if let Some(modem) = &mut self.modem {
            modem.set_private_reception(false);
            modem.set_wap_reception(false);
        }
    }
    fn projection(&self, epoch: u64) -> Projection {
        use gen_hal::services::Unavailable;
        Projection {
            epoch,
            wifi: self
                .links
                .wifi()
                .copied()
                .unwrap_or_else(|| *gen_connectivity::wifi::Owner::new(Unavailable).snapshot()),
            bluetooth: self.links.bluetooth().copied().unwrap_or_else(|| {
                *gen_connectivity::bluetooth::Owner::new(Unavailable).snapshot()
            }),
            usb: self
                .links
                .usb()
                .copied()
                .unwrap_or_else(|| *gen_connectivity::usb::Owner::new(Unavailable).snapshot()),
            cellular: self.cellular.snapshot(),
        }
    }
    pub fn publish(&mut self, port: &mut Port) {
        let calls = self.cellular.public_calls();
        if self.public_revision != Some(calls.revision) {
            self.public_revision = Some(calls.revision);
            port.send(Event::PublicCalls(calls));
        }
        if self.unlocked
            && let Some(epoch) = self.view_epoch
        {
            let projection = self.projection(epoch);
            let revisions = [
                projection.wifi.status.revision,
                projection.bluetooth.status.revision,
                projection.usb.status.revision,
                projection.cellular.revision,
            ];
            if self.published != Some(revisions) {
                self.published = Some(revisions);
                port.send(Event::Connectivity(Box::new(projection)));
            }
        }
        // Publish observed state before acknowledging its operation. Port keeps
        // a full-mailbox envelope until delivered, unless its epoch is revoked.
        while let Some(event) = self.take_operation_event() {
            port.send(Event::ConnectivityOperation(event));
        }
    }
    fn authority(&self) -> Permit {
        Permit {
            epoch: super::epoch(),
            unlocked: self.unlocked,
            allowed: self.permitted,
        }
    }
    pub fn take_operation_event(&mut self) -> Option<OperationEvent> {
        self.links.operations().take_event()
    }
    pub fn cellular_snapshot(&self) -> gen_telephony::Snapshot {
        self.cellular.snapshot()
    }
    pub fn request(
        &mut self,
        request: Request,
        input: SecretInput,
        runtime: Option<&mut Runtime>,
        now: u64,
    ) -> Result<(), Failure> {
        if !self.unlocked || !super::operation_current() {
            return Err(Failure::Denied);
        }
        self.view_epoch = Some(request.epoch);
        self.published = None;
        let auth = self.authority();
        if Domain::command(request.command) != Domain::Cellular {
            return self.links.request(
                request,
                input,
                &mut profiles::Store(runtime),
                &ServiceClock,
                &auth,
            );
        }
        if !self.permitted[3] {
            return Err(Failure::Denied);
        }
        if request.generation != self.cellular.snapshot().modem_epoch {
            return Err(Failure::Stale);
        }
        self.links.operations().can_accept(request)?;
        let slot = self
            .cellular_operations
            .iter()
            .position(Option::is_none)
            .ok_or(Failure::Busy)?;
        let ticket = match request.command {
            Command::SetCellularRadio { id, enabled } => {
                // Replacing a revoked BSP transport requires an explicit
                // generation/UICC readmission contract. Until that exists,
                // report unavailable rather than resurrecting stale SIM facts.
                if self.cellular.modem_reinit_required() {
                    return Err(Failure::Unavailable);
                }
                self.cellular
                    .set_radio(
                        id,
                        enabled,
                        now,
                        30_000_000,
                        self.modem.as_mut().ok_or(Failure::Unavailable)?,
                    )
                    .map_err(cellular_failure)?
            }
            Command::UnlockSim { id, puk } => {
                let modem = self.modem.as_mut().ok_or(Failure::Unavailable)?;
                if puk {
                    self.cellular.unblock_pin(
                        id,
                        gen_telephony::SecretDigits::puk(input.secret())
                            .map_err(cellular_failure)?,
                        gen_telephony::SecretDigits::pin(input.confirmation())
                            .map_err(cellular_failure)?,
                        now,
                        30_000_000,
                        modem,
                    )
                } else {
                    self.cellular.unlock_pin(
                        id,
                        gen_telephony::SecretDigits::pin(input.secret())
                            .map_err(cellular_failure)?,
                        now,
                        30_000_000,
                        modem,
                    )
                }
                .map_err(cellular_failure)?
            }
            Command::SetCellularDefault { id, kind } => {
                let s = self.cellular.snapshot();
                let subscription = s
                    .subscriptions
                    .iter()
                    .flatten()
                    .find(|s| s.id == id)
                    .ok_or(Failure::Stale)?;
                let supported = match kind {
                    DefaultService::Voice => subscription.capabilities.voice,
                    DefaultService::Sms => subscription.capabilities.sms,
                    DefaultService::Data => false,
                };
                if !supported {
                    return Err(Failure::Unsupported);
                }
                let identity = self
                    .modem
                    .as_ref()
                    .and_then(|m| m.subscription_identity(id))
                    .ok_or(Failure::Unavailable)?;
                runtime
                    .ok_or(Failure::Unavailable)?
                    .save_radio_default(kind, Some(identity.stable_sim))
                    .map_err(storage_failure)?;
                if !super::operation_current() {
                    return Err(Failure::Denied);
                }
                let index = match kind {
                    DefaultService::Voice => 0,
                    DefaultService::Sms => 1,
                    DefaultService::Data => 2,
                };
                self.default_sim[index] = identity.stable_sim;
                self.cellular
                    .set_defaults(
                        if kind == DefaultService::Voice {
                            Some(id)
                        } else {
                            s.default_voice
                        },
                        if kind == DefaultService::Sms {
                            Some(id)
                        } else {
                            s.default_sms
                        },
                        if kind == DefaultService::Data {
                            Some(id)
                        } else {
                            s.default_data
                        },
                    )
                    .map_err(cellular_failure)?;
                let operation = Operation {
                    id: request.id,
                    generation: request.generation,
                };
                self.links.operations().accepted(
                    request,
                    operation,
                    super::epoch(),
                    now.saturating_add(30_000_000),
                );
                self.links.operations().complete(request, Ok(()));
                return Ok(());
            }
            Command::RecoverCellular => {
                if self.recovering.is_some() {
                    return Err(Failure::Busy);
                }
                let ticket = self
                    .cellular
                    .begin_recovery(
                        self.modem.as_mut().ok_or(Failure::Unavailable)?,
                        now,
                        30_000_000,
                    )
                    .map_err(cellular_failure)?;
                self.recovering = Some((request, ticket));
                self.links.operations().accepted(
                    request,
                    Operation {
                        id: request.id,
                        generation: ticket.modem_epoch(),
                    },
                    super::epoch(),
                    ticket.deadline(),
                );
                return Ok(());
            }
            _ => return Err(Failure::Invalid),
        };
        self.cellular_operations[slot] = Some((request, ticket));
        self.links.operations().accepted(
            request,
            Operation {
                id: ticket.operation.raw(),
                generation: ticket.modem_epoch,
            },
            super::epoch(),
            now.saturating_add(30_000_000),
        );
        Ok(())
    }
    fn restore_defaults(&mut self, runtime: Option<&mut Runtime>) {
        if !self.unlocked || !self.permitted[3] || !super::operation_current() {
            return;
        }
        if !self.defaults_loaded {
            let Some(runtime) = runtime else {
                return;
            };
            self.defaults_loaded = true;
            let Ok(prefs) = runtime.load_radio_preferences() else {
                return;
            };
            if !super::operation_current() {
                self.lock(false);
                return;
            }
            for (index, kind) in [
                DefaultService::Voice,
                DefaultService::Sms,
                DefaultService::Data,
            ]
            .into_iter()
            .enumerate()
            {
                self.default_sim[index] = prefs.default_sim(kind).copied().unwrap_or([0; 32]);
            }
        }
        let Some(modem) = &self.modem else {
            return;
        };
        let snapshot = self.cellular.snapshot();
        let mut selected = [None; 3];
        for (index, identity) in self.default_sim.iter().enumerate() {
            if *identity == [0; 32] {
                continue;
            }
            let mut matches = snapshot
                .subscriptions
                .iter()
                .flatten()
                .filter(|subscription| {
                    let capable = match index {
                        0 => subscription.capabilities.voice,
                        1 => subscription.capabilities.sms,
                        _ => false,
                    };
                    capable
                        && modem
                            .subscription_identity(subscription.id)
                            .is_some_and(|found| found.stable_sim == *identity)
                });
            if let Some(first) = matches.next()
                && matches.next().is_none()
            {
                selected[index] = Some(first.id);
            }
        }
        if [
            snapshot.default_voice,
            snapshot.default_sms,
            snapshot.default_data,
        ] != selected
        {
            let _ = self
                .cellular
                .set_defaults(selected[0], selected[1], selected[2]);
        }
    }
    pub fn poll(
        &mut self,
        mut runtime: Option<&mut Runtime>,
        manager: &gen_apps::ApplicationManager,
        port: &mut Port,
        now: u64,
    ) {
        if let Some(runtime) = runtime.as_deref_mut() {
            if !self.receive_policy || !self.admitted {
                runtime.revoke_sealed_reception();
                self.sealed_ready = false;
                self.seal_attempted = false;
            } else if self.unlocked && !self.seal_attempted {
                self.seal_attempted = true;
                self.sealed_ready = runtime.prepare_sealed_reception().is_ok();
            }
        }
        let auth = self.authority();
        self.links.poll(
            &mut profiles::Store(runtime.as_deref_mut()),
            &ServiceClock,
            &auth,
        );
        // Reconnect/profile I/O above may have been preempted by a lock or
        // permission change. Revalidate immediately before transport progress.
        self.validate_outbox(runtime.as_deref(), manager, super::timer::seconds());
        if !super::operation_current() {
            self.lock(false);
            return;
        }
        if let Some((request, ticket)) = self.recovering {
            let result = if self.unlocked && self.permitted[3] {
                self.modem
                    .as_mut()
                    .ok_or(gen_telephony::Error::Unavailable)
                    .and_then(|modem| {
                        self.cellular
                            .poll_recovery(modem, ticket, super::timer::microseconds())
                    })
            } else {
                if let Some(modem) = &mut self.modem {
                    let _ = self.cellular.cancel_recovery(modem, ticket);
                }
                Err(gen_telephony::Error::Forbidden)
            };
            match result {
                Ok(gen_telephony::RecoveryStatus::Pending) => self
                    .links
                    .operations()
                    .progress(request, gen_app_contract::connectivity::Progress::Working),
                Ok(gen_telephony::RecoveryStatus::Ready) => {
                    self.recovering = None;
                    self.query_cursor = 0;
                    self.links.operations().complete(request, Ok(()));
                }
                Err(error) => {
                    self.recovering = None;
                    self.links
                        .operations()
                        .complete(request, Err(cellular_failure(error)));
                }
            }
        }
        if let Some(modem) = &mut self.modem {
            let _ = self.cellular.poll(modem, now, 16);
            if !self.voice_allowed
                && self.cellular.snapshot().calls.iter().flatten().any(|call| {
                    !matches!(
                        call.state,
                        gen_telephony::CallState::Ended | gen_telephony::CallState::Unknown
                    )
                })
            {
                let _ = self.cellular.revoke_voice(modem);
            }
            if self.unlocked && !self.cellular.modem_reinit_required() {
                let snapshot = self.cellular.snapshot();
                while self.query_cursor < snapshot.subscriptions.len() {
                    if let Some(subscription) = snapshot.subscriptions[self.query_cursor] {
                        match self.cellular.query(subscription.id, now, 30_000_000, modem) {
                            Ok(ticket) => {
                                self.queries[self.query_cursor] = Some(ticket);
                                self.query_cursor += 1;
                                let _ = self.cellular.poll(modem, now, 16);
                            }
                            Err(gen_telephony::Error::Busy) => {}
                            Err(_) => self.query_cursor += 1,
                        }
                        break;
                    }
                    self.query_cursor += 1;
                }
            }
            if !self.cellular.modem_reinit_required()
                && self
                    .outbox
                    .progress(&mut self.cellular, now, modem)
                    .is_ok_and(|sent| sent > 0)
            {
                // Start a newly queued transport write immediately. Subsequent
                // RX/TX progress is driven by the BSP wakeup, not the timeout.
                let _ = self.cellular.poll(modem, now, 16);
            }
        }
        for pending in &mut self.cellular_operations {
            let Some((request, ticket)) = *pending else {
                continue;
            };
            if let Some(result) = self.cellular.operation_outcome(ticket) {
                self.links
                    .operations()
                    .complete(request, result.map_err(cellular_failure));
                let _ = self.cellular.acknowledge_operation_outcome(ticket);
                *pending = None;
            } else if ticket.modem_epoch != self.cellular.snapshot().modem_epoch {
                self.links
                    .operations()
                    .complete(request, Err(Failure::Stale));
                *pending = None;
            }
        }
        for ticket in &mut self.queries {
            if let Some(value) = *ticket {
                if self.cellular.operation_outcome(value).is_some() {
                    let _ = self.cellular.acknowledge_operation_outcome(value);
                    *ticket = None;
                } else if value.modem_epoch != self.cellular.snapshot().modem_epoch {
                    *ticket = None;
                }
            }
        }
        if self.cellular.modem_reinit_required() {
            self.quarantine_modem();
        }
        self.restore_defaults(runtime.as_deref_mut());
        self.journal.observe(&self.cellular.snapshot());
        self.journal.observe_incoming(
            &self.cellular.snapshot(),
            &self.cellular.incoming_calls(),
            now,
        );
        if let Some(runtime) = runtime {
            let mut wrote = self.journal.flush(runtime, now, super::operation_current);
            if !wrote && let Some(modem) = &self.modem {
                wrote = self
                    .journal
                    .flush_incoming(runtime, modem, now, super::operation_current);
            }
            if !wrote
                && self.unlocked
                && self.receive_allowed
                && let Some(modem) = &mut self.modem
            {
                wrote = self.delivery.poll_qualified(
                    runtime,
                    modem,
                    &mut self.cellular,
                    &mut self.journal,
                    now,
                    <platform::Active as gen_hal::Platform>::qualified_utc(),
                    super::operation_current,
                );
            }
            if !wrote
                && self.unlocked
                && self.receive_policy
                && let Some(modem) = &mut self.modem
            {
                wrote = self.wap.poll(
                    runtime,
                    modem,
                    &WapPermit {
                        epoch: super::epoch(),
                        unlocked: self.unlocked,
                        admitted: self.admitted,
                        allowed: self.receive_policy,
                        modem_epoch: self.cellular.snapshot().modem_epoch,
                    },
                    now,
                );
            }
            if !wrote
                && self.unlocked
                && self.sealed_ready
                && self.spool_import.is_some_and(|at| now >= at)
            {
                match runtime.import_sealed_receipt() {
                    Ok(Some(id)) => {
                        self.journal.imported(id);
                        wrote = true;
                        self.spool_import = Some(now.saturating_add(1_000));
                        self.spool_errors = 0;
                    }
                    Ok(None) => self.spool_import = None,
                    Err(_) => {
                        self.spool_errors = self.spool_errors.saturating_add(1);
                        self.spool_import = (self.spool_errors < 6)
                            .then(|| now.saturating_add(1_000_000u64 << self.spool_errors));
                    }
                }
            }
            if !wrote
                && self.receive_allowed
                && let Some(modem) = &mut self.modem
            {
                if self.unlocked {
                    self.journal.receive(
                        runtime,
                        modem,
                        self.cellular.snapshot().modem_epoch,
                        now,
                        super::operation_current,
                    );
                } else if self.sealed_ready {
                    self.journal.receive_sealed(
                        runtime,
                        modem,
                        self.cellular.snapshot().modem_epoch,
                        now,
                        super::operation_current,
                    );
                }
            }
        }
        for call in self.journal.committed_incoming().into_iter().flatten() {
            if self.cellular.retire_incoming_call(call).is_ok() {
                let _ = self.cellular.release_call(call);
            }
        }
        for _ in 0..gen_telephony::MAX_CALLS {
            let Some(call) = self.journal.take_completed_call() else {
                break;
            };
            let _ = self.cellular.release_call(call);
        }
        for _ in 0..gen_telephony::MAX_MESSAGES {
            if self.cellular.segment_acceptance().is_some() {
                break;
            }
            let Some(message) = self.journal.take_completed_message() else {
                break;
            };
            let _ = self.cellular.release_message(message);
        }
        if !super::operation_current() {
            self.lock(false);
            return;
        }
        self.publish(port);
    }
    pub fn delay(&self, now: u64) -> Option<u64> {
        [
            self.cellular.next_deadline(),
            self.outbox.next_deadline(),
            self.modem.as_ref().and_then(|m| m.next_deadline()),
            self.journal.next_deadline(),
            self.delivery
                .next_deadline()
                .filter(|_| self.unlocked && self.receive_allowed),
            self.wap
                .next_deadline()
                .filter(|_| self.unlocked && self.receive_policy),
            self.spool_import
                .filter(|_| self.unlocked && self.sealed_ready),
            self.links.next_deadline(now, self.unlocked),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|d| d.saturating_sub(now))
    }
    pub fn call_action(
        &mut self,
        request: gen_app_contract::connectivity::CallRequest,
        now: u64,
    ) -> Result<(), Failure> {
        let snapshot = self.cellular.snapshot();
        if !super::operation_current()
            || request.id == 0
            || request.modem_epoch != snapshot.modem_epoch
            || !snapshot
                .calls
                .iter()
                .flatten()
                .any(|call| call.id == request.call && call.subscription == request.subscription)
        {
            return Err(Failure::Stale);
        }
        if !self.voice_allowed
            && matches!(
                request.action,
                gen_telephony::CallAction::Answer | gen_telephony::CallAction::Resume
            )
        {
            return Err(Failure::Denied);
        }
        self.cellular
            .call_action(
                request.call,
                request.action,
                now,
                30_000_000,
                self.modem.as_mut().ok_or(Failure::Unavailable)?,
            )
            .map(|_| ())
            .map_err(cellular_failure)
    }
    pub fn validate_outbox(
        &mut self,
        runtime: Option<&Runtime>,
        manager: &gen_apps::ApplicationManager,
        now: u64,
    ) {
        let snapshot = self.cellular.snapshot();
        for admission in &mut self.admissions {
            if admission.as_ref().is_some_and(|(id, _)| {
                !snapshot
                    .messages
                    .iter()
                    .flatten()
                    .any(|m| m.id == *id && m.state == gen_telephony::MessageState::Submitting)
            }) {
                *admission = None;
            }
        }
        if self.admissions.iter().flatten().any(|(_, admission)| {
            runtime.is_none_or(|r| !r.validate_telephony_admission(admission, manager, now))
        }) {
            // Conservative group cancellation: no pending segment may escape
            // a revocation while another message owns the single AT channel.
            self.outbox.clear(&mut self.cellular);
            self.admissions.fill_with(|| None);
        }
    }
    /// The runtime has validated the caller and consumed its capability lease.
    /// No ordinary application can choose an emergency bypass or a SIM identity.
    pub fn submit(
        &mut self,
        submission: gen_runtime::telephony::Submission,
        runtime: &mut Runtime,
        manager: &gen_apps::ApplicationManager,
        now: u64,
    ) -> Result<(), Failure> {
        let handoff = submission.id;
        let result = self.submit_inner(submission, runtime, manager, now);
        runtime.release_telephony_handoff(handoff);
        result
    }
    fn submit_inner(
        &mut self,
        submission: gen_runtime::telephony::Submission,
        runtime: &mut Runtime,
        manager: &gen_apps::ApplicationManager,
        now: u64,
    ) -> Result<(), Failure> {
        if !self.unlocked || !super::operation_current() {
            return Err(Failure::Denied);
        }
        if !runtime.validate_telephony_admission(&submission.admission, manager, now / 1_000_000) {
            return Err(Failure::Denied);
        }
        if !self.journal.capacity_available() {
            return Err(Failure::Capacity);
        }
        let modem = self.modem.as_mut().ok_or(Failure::Unavailable)?;
        let state = self.cellular.snapshot();
        let request = &submission.request;
        use gen_app_contract::telephony_request::Request as R;
        let voice = matches!(request, R::Dial { .. });
        let dial_number = match request {
            R::Dial { number } => {
                Some(gen_telephony::DialNumber::new(number.as_str()).map_err(cellular_failure)?)
            }
            R::Sms { .. } => None,
        };
        if voice && !self.voice_allowed {
            return Err(Failure::Denied);
        }
        let default = if voice {
            state.default_voice
        } else {
            state.default_sms
        };
        let selected = default
            .or_else(|| {
                let mut candidates = state.subscriptions.iter().flatten().filter(|s| {
                    if voice {
                        s.capabilities.voice
                    } else {
                        s.capabilities.sms
                    }
                });
                let first = candidates.next()?;
                candidates.next().is_none().then_some(first.id)
            })
            .ok_or(Failure::Unavailable)?;
        let sms_slot = if voice {
            None
        } else {
            if self.outbox.len() >= gen_telephony::outbox::CAPACITY {
                return Err(Failure::Busy);
            }
            Some(
                self.admissions
                    .iter()
                    .position(Option::is_none)
                    .ok_or(Failure::Busy)?,
            )
        };
        let identity = modem
            .subscription_identity(selected)
            .ok_or(Failure::Unavailable)?;
        let reservation = self
            .journal
            .prepare_identified(
                runtime,
                submission.owner,
                submission.intent,
                request,
                gen_runtime::communication_store::OutgoingContext {
                    subscription: selected.raw(),
                    stable_sim: identity.stable_sim,
                    modem_identity: identity.modem_identity,
                    at: now / 1_000_000,
                },
                state.modem_epoch,
                super::operation_current,
            )
            .map_err(storage_failure)?;
        let reservation = match reservation {
            journal::Prepared::New(reservation) => reservation,
            journal::Prepared::Existing { id, state } => {
                // The caller queries this same durable intent through the ABI;
                // an existing journal state is never an emission permission.
                let _ = (id, state);
                return Ok(());
            }
        };
        let reference = if voice {
            None
        } else {
            let Some(minimum) = self.outbox.next_reference() else {
                self.journal.rejected(reservation);
                return Err(Failure::Unavailable);
            };
            match runtime.reserve_sms_reference_at_least(identity.stable_sim, minimum) {
                Ok(reference) => Some(reference),
                Err(error) => {
                    self.journal.rejected(reservation);
                    return Err(storage_failure(error));
                }
            }
        };
        // The store may yield to the UI. Recheck the actual lease and clock
        // after BOTH commits and before any irreversible transport action.
        if !super::operation_current()
            || !runtime.validate_telephony_admission(
                &submission.admission,
                manager,
                super::timer::seconds(),
            )
        {
            self.journal.rejected(reservation);
            return Err(Failure::Denied);
        }
        let now = super::timer::microseconds();
        match request {
            R::Dial { .. } => {
                let result = self.cellular.dial(
                    selected,
                    dial_number.expect("validated dial request"),
                    now,
                    30_000_000,
                    modem,
                );
                match result {
                    Ok((id, _)) => {
                        self.journal.bind_call(reservation, id);
                        Ok(())
                    }
                    Err(error) => {
                        self.journal.rejected(reservation);
                        Err(cellular_failure(error))
                    }
                }
            }
            R::Sms { number, text } => {
                let utc = self.delivery.qualified_utc(
                    <platform::Active as gen_hal::Platform>::qualified_utc(),
                    now,
                );
                let result = self.outbox.submit_reserved_with_reports(
                    &mut self.cellular,
                    selected,
                    number.as_str(),
                    text.as_str(),
                    reference.expect("reserved concatenation reference"),
                    utc.is_some(),
                    now,
                    60_000_000,
                );
                match result {
                    Ok(id) => {
                        self.journal.bind_message(reservation, id);
                        let parts = self
                            .cellular
                            .snapshot()
                            .messages
                            .iter()
                            .flatten()
                            .find(|m| m.id == id)
                            .map(|m| m.parts_total)
                            .ok_or(Failure::Stale)?;
                        let journal_id = self
                            .journal
                            .message_record(id)
                            .expect("reserved SMS journal");
                        let prepared = runtime
                            .prepare_sms_delivery(journal_id, id, parts, utc)
                            .map_err(storage_failure)
                            .and_then(|()| {
                                if super::operation_current()
                                    && runtime.validate_telephony_admission(
                                        &submission.admission,
                                        manager,
                                        super::timer::seconds(),
                                    )
                                {
                                    Ok(())
                                } else {
                                    Err(Failure::Denied)
                                }
                            });
                        if let Err(error) = prepared {
                            let _ = self.outbox.cancel_queued(&mut self.cellular, id);
                            self.journal.rejected(reservation);
                            return Err(error);
                        }
                        self.admissions[sms_slot.expect("reserved SMS admission")] =
                            Some((id, submission.admission));
                        Ok(())
                    }
                    Err(error) => {
                        self.journal.rejected(reservation);
                        Err(cellular_failure(error))
                    }
                }
            }
        }
    }
    pub fn take_notification(&mut self) -> Option<gen_runtime::communication_store::JournalId> {
        self.journal
            .take_notification()
            .or_else(|| self.wap.take_notification())
    }
}
fn storage_failure(error: gen_app_contract::AppError) -> Failure {
    match error {
        gen_app_contract::AppError::Denied => Failure::Denied,
        gen_app_contract::AppError::Locked => Failure::Denied,
        gen_app_contract::AppError::Busy => Failure::Busy,
        gen_app_contract::AppError::StaleInstance => Failure::Stale,
        gen_app_contract::AppError::Capacity => Failure::Capacity,
        gen_app_contract::AppError::NotFound => Failure::Stale,
        gen_app_contract::AppError::Invalid => Failure::Invalid,
        _ => Failure::Transport,
    }
}
fn cellular_failure(error: gen_telephony::Error) -> Failure {
    use gen_telephony::Error as E;
    match error {
        E::Unavailable => Failure::Unavailable,
        E::Unsupported => Failure::Unsupported,
        E::Forbidden | E::Locked => Failure::Denied,
        E::SimLocked | E::Rejected => Failure::Authentication,
        E::Busy => Failure::Busy,
        E::Stale => Failure::Stale,
        E::Timeout => Failure::Timeout,
        E::Bounds | E::Invalid => Failure::Invalid,
        E::Exhausted => Failure::Capacity,
        E::NoService => Failure::Disconnected,
        E::OutcomeUnknown => Failure::Transport,
    }
}
