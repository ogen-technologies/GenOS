//! Public metadata, no allocation or secret payload in the input mailbox.
use super::*;
use gen_runtime::dispatch::pointer::{
    Admission, Event as InputEvent, Input, Inputs, ProjectionStamp, Scope, Viewport,
};
static ORDER: AtomicU64 = AtomicU64::new(0);
struct InputMailbox(UnsafeCell<Inputs>);
// SAFETY: CPU0's two actors use the same short IRQ guard as Mailbox. No IRQ
// borrows either queue; it only wakes the owner.
unsafe impl Sync for InputMailbox {}
static INPUTS: InputMailbox = InputMailbox(UnsafeCell::new(Inputs::new()));
/// Caller holds InterruptGuard across ticket+insertion. Never wrap identity.
pub(super) fn ticket() -> Option<(u64, u64)> {
    let previous = ORDER.load(Ordering::Relaxed);
    let next = previous.checked_add(1)?;
    ORDER.store(next, Ordering::Release);
    Some((previous, next))
}
pub(super) fn clear() {
    let _guard = InterruptGuard::new();
    unsafe {
        (&mut *INPUTS.0.get()).clear();
    }
}
pub(super) fn retire_app(app: AppId) {
    let _guard = InterruptGuard::new();
    unsafe {
        (&mut *INPUTS.0.get()).retire_app(app);
    }
}
pub(super) fn is_empty() -> bool {
    let _guard = InterruptGuard::new();
    unsafe { (&*INPUTS.0.get()).is_empty() }
}
pub(super) enum Pending {
    Owned(Box<Job>, bool),
    Input(Input),
}
pub(super) fn next(ordinary: bool) -> Option<Pending> {
    let _guard = InterruptGuard::new();
    if let Some(job) = PRIORITY.pop() {
        return Some(Pending::Owned(job, true));
    }
    if !ordinary {
        return None;
    }
    let metadata = unsafe { (&*INPUTS.0.get()).front_order() };
    let boxed = unsafe { (&*COMMANDS.0.get()).front().map(|job| job.order) };
    if gen_runtime::dispatch::pointer::metadata_first(metadata, boxed) {
        unsafe { (&mut *INPUTS.0.get()).pop().map(Pending::Input) }
    } else {
        COMMANDS.pop().map(|job| Pending::Owned(job, false))
    }
}
pub(super) fn request(request: &SystemRequest, ui: &mut Interface, snapshot: &Snapshot) -> bool {
    let (app, event, request_id) = match request {
        SystemRequest::AppEvent(app, gen_app_contract::scene::AppEvent::Pointer(sample)) => (
            *app,
            InputEvent::Pointer(*sample),
            ui.application_request(*app),
        ),
        SystemRequest::Viewport(v) => (
            v.app,
            InputEvent::Viewport(Viewport {
                window_generation: v.window.generation,
                metrics: v.viewport,
            }),
            (v.window.app == v.app && ui.application_request(v.app) == Some(v.request))
                .then_some(v.request),
        ),
        _ => return false,
    };
    let scope = snapshot
        .view()
        .applications()
        .get(app)
        .filter(|record| record.running())
        .and_then(|record| {
            Some(Scope {
                app,
                epoch: epoch(),
                request: request_id?,
                instance: gen_app_contract::AppInstanceId {
                    subject: record.subject?,
                    generation: record.instance_generation,
                },
            })
        });
    let result = scope.map_or(Admission::Rejected, |scope| {
        let _guard = InterruptGuard::new();
        let queue = unsafe { &mut *INPUTS.0.get() };
        queue.retire_epoch(scope.epoch);
        if let Some((previous, order)) = ticket() {
            queue.push(
                Input {
                    order,
                    scope,
                    event,
                },
                previous,
            )
        } else {
            Admission::Rejected
        }
    });
    match result {
        Admission::Queued | Admission::Coalesced => {}
        Admission::Cancelled | Admission::Rejected => match request {
            SystemRequest::AppEvent(_, gen_app_contract::scene::AppEvent::Pointer(sample)) => {
                ui.reject_application_pointer(app, *sample)
            }
            SystemRequest::Viewport(v) => ui.retry_viewport_request(*v),
            _ => unreachable!(),
        },
    }
    scheduler::wake_service();
    true
}
impl Service {
    fn input_stamp(&self) -> ProjectionStamp {
        ProjectionStamp {
            registry: self.shell.applications().revision(),
            privacy: self.shell.policy().privacy_revision(),
            epoch: epoch(),
            display: display_epoch(),
            unlocked: !self.shell.policy().locked()
                && self.runtime.as_ref().is_none_or(|r| r.unlocked()),
            changed: self.port.changed,
        }
    }
    pub(super) fn input(&mut self, input: Input) {
        if input.scope.epoch != epoch() {
            return;
        }
        let Ok(record) = self
            .shell
            .applications()
            .validate_instance(input.scope.instance)
        else {
            return;
        };
        if record.id != input.scope.app
            || self.tasks.presentations.request(input.scope.instance) != Some(input.scope.request)
        {
            return;
        }
        let supervised = crate::projects::Projects::handles(record);
        if let InputEvent::Pointer(p) = input.event
            && self
                .tasks
                .presentations
                .viewport(input.scope.instance)
                .is_none_or(|v| v.revision != p.viewport_revision)
        {
            return;
        }
        {
            let _guard = InterruptGuard::new();
            self.port.epoch = input.scope.epoch;
            ACTIVE_EPOCH.store(input.scope.epoch, Ordering::Release);
        }
        let before = self.input_stamp();
        let request = match input.event {
            InputEvent::Pointer(sample) => SystemRequest::AppEvent(
                input.scope.app,
                gen_app_contract::scene::AppEvent::Pointer(sample),
            ),
            InputEvent::Viewport(v) => SystemRequest::Viewport(gen_ui::ViewportRequest {
                app: input.scope.app,
                request: input.scope.request,
                window: gen_desktop::windows::WindowId {
                    app: input.scope.app,
                    generation: v.window_generation,
                },
                viewport: v.metrics,
            }),
        };
        let console = self.work(Work::Request(request, Zeroizing::new([0; 128]), 0, None));
        debug_assert!(
            console.is_none(),
            "metadata cannot produce console payloads"
        );
        self.settle_vault_loss();
        if self.port.epoch != epoch() {
            if graceful_close_pending() {
                return;
            }
            self.lock();
            self.port.epoch = epoch();
            self.project_locked();
        }
        // EL0 callbacks may change legacy Shell notes. Only the supervised
        // project owner has the memory-input/publication contract here.
        if !supervised || !before.can_reuse(self.input_stamp()) {
            self.publish();
        }
    }
}
