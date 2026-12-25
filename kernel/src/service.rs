//! Service actor. Runtime, registry, storage, network and EL0 have one owner on
//! a separate guarded stack. UI owns only a copied projection and typed intents.
//! No mutable object is borrowed across actors. Queues hold bounded owned values.
use crate::{
    applications,
    console::Console,
    interface::{Interface, SystemRequest},
    platform,
    scheduler::{self, InterruptGuard},
    store::Store,
    task::Tasks,
    timer,
};
use alloc::{boxed::Box, vec::Vec};
use core::{
    cell::UnsafeCell,
    fmt::Write,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use gen_app_contract::{
    AppError, AppId, Resource, Rule,
    scene::AppScene,
    store::{Catalogue, PackageReview},
};
use gen_desktop::catalog::Control;
use gen_hal::Platform;
use gen_policy::{App, Mode};
use gen_shell::{Command, Key, Shell};
use gen_ui::Effect;
use zeroize::{Zeroize, Zeroizing};
type Runtime = gen_runtime::Runtime<platform::Block>;
type Revision = (u64, bool, bool);
mod assistant;
mod bootstrap;
mod cloud;
mod communication;
pub(crate) mod connectivity;
mod esim;
mod key_portfolio;
pub(crate) mod network;
mod pointer_queue;
mod project_connections;
mod project_credentials;
mod push;
mod target;
mod terminal;
use gen_system::terminal as tty;
pub(crate) use target::execution_target;
static ACTIVE_EPOCH: AtomicU64 = AtomicU64::new(1);
static EPOCH: AtomicU64 = AtomicU64::new(1);
static DISPLAY_EPOCH: AtomicU64 = AtomicU64::new(1);
// Service faults have no synchronous UI intent. The UI observes this boundary
// before accepting more input, even while cleanup has not emitted any event.
static FORCED_LOCK_EPOCH: AtomicU64 = AtomicU64::new(0);
static EMERGENCY: AtomicBool = AtomicBool::new(false);
// Only an explicit session closure may drain already accepted local state after
// pre-cover. Any intervening restriction or emergency invalidates this stamp.
static GRACEFUL_CLOSE_EPOCH: AtomicU64 = AtomicU64::new(0);
// Rearmed only after the UI has consumed publications and released readers.
static PROJECT_PUBLICATION_PENDING: AtomicBool = AtomicBool::new(false);
pub fn operation_current() -> bool {
    ACTIVE_EPOCH.load(Ordering::Acquire) == epoch() && !EMERGENCY.load(Ordering::Acquire)
}
fn graceful_close_pending() -> bool {
    GRACEFUL_CLOSE_EPOCH.load(Ordering::Acquire) == epoch() && !EMERGENCY.load(Ordering::Acquire)
}
pub fn epoch() -> u64 {
    EPOCH.load(Ordering::Acquire)
}
pub fn display_epoch() -> u64 {
    DISPLAY_EPOCH.load(Ordering::Acquire)
}
pub fn forced_lock_epoch() -> u64 {
    FORCED_LOCK_EPOCH.load(Ordering::Acquire)
}
/// IRQ acknowledgement only publishes an event stamp and wakes its owner.
pub fn wake_network() {
    network::acknowledge_interrupt();
    scheduler::wake_service();
}

// CPU0 only. IRQ guards protect queue metadata and ownership moves; destructors,
// allocations and all work run after the guard is dropped. Never used by an IRQ.
struct Mailbox<T, const N: usize>(UnsafeCell<gen_runtime::dispatch::Queue<T, N>>);
unsafe impl<T: Send, const N: usize> Sync for Mailbox<T, N> {}
impl<T, const N: usize> Mailbox<T, N> {
    const fn new() -> Self {
        Self(UnsafeCell::new(gen_runtime::dispatch::Queue::new()))
    }
    fn push(&self, value: T) -> Result<(), T> {
        let _guard = InterruptGuard::new();
        unsafe { (&mut *self.0.get()).push(value) }
    }
    fn pop(&self) -> Option<T> {
        let _guard = InterruptGuard::new();
        unsafe { (&mut *self.0.get()).pop() }
    }
    fn is_empty(&self) -> bool {
        let _guard = InterruptGuard::new();
        unsafe { (&*self.0.get()).is_empty() }
    }
}
static COMMANDS: Mailbox<Box<Job>, 16> = Mailbox::new();
static PRIORITY: Mailbox<Box<Job>, 8> = Mailbox::new();
static EVENTS: Mailbox<Envelope, 32> = Mailbox::new();
struct Job {
    order: u64,
    epoch: u64,
    command: Work,
}
// The queue owns bounded jobs; large private inputs have separate owned boxes.
// Pointer/viewport metadata bypass this allocation through their fixed mailbox.
#[allow(clippy::large_enum_variant)]
enum Work {
    Terminal(Box<tty::Request>, tty::Environment),
    ProjectCredential(
        gen_app_contract::project_credentials::Command,
        Option<Box<gen_ui::ProjectCredentialSecrets>>,
    ),
    ProjectCredentialPresented(u64, u64, bool),
    AssistantIntent(
        gen_system::assistant::intent::Request,
        Option<gen_system::assistant::intent::Input>,
    ),
    CallAction(gen_ui::calls::Request),
    Connectivity(
        gen_app_contract::connectivity::Request,
        gen_app_contract::connectivity::SecretInput,
    ),
    #[cfg(feature = "runtime-lab")]
    SealDiagnostic,
    ContinueActions,
    System(
        gen_system::setup::Command,
        gen_system::credential::Secret,
        gen_system::credential::Secret,
    ),
    Request(
        SystemRequest,
        Zeroizing<[u8; 128]>,
        usize,
        Option<Box<Preferences>>,
    ),
    Launch(App),
    Console(Box<str>),
    Preferences(Preferences),
    Visibility {
        application: bool,
        store: bool,
    },
}
pub struct Preferences {
    bytes: Zeroizing<[u8; gen_desktop::preferences::MAX_BYTES]>,
    len: usize,
    revision: Revision,
}
enum Event {
    Terminal(tty::Ticket, tty::Response, gen_terminal::Text),
    ProjectConnections(Box<gen_app_contract::project_connections::Projection>),
    ProjectCredentials(Box<gen_app_contract::project_credentials::Request>),
    ProjectCredentialsFinished(u64, u64),
    ProjectCredentialsRetry(u64, u64),
    ProjectReview(Box<gen_app_contract::project_review::Review>),
    ProjectReviewFinished(u64, u64),
    ProjectReviewRetry(u64, u64),
    Assistant(
        gen_system::assistant::Request,
        gen_system::assistant::Snapshot,
    ),
    AssistantBusy(gen_system::assistant::Request),
    AssistantIntent(Box<gen_system::assistant::intent::Projection>),
    AssistantIntentBusy(gen_system::assistant::intent::Request),
    AssistantNavigate(
        gen_system::assistant::intent::Request,
        gen_system::assistant::intent::Destination,
    ),
    RetryGeometry(GeometryRetry),
    NotificationBusy(gen_app_contract::notifications::management::Request),
    PublicCalls(gen_app_contract::telephony::PublicCalls),
    CallActionCompleted(
        gen_ui::calls::Request,
        Result<(), gen_hal::connectivity::Failure>,
    ),
    ScopeChanged(bool),
    Notifications(u64, Box<gen_app_contract::notifications::Projection>),
    NotificationPreferences(
        gen_app_contract::notifications::management::Request,
        Box<gen_app_contract::notifications::management::Projection>,
        Option<AppError>,
    ),
    PushPending(u8),
    NotificationTarget(gen_app_contract::notifications::Target),
    Connectivity(Box<connectivity::Projection>),
    Esim(u64, Box<gen_app_contract::connectivity::esim::Snapshot>),
    ConnectivityOperation(gen_app_contract::connectivity::OperationEvent),
    Communication(u64, Box<gen_app_contract::communication::Projection>),
    #[cfg(feature = "runtime-lab")]
    DiagnosticSealed,
    ActionReview(Option<Box<gen_app_contract::actions::ReviewView>>),
    ActionGrants(Box<[gen_app_contract::actions::GrantSummary]>),
    PowerReady(gen_system::power::Request),
    PowerFailed(gen_system::power::Request, gen_system::power::Failure),
    Account(gen_system::account::Status),
    KeyPortfolio(
        gen_app_contract::key_portfolio::Request,
        Box<gen_app_contract::key_portfolio::Projection>,
    ),
    System(gen_system::setup::Projection),
    Recovery(Zeroizing<Vec<u8>>),
    SystemFailed,
    Snapshot(Box<Snapshot>),
    Notify(&'static str),
    UnlockPrompt,
    Unlocked,
    Preferences(Zeroizing<Vec<u8>>),
    PreferencesSaved(Option<Revision>),
    Application(
        AppId,
        u64,
        Box<AppScene>,
        Option<gen_app_contract::vector::Assets>,
    ),
    ApplicationSet(
        AppId,
        u64,
        alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>,
        Option<gen_app_contract::vector::Assets>,
    ),
    ApplicationFailed(AppId, u64),
    Catalogue(u64, Box<Catalogue>),
    Review(u64, Box<PackageReview>),
    Busy(u64, bool),
    Console(Box<str>),
}
#[derive(Clone, Copy)]
enum GeometryRetry {
    Viewport(gen_ui::ViewportRequest),
    Scroll(gen_ui::ScrollRequest),
}
impl Event {
    fn retry_metadata(&self) -> bool {
        matches!(
            self,
            Self::RetryGeometry(_)
                | Self::NotificationBusy(_)
                | Self::AssistantBusy(_)
                | Self::AssistantIntentBusy(_)
                | Self::ProjectReviewRetry(..)
                | Self::ProjectCredentialsRetry(..)
        ) || matches!(self, Self::ProjectConnections(value) if value.error.is_some())
    }
    fn apply_retry(&self, ui: &mut Interface) -> bool {
        match self {
            Self::ProjectConnections(value) if value.error.is_some() => {
                ui.apply_project_connections((**value).clone());
            }
            Self::ProjectCredentialsRetry(token, epoch) => {
                ui.retry_project_credentials(*token, *epoch);
            }
            Self::ProjectReviewRetry(token, epoch) => {
                ui.retry_project_review(*token, *epoch);
            }
            Self::AssistantBusy(request) => ui.assistant_busy(*request),
            Self::AssistantIntentBusy(request) => ui.assistant_intent_busy(*request),
            Self::RetryGeometry(GeometryRetry::Viewport(request)) => {
                ui.retry_viewport_request(*request);
            }
            Self::RetryGeometry(GeometryRetry::Scroll(request)) => {
                ui.retry_scroll_request(*request);
            }
            Self::NotificationBusy(request) => {
                ui.notification_preferences(*request, Default::default(), Some(AppError::Busy))
            }
            _ => return false,
        }
        true
    }
}
fn unstarted_feedback(request: &SystemRequest) -> Option<Event> {
    match request {
        SystemRequest::Desktop(Effect::ProjectConnections(request)) => {
            Some(Event::ProjectConnections(Box::new(
                gen_app_contract::project_connections::Projection::failure(
                    *request,
                    AppError::Busy,
                ),
            )))
        }
        SystemRequest::Desktop(Effect::ProjectCredential(command)) => {
            Some(Event::ProjectCredentialsRetry(command.token, command.epoch))
        }
        SystemRequest::Desktop(Effect::ProjectReviewDecision(token, epoch, _)) => {
            Some(Event::ProjectReviewRetry(*token, *epoch))
        }
        SystemRequest::Viewport(request) => {
            Some(Event::RetryGeometry(GeometryRetry::Viewport(*request)))
        }
        SystemRequest::Scroll(request) => {
            Some(Event::RetryGeometry(GeometryRetry::Scroll(*request)))
        }
        SystemRequest::Desktop(Effect::NotificationManage(request)) => {
            Some(Event::NotificationBusy(*request))
        }
        SystemRequest::Desktop(Effect::Assistant(request)) => Some(Event::AssistantBusy(*request)),
        SystemRequest::Desktop(Effect::AssistantIntent(request)) => {
            Some(Event::AssistantIntentBusy(*request))
        }
        _ => None,
    }
}
struct Envelope {
    epoch: u64,
    event: Event,
}
impl Drop for Envelope {
    fn drop(&mut self) {
        if let Event::Application(_, _, scene, _) = &mut self.event {
            scene.clear();
        }
    }
}
/// Trusted UI projection; no key material or mutable runtime reference. Dropping
/// a replaced projection clears the notes and published private values it owns.
struct Discard;
impl core::fmt::Write for Discard {
    fn write_str(&mut self, _: &str) -> core::fmt::Result {
        Ok(())
    }
}
pub struct Snapshot {
    view: Shell,
    pub version: u64,
    pub epoch: u64,
}
impl Snapshot {
    pub fn new(shell: &Shell, version: u64) -> Box<Self> {
        Box::new(Self {
            view: shell.clone(),
            version,
            epoch: epoch(),
        })
    }
    pub fn view(&self) -> &Shell {
        &self.view
    }
    fn retire_forced_lock(&mut self, observed: &mut u64) -> bool {
        let forced = forced_lock_epoch();
        if forced <= *observed {
            return false;
        }
        self.restrict(&SystemRequest::Lock(true));
        self.epoch = epoch();
        *observed = forced;
        true
    }
    fn restrict(&mut self, request: &SystemRequest) {
        self.view.clear_private_session();
        let now = timer::seconds();
        match request {
            SystemRequest::Uninstall(id)
            | SystemRequest::Desktop(Effect::UninstallProject { id, .. }) => {
                // Retire local windows and old callback generations before
                // storage work. The installed catalogue changes only on receipt.
                let _ = self.view.trusted_applications_mut().close(*id, now);
            }
            SystemRequest::Permission(
                id,
                resource,
                Rule {
                    mode: Mode::Deny, ..
                },
            )
            | SystemRequest::Desktop(Effect::AppRule {
                id,
                resource,
                mode: Mode::Deny,
                ..
            }) => {
                if let Some(subject) = self.view.applications().get(*id).and_then(|r| r.subject) {
                    let _ = self
                        .view
                        .trusted_applications_mut()
                        .trusted_policy_mut()
                        .set_rule(subject, *resource, Rule::DENY, now);
                }
            }
            SystemRequest::Kill(resource, true) => {
                let _ = self
                    .view
                    .execute_command(Command::Select(*resource), now, &mut Discard);
                let _ = self
                    .view
                    .execute_command(Command::Kill(true), now, &mut Discard);
            }
            SystemRequest::Lock(true) | SystemRequest::Power(_) | SystemRequest::Emergency => {
                let _ = self
                    .view
                    .execute_command(Command::Lock(true), now, &mut Discard);
            }
            _ => {}
        }
    }
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        self.view.clear_private_session();
    }
}

// Service-side UI port: callbacks become owned, versioned messages. They never
// reach into UiState, renderer caches or a reference suspended on the UI stack.
pub trait Presentation {
    /// Correlation of the current trusted application-view request.
    fn request_id(&self) -> u64 {
        0
    }
    fn system_projection(&mut self, projection: gen_system::setup::Projection);
    fn recovery(&mut self, code: &[u8]);
    fn notify(&mut self, text: &'static str);
    fn changed(&mut self, shell: &Shell, toast: bool);
    fn unlock_prompt(&mut self);
    fn unlocked(&mut self);
    fn take_secret(&mut self, out: &mut [u8; 128]) -> usize;
    fn restore_preferences(&mut self, bytes: &[u8]) -> Result<(), AppError>;
    fn preferences_saved(&mut self);
    fn preferences_due(&mut self, force: bool) -> bool;
    fn encode_preferences(&self, out: &mut [u8; gen_desktop::preferences::MAX_BYTES]) -> usize;
    fn show_application(&mut self, id: AppId, scene: AppScene);
    fn show_application_set(
        &mut self,
        id: AppId,
        _scene: gen_app_contract::scene::segmented::SceneSet,
        _assets: Option<gen_app_contract::vector::Assets>,
    ) {
        // A host without this capability must fail, never display only chunk0.
        self.application_failed(id);
    }
    fn show_application_shared(
        &mut self,
        id: AppId,
        _scene: alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>,
        _assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.application_failed(id);
    }
    fn show_application_vectors(
        &mut self,
        id: AppId,
        scene: AppScene,
        _assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.show_application(id, scene);
    }
    fn application_failed(&mut self, id: AppId);
    fn store_visible(&self) -> bool;
    fn store_catalogue(&mut self, request: u64, page: Catalogue);
    fn store_busy(&mut self, request: u64, busy: bool);
    fn store_review(&mut self, request: u64, review: PackageReview);
}
struct Port {
    application_request: u64,
    epoch: u64,
    secret: Zeroizing<[u8; 128]>,
    secret_len: usize,
    preferences: Option<Preferences>,
    store: bool,
    changed: bool,
}
impl Port {
    fn new() -> Self {
        Self {
            epoch: epoch(),
            application_request: 0,
            secret: Zeroizing::new([0; 128]),
            secret_len: 0,
            preferences: None,
            store: false,
            changed: false,
        }
    }
    fn send(&mut self, event: Event) {
        let mut value = Envelope {
            epoch: self.epoch,
            event,
        };
        loop {
            let current = epoch();
            // Only negative acknowledgements carrying public request metadata
            // may survive retirement. The UI rechecks their exact identity;
            // no success, private projection or authority is rebound here.
            if value.event.retry_metadata() {
                value.epoch = current;
            } else if self.epoch != current {
                return;
            }
            match EVENTS.push(value) {
                Ok(()) => return,
                Err(returned) => {
                    value = returned;
                    scheduler::sleep_service(Some(0), || true);
                }
            }
        }
    }
}
impl Presentation for Port {
    fn request_id(&self) -> u64 {
        self.application_request
    }
    fn system_projection(&mut self, mut projection: gen_system::setup::Projection) {
        projection.cloud_available = cloud::Cloud::configured();
        projection.settings.energy_saver &= scheduler::energy_admission().is_ok();
        self.send(Event::System(projection));
    }
    fn recovery(&mut self, code: &[u8]) {
        self.send(Event::Recovery(Zeroizing::new(code.to_vec())));
    }
    fn notify(&mut self, text: &'static str) {
        self.send(Event::Notify(text));
    }
    fn changed(&mut self, shell: &Shell, toast: bool) {
        self.changed = true;
        if toast {
            self.notify(gen_ui::feedback(shell.last()));
        }
    }
    fn unlock_prompt(&mut self) {
        self.changed = true;
        self.send(Event::UnlockPrompt);
    }
    fn unlocked(&mut self) {
        if forced_lock_epoch() != 0 && self.epoch <= forced_lock_epoch() {
            // Called only after successful authentication. The new projection
            // must use a later epoch; an old Unlocked event is insufficient.
            let _guard = InterruptGuard::new();
            advance_access_epoch();
            self.epoch = epoch();
            ACTIVE_EPOCH.store(self.epoch, Ordering::Release);
        }
        self.changed = true;
        self.send(Event::Unlocked);
    }
    fn take_secret(&mut self, out: &mut [u8; 128]) -> usize {
        out.copy_from_slice(&*self.secret);
        self.secret.zeroize();
        core::mem::take(&mut self.secret_len)
    }
    fn restore_preferences(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        gen_desktop::Desktop::decode_preferences(bytes)?;
        self.send(Event::Preferences(Zeroizing::new(bytes.to_vec())));
        Ok(())
    }
    fn preferences_saved(&mut self) {
        let revision = self.preferences.take().map(|p| p.revision);
        self.send(Event::PreferencesSaved(revision));
    }
    fn preferences_due(&mut self, _force: bool) -> bool {
        self.preferences.is_some()
    }
    fn encode_preferences(&self, out: &mut [u8; gen_desktop::preferences::MAX_BYTES]) -> usize {
        self.preferences.as_ref().map_or(0, |p| {
            out.copy_from_slice(&*p.bytes);
            p.len
        })
    }
    fn show_application(&mut self, id: AppId, scene: AppScene) {
        self.show_application_vectors(id, scene, None);
    }
    fn show_application_set(
        &mut self,
        id: AppId,
        scene: gen_app_contract::scene::segmented::SceneSet,
        assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.show_application_shared(id, alloc::sync::Arc::new(scene), assets);
    }
    fn show_application_shared(
        &mut self,
        id: AppId,
        scene: alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>,
        assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.send(Event::ApplicationSet(
            id,
            self.application_request,
            scene,
            assets,
        ));
    }
    fn show_application_vectors(
        &mut self,
        id: AppId,
        scene: AppScene,
        assets: Option<gen_app_contract::vector::Assets>,
    ) {
        self.send(Event::Application(
            id,
            self.application_request,
            Box::new(scene),
            assets,
        ));
    }
    fn store_visible(&self) -> bool {
        self.store
    }
    fn application_failed(&mut self, id: AppId) {
        self.send(Event::ApplicationFailed(id, self.application_request));
    }
    fn store_catalogue(&mut self, request: u64, page: Catalogue) {
        self.store = true;
        self.send(Event::Catalogue(request, Box::new(page)));
    }
    fn store_busy(&mut self, request: u64, busy: bool) {
        // Opening the store is asynchronous on the UI actor. Keep the service
        // projection current before polling the download; otherwise the first
        // poll can cancel it before the UI acknowledges the new modal.
        if busy {
            self.store = true;
        }
        self.send(Event::Busy(request, busy));
    }
    fn store_review(&mut self, request: u64, review: PackageReview) {
        self.store = true;
        self.send(Event::Review(request, Box::new(review)));
    }
}
pub struct Service {
    terminal: terminal::Sessions,
    project_credentials: project_credentials::Credentials,
    projects: crate::projects::Projects,
    assistant: assistant::Assistant,
    notifications: Option<Box<gen_runtime::notifications::Center>>,
    notification_job: Option<gen_runtime::communication_store::JournalId>,
    notification_retry: gen_runtime::notifications::DeliverySchedule,
    notification_scan: bool,
    notification_view_epoch: Option<u64>,
    last_feedback: Option<gen_app_contract::notifications::Token>,
    communication: Option<communication::Pending>,
    connections: Box<connectivity::Connections>,
    esim: Box<esim::Esim>,
    action_projection: Option<((u64, u64, u64), u64)>,
    cloud: cloud::Cloud,
    push: push::Push,
    wallet: key_portfolio::Wallet,
    blank_disk: Option<platform::Block>,
    boot_failed: bool,
    shell: Shell,
    runtime: Option<Box<Runtime>>,
    tasks: Tasks,
    store: Store,
    network: network::Network,
    port: Port,
    version: u64,
}
impl Service {
    #[inline(never)]
    pub fn new(shell: Shell, mut runtime: Option<Box<Runtime>>, tasks: Tasks) -> Box<Self> {
        if let Some(runtime) = runtime.as_deref_mut() {
            runtime.set_operation_probe(operation_current);
        }
        Box::new(Self {
            terminal: terminal::Sessions::new(),
            project_credentials: project_credentials::Credentials::new(),
            projects: crate::projects::Projects::new(),
            notifications: None,
            assistant: assistant::Assistant::new(),
            notification_job: None,
            notification_retry: Default::default(),
            notification_scan: true,
            notification_view_epoch: None,
            last_feedback: None,
            communication: None,
            connections: connectivity::Connections::new(),
            esim: esim::Esim::new(),
            action_projection: None,
            cloud: cloud::Cloud::new(),
            push: push::Push::new(),
            wallet: key_portfolio::Wallet::new(),
            blank_disk: None,
            boot_failed: true,
            shell,
            runtime,
            tasks,
            store: Store::new(),
            network: network::Network::new(),
            port: Port::new(),
            version: 0,
        })
    }
    fn lock(&mut self) {
        let _ = self.close_session(false);
    }
    /// A failed storage transaction may retire Runtime's vault without a UI
    /// command. Retire its projections and all private execution as well. The
    /// epoch changes before cleanup, so queued completions cannot republish
    /// pixels or permissions from the failed session.
    fn settle_vault_loss(&mut self) {
        if self.shell.policy().locked()
            || !self
                .runtime
                .as_ref()
                .is_some_and(|runtime| runtime.setup_complete() && !runtime.unlocked())
        {
            return;
        }
        self.announce_vault_loss();
        self.retire_lost_vault();
    }
    fn announce_vault_loss(&mut self) {
        {
            let _guard = InterruptGuard::new();
            advance_epoch();
            self.port.epoch = epoch();
            ACTIVE_EPOCH.store(self.port.epoch, Ordering::Release);
            FORCED_LOCK_EPOCH.store(self.port.epoch, Ordering::Release);
        }
    }
    fn retire_lost_vault(&mut self) {
        self.assistant.retire(self.runtime.as_deref_mut());
        // A fault also withdraws the sealed receive admission. This is stronger
        // than an ordinary screen lock; never write through a poisoned store.
        self.retire_push();
        self.connections.lock(true);
        self.network.revoke_all();
        self.lock();
        self.project_locked();
        self.port.changed = true;
    }
    fn clear_notifications(&mut self) {
        self.notifications = None;
        self.notification_job = None;
        self.notification_retry = Default::default();
        self.notification_scan = true;
        self.notification_view_epoch = None;
    }
    /// System-owned projections bypass application leases, but their pixels
    /// must carry the same conservative source provenance for revocation.
    fn note_system_reads(&mut self, resources: &[Resource]) {
        let mut changed = false;
        for &resource in resources {
            let policy = self.shell.trusted_applications_mut().trusted_policy_mut();
            let known = policy.resource_was_issued(resource);
            if policy.note_system_read(resource).is_ok() && !known {
                changed = true;
            }
        }
        if changed {
            // Publish provenance before private data, so a concurrent UI kill
            // retires these pixels even when no application ever held a lease.
            self.publish();
        }
    }
    /// One committed event per service pass. Notification storage is secondary
    /// to the communication journal: failure cannot cause another SMS send or
    /// delete an uncommitted modem receipt. The durable outbox survives both
    /// crashes and the volatile notice queue; only committed delivery ACKs it.
    fn poll_notifications(&mut self, now: u64) {
        if self.shell.policy().locked()
            || !self.runtime.as_ref().is_some_and(|r| r.unlocked())
            || !operation_current()
        {
            return;
        }
        if self
            .runtime
            .as_ref()
            .is_some_and(|r| r.notification_requests_pending())
        {
            self.note_system_reads(&[Resource::Notifications]);
            let result = (|| {
                let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                if self.notifications.is_none() {
                    self.notifications = Some(Box::new(runtime.load_notifications()?));
                }
                runtime.process_notification(
                    self.shell.trusted_applications_mut(),
                    self.notifications
                        .as_deref_mut()
                        .ok_or(AppError::Unsupported)?,
                    timer::seconds(),
                )
            })();
            match result {
                Ok(true) => self.publish_notifications(),
                Ok(false) => {}
                Err(_) => {
                    self.notifications = None;
                    self.port.notify("La notification n’a pas été publiée.");
                }
            }
            return;
        }
        if self.connections.take_notification().is_some() {
            self.notification_scan = true;
            self.notification_retry.wake();
        }
        if !self.notification_retry.due(now) {
            return;
        }
        if self.notification_job.is_none() && self.notification_scan {
            let result = self
                .runtime
                .as_deref_mut()
                .ok_or(AppError::Unsupported)
                .and_then(|runtime| runtime.pending_communication_notification());
            match result {
                Ok(Some(id)) => self.notification_job = Some(id),
                Ok(None) => {
                    self.notification_scan = false;
                    self.notification_retry.idle();
                }
                Err(_) => {
                    self.notification_retry.failed(now);
                    return;
                }
            }
        }
        let Some(id) = self.notification_job else {
            return;
        };
        self.note_system_reads(&[
            Resource::MessagesRead,
            Resource::CallHistory,
            Resource::Notifications,
        ]);
        let result = (|| {
            let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
            if self.notifications.is_none() {
                self.notifications = Some(Box::new(runtime.load_notifications()?));
            }
            let center = self.notifications.as_mut().ok_or(AppError::Unsupported)?;
            let changed = runtime.deliver_communication_notification(
                id,
                center,
                !self.shell.policy().killed(Resource::MessagesRead),
                !self.shell.policy().killed(Resource::CallHistory),
            )?;
            if changed {
                self.publish_notifications();
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.notification_job = None;
                self.notification_scan = true;
                self.notification_retry.completed();
            }
            Err(error) => {
                // Reload the last committed center before retrying, never a
                // partially changed in-memory projection.
                self.notifications = None;
                if matches!(
                    error,
                    AppError::Locked | AppError::Denied | AppError::StaleInstance
                ) {
                    self.notification_job = None;
                    self.notification_scan = true;
                }
                self.notification_retry.failed(now);
            }
        }
    }
    pub(super) fn system_notification(&mut self, code: u16, title: &str, body: &str) {
        if !operation_current() || self.shell.policy().locked() {
            return;
        }
        let result = (|| {
            let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
            if self.notifications.is_none() {
                self.notifications = Some(Box::new(runtime.load_notifications()?));
            }
            let center = self
                .notifications
                .as_deref_mut()
                .ok_or(AppError::Unsupported)?;
            if center.publish_system(code, title, body, timer::seconds())? {
                runtime.save_notifications(center)?;
            }
            Ok::<(), AppError>(())
        })();
        if result.is_ok() {
            self.publish_notifications();
        } else {
            self.notifications = None;
        }
    }
    fn publish_notifications(&mut self) {
        let Some(view_epoch) = self.notification_view_epoch else {
            return;
        };
        let Some(center) = &self.notifications else {
            return;
        };
        let manager = self.shell.applications();
        let projection = center.project_filtered(
            !self.shell.policy().locked(),
            epoch(),
            !self.shell.policy().killed(Resource::MessagesRead),
            !self.shell.policy().killed(Resource::CallHistory),
            |id| {
                self.runtime
                    .as_deref()
                    .is_some_and(|runtime| runtime.notification_application_current(center, id))
                    && !manager.policy().killed(Resource::Notifications)
                    && manager
                        .records()
                        .find(|r| r.id == id)
                        .is_some_and(|record| {
                            record
                                .manifest
                                .permissions
                                .contains(Resource::Notifications)
                                && record.subject.is_some_and(|subject| {
                                    manager.policy().rule(subject, Resource::Notifications).mode
                                        != Mode::Deny
                                })
                        })
            },
        );
        if let Some(alert) = projection.alert
            && self.last_feedback != Some(alert.token)
            && !self.shell.policy().locked()
            && operation_current()
        {
            self.last_feedback = Some(alert.token);
            let cue = gen_hal::feedback::Cue {
                sound: alert.sound,
                vibration: alert.vibration,
            }
            .admitted(platform::Active::notification_feedback_capabilities());
            if cue.active() {
                let _ = platform::Active::notification_feedback(cue);
            }
        }
        self.port
            .send(Event::Notifications(view_epoch, Box::new(projection)));
    }
    fn notification_delay(&self, now: u64) -> Option<u64> {
        (!self.shell.policy().locked()
            && self.runtime.as_ref().is_some_and(|r| r.unlocked())
            && (self.notification_job.is_some()
                || self.notification_scan
                || self
                    .runtime
                    .as_ref()
                    .is_some_and(|r| r.notification_requests_pending())))
        .then(|| {
            if self
                .runtime
                .as_ref()
                .is_some_and(|r| r.notification_requests_pending())
            {
                Some(0)
            } else {
                self.notification_retry.delay(now)
            }
        })
        .flatten()
    }
    fn retire_push(&mut self) {
        self.push.cancel();
        if let Some(runtime) = self.runtime.as_deref_mut() {
            runtime.revoke_push_reception();
        }
        self.port.send(Event::PushPending(0));
    }
    fn close_session(&mut self, durable: bool) -> Result<(), AppError> {
        self.close_private(durable, None)
    }
    fn close_private(
        &mut self,
        durable: bool,
        retirement: Option<crate::projects::Retirement>,
    ) -> Result<(), AppError> {
        let draining = retirement.is_some();
        if draining {
            let _ = GRACEFUL_CLOSE_EPOCH.compare_exchange(
                self.port.epoch,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            let _ = writeln!(
                Console,
                "PROJECT_CLOSURE_DRAIN at_ms={}",
                timer::milliseconds()
            );
        }
        let saved = if let Some(runtime) = self.runtime.as_deref_mut().filter(|r| r.unlocked()) {
            match retirement {
                Some(reason) => self.projects.flush_retiring(runtime, &self.shell, reason),
                None => self.projects.flush(runtime, &self.shell, None),
            }
        } else {
            Ok(())
        };
        if draining && self.port.epoch != epoch() && graceful_close_pending() {
            // A newer explicit closure owns the final drain. Do not destroy
            // accepted state before its priority command reaches this owner.
            return Err(AppError::StaleInstance);
        }
        self.terminal = terminal::Sessions::new();
        self.project_credentials.clear();
        PROJECT_PUBLICATION_PENDING.store(false, Ordering::Release);
        self.projects.clear();
        self.assistant.retire(self.runtime.as_deref_mut());
        // The persisted ciphertext is retained; no decrypted notification body
        // survives vault closure or a switch of local/account scope.
        if durable {
            self.retire_push();
        }
        self.clear_notifications();
        self.cancel_communication();
        self.connections.lock(durable);
        self.esim.lock();
        self.cloud.cancel();
        self.wallet.clear();
        self.store.cancel();
        if durable {
            self.network.revoke_all();
        } else {
            self.network.revoke_application();
        }
        self.port.secret.zeroize();
        self.port.secret_len = 0;
        self.port.preferences = None;
        let result = if let Some(runtime) = self.runtime.as_deref_mut() {
            if durable {
                runtime.prepare_power(self.shell.trusted_applications_mut(), timer::seconds())
            } else {
                runtime.lock(self.shell.trusted_applications_mut(), timer::seconds())
            }
        } else {
            let locked = self
                .shell
                .execute_command(Command::Lock(true), timer::seconds(), &mut Console)
                .map_err(|_| AppError::Denied);
            let closed = self
                .shell
                .trusted_applications_mut()
                .close_all(timer::seconds());
            let synced = if durable {
                self.blank_disk.as_mut().map_or(Ok(()), |disk| {
                    use gen_hal::services::BlockDevice;
                    disk.flush().map_err(|_| AppError::Storage)
                })
            } else {
                Ok(())
            };
            locked.and(closed).and(synced)
        };
        unsafe {
            self.tasks.reset();
        }
        self.shell.clear_private_session();
        result.and(saved)
    }
    fn prepare_power(
        &mut self,
        request: gen_system::power::Request,
        preferences: Option<Box<Preferences>>,
    ) {
        use gen_hal::Platform;
        use gen_system::power::Failure;
        if request.id == 0 || !platform::Active::power_capabilities().supports(request.action) {
            self.port
                .send(Event::PowerFailed(request, Failure::Unavailable));
            return;
        }
        let saved = if let Some(p) = preferences
            && let Some(runtime) = self.runtime.as_deref_mut()
            && runtime.unlocked()
        {
            gen_desktop::Desktop::decode_preferences(&p.bytes[..p.len]).and_then(
                |(_, reduced, contrast)| {
                    runtime.write_preferences_with_accessibility(
                        &p.bytes[..p.len],
                        reduced,
                        contrast,
                    )
                },
            )
        } else {
            Ok(())
        };
        let closed = self.close_private(true, Some(crate::projects::Retirement::Power));
        if self.port.epoch != epoch() && graceful_close_pending() {
            return;
        }
        self.project_locked();
        while COMMANDS.pop().is_some() {}
        while PRIORITY.pop().is_some() {}
        pointer_queue::clear();
        let durable = saved.and(closed).is_ok();
        // close_session erased keys, reset EL0 tasks and cleared private state
        // even if the storage barrier failed. Preserve that failure separately
        // so a terminal public diagnostic does not need to claim durability.
        platform::Active::qualification_storage_retired(durable);
        if durable {
            self.port.send(Event::PowerReady(request));
        } else {
            self.port
                .send(Event::PowerFailed(request, Failure::Storage));
        }
    }
    fn publish(&mut self) {
        self.settle_vault_loss();
        self.network.synchronize(epoch());
        let unlocked = !self.boot_failed
            && self.blank_disk.is_none()
            && self
                .runtime
                .as_ref()
                .is_none_or(|r| r.setup_complete() && r.unlocked())
            && !self.shell.policy().locked();
        if unlocked
            && self
                .runtime
                .as_ref()
                .is_some_and(|runtime| runtime.unlocked())
        {
            // Optional admission follows restored app principals; a full legacy
            // registry keeps its existing applications rather than failing boot.
            let _ = self
                .shell
                .trusted_applications_mut()
                .admit_studio(timer::seconds());
        }
        self.connections.synchronize(unlocked, &self.shell);
        self.esim
            .synchronize(unlocked, &self.shell, &self.connections.cellular_snapshot());
        self.version = self.version.saturating_add(1);
        self.port
            .send(Event::Snapshot(Snapshot::new(&self.shell, self.version)));
        self.port.changed = false;
    }
    fn poll_projects(&mut self) {
        let publication = if let Some(runtime) = self.runtime.as_deref_mut() {
            self.projects
                .poll(runtime, &mut self.shell, &mut self.network)
        } else {
            None
        };
        self.settle_vault_loss();
        if operation_current()
            && !self.shell.policy().locked()
            && self.runtime.as_ref().is_some_and(|r| r.unlocked())
            && let Some(publication) = publication
        {
            self.port.application_request = publication.request;
            self.port.show_application_shared(
                publication.application,
                publication.scene,
                publication.assets,
            );
        }
        if let Some(message) = self.projects.take_feedback() {
            self.port.notify(message);
        }
        self.poll_project_credentials();
        PROJECT_PUBLICATION_PENDING.store(self.projects.publication_pending(), Ordering::Release);
        if operation_current()
            && !self.shell.policy().locked()
            && !self.project_credentials.active()
        {
            match self.projects.review_change() {
                Some(crate::projects::ReviewChange::Show(review)) => {
                    self.port.send(Event::ProjectReview(review))
                }
                Some(crate::projects::ReviewChange::Finish(token, epoch)) => {
                    self.port.send(Event::ProjectReviewFinished(token, epoch))
                }
                None => {}
            }
        }
    }
    fn work(&mut self, work: Work) -> Option<Box<str>> {
        let applications_ready = !self.boot_failed
            && self.blank_disk.is_none()
            && self
                .runtime
                .as_ref()
                .is_none_or(|r| r.setup_complete() && r.unlocked())
            && !self.shell.policy().locked();
        let assistant_cancel = matches!(
            &work,
            Work::AssistantIntent(
                gen_system::assistant::intent::Request {
                    command: gen_system::assistant::intent::Command::Cancel,
                    ..
                },
                _
            )
        ) || matches!(
            &work,
            Work::Request(
                SystemRequest::Desktop(Effect::Assistant(gen_system::assistant::Request {
                    command: gen_system::assistant::Command::Cancel,
                    ..
                })),
                ..
            )
        );
        if matches!(
            work,
            Work::Launch(_)
                | Work::ProjectCredential(..)
                | Work::ContinueActions
                | Work::Request(
                    SystemRequest::AppEvent(..)
                        | SystemRequest::Viewport(_)
                        | SystemRequest::Scroll(_)
                        | SystemRequest::Desktop(_),
                    ..
                )
        ) && !applications_ready
            && !assistant_cancel
        {
            return None;
        }
        let was_locked = self.shell.policy().locked();
        let mut console_ack = None;
        match work {
            Work::ProjectCredential(command, secrets) => {
                self.project_credential_command(command, secrets)
            }
            Work::ProjectCredentialPresented(token, epoch, shown) => {
                self.credential_presented(token, epoch, shown)
            }
            Work::AssistantIntent(request, input) => self.request_assistant_intent(request, input),
            Work::CallAction(request) => {
                self.connections
                    .synchronize(applications_ready, &self.shell);
                let result = self.connections.call_action(request, timer::microseconds());
                self.connections.publish(&mut self.port);
                self.port.send(Event::CallActionCompleted(request, result));
            }
            Work::Connectivity(request, input) => {
                self.note_system_reads(&[
                    Resource::Wifi,
                    Resource::Bluetooth,
                    Resource::Usb,
                    Resource::Cellular,
                ]);
                self.connections
                    .synchronize(applications_ready, &self.shell);
                self.esim.synchronize(
                    applications_ready,
                    &self.shell,
                    &self.connections.cellular_snapshot(),
                );
                let result = if matches!(
                    request.command,
                    gen_app_contract::connectivity::Command::Esim(_)
                ) {
                    self.esim
                        .request(
                            request,
                            Some(&input),
                            self.runtime.as_deref_mut(),
                            timer::microseconds(),
                        )
                        .map(|id| {
                            // Admission precedes the first operation projection;
                            // acceptance is not a successful profile installation.
                            use gen_app_contract::connectivity::{
                                Operation, OperationEvent, Stage,
                            };
                            self.port.send(Event::ConnectivityOperation(OperationEvent {
                                request,
                                operation: Operation {
                                    id,
                                    generation: request.generation,
                                },
                                stage: Stage::Accepted,
                            }));
                        })
                } else {
                    if request.command == gen_app_contract::connectivity::Command::Refresh {
                        self.esim.refresh_view(request.epoch);
                    }
                    self.connections.request(
                        request,
                        input,
                        self.runtime.as_deref_mut(),
                        timer::microseconds(),
                    )
                };
                self.connections.publish(&mut self.port);
                self.esim.publish(&mut self.port);
                if let Err(error) = result {
                    use gen_app_contract::connectivity::{Operation, OperationEvent, Stage};
                    self.port.send(Event::ConnectivityOperation(OperationEvent {
                        request,
                        operation: Operation {
                            id: request.id,
                            generation: request.generation,
                        },
                        stage: Stage::Completed(Err(error)),
                    }));
                }
            }
            #[cfg(feature = "runtime-lab")]
            Work::SealDiagnostic => {
                use gen_hal::Platform;
                // Terminal negative diagnostic only: finish the current Rust
                // operation, erase private state and cancel queued work. Never
                // retry a failed durable flush or authorize hardware power.
                let _ = self.close_session(false);
                self.project_locked();
                while COMMANDS.pop().is_some() {}
                while PRIORITY.pop().is_some() {}
                pointer_queue::clear();
                platform::Active::qualification_service_sealed();
                self.port.send(Event::DiagnosticSealed);
            }
            Work::ContinueActions => {}
            Work::Request(SystemRequest::Action(command), _, _, _) => self.action_command(command),
            Work::System(command, mut secret, mut previous) => {
                self.system_command(command, &mut secret, &mut previous)
            }
            Work::Request(SystemRequest::Desktop(effect), _, _, _) => self.desktop(effect),
            Work::Request(SystemRequest::Power(request), _, _, preferences) => {
                self.prepare_power(request, preferences)
            }
            Work::Request(SystemRequest::Lock(true), _, _, preferences) => {
                self.port.preferences = preferences.map(|p| *p);
                if let Some(runtime) = self.runtime.as_deref_mut().filter(|r| r.unlocked()) {
                    applications::save_preferences(
                        &mut self.tasks,
                        &mut self.shell,
                        runtime,
                        &mut self.port,
                        true,
                    );
                }
                let result = self.close_private(false, Some(crate::projects::Retirement::Lock));
                self.project_locked();
                if result.is_err() {
                    self.port
                        .notify("Les dernières modifications n’ont pas de sauvegarde confirmée.");
                }
            }
            Work::Request(SystemRequest::AppEvent(id, event), _, _, _) => {
                if matches!(
                    event,
                    gen_app_contract::scene::AppEvent::Invoke(_)
                        | gen_app_contract::scene::AppEvent::ActionResult(_)
                ) {
                    return None;
                }
                if let Some(subject) = self.shell.applications().get(id).and_then(|r| r.subject) {
                    let instance = gen_app_contract::AppInstanceId {
                        subject,
                        generation: self
                            .shell
                            .applications()
                            .get(id)
                            .expect("known app")
                            .instance_generation,
                    };
                    if let Some(request) = self.tasks.presentations.request(instance) {
                        self.port.application_request = request;
                    }
                    applications::launch(
                        &mut self.tasks,
                        &mut self.projects,
                        &mut self.shell,
                        self.runtime.as_deref_mut(),
                        &mut self.port,
                        subject,
                        Some(event),
                    );
                }
            }
            Work::Request(SystemRequest::Viewport(request), _, _, _) => {
                let record = self.shell.applications().get(request.app)?;
                let subject = record.subject?;
                let instance = gen_app_contract::AppInstanceId {
                    subject,
                    generation: record.instance_generation,
                };
                if self
                    .shell
                    .applications()
                    .validate_instance(instance)
                    .is_err()
                    || (!record.builtin
                        && record.manifest.target.is_some_and(|target| {
                            !target
                                .viewport
                                .contains(request.viewport.width, request.viewport.height)
                        }))
                    || self
                        .tasks
                        .presentations
                        .update(instance, request.request, request.viewport)
                        .is_err()
                {
                    return None;
                }
                self.port.application_request = request.request;
                applications::launch(
                    &mut self.tasks,
                    &mut self.projects,
                    &mut self.shell,
                    self.runtime.as_deref_mut(),
                    &mut self.port,
                    subject,
                    Some(gen_app_contract::scene::AppEvent::ViewportChanged(
                        request.viewport,
                    )),
                );
            }
            Work::Request(SystemRequest::Scroll(request), _, _, _) => {
                let record = self.shell.applications().get(request.app)?;
                let subject = record.subject?;
                let instance = gen_app_contract::AppInstanceId {
                    subject,
                    generation: record.instance_generation,
                };
                if self
                    .shell
                    .applications()
                    .validate_instance(instance)
                    .is_err()
                    || self
                        .tasks
                        .presentations
                        .viewport(instance)
                        .is_none_or(|viewport| viewport.revision != request.viewport_revision)
                    || self
                        .tasks
                        .presentations
                        .scroll(instance, request.request, request.offset)
                        .is_err()
                {
                    return None;
                }
                self.port.application_request = request.request;
                applications::launch(
                    &mut self.tasks,
                    &mut self.projects,
                    &mut self.shell,
                    self.runtime.as_deref_mut(),
                    &mut self.port,
                    subject,
                    Some(gen_app_contract::scene::AppEvent::ScrollWindow(
                        request.offset,
                    )),
                );
            }
            Work::Request(request, secret, n, preferences) => {
                self.port.preferences = preferences.map(|p| *p);
                self.port.secret = secret;
                self.port.secret_len = n;
                if let Some(runtime) = self.runtime.as_deref_mut() {
                    match request {
                        SystemRequest::Store(intent, request) => self.store.request(
                            intent,
                            request,
                            &mut self.shell,
                            runtime,
                            &mut self.port,
                            &mut self.tasks,
                            &mut self.network,
                        ),
                        _ => applications::request(
                            request,
                            &mut self.tasks,
                            &mut self.projects,
                            &mut self.shell,
                            runtime,
                            &mut self.port,
                        ),
                    }
                } else {
                    // The development session uses the same typed lock path,
                    // but has no credentials or persistent vault to unlock.
                    match request {
                        SystemRequest::Lock(true) | SystemRequest::Emergency => {
                            self.lock();
                            self.project_locked();
                        }
                        SystemRequest::Lock(false) => self.port.unlock_prompt(),
                        SystemRequest::Unlock if self.blank_disk.is_none() && !self.boot_failed => {
                            let _ = self.shell.execute_command(
                                Command::Lock(false),
                                timer::seconds(),
                                &mut Console,
                            );
                            if !self.shell.policy().locked() {
                                self.port.unlocked();
                            }
                        }
                        _ => {}
                    }
                }
                self.port.secret.zeroize();
                self.port.secret_len = 0;
                self.port.preferences = None;
            }
            Work::Launch(app) => {
                let _ =
                    self.shell
                        .execute_command(Command::App(app), timer::seconds(), &mut Console);
                if self.shell.app() == app {
                    // Explicit developer hotkey; graphical launches exclusively
                    // use TaskIntent and the native application lifecycle.
                    crate::run_application(&mut self.tasks, &mut self.shell, app);
                }
            }
            Work::Terminal(request, env) => {
                if applications_ready {
                    self.terminal_command(*request, env);
                }
            }
            Work::Console(line) => {
                if (self.runtime.is_some() || self.blank_disk.is_some() || self.boot_failed)
                    && !matches!(
                        gen_shell::parse(&line),
                        Ok(Command::Help | Command::Status | Command::Audit)
                    )
                {
                    let _ = writeln!(Console, "SECURE SESSION: use trusted on-screen controls");
                } else if gen_shell::parse(&line) == Ok(Command::Run) {
                    let app = self.shell.app();
                    crate::run_application(&mut self.tasks, &mut self.shell, app);
                } else {
                    let _ = self.shell.execute(&line, timer::seconds(), &mut Console);
                }
                // Acknowledgement must follow the resulting snapshot. Sending
                // it here makes the UI interpret unlock/selection against the
                // previous policy and can leave its cover or route stale.
                console_ack = Some(line);
            }
            Work::Preferences(preferences) => {
                let _ = self
                    .projects
                    .preferences(&preferences.bytes[..preferences.len]);
                self.port.preferences = Some(preferences);
                if let Some(runtime) = self.runtime.as_deref_mut() {
                    applications::save_preferences(
                        &mut self.tasks,
                        &mut self.shell,
                        runtime,
                        &mut self.port,
                        true,
                    );
                }
                self.port.preferences = None;
            }
            Work::Visibility { application, store } => {
                self.port.store = store;
                if !store {
                    self.store.cancel();
                }
                if !application {
                    let _ = self
                        .shell
                        .trusted_applications_mut()
                        .leave_foreground(timer::seconds());
                }
            }
        }
        if !was_locked && self.shell.policy().locked() && self.runtime.is_none() {
            // The ephemeral session has no vault to erase its private objects.
            // Cover both trusted controls and the development console lock.
            unsafe {
                self.tasks.reset();
            }
            let _ = self
                .shell
                .trusted_applications_mut()
                .close_all(timer::seconds());
            self.shell.clear_private_session();
        }
        if let Some(review) = self.tasks.take_action_review() {
            if review.remembered {
                self.execute_action(review.id, false, true);
            } else {
                let _ = writeln!(Console, "ACTION_REVIEW request={}", review.id);
                self.port.send(Event::ActionReview(Some(Box::new(review))));
            }
        }
        let obsolete = self
            .runtime
            .as_deref_mut()
            .and_then(|r| r.cancel_obsolete_action(self.shell.applications()));
        if let Some((caller, value)) = obsolete {
            self.deliver_action(caller, value);
        }
        if let Some(runtime) = self.runtime.as_deref() {
            if runtime.pending_action().is_none() {
                self.port.send(Event::ActionReview(None));
            }
            let key = (
                runtime.action_projection_key(self.shell.applications()),
                self.port.epoch,
            );
            if self.action_projection != Some(key) {
                self.port.send(Event::ActionGrants(
                    runtime
                        .action_grants(self.shell.applications())
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                ));
                self.action_projection = Some(key);
            }
        }
        if self.tasks.has_action_review() {
            // One continuation per work item; no recursive action loop. If the
            // bounded queue is full, its next existing item drains this review.
            let _ = enqueue(Work::ContinueActions, false);
        }
        console_ack
    }
    fn fail_closed(&mut self) {
        let _ = self.close_session(false);
        self.project_locked();
    }
    fn action_command(&mut self, command: gen_app_contract::actions::Command) {
        use gen_app_contract::actions::Command as A;
        match command {
            A::Confirm { request, remember } => {
                self.execute_action(request, remember, false);
                self.assistant.finish_review(request);
            }
            A::Cancel(id) => {
                self.assistant.finish_review(id);
                if let Some((caller, value)) = self
                    .runtime
                    .as_deref_mut()
                    .and_then(|r| r.cancel_action(id))
                {
                    self.deliver_action(caller, value);
                }
            }
            A::Revoke(g) => {
                if let Some(r) = self.runtime.as_deref_mut() {
                    match r.revoke_action_grant(g) {
                        Ok(()) => {
                            let _ = writeln!(Console, "ACTION_GRANT_REVOKED");
                        }
                        Err(_) => self.fail_closed(),
                    }
                }
            }
        }
    }
    fn execute_action(&mut self, id: u32, remember: bool, remembered: bool) {
        use gen_app_contract::actions::{Completion, Failure};
        let Some(runtime) = self.runtime.as_deref_mut() else {
            return;
        };
        let caller = runtime.pending_action_caller(id);
        let mut result = match runtime.authorize_action(
            self.shell.trusted_applications_mut(),
            id,
            remember,
            remembered,
            timer::seconds(),
        ) {
            Ok(execution) => self.tasks.run_action(&mut self.shell, runtime, execution),
            Err(error) => Completion {
                request: id,
                result: Err(error),
            },
        };
        self.port.send(Event::ActionReview(None));
        let _ = writeln!(
            Console,
            "ACTION_RESULT request={} success={}",
            result.request,
            result.result.is_ok()
        );
        if result.result == Err(Failure::Storage) {
            result.clear();
            self.fail_closed();
            return;
        }
        if let Some(caller) = caller {
            self.deliver_action(caller, result);
        }
        result.clear();
    }
    fn deliver_action(
        &mut self,
        caller: gen_app_contract::AppInstanceId,
        mut value: gen_app_contract::actions::Completion,
    ) {
        if self.shell.applications().validate_instance(caller).is_ok()
            && self.shell.policy().foreground() == Some(caller.subject)
            && operation_current()
        {
            applications::launch(
                &mut self.tasks,
                &mut self.projects,
                &mut self.shell,
                self.runtime.as_deref_mut(),
                &mut self.port,
                caller.subject,
                Some(gen_app_contract::scene::AppEvent::ActionResult(value)),
            );
        }
        value.clear();
    }
    fn task_intent(&mut self, intent: gen_app_contract::tasks::TaskIntent) {
        use gen_app_contract::tasks::TaskIntent;
        let now = timer::seconds();
        match intent {
            TaskIntent::Open { app, request } => {
                let Some(record) = self.shell.applications().get(app).cloned() else {
                    return;
                };
                let Some(subject) = record.subject else {
                    return;
                };
                self.port.application_request = request;
                let resume = self
                    .shell
                    .trusted_applications_mut()
                    .resume(app, now)
                    .is_ok();
                let _ = writeln!(
                    Console,
                    "TASK_OPEN {app:?} request={request} resume={resume}"
                );
                applications::launch(
                    &mut self.tasks,
                    &mut self.projects,
                    &mut self.shell,
                    self.runtime.as_deref_mut(),
                    &mut self.port,
                    subject,
                    resume.then_some(gen_app_contract::scene::AppEvent::Resume),
                );
                if let Some(record) = self.shell.applications().get(app) {
                    let instance = gen_app_contract::AppInstanceId {
                        subject,
                        generation: record.instance_generation,
                    };
                    if self
                        .shell
                        .applications()
                        .validate_instance(instance)
                        .is_ok()
                    {
                        let _ = self.tasks.presentations.admit(instance, request);
                    }
                }
            }
            TaskIntent::Close(id) => {
                let result = self
                    .runtime
                    .as_deref_mut()
                    .map_or(Ok(()), |runtime| {
                        self.projects.flush(runtime, &self.shell, Some(id))
                    })
                    .and_then(|()| self.shell.trusted_applications_mut().close(id, now));
                if result.is_ok()
                    && let Some(subject) = self.shell.applications().get(id).and_then(|r| r.subject)
                {
                    pointer_queue::retire_app(id);
                    self.projects.close(id);
                    self.tasks.evict(subject);
                }
                if result.is_err() {
                    self.port
                        .notify("Fermeture non confirmée. Vérifie la sauvegarde dans Studio.");
                }
                let _ = writeln!(Console, "TASK_CLOSE {id:?}: {result:?}");
            }
            TaskIntent::CloseAll => {
                let result = self
                    .runtime
                    .as_deref_mut()
                    .map_or(Ok(()), |runtime| {
                        self.projects.flush(runtime, &self.shell, None)
                    })
                    .and_then(|()| self.shell.trusted_applications_mut().close_all(now));
                if result.is_ok() {
                    pointer_queue::clear();
                    self.projects.close_all();
                    self.tasks.clear_residents();
                }
                if result.is_err() {
                    self.port
                        .notify("Certaines modifications attendent leur sauvegarde.");
                }
                let _ = writeln!(Console, "TASK_CLOSE_ALL: {result:?}");
            }
        }
    }
    fn desktop(&mut self, effect: Effect) {
        let now = timer::seconds();
        let execute = |shell: &mut Shell, command| {
            let _ = shell.execute_command(command, now, &mut Console);
        };
        match effect {
            Effect::ProjectCredential(command) => self.project_credential_command(command, None),
            Effect::ProjectConnections(request) => self.request_project_connections(request),
            Effect::UninstallProject {
                id,
                artifact,
                registry_revision,
                erase_data,
            } => self.uninstall_project(id, artifact, registry_revision, erase_data),
            Effect::ProjectReviewDecision(token, review_epoch, allow) => {
                let result = self
                    .runtime
                    .as_deref()
                    .ok_or(AppError::Locked)
                    .and_then(|runtime| {
                        self.projects.decide_review(
                            token,
                            review_epoch,
                            allow,
                            runtime,
                            &self.shell,
                        )
                    });
                self.port
                    .send(Event::ProjectReviewFinished(token, review_epoch));
                if result.is_err() {
                    self.port.notify("Cette demande n’est plus disponible.");
                }
            }
            Effect::Assistant(request) => self.request_assistant(request),
            Effect::AssistantIntent(request) => self.request_assistant_intent(request, None),
            Effect::NotificationManage(request) => {
                let result = (|| {
                    let refresh = request.command
                        == gen_app_contract::notifications::management::Command::Refresh;
                    if self.shell.policy().locked()
                        || (!refresh && self.notification_view_epoch != Some(request.epoch))
                    {
                        return Err(AppError::StaleInstance);
                    }
                    if refresh {
                        self.notification_view_epoch = Some(request.epoch);
                    }
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    if !runtime.unlocked() {
                        return Err(AppError::Locked);
                    }
                    if self.notifications.is_none() {
                        self.notifications = Some(Box::new(runtime.load_notifications()?));
                    }
                    let center = self
                        .notifications
                        .as_deref_mut()
                        .ok_or(AppError::NotFound)?;
                    runtime.manage_notifications(center, request, self.port.epoch)
                })();
                let preferences = self
                    .notifications
                    .as_deref()
                    .map_or_else(Default::default, |c| c.preferences());
                self.port.send(Event::NotificationPreferences(
                    request,
                    Box::new(preferences),
                    result.err(),
                ));
                if result.is_ok() {
                    match request.command {
                        gen_app_contract::notifications::management::Command::Push(true) => {
                            self.push.refresh()
                        }
                        gen_app_contract::notifications::management::Command::Push(false) => {
                            self.retire_push()
                        }
                        _ => {}
                    }
                    self.notification_view_epoch = Some(request.epoch);
                    self.publish_notifications();
                }
            }
            Effect::RefreshNotifications { epoch: view_epoch } => {
                self.notification_scan = true;
                self.notification_retry.wake();
                self.note_system_reads(&[
                    Resource::MessagesRead,
                    Resource::CallHistory,
                    Resource::Notifications,
                ]);
                self.notification_view_epoch = Some(view_epoch);
                if self.notifications.is_none() {
                    match self.runtime.as_mut().map(|r| r.load_notifications()) {
                        Some(Ok(center)) => self.notifications = Some(Box::new(center)),
                        Some(Err(_)) => self
                            .port
                            .notify("Les notifications enregistrées sont indisponibles."),
                        None => self.notifications = Some(Box::default()),
                    }
                }
                self.publish_notifications();
            }
            Effect::Notification(token) => {
                use gen_app_contract::notifications::Activation;
                let unlocked = !self.shell.policy().locked()
                    && self.runtime.as_ref().is_none_or(|r| r.unlocked());
                let activation = self
                    .notifications
                    .as_ref()
                    .ok_or(AppError::NotFound)
                    .and_then(|center| center.activate(token, epoch(), unlocked))
                    .and_then(|activation| {
                        use gen_app_contract::notifications::Target;
                        let resource = match activation {
                            Activation::Open(Target::Conversation { .. })
                            | Activation::Authenticate(Target::Conversation { .. }) => {
                                Some(Resource::MessagesRead)
                            }
                            Activation::Open(Target::Call { .. } | Target::CallHistory { .. })
                            | Activation::Authenticate(
                                Target::Call { .. } | Target::CallHistory { .. },
                            )
                            | Activation::PublicCall { .. } => Some(Resource::CallHistory),
                            Activation::Open(Target::Application { .. })
                            | Activation::Authenticate(Target::Application { .. }) => {
                                Some(Resource::Notifications)
                            }
                            _ => None,
                        };
                        if resource.is_some_and(|r| self.shell.policy().killed(r)) {
                            Err(AppError::Denied)
                        } else {
                            Ok(activation)
                        }
                    });
                match activation {
                    Ok(Activation::Open(target)) => {
                        let allowed =
                            if let gen_app_contract::notifications::Target::Application {
                                application,
                                ..
                            } = target
                            {
                                self.shell
                                    .applications()
                                    .get(application)
                                    .is_some_and(|record| {
                                        record
                                            .manifest
                                            .permissions
                                            .contains(Resource::Notifications)
                                            && record.subject.is_some_and(|subject| {
                                                self.shell
                                                    .policy()
                                                    .rule(subject, Resource::Notifications)
                                                    .mode
                                                    != Mode::Deny
                                            })
                                    })
                            } else {
                                true
                            };
                        if allowed {
                            self.port.send(Event::NotificationTarget(target));
                        }
                    }
                    Ok(Activation::Authenticate(_) | Activation::PublicCall { .. }) => {
                        self.port.send(Event::UnlockPrompt)
                    }
                    Err(_) => self
                        .port
                        .notify("Cette notification n’est plus disponible."),
                }
            }
            Effect::Communication(request) => {
                self.request_communication(request);
            }
            Effect::KeyPortfolio(request) => self.request_key_portfolio(request),
            Effect::Task(intent) => self.task_intent(intent),
            Effect::AppRule {
                id,
                resource,
                mode,
                seconds,
            } => {
                if let Some(subject) = self
                    .shell
                    .applications()
                    .get(id)
                    .filter(|r| r.manifest.permissions.contains(resource))
                    .and_then(|r| r.subject)
                {
                    let result = self
                        .shell
                        .trusted_applications_mut()
                        .trusted_policy_mut()
                        .set_rule(
                            subject,
                            resource,
                            Rule::new(
                                mode,
                                if mode == Mode::Deny || seconds == 0 {
                                    None
                                } else {
                                    now.checked_add(seconds)
                                },
                            ),
                            now,
                        );
                    let _ = writeln!(Console, "APP_PERMISSION {id:?} {resource:?}: {result:?}");
                    self.port.changed(&self.shell, false);
                }
            }
            Effect::Control(control) => {
                if control == Control::Lock {
                    let locked = !self.shell.policy().locked();
                    execute(&mut self.shell, Command::Lock(locked));
                } else {
                    let enabled = !control
                        .resources()
                        .iter()
                        .all(|r| self.shell.policy().killed(*r));
                    for r in control.resources() {
                        execute(&mut self.shell, Command::Select(*r));
                        execute(&mut self.shell, Command::Kill(enabled));
                    }
                }
            }
            Effect::Grant(field, enabled) => {
                let _ = self.shell.widget_share(field, enabled, now);
                let _ = writeln!(Console, "WIDGET_SHARE {field:?}={enabled}");
            }
            Effect::Kill { resource, enabled } => {
                execute(&mut self.shell, Command::Select(resource));
                execute(&mut self.shell, Command::Kill(enabled));
            }
            Effect::Lock(locked) => execute(&mut self.shell, Command::Lock(locked)),
            Effect::Emergency => execute(&mut self.shell, Command::Panic),
            Effect::Key(key) => {
                let _ = self.shell.key(key, now, &mut Console);
            }
            // These families have dedicated admissions in Interface/Client or
            // SystemRequest. A new Effect requires a compiler-checked decision.
            Effect::CallAction(_)
            | Effect::Connectivity(_)
            | Effect::Action(_)
            | Effect::Power(_)
            | Effect::System(_)
            | Effect::Run(_)
            | Effect::Connect
            | Effect::ExternalSearch(_)
            | Effect::Unlock
            | Effect::Uninstall(_)
            | Effect::AppEvent(..)
            | Effect::Store(_) => {
                self.port
                    .notify("Cette demande utilise une admission dédiée.");
            }
        }
    }
}
/// Only called by the sentinelled disposable-disk EL0 harness, which transfers
/// the original task/image owner here and never enters the ordinary bootstrap.
#[cfg(feature = "el0-selftest")]
struct VaultLossProbe<'a> {
    service: Box<Service>,
    ui: &'a mut Interface,
}
#[cfg(feature = "el0-selftest")]
pub(crate) fn vault_loss_probe(
    shell: Shell,
    runtime: Runtime,
    tasks: Tasks,
    ui: &mut Interface,
) -> ! {
    let probe = Box::new(VaultLossProbe {
        service: Service::new(shell, Some(Box::new(runtime)), tasks),
        ui,
    });
    // SAFETY: this sentinelled branch never returns or enters bootstrap. Its
    // unique service and UI borrow remain valid for the entire test. No caller
    // accesses either owner while the real guarded Background stack runs them.
    unsafe {
        scheduler::start(vault_loss_probe_entry, Box::into_raw(probe) as usize);
    }
    scheduler::wake_service();
    loop {
        if !scheduler::run_service() {
            timer::wait();
        }
    }
}
#[cfg(feature = "el0-selftest")]
extern "C" fn vault_loss_probe_entry(argument: usize) -> ! {
    // SAFETY: the nonreturning fixture transferred this allocation and exclusive
    // borrow. The original UI allocation outlives this terminating test branch.
    let mut probe = unsafe { Box::from_raw(argument as *mut VaultLossProbe<'static>) };
    let VaultLossProbe { service, ui } = &mut *probe;
    service.boot_failed = false;
    assert!(!service.shell.policy().locked());
    assert!(service.runtime.as_ref().unwrap().unlocked());
    assert!(service.shell.applications().records().any(|r| r.running()));
    crate::projects::studio_selftest(service.runtime.as_deref_mut().unwrap(), &mut service.shell);
    crate::projects::project_persistence_selftest(
        service.runtime.as_deref_mut().unwrap(),
        &mut service.shell,
    );
    service.port.secret[..16].copy_from_slice(b"private-fixture!");
    service.port.secret_len = 16;
    let mut prior = Snapshot::new(&service.shell, 1);
    ui.system_projection(service.runtime.as_ref().unwrap().projection());
    ui.security_probe_prepare(&service.shell);
    let old_access = epoch();
    let old_display = display_epoch();
    let private_image = service.tasks.physical_image(gen_policy::App::Phone);
    // Calling unlock on an already open vault advances the validated clock and
    // returns Busy without KDF or disk I/O. A real rollback then invalidates
    // Runtime alone, reproducing the previously missed owner/renderer boundary.
    let future = timer::seconds().checked_add(1).unwrap();
    let runtime = service.runtime.as_deref_mut().unwrap();
    assert_eq!(
        runtime.unlock(service.shell.trusted_applications_mut(), &mut [], future),
        Err(AppError::Busy)
    );
    assert_eq!(
        runtime.unlock(service.shell.trusted_applications_mut(), &mut [], 0),
        Err(AppError::Locked)
    );
    assert!(!runtime.unlocked());
    assert!(!service.shell.policy().locked());
    // Stop at the real announcement boundary, before cleanup or event enqueue.
    service.announce_vault_loss();
    assert!(EVENTS.pop().is_none());
    assert!(!service.shell.policy().locked());
    ui.security_probe_old_projection(&service.shell);
    let mut client = Client::new();
    assert!(client.security_barrier(ui, &mut prior));
    assert!(prior.view().policy().locked());
    ui.security_probe_restricted_projection(prior.view());
    let _ = writeln!(Console, "EL0_TELEPHONY vault-loss-before-cleanup: PASS");
    service.retire_lost_vault();
    assert!(epoch() > old_access && display_epoch() > old_display);
    assert_eq!(service.port.epoch, epoch());
    assert!(operation_current());
    assert!(service.shell.policy().locked());
    assert!(service.shell.applications().records().all(|r| !r.running()));
    for offset in 0..gen_abi::IMAGE_SIZE + gen_abi::STACK_SIZE {
        // SAFETY: the original resident allocation remains mapped to EL1 after
        // reset. No user task is active; the fixed backing bounds are the same
        // as the ordinary resident eviction/erasure probes.
        assert_eq!(
            unsafe { (private_image as *const u8).add(offset).read_volatile() },
            0
        );
    }
    assert!(service.port.secret.iter().all(|b| *b == 0));
    assert_eq!(service.port.secret_len, 0);
    assert!(service.notifications.is_none());
    assert_ne!(old_access, epoch());
    let current = Snapshot::new(&service.shell, 2);
    assert_eq!(current.epoch, epoch());
    assert!(current.view().policy().locked());
    let retired = epoch();
    service.settle_vault_loss();
    assert_eq!(epoch(), retired, "fault retirement must be idempotent");
    // Reopen the disposable vault through the actual authentication boundary.
    let runtime = service.runtime.as_deref_mut().unwrap();
    let mut secret = *b"OGEN test only password";
    runtime
        .unlock(
            service.shell.trusted_applications_mut(),
            &mut secret,
            future + 1,
        )
        .unwrap();
    assert!(runtime.unlocked());
    assert!(!service.shell.policy().locked());
    service.port.unlocked();
    client.poll(ui, &mut prior);
    ui.security_probe_unlock_pending();
    service
        .port
        .send(Event::Snapshot(Snapshot::new(&service.shell, 3)));
    client.poll(ui, &mut prior);
    ui.security_probe_unlock_complete(prior.view());
    let _ = writeln!(
        Console,
        "EL0_TELEPHONY vault-loss-authenticated-projection: PASS"
    );
    let _ = writeln!(Console, "EL0_TELEPHONY vault-loss-service: PASS");
    let _ = writeln!(Console, "EL0_TELEPHONY complete: PASS");
    crate::halt();
}

pub extern "C" fn entry(argument: usize) -> ! {
    // SAFETY: main transfers the unique allocation; no other actor retains it.
    let mut service = unsafe { Box::from_raw(argument as *mut Service) };
    #[cfg(any(feature = "update-selftest", feature = "update-health-selftest"))]
    crate::platform::update_selftest::run();
    service.bootstrap();
    #[cfg(feature = "el0-selftest")]
    scheduler::selftest::run();
    #[cfg(feature = "el0-selftest")]
    crate::task_tests::scheduled(&mut service.tasks);
    let mut ordinary_jobs = 0u8;
    loop {
        if EMERGENCY.swap(false, Ordering::AcqRel) {
            let _ = writeln!(Console, "SERVICE_CANCEL emergency");
            service.retire_push();
            service.lock();
            service.port.epoch = epoch();
            service.project_locked();
            service.publish();
        }
        let pending = pointer_queue::next(ordinary_jobs < 4);
        let job = match pending {
            Some(pointer_queue::Pending::Input(input)) => {
                ordinary_jobs += 1;
                service.input(input);
                continue;
            }
            Some(pointer_queue::Pending::Owned(job, priority)) => Some((job, priority)),
            None => None,
        };
        if let Some((job, priority)) = job {
            if !priority {
                ordinary_jobs += 1;
            }
            if !priority && job.epoch != epoch() {
                if let Work::ProjectCredential(command, _) = &job.command {
                    service
                        .port
                        .send(Event::ProjectCredentialsRetry(command.token, command.epoch));
                }
                if let Work::AssistantIntent(request, _) = &job.command {
                    service.port.send(Event::AssistantIntentBusy(*request));
                }
                if let Work::Request(request, ..) = &job.command
                    && let Some(feedback) = unstarted_feedback(request)
                {
                    service.port.send(feedback);
                }
                continue;
            }
            // Priority intents remain executable after a newer restriction.
            // Bind their events and access checks to the same execution epoch,
            // rather than closing the vault for their older queue timestamp.
            let control = administrative_control(&job.command);
            let retirement = {
                let _guard = InterruptGuard::new();
                service.port.epoch = if priority { epoch() } else { job.epoch };
                ACTIVE_EPOCH.store(service.port.epoch, Ordering::Release);
                display_epoch()
            };
            let mut console_ack = service.work(job.command);
            if service.port.epoch != epoch() {
                console_ack = None;
                if graceful_close_pending() {
                    continue;
                }
                // A newer unused-resource control cancels this completion, not
                // the authenticated session. Its transaction has unwound before
                // we continue. Drop its stale events; the next priority intent
                // will publish the authoritative state. Lock/emergency/fault or
                // any cancellation of private/application work still closes.
                if control
                    && retirement == display_epoch()
                    && !EMERGENCY.load(Ordering::Acquire)
                    && !service.shell.policy().locked()
                    && service.runtime.as_ref().is_none_or(|r| r.unlocked())
                {
                    continue;
                }
                // Never abandon a Rust/crypto stack. Finish its bounded operation,
                // erase keys and private pages, discard its stale UI results.
                service.lock();
                service.port.epoch = epoch();
                service.project_locked();
            }
            service.publish();
            if let Some(line) = console_ack {
                service.port.send(Event::Console(line));
            }
            continue;
        }
        if graceful_close_pending() {
            // The UI publishes the stamp before pre-cover and queue admission.
            // Wait for that priority command instead of rebinding old owners.
            scheduler::sleep_service(None, || PRIORITY.is_empty() && graceful_close_pending());
            continue;
        }
        // Bounded normal UI work cannot starve network, notifications or
        // deadlines indefinitely. Security intents retain immediate priority.
        ordinary_jobs = 0;
        service.port.epoch = epoch();
        ACTIVE_EPOCH.store(service.port.epoch, Ordering::Release);
        service.network.synchronize(service.port.epoch);
        let unlocked = !service.boot_failed
            && service.blank_disk.is_none()
            && service
                .runtime
                .as_ref()
                .is_none_or(|r| r.setup_complete() && r.unlocked())
            && !service.shell.policy().locked();
        service.connections.synchronize(unlocked, &service.shell);
        service.esim.synchronize(
            unlocked,
            &service.shell,
            &service.connections.cellular_snapshot(),
        );
        if unlocked && let Some(runtime) = service.runtime.as_deref_mut() {
            // A cache miss never reads encrypted storage from SVC. At most one
            // authenticated lookup is serviced here before the next owner.
            let _ = runtime.service_telephony_intent_queries();
        }
        service.settle_vault_loss();
        service.poll_communication();
        service.settle_vault_loss();
        if unlocked
            && !service.shell.policy().locked()
            && let Some(runtime) = service.runtime.as_deref_mut().filter(|r| r.unlocked())
        {
            // One admitted request per pass bounds work; the queue holds eight.
            match runtime
                .take_telephony_request(service.shell.trusted_applications_mut(), timer::seconds())
            {
                Ok(Some(submission)) => {
                    let result = service.connections.submit(
                        submission,
                        runtime,
                        service.shell.applications(),
                        timer::microseconds(),
                    );
                    if let Err(error) = result {
                        service.port.notify(gen_ui::connectivity::failure_label(
                            error,
                            gen_system::locale::Language::French,
                        ));
                    }
                }
                Err(_) => service
                    .port
                    .notify("La demande de communication a été annulée."),
                Ok(None) => {}
            }
        }
        service.connections.validate_outbox(
            service.runtime.as_deref(),
            service.shell.applications(),
            timer::seconds(),
        );
        service.connections.poll(
            service.runtime.as_deref_mut(),
            service.shell.applications(),
            &mut service.port,
            timer::microseconds(),
        );
        service.settle_vault_loss();
        service.esim.poll(
            service.runtime.as_deref_mut(),
            &mut service.port,
            timer::microseconds(),
        );
        service.settle_vault_loss();
        service.poll_notifications(timer::microseconds());
        service.poll_terminal();
        service.settle_vault_loss();
        service.poll_projects();
        service.settle_vault_loss();
        service.poll_assistant();
        service.settle_vault_loss();
        service.store.poll(
            &service.shell,
            service.runtime.as_deref_mut(),
            &mut service.port,
        );
        service.settle_vault_loss();
        service.poll_cloud();
        service.settle_vault_loss();
        service.poll_push();
        service.settle_vault_loss();
        service.poll_key_portfolio();
        service.settle_vault_loss();
        service.network.poll();
        if service.port.epoch != epoch() {
            if graceful_close_pending() {
                continue;
            }
            service.lock();
            service.port.epoch = epoch();
            service.project_locked();
        }
        service.settle_vault_loss();
        if service.port.changed {
            service.publish();
        }
        // Capture before calculating deadlines. A new IRQ after that snapshot
        // must fail the scheduler's IRQ-masked work recheck before parking.
        let network_generation = network::interrupt_generation();
        let document_delay = service
            .runtime
            .as_deref_mut()
            .and_then(|r| r.expire_document(service.shell.applications(), timer::seconds()))
            .map(|deadline| {
                deadline
                    .saturating_mul(1_000_000)
                    .saturating_sub(timer::microseconds())
            });
        let delay = [
            document_delay,
            service.network.delay_us(),
            service.cloud.delay(),
            service.push.delay_us(),
            service.wallet.delay(),
            service.esim.delay(timer::microseconds()),
            service.connections.delay(timer::microseconds()),
            service.notification_delay(timer::microseconds()),
            service.assistant.delay_us(),
            service.terminal.delay_us(),
            service.projects.delay_us(),
            service.project_credentials.delay_us(),
            service.communication.is_some().then_some(1_000),
            service.store.busy().then_some(5_000),
            service
                .runtime
                .as_ref()
                .is_some_and(|r| r.telephony_pending())
                .then_some(0),
        ]
        .into_iter()
        .flatten()
        .min();
        scheduler::sleep_service(delay, || {
            !EMERGENCY.load(Ordering::Acquire)
                && PRIORITY.is_empty()
                && COMMANDS.is_empty()
                && pointer_queue::is_empty()
                && network::interrupt_generation() == network_generation
        });
    }
}

// Only trusted resource administration can finish a durable transaction while
// a later non-revocatory control supersedes its UI completion. Never broaden
// this to authentication, application work, preferences, network or store I/O.
fn administrative_control(work: &Work) -> bool {
    match work {
        Work::Request(SystemRequest::Control(control), ..)
        | Work::Request(SystemRequest::Desktop(Effect::Control(control)), ..) => {
            !control.resources().is_empty()
        }
        Work::Request(SystemRequest::Kill(..), ..)
        | Work::Request(SystemRequest::Desktop(Effect::Kill { .. }), ..) => true,
        _ => false,
    }
}

fn restrictive(request: &SystemRequest) -> bool {
    matches!(
        request,
        SystemRequest::Action(gen_app_contract::actions::Command::Revoke(_))
            | SystemRequest::Lock(true)
            | SystemRequest::Power(_)
            | SystemRequest::Emergency
            | SystemRequest::Permission(
                _,
                _,
                Rule {
                    mode: Mode::Deny,
                    ..
                }
            )
            | SystemRequest::Kill(_, true)
            | SystemRequest::Control(_)
            | SystemRequest::FieldGrant(_, _, false)
            | SystemRequest::Uninstall(_)
            | SystemRequest::Desktop(
                Effect::AppRule {
                    mode: Mode::Deny,
                    ..
                } | Effect::Lock(true)
                    | Effect::Emergency
                    | Effect::Kill { enabled: true, .. }
                    | Effect::Grant(_, false)
                    | Effect::Control(_)
                    | Effect::UninstallProject { .. }
                    | Effect::Key(Key::Deny | Key::Kill | Key::Lock | Key::Emergency)
            )
    )
}
fn advance_access_epoch() {
    if EPOCH
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
        .is_err()
    {
        crate::halt();
    }
}
fn advance_epoch() {
    advance_access_epoch();
    if DISPLAY_EPOCH
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
        .is_err()
    {
        crate::halt();
    }
}

fn retires_pixels(request: &SystemRequest, shell: &Shell) -> bool {
    let policy = shell.policy();
    match request {
        SystemRequest::Control(Control::Lock)
        | SystemRequest::Desktop(Effect::Control(Control::Lock)) => true,
        SystemRequest::Control(control) | SystemRequest::Desktop(Effect::Control(control)) => {
            // All queued operations still lose their access epoch immediately.
            // A resource never issued to any subject cannot have produced
            // private pixels. Once issued, remain conservative in both toggle
            // directions: the worker may be ahead of the UI projection.
            control
                .resources()
                .iter()
                .any(|r| policy.resource_was_issued(*r))
        }
        SystemRequest::Kill(resource, true)
        | SystemRequest::Desktop(Effect::Kill {
            resource,
            enabled: true,
        }) => policy.resource_was_issued(*resource),
        _ => true,
    }
}
fn enqueue(command: Work, priority: bool) -> bool {
    let mut job = Box::new(Job {
        order: 0,
        epoch: epoch(),
        command,
    });
    let result = {
        let _guard = InterruptGuard::new();
        if let Some((_, order)) = pointer_queue::ticket() {
            job.order = order;
            if priority {
                PRIORITY.push(job)
            } else {
                COMMANDS.push(job)
            }
        } else {
            Err(job)
        }
    };
    if result.is_err() && priority {
        EMERGENCY.store(true, Ordering::Release);
    }
    scheduler::wake_service();
    result.is_ok()
}
pub struct Client {
    credential_rejection: Option<(u64, u64)>,
    #[cfg(feature = "runtime-lab")]
    diagnostic_seal: (bool, bool),
    deferred_closes: [Option<gen_app_contract::tasks::TaskIntent>; gen_app_contract::APP_CAPACITY],
    preferences: Option<Revision>,
    visibility: (bool, bool),
    forced_lock: u64,
    pending_unlock: Option<u64>,
}
impl Client {
    pub fn new() -> Self {
        Self {
            credential_rejection: None,
            #[cfg(feature = "runtime-lab")]
            diagnostic_seal: (false, false),
            preferences: None,
            visibility: (false, false),
            forced_lock: 0,
            pending_unlock: None,
            deferred_closes: [None; gen_app_contract::APP_CAPACITY],
        }
    }
    /// Service may be preempted after publishing a fault and before cleanup.
    /// Apply that restriction without waiting for a mailbox event.
    pub fn security_barrier(&mut self, ui: &mut Interface, snapshot: &mut Snapshot) -> bool {
        let retired = snapshot.retire_forced_lock(&mut self.forced_lock);
        if retired {
            self.credential_rejection = None;
            self.pending_unlock = None;
            self.preferences = None;
            self.deferred_closes.fill(None);
            self.visibility = (false, false);
            ui.observe_forced_lock();
            ui.changed(snapshot.view(), false);
        }
        ui.applied_projection(snapshot.epoch, snapshot.view().policy().locked());
        retired
    }
    #[cfg(feature = "runtime-lab")]
    pub fn seal_diagnostic(&mut self, ui: &mut Interface, snapshot: &mut Snapshot) -> bool {
        if self.diagnostic_seal.1 {
            return true;
        }
        if !self.diagnostic_seal.0 {
            advance_epoch();
            snapshot.restrict(&SystemRequest::Emergency);
            ui.revoke_private_content();
            ui.unlock_prompt();
            self.preferences = None;
            self.deferred_closes.fill(None);
            self.diagnostic_seal.0 = enqueue(Work::SealDiagnostic, true);
        }
        false
    }
    // A saturated normal queue must not turn a requested close into a merely
    // hidden window. Retry bounded close intents before accepting new opens.
    fn flush_closes(&mut self) {
        for slot in &mut self.deferred_closes {
            let Some(intent) = *slot else { continue };
            if !enqueue(
                Work::Request(
                    SystemRequest::Desktop(Effect::Task(intent)),
                    Zeroizing::new([0; 128]),
                    0,
                    None,
                ),
                false,
            ) {
                break;
            }
            *slot = None;
        }
    }
    fn defer_close(&mut self, intent: gen_app_contract::tasks::TaskIntent) {
        use gen_app_contract::tasks::TaskIntent;
        if intent == TaskIntent::CloseAll {
            self.deferred_closes.fill(None);
        }
        if self.deferred_closes.contains(&Some(TaskIntent::CloseAll))
            || self.deferred_closes.contains(&Some(intent))
        {
            return;
        }
        if let Some(slot) = self.deferred_closes.iter_mut().find(|s| s.is_none()) {
            *slot = Some(intent);
        }
    }
    pub fn request(&mut self, request: SystemRequest, ui: &mut Interface, snapshot: &mut Snapshot) {
        if self.security_barrier(ui, snapshot) {
            return;
        }
        if pointer_queue::request(&request, ui, snapshot) {
            return;
        }
        if let SystemRequest::Desktop(Effect::ProjectCredential(command)) = request {
            let secrets = ui.take_project_credential_secrets(command).map(Box::new);
            if (command.decision == gen_app_contract::project_credentials::Decision::Save
                && secrets.is_none())
                || !enqueue(Work::ProjectCredential(command, secrets), false)
            {
                ui.retry_project_credentials(command.token, command.epoch);
            }
            return;
        }
        if let SystemRequest::Desktop(Effect::AssistantIntent(request)) = request {
            let input = ui.take_assistant_intent_input(request);
            let priority = request.command == gen_system::assistant::intent::Command::Cancel;
            if (request.command == gen_system::assistant::intent::Command::Submit
                && input.is_none())
                || !enqueue(Work::AssistantIntent(request, input), priority)
            {
                ui.assistant_intent_busy(request);
            }
            return;
        }
        if let SystemRequest::Desktop(Effect::Assistant(request)) = request {
            let priority = request.command == gen_system::assistant::Command::Cancel;
            if !enqueue(
                Work::Request(
                    SystemRequest::Desktop(Effect::Assistant(request)),
                    Zeroizing::new([0; 128]),
                    0,
                    None,
                ),
                priority,
            ) {
                ui.assistant_busy(request);
            }
            return;
        }
        if let SystemRequest::Desktop(Effect::CallAction(request)) = request {
            if !enqueue(Work::CallAction(request), false) {
                ui.complete_call_action(request, Err(gen_hal::connectivity::Failure::Busy));
            }
            return;
        }
        if let SystemRequest::Desktop(Effect::Connectivity(request)) = request {
            if let Some(input) = ui.take_connectivity_input(request) {
                if !enqueue(Work::Connectivity(request, input), false) {
                    ui.connectivity_completed(request, Err(gen_hal::connectivity::Failure::Busy));
                }
            } else {
                ui.connectivity_completed(request, Err(gen_hal::connectivity::Failure::Stale));
            }
            return;
        }
        if let SystemRequest::System(command) = request {
            let restrictive = matches!(
                command,
                gen_system::setup::Command::SignOut | gen_system::setup::Command::EndGuestSession
            );
            if restrictive {
                advance_epoch();
                snapshot.restrict(&SystemRequest::Lock(true));
                ui.revoke_private_content();
                ui.unlock_prompt();
            }
            let (secret, previous) = ui.take_system_secrets();
            if !enqueue(Work::System(command, secret, previous), restrictive) {
                ui.system_failed();
            }
            return;
        }
        self.flush_closes();
        let visibility = (ui.application_visible(), ui.store_visible());
        if visibility != self.visibility
            && enqueue(
                Work::Visibility {
                    application: visibility.0,
                    store: visibility.1,
                },
                false,
            )
        {
            self.visibility = visibility;
        }
        let preferences = if matches!(request, SystemRequest::Lock(true) | SystemRequest::Power(_))
            && ui.preferences_due(true)
        {
            let mut bytes = Zeroizing::new([0; gen_desktop::preferences::MAX_BYTES]);
            let len = ui.encode_preferences(&mut bytes);
            Some(Box::new(Preferences {
                bytes,
                len,
                revision: ui.preferences_revision(),
            }))
        } else {
            None
        };
        let priority = restrictive(&request);
        if priority {
            let retire_pixels = retires_pixels(&request, snapshot.view());
            {
                let _guard = InterruptGuard::new();
                if retire_pixels {
                    advance_epoch();
                } else {
                    advance_access_epoch();
                }
                if matches!(request, SystemRequest::Lock(true) | SystemRequest::Power(_)) {
                    GRACEFUL_CLOSE_EPOCH.store(epoch(), Ordering::Release);
                }
            }
            if retire_pixels {
                snapshot.restrict(&request);
                if matches!(request, SystemRequest::Lock(true) | SystemRequest::Power(_)) {
                    // Ordinary session closure destroys private payloads, but
                    // retains the lock screen's already-redacted summaries.
                    // A general revocation below must still discard those.
                    ui.unlock_prompt();
                } else if matches!(
                    request,
                    SystemRequest::Action(gen_app_contract::actions::Command::Revoke(_))
                ) {
                    ui.revoke_action_content();
                } else {
                    ui.revoke_private_content();
                }
                self.preferences = None;
                if matches!(request, SystemRequest::Emergency) {
                    ui.unlock_prompt();
                }
                ui.changed(snapshot.view(), false);
            }
        }
        let mut secret = Zeroizing::new([0; 128]);
        let n = if matches!(request, SystemRequest::Unlock) {
            ui.take_secret(&mut secret)
        } else {
            0
        };
        let store_request = match &request {
            SystemRequest::Store(_, id) => Some(*id),
            _ => None,
        };
        let task = match &request {
            SystemRequest::Desktop(Effect::Task(intent)) => Some(*intent),
            _ => None,
        };
        let communication = match &request {
            SystemRequest::Desktop(Effect::Communication(request)) => Some(request.generation),
            _ => None,
        };
        let communication_cancel = match &request {
            SystemRequest::Desktop(Effect::Communication(
                gen_app_contract::communication::Request {
                    command: gen_app_contract::communication::Command::CancelPending { generation },
                    ..
                },
            )) => Some(*generation),
            _ => None,
        };
        let portfolio = match &request {
            SystemRequest::Desktop(Effect::KeyPortfolio(request)) => Some(*request),
            _ => None,
        };
        let unlocking = matches!(request, SystemRequest::Unlock);
        let feedback = unstarted_feedback(&request);
        if !enqueue(Work::Request(request, secret, n, preferences), priority) {
            if let Some(feedback) = feedback {
                feedback.apply_retry(ui);
                return;
            }
            if let Some(request) = portfolio {
                if request.command == gen_app_contract::key_portfolio::Command::Cancel {
                    ui.defer_key_portfolio_cancel(request);
                    return;
                }
                ui.key_portfolio(
                    request,
                    gen_app_contract::key_portfolio::Projection {
                        revision: request.revision,
                        error: Some(AppError::Busy),
                        ..Default::default()
                    },
                );
            }
            if let Some(generation) = communication_cancel {
                ui.defer_communication_cancel(generation);
                return;
            }
            if unlocking {
                ui.unlock_prompt();
            }
            if let Some(intent) = task {
                match intent {
                    gen_app_contract::tasks::TaskIntent::Open { app, request } => {
                        ui.fail_application(app, request)
                    }
                    _ => self.defer_close(intent),
                }
            }
            if let Some(generation) = communication {
                ui.complete_communication(
                    generation,
                    gen_app_contract::communication::Projection::failed(AppError::Busy),
                );
            }

            if let Some(id) = store_request {
                ui.store_busy(id, false);
            }
            ui.notify("Opération en attente. Réessayez.");
        }
    }
    pub fn launch(&mut self, app: App, ui: &mut Interface) {
        if ui.observe_forced_lock() {
            return;
        }
        if !enqueue(Work::Launch(app), false) {
            ui.notify("Opération en attente. Réessayez.");
        }
    }
    pub fn console(&mut self, line: &str) {
        let priority = matches!(
            gen_shell::parse(line),
            Ok(Command::Lock(true) | Command::Panic | Command::Deny | Command::Kill(true))
        );
        if priority {
            advance_epoch();
        }
        if !enqueue(Work::Console(Box::from(line)), priority) {
            let _ = writeln!(Console, "SERVICE: busy\ngen> ");
        }
    }
    pub fn poll(&mut self, ui: &mut Interface, snapshot: &mut Box<Snapshot>) {
        self.security_barrier(ui, snapshot);
        self.flush_closes();
        ui.terminal_poll(epoch(), |request, env| {
            enqueue(Work::Terminal(request, env), false)
        });
        if let Some((token, request_epoch)) = self.credential_rejection
            && enqueue(
                Work::ProjectCredentialPresented(token, request_epoch, false),
                false,
            )
        {
            self.credential_rejection = None;
        }
        for _ in 0..32 {
            let Some(mut envelope) = EVENTS.pop() else {
                break;
            };
            // These are only retry/Busy callbacks. Applying their exact UI
            // request fence even after another retirement cannot restore old
            // content or authorize work on a replaced/closed window.
            if envelope.event.apply_retry(ui) {
                continue;
            }
            if envelope.epoch != epoch() {
                continue;
            }
            // Take the event, leaving a harmless value so Drop clears only values
            // discarded while queued (in particular private application scenes).
            match core::mem::replace(&mut envelope.event, Event::Busy(0, false)) {
                Event::Assistant(request, state) => ui.assistant_response(request, state),
                Event::AssistantIntent(projection) => ui.assistant_intent(*projection),
                Event::AssistantNavigate(request, destination) => {
                    ui.assistant_intent_navigation(request, destination)
                }
                Event::RetryGeometry(_)
                | Event::NotificationBusy(_)
                | Event::AssistantBusy(_)
                | Event::AssistantIntentBusy(_) => {}
                Event::PublicCalls(calls) => ui.public_calls(calls),
                Event::CallActionCompleted(request, result) => {
                    ui.complete_call_action(request, result)
                }
                Event::ScopeChanged(unlocked) => {
                    self.preferences = None;
                    ui.revoke_private_content();
                    if unlocked {
                        ui.unlocked();
                    }
                }
                Event::Notifications(view_epoch, projection) => {
                    ui.notifications(*projection, view_epoch)
                }
                Event::NotificationPreferences(request, projection, error) => {
                    ui.notification_preferences(request, *projection, error)
                }
                Event::PushPending(count) => ui.push_pending(count),
                Event::NotificationTarget(target) => ui.notification_target(target),
                Event::Connectivity(projection) => ui.connectivity_projection(&projection),
                Event::Esim(view_epoch, projection) => ui.esim_projection(*projection, view_epoch),
                Event::ConnectivityOperation(event) => ui.connectivity_operation(event),
                #[cfg(feature = "runtime-lab")]
                Event::DiagnosticSealed => self.diagnostic_seal.1 = true,
                Event::PowerReady(request) => ui.power_prepared(request),
                Event::PowerFailed(request, why) => ui.power_request_failed(request, why),
                Event::Communication(generation, projection) => {
                    ui.complete_communication(generation, *projection)
                }
                Event::Account(status) => ui.account_status(status),
                Event::KeyPortfolio(request, projection) => ui.key_portfolio(request, *projection),
                Event::Snapshot(next) => {
                    if next.epoch == epoch() && next.version > snapshot.version {
                        *snapshot = next;
                        ui.applied_projection(snapshot.epoch, snapshot.view().policy().locked());
                        ui.changed(snapshot.view(), false);
                        if self.pending_unlock == Some(snapshot.epoch)
                            && !snapshot.view().policy().locked()
                            && snapshot.epoch > forced_lock_epoch()
                        {
                            self.pending_unlock = None;
                            ui.unlocked();
                        }
                    }
                }
                Event::System(projection) => ui.system_projection(projection),
                Event::Recovery(code) => ui.setup_recovery(&code),
                Event::SystemFailed => ui.system_failed(),
                Event::Notify(text) => ui.notify(text),
                Event::UnlockPrompt => {
                    self.preferences = None;
                    ui.unlock_prompt();
                }
                Event::Unlocked => {
                    if forced_lock_epoch() == 0 {
                        ui.unlocked();
                    } else {
                        self.pending_unlock = Some(envelope.epoch);
                        if snapshot.epoch == envelope.epoch
                            && !snapshot.view().policy().locked()
                            && snapshot.epoch > forced_lock_epoch()
                        {
                            self.pending_unlock = None;
                            ui.unlocked();
                        }
                    }
                }
                Event::Preferences(bytes) => {
                    if ui.restore_preferences(&bytes).is_err() {
                        advance_epoch();
                        EMERGENCY.store(true, Ordering::Release);
                        scheduler::wake_service();
                        ui.unlock_prompt();
                    }
                }
                Event::PreferencesSaved(Some(revision)) => {
                    ui.acknowledge_preferences(revision);
                    self.preferences = None;
                }
                Event::PreferencesSaved(None) => {
                    ui.preferences_saved();
                    self.preferences = None;
                }
                Event::Application(id, request, mut scene, assets) => {
                    ui.complete_application_vectors(id, request, *scene, assets);
                    scene.clear();
                }
                Event::ApplicationSet(id, request, scene, assets) => {
                    ui.complete_application_shared(id, request, scene, assets);
                }
                Event::ActionReview(review) => ui.action_review(review.map(|v| *v)),
                Event::ActionGrants(grants) => ui.action_grants(&grants),
                Event::ApplicationFailed(id, request) => ui.fail_application(id, request),
                Event::ProjectConnections(projection) => {
                    ui.apply_project_connections(*projection);
                }
                Event::ProjectCredentials(request) => {
                    let (token, request_epoch) = (request.token, request.scope.epoch);
                    let shown = ui.show_project_credentials(*request);
                    // A successful display needs no acknowledgement. If a
                    // stale/covered destination refuses the prompt, retain only
                    // this metadata until its negative acknowledgement fits.
                    if !shown {
                        self.credential_rejection = Some((token, request_epoch));
                    }
                }
                Event::ProjectCredentialsFinished(token, epoch) => {
                    ui.finish_project_credentials(token, epoch);
                }
                Event::ProjectCredentialsRetry(token, epoch) => {
                    ui.retry_project_credentials(token, epoch);
                }
                Event::ProjectReview(review) => {
                    ui.show_project_review(*review);
                }
                Event::ProjectReviewFinished(token, epoch) => {
                    ui.finish_project_review(token, epoch);
                }
                Event::ProjectReviewRetry(token, epoch) => {
                    ui.retry_project_review(token, epoch);
                }
                Event::Catalogue(request, page) => ui.store_catalogue(request, *page),
                Event::Review(request, review) => ui.store_review(request, *review),
                Event::Busy(request, busy) => ui.store_busy(request, busy),
                Event::Terminal(ticket, reply, value) => ui.terminal_reply(ticket, reply, &value),
                Event::Console(line) => {
                    ui.console_changed(&line, snapshot.view());
                    let _ = write!(Console, "gen> ");
                }
            }
        }
        self.security_barrier(ui, snapshot);
        let visibility = (ui.application_visible(), ui.store_visible());
        if visibility != self.visibility
            && enqueue(
                Work::Visibility {
                    application: visibility.0,
                    store: visibility.1,
                },
                false,
            )
        {
            self.visibility = visibility;
        }
        if self.preferences.is_none()
            && ui.preferences_due(false)
            && !snapshot.view().policy().locked()
        {
            let mut bytes = Zeroizing::new([0; gen_desktop::preferences::MAX_BYTES]);
            let len = ui.encode_preferences(&mut bytes);
            let revision = ui.preferences_revision();
            if enqueue(
                Work::Preferences(Preferences {
                    bytes,
                    len,
                    revision,
                }),
                false,
            ) {
                self.preferences = Some(revision);
            }
        }
        if PROJECT_PUBLICATION_PENDING.load(Ordering::Acquire) {
            scheduler::wake_service();
        }
    }
}
