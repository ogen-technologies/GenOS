//! Background composition of the eUICC owner, private Runtime and the one
//! supervisor network owner. No physical route or TLS trust is inferred from
//! an IP address: current BSPs deliberately expose no admitted RSP route.
use super::{Event, Port, Runtime, platform};
use alloc::boxed::Box;
use gen_app_contract::{
    Resource,
    connectivity::{
        Failure, Operation, OperationEvent, Progress, Request, SecretInput, Stage, esim as view,
    },
};
use gen_shell::Shell;
use gen_telephony::{
    Error, Snapshot,
    carrier::{EuiccAdmission, EuiccIdentity, ProfilePresence, RouteChoice},
    esim::{
        es10::Iccid,
        network::{Https, Routes},
        service::{self as owner, Device, DevicePlatform, ObservedCard, OwnedRoute, Platform},
    },
    private_io::{CHECKPOINT_BYTES, Store},
};
use zeroize::Zeroizing;

/// The implementation must borrow the supervisor's existing SharedNetwork;
/// cloning this handle must never initialize a second NIC or TCP stack. Route
/// selection rechecks association/addressing, policy and all three generations.
pub(crate) trait RouteProvider: Routes + Clone {
    fn catalog(&self) -> Result<[Option<view::Route>; view::ROUTES], Error>;
    fn select(&self, route: view::NetworkRoute) -> Result<OwnedRoute, Error>;
    fn revoke(&mut self);
}

#[derive(Clone)]
pub(crate) struct UnavailableRoutes;
impl Routes for UnavailableRoutes {
    type Device = <platform::Active as gen_hal::Platform>::Network;
    fn connect(
        &mut self,
        _: RouteChoice<'_>,
        _: &gen_telephony::carrier::HttpUrl,
        _: u64,
    ) -> Result<gen_network::Connection<Self::Device>, Error> {
        Err(Error::Unavailable)
    }
    fn trust(
        &mut self,
        _: &str,
        _: &mut [u8; 32],
    ) -> Result<gen_telephony::mms::network::Trust<'_>, Error> {
        Err(Error::Unavailable)
    }
}
impl RouteProvider for UnavailableRoutes {
    fn catalog(&self) -> Result<[Option<view::Route>; view::ROUTES], Error> {
        Ok([const { None }; view::ROUTES])
    }
    fn select(&self, _: view::NetworkRoute) -> Result<OwnedRoute, Error> {
        Err(Error::Unavailable)
    }
    fn revoke(&mut self) {}
}

type Apdu = <platform::Euicc as Device>::Apdu;
pub(super) type Esim = Controller<UnavailableRoutes>;
pub(crate) struct Controller<R: RouteProvider> {
    device: Option<platform::Euicc>,
    service: Box<owner::Service<Apdu, Https<R>>>,
    routes: R,
    cards: [Option<ObservedCard>; view::CARDS],
    cellular: Snapshot,
    catalog: view::Snapshot,
    projection: view::Snapshot,
    published: Option<view::Snapshot>,
    view_epoch: Option<u64>,
    permitted: bool,
    wifi_permitted: bool,
    cellular_permitted: bool,
    unlocked: bool,
    loaded: bool,
    storage_fault: bool,
    pending: Option<(Request, u64, Option<view::Phase>)>,
}

fn failure(error: Error) -> Failure {
    match error {
        Error::Forbidden | Error::Locked | Error::SimLocked => Failure::Denied,
        Error::Bounds | Error::Exhausted => Failure::Capacity,
        Error::Busy => Failure::Busy,
        Error::Stale => Failure::Stale,
        Error::Unavailable | Error::NoService => Failure::Unavailable,
        Error::Unsupported => Failure::Unsupported,
        Error::Timeout => Failure::Timeout,
        Error::OutcomeUnknown => Failure::Transport,
        _ => Failure::Invalid,
    }
}

impl Esim {
    pub fn new() -> Box<Self> {
        Self::with_routes(UnavailableRoutes)
    }
}
impl<R: RouteProvider> Controller<R> {
    /// Route injection happens in supervisor composition, never inside a BSP.
    pub fn with_routes(routes: R) -> Box<Self> {
        Box::new(Self {
            device: platform::Active::init_euicc().ok(),
            service: Box::new(owner::Service::default()),
            routes,
            cards: core::array::from_fn(|_| None),
            cellular: Snapshot::EMPTY,
            catalog: view::Snapshot::default(),
            projection: view::Snapshot::default(),
            published: None,
            view_epoch: None,
            permitted: false,
            wifi_permitted: false,
            cellular_permitted: false,
            unlocked: false,
            loaded: false,
            storage_fault: false,
            pending: None,
        })
    }
    pub fn refresh_view(&mut self, epoch: u64) {
        if epoch != 0 && self.view_epoch != Some(epoch) {
            self.view_epoch = Some(epoch);
            self.published = None;
        }
    }
    pub fn delay(&self, _now: u64) -> Option<u64> {
        // No wakeup while idle, awaiting human consent, terminal or revoked.
        self.projection
            .pending
            .filter(|p| !p.phase.terminal() && p.phase != view::Phase::AwaitConsent)
            .map(|_| 20_000)
    }
    pub fn synchronize(&mut self, unlocked: bool, shell: &Shell, cellular: &Snapshot) {
        let internet = !shell.policy().killed(Resource::Internet);
        let wifi = !shell.policy().killed(Resource::Wifi);
        let cell = !shell.policy().killed(Resource::Cellular);
        let permitted = unlocked && internet && cell;
        if self.unlocked && !unlocked || self.permitted && !permitted {
            self.lock();
        }
        self.unlocked = unlocked;
        self.permitted = permitted;
        self.wifi_permitted = unlocked && internet && wifi;
        self.cellular_permitted = unlocked && internet && cell;
        self.cellular = *cellular;
    }
    /// Only in Background. Actual native observations are cached and bounded;
    /// neither profile readiness nor radio registration is synthesized here.
    fn observe(&mut self, storage_ready: bool) -> Result<(), Error> {
        let mut next = view::Snapshot {
            generation: self.catalog.generation.max(1),
            revision: self.catalog.revision.max(1),
            allowed: self.permitted
                && storage_ready
                && !self.storage_fault
                && self.device.is_some(),
            ..view::Snapshot::default()
        };
        let mut cards = core::array::from_fn(|_| None);
        if next.allowed
            && let Some(device) = self.device.as_mut()
        {
            device.poll()?;
            for (index, item) in cards.iter_mut().enumerate() {
                *item = device.observe(index)?;
            }
            next.routes = self.routes.catalog()?;
            for route in &mut next.routes {
                if let Some(value) = route {
                    let selected = self.routes.select(value.identity)?;
                    if !route_allowed(&selected, self.wifi_permitted, self.cellular_permitted) {
                        *route = None;
                    }
                }
            }
            let route_ready = next.routes.iter().any(Option::is_some);
            let mut profile_index = 0;
            for (index, card) in cards.iter().enumerate() {
                let Some(card) = card else { continue };
                if card.id == 0
                    || cards[..index]
                        .iter()
                        .flatten()
                        .any(|other| other.id == card.id)
                {
                    return Err(Error::Invalid);
                }
                let caps = device.capabilities(card.id);
                // A real empty-card observation is admitted independently from
                // modem SIM readiness; any actual PIN/PUK requirement wins.
                let admitted = admission(card, &self.cellular, self.permitted).is_ok();
                next.cards[index] = Some(view::Card {
                    id: card.id,
                    slot: card.identity.session.port.slot,
                    port: card.identity.session.port.port,
                    can_install: admitted && route_ready && caps.install,
                    can_manage: admitted && route_ready && caps.manage,
                });
                for profile in card.profiles.iter().flatten() {
                    if profile_index == next.profiles.len() {
                        return Err(Error::Bounds);
                    }
                    if profile.id == 0 || next.profiles.iter().flatten().any(|p| p.id == profile.id)
                    {
                        return Err(Error::Invalid);
                    }
                    next.profiles[profile_index] = Some(view::Profile {
                        id: profile.id,
                        euicc: card.id,
                        name: gen_app_contract::Text::new(profile.name.as_str())
                            .map_err(|_| Error::Invalid)?,
                        state: if profile.enabled {
                            view::ProfileState::Enabled
                        } else {
                            view::ProfileState::Disabled
                        },
                    });
                    profile_index += 1;
                }
            }
        }
        let identity_changed = self
            .cards
            .iter()
            .zip(&cards)
            .any(|(a, b)| !same_card(a.as_ref(), b.as_ref()));
        if identity_changed || self.catalog.allowed != next.allowed {
            next.generation = self
                .catalog
                .generation
                .checked_add(1)
                .ok_or(Error::Exhausted)?
                .max(1);
        }
        if identity_changed || self.catalog != next {
            next.revision = self
                .catalog
                .revision
                .checked_add(1)
                .ok_or(Error::Exhausted)?
                .max(1);
        }
        if !next.valid() {
            return Err(Error::Invalid);
        }
        self.catalog = next;
        self.cards = cards;
        Ok(())
    }
    fn restore(&mut self, runtime: &mut Runtime) -> Result<(), Error> {
        if self.loaded {
            return Ok(());
        }
        let result = self.restore_once(runtime);
        if result.is_err() {
            // Do not reread a corrupt/unavailable inventory every scheduler
            // pass. A new unlocked session must explicitly read it afresh.
            self.storage_fault = true;
        }
        result
    }
    fn restore_once(&mut self, runtime: &mut Runtime) -> Result<(), Error> {
        let mut store = runtime.private_blob_store();
        let inventory = store.inventory()?;
        let mut bytes = Zeroizing::new([0; CHECKPOINT_BYTES]);
        let mut latest = None;
        for item in inventory.checkpoints.iter().flatten() {
            if item.revision == 0 {
                continue;
            }
            let (_, n) = store
                .read_checkpoint(item.operation, &mut bytes[..])?
                .ok_or(Error::Stale)?;
            if bytes[..n].starts_with(b"ESJ1") {
                latest = Some(latest.map_or(item.operation, |old: u64| old.max(item.operation)));
            }
        }
        if let Some(operation) = latest {
            self.service.restore(&mut store, operation)?;
        }
        self.loaded = true;
        Ok(())
    }
    pub fn request(
        &mut self,
        request: Request,
        input: Option<&SecretInput>,
        runtime: Option<&mut Runtime>,
        now: u64,
    ) -> Result<u64, Failure> {
        if !super::operation_current() || self.view_epoch != Some(request.epoch) {
            return Err(Failure::Stale);
        }
        let runtime = runtime
            .filter(|r| r.unlocked() && r.provisioned())
            .ok_or(Failure::Unavailable)?;
        self.observe(true).map_err(failure)?;
        if !self.catalog.allowed {
            self.projection = self.catalog.clone();
            return Err(Failure::Unavailable);
        }
        self.restore(runtime).map_err(failure)?;
        let mut context = Context {
            device: self.device.as_mut(),
            cards: &self.cards,
            routes: &mut self.routes,
            cellular: &self.cellular,
            catalog: &self.catalog,
            epoch: request.epoch,
            wifi_permitted: self.wifi_permitted,
            cellular_permitted: self.cellular_permitted,
        };
        let result = self
            .service
            .act(
                &mut context,
                &mut runtime.private_blob_store(),
                request,
                input,
                now,
            )
            .map_err(failure);
        if !super::operation_current() {
            self.lock();
            return Err(Failure::Stale);
        }
        self.projection = self.service.snapshot().clone();
        let operation = result?;
        self.pending = Some((request, operation, None));
        Ok(operation)
    }
    pub fn poll(&mut self, runtime: Option<&mut Runtime>, port: &mut Port, now: u64) {
        if !super::operation_current() {
            self.lock();
            return;
        }
        let Some(runtime) = runtime.filter(|r| r.unlocked() && r.provisioned()) else {
            self.lock();
            return;
        };
        let result = (|| {
            self.observe(true)?;
            if !self.catalog.allowed {
                self.service.revoke_local();
                self.projection = self.catalog.clone();
                return Ok(());
            }
            self.restore(runtime)?;
            let mut context = Context {
                device: self.device.as_mut(),
                cards: &self.cards,
                routes: &mut self.routes,
                cellular: &self.cellular,
                catalog: &self.catalog,
                epoch: self.view_epoch.unwrap_or(0),
                wifi_permitted: self.wifi_permitted,
                cellular_permitted: self.cellular_permitted,
            };
            let result = self
                .service
                .poll(&mut context, &mut runtime.private_blob_store(), now);
            self.projection = self.service.snapshot().clone();
            result
        })();
        if let Err(error) = result {
            self.service.revoke_local();
            // Keep an authoritative Unknown projection produced by the owner.
            // An earlier catalog/storage failure instead fences all live I/O.
            if self
                .projection
                .pending
                .is_none_or(|p| p.phase != view::Phase::Unknown)
            {
                self.cards = core::array::from_fn(|_| None);
                self.projection.clear_private();
                self.projection.allowed = false;
            }
            self.projection.error = Some(failure(error));
        }
        if !super::operation_current() {
            self.lock();
            return;
        }
        self.publish(port);
        if let Some((request, operation, previous)) = self.pending {
            let observed = self.projection.pending.filter(|p| p.operation == operation);
            if let Some(pending) = observed {
                if previous == Some(pending.phase) {
                    return;
                }
                let stage = match pending.phase {
                    view::Phase::Complete => Stage::Completed(Ok(())),
                    view::Phase::Unknown => Stage::Completed(Err(Failure::Transport)),
                    view::Phase::Rejected => Stage::Completed(Err(Failure::Cancelled)),
                    view::Phase::AwaitConsent => Stage::Progress(Progress::AwaitingConfirmation),
                    _ => Stage::Progress(Progress::Working),
                };
                port.send(Event::ConnectivityOperation(OperationEvent {
                    request,
                    operation: Operation {
                        id: operation,
                        generation: request.generation,
                    },
                    stage,
                }));
                self.pending =
                    if pending.phase.terminal() || pending.phase == view::Phase::AwaitConsent {
                        None
                    } else {
                        Some((request, operation, Some(pending.phase)))
                    };
            } else if let Some(error) = self.projection.error {
                port.send(Event::ConnectivityOperation(OperationEvent {
                    request,
                    operation: Operation {
                        id: operation,
                        generation: request.generation,
                    },
                    stage: Stage::Completed(Err(error)),
                }));
                self.pending = None;
            }
        }
    }
    pub fn publish(&mut self, port: &mut Port) {
        if let Some(epoch) = self.view_epoch
            && self.published.as_ref() != Some(&self.projection)
        {
            port.send(Event::Esim(epoch, Box::new(self.projection.clone())));
            self.published = Some(self.projection.clone());
        }
    }
    /// No storage or physical I/O. Resume will read the durable journal and
    /// conservatively expose Unknown; it never resends a mutation by itself.
    pub fn lock(&mut self) {
        self.service.revoke_local();
        self.routes.revoke();
        if let Some(device) = self.device.as_mut() {
            device.revoke();
        }
        self.cards = core::array::from_fn(|_| None);
        self.catalog.clear_private();
        self.projection.clear_private();
        for card in self
            .catalog
            .cards
            .iter_mut()
            .chain(self.projection.cards.iter_mut())
            .flatten()
        {
            card.can_install = false;
            card.can_manage = false;
        }
        self.catalog.allowed = false;
        self.projection.allowed = false;
        self.published = None;
        self.pending = None;
        self.loaded = false;
        self.storage_fault = false;
        self.unlocked = false;
        self.permitted = false;
        self.wifi_permitted = false;
        self.cellular_permitted = false;
        self.cellular = Snapshot::EMPTY;
    }
}

fn route_allowed(route: &OwnedRoute, wifi: bool, cellular: bool) -> bool {
    match route {
        OwnedRoute::Wifi(_) => wifi,
        OwnedRoute::Cellular { .. } => cellular,
    }
}
fn same_card(a: Option<&ObservedCard>, b: Option<&ObservedCard>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.id == b.id
                && a.identity.binding == b.identity.binding
                && a.identity.session == b.identity.session
                && a.identity.eid == b.identity.eid
                && a.identity.card_identity == b.identity.card_identity
                && a.identity.modem_identity == b.identity.modem_identity
        }
        _ => false,
    }
}
fn admission(
    card: &ObservedCard,
    cellular: &Snapshot,
    allowed: bool,
) -> Result<EuiccAdmission, Error> {
    let identity = &card.identity;
    let kind = gen_telephony::SimKind::Esim {
        slot: identity.session.port.slot,
        port: identity.session.port.port,
    };
    let mut snapshot = *cellular;
    snapshot.allowed = allowed;
    if identity.profiles == ProfilePresence::Empty {
        // Independent eUICC discovery may precede modem subscription creation.
        // Preserve a real PIN/PUK/blocked observation for this exact slot/port.
        if snapshot
            .subscriptions
            .iter()
            .flatten()
            .any(|s| s.kind == kind && s.sim != gen_telephony::SimState::Unknown)
        {
            return Err(Error::SimLocked);
        }
        let index = snapshot
            .subscriptions
            .iter()
            .position(|s| s.is_some_and(|s| s.id == identity.binding.subscription))
            .or_else(|| snapshot.subscriptions.iter().position(Option::is_none))
            .ok_or(Error::Bounds)?;
        if snapshot.subscriptions[index].is_some_and(|s| s.kind != kind) {
            return Err(Error::Stale);
        }
        snapshot.subscriptions[index] = Some(gen_telephony::Subscription {
            id: identity.binding.subscription,
            kind,
            sim: gen_telephony::SimState::Unknown,
            pin_remaining: None,
            puk_remaining: None,
            registration: gen_telephony::Registration::Unknown,
            radio_enabled: false,
            capabilities: gen_telephony::Capabilities::default(),
        });
        snapshot.modem_epoch = identity.binding.modem_epoch;
    }
    EuiccAdmission::from_snapshot(
        &snapshot,
        EuiccIdentity {
            binding: identity.binding,
            session: identity.session,
            eid: identity.eid,
            card_identity: identity.card_identity,
            modem_identity: identity.modem_identity,
            profiles: identity.profiles,
        },
    )
}
struct Context<'a, R: RouteProvider> {
    device: Option<&'a mut platform::Euicc>,
    cards: &'a [Option<ObservedCard>; view::CARDS],
    routes: &'a mut R,
    cellular: &'a Snapshot,
    catalog: &'a view::Snapshot,
    epoch: u64,
    wifi_permitted: bool,
    cellular_permitted: bool,
}
impl<R: RouteProvider> Platform for Context<'_, R> {
    type Apdu = Apdu;
    type Remote = Https<R>;
    fn presentation_epoch(&self) -> u64 {
        self.epoch
    }
    fn catalog(&mut self) -> Result<view::Snapshot, Error> {
        Ok(self.catalog.clone())
    }
    fn admission(&mut self, euicc: u64) -> Result<EuiccAdmission, Error> {
        if !super::operation_current() || !self.catalog.allowed {
            return Err(Error::Forbidden);
        }
        admission(
            self.cards
                .iter()
                .flatten()
                .find(|c| c.id == euicc)
                .ok_or(Error::Unavailable)?,
            self.cellular,
            self.catalog.allowed,
        )
    }
    fn route(&mut self, route: view::NetworkRoute) -> Result<OwnedRoute, Error> {
        if !super::operation_current()
            || !self
                .catalog
                .routes
                .iter()
                .flatten()
                .any(|r| r.identity == route)
        {
            return Err(Error::Stale);
        }
        let selected = self.routes.select(route)?;
        if !route_allowed(&selected, self.wifi_permitted, self.cellular_permitted) {
            return Err(Error::Forbidden);
        }
        Ok(selected)
    }
    fn device_info(&mut self, euicc: u64, output: &mut [u8]) -> Result<usize, Error> {
        self.device
            .as_ref()
            .ok_or(Error::Unavailable)?
            .device_info(euicc, output)
    }
    fn open_apdu(&mut self, admitted: &EuiccAdmission) -> Result<Apdu, Error> {
        self.device
            .as_mut()
            .ok_or(Error::Unavailable)?
            .open(admitted.session())
    }
    fn remote(&mut self) -> Result<Self::Remote, Error> {
        Ok(Https::new(self.routes.clone()))
    }
    fn profile(&mut self, euicc: u64, profile: u64) -> Result<Iccid, Error> {
        self.cards
            .iter()
            .flatten()
            .find(|c| c.id == euicc)
            .and_then(|c| c.profiles.iter().flatten().find(|p| p.id == profile))
            .map(|p| p.iccid.clone())
            .ok_or(Error::Stale)
    }
}
