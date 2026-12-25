//! One Background owner for optional, genuinely isolated inference. The empty
//! registry is the production default; no model or microphone is simulated.
use super::*;
use gen_system::assistant::{
    self as model, Command, Controller, Preferences, Request, Runner, Snapshot,
};

mod broker;
mod orchestration;

struct Installed {
    registration: model::Registration,
    principal: gen_app_contract::AppInstanceId,
    runner: Box<dyn Runner<Proposal = gen_app_contract::actions::Request>>,
}
pub(super) struct Assistant {
    native: Box<orchestration::Orchestration>,
    registry: model::Registry,
    controller: Controller,
    installed: Option<Installed>,
    preferences: Preferences,
    persisted: bool,
    current: Option<Request>,
    ticket: Option<model::Ticket>,
    starting: Option<u64>,
    review: Option<u32>,
    scope: Option<gen_system::account::DataScope>,
    error: Option<gen_system::Error>,
    observed: Option<Snapshot>,
    fault_reported: bool,
}
impl Assistant {
    pub fn new() -> Self {
        Self {
            native: Box::new(orchestration::Orchestration::new()),
            registry: model::Registry::default(),
            controller: Controller::default(),
            installed: None,
            preferences: Preferences::default(),
            persisted: false,
            current: None,
            ticket: None,
            starting: None,
            review: None,
            scope: None,
            error: None,
            observed: None,
            fault_reported: false,
        }
    }
    /// Only a trusted BSP/service adapter may install a verified application
    /// principal and an executor with real preemption/private retirement.
    /// Registration never starts capture or grants microphone/DataShare rights.
    #[expect(
        dead_code,
        reason = "no inference provider supplied by the product yet"
    )]
    pub fn install(
        &mut self,
        id: model::ProviderId,
        principal: gen_app_contract::AppInstanceId,
        runner: Box<dyn Runner<Proposal = gen_app_contract::actions::Request>>,
    ) -> Result<(), AppError> {
        if self.installed.is_some() {
            return Err(AppError::Busy);
        }
        let budget = scheduler::assistant_budget();
        if runner.isolation() != budget.isolation {
            return Err(AppError::Unsupported);
        }
        let registration = self
            .registry
            .register(id, runner.requirements(), budget)
            .map_err(map_error)?;
        self.installed = Some(Installed {
            registration,
            principal,
            runner,
        });
        Ok(())
    }
    fn identity_current(&self, shell: &Shell, runtime: Option<&Runtime>) -> bool {
        let Some(installed) = self.installed.as_ref() else {
            return false;
        };
        let Ok(record) = shell.applications().validate_instance(installed.principal) else {
            return false;
        };
        self.registry.current(installed.registration)
            && runtime.is_some_and(|runtime| {
                record.kind == gen_apps::ApplicationKind::Native
                    && record.manifest.abi >= 3
                    && (record.builtin || runtime.publisher_trusted(record.publisher))
            })
    }
    fn environment(&self, shell: &Shell, unlocked: bool, trusted: bool) -> model::Environment {
        let now = timer::seconds();
        let principal = self.installed.as_ref().map(|i| i.principal);
        let valid = principal.is_some_and(|principal| {
            shell.applications().validate_instance(principal).is_ok()
                && shell.policy().foreground() == Some(principal.subject)
                && shell
                    .policy()
                    .blocked_reason(principal.subject, Resource::DataShare, now)
                    .is_none()
        });
        let microphone = principal.is_some_and(|principal| {
            shell
                .policy()
                .blocked_reason(principal.subject, Resource::Microphone, now)
                .is_none()
        });
        model::Environment {
            budget: scheduler::assistant_budget(),
            consent: model::Consent {
                enabled: self.preferences.enabled && valid,
                microphone: self.preferences.voice && microphone,
            },
            unlocked: unlocked && trusted && !shell.policy().locked(),
            security_epoch: epoch(),
            now_ms: timer::milliseconds(),
        }
    }
    fn snapshot(&self, shell: &Shell, unlocked: bool, trusted: bool) -> Snapshot {
        let environment = self.environment(shell, unlocked, trusted);
        let requirements = self
            .installed
            .as_ref()
            .filter(|i| self.registry.current(i.registration))
            .map(|i| i.runner.requirements());
        Snapshot {
            projection: self.controller.projection(
                requirements,
                environment.budget,
                environment.consent,
                environment.unlocked,
            ),
            preferences: self.preferences,
            providers: self.registry.len() as u8,
            persisted: self.persisted,
            error: self.error,
        }
    }
    fn cancel(&mut self, runtime: Option<&mut Runtime>) {
        self.native.cancel();
        if let Some(installed) = self.installed.as_mut() {
            self.controller.cancel_runner(installed.runner.as_mut());
        }
        if let Some(review) = self.review.take()
            && let Some(runtime) = runtime
        {
            let _ = runtime.cancel_action(review);
        }
        self.ticket = None;
        self.starting = None;
        self.scope = None;
    }
    pub fn retire(&mut self, runtime: Option<&mut Runtime>) {
        self.cancel(runtime);
        self.current = None;
        self.native.retire();
        self.preferences = Preferences::default();
        self.persisted = false;
        self.error = None;
        self.observed = None;
    }
    /// A protected credential form cancels all private work, not the user's
    /// saved preference. Account/lock retirement still uses retire above.
    pub fn suspend_for_protected_input(&mut self, runtime: Option<&mut Runtime>) {
        self.cancel(runtime);
        self.current = None;
        self.native.abandon_request();
        self.error = None;
        self.observed = None;
    }
    pub fn request(
        &mut self,
        request: Request,
        mut runtime: Option<&mut Runtime>,
        shell: &Shell,
    ) -> Result<Option<Snapshot>, AppError> {
        if !request.valid()
            || self.current.is_some_and(|old| {
                old.epoch > request.epoch
                    || (old.epoch == request.epoch && old.generation >= request.generation)
            })
        {
            return Ok(None);
        }
        self.current = Some(request);
        self.error = None;
        let unlocked = runtime
            .as_ref()
            .is_some_and(|r| r.setup_complete() && r.unlocked());
        let trusted = self.identity_current(shell, runtime.as_deref());
        let result = match request.command {
            Command::Cancel => {
                self.cancel(runtime.as_deref_mut());
                Ok(())
            }
            Command::Refresh => {
                self.cancel(runtime.as_deref_mut());
                self.preferences = Preferences::default();
                self.persisted = false;
                if let Some(runtime) = runtime.as_deref_mut()
                    && runtime.assistant_preferences_persistent()
                {
                    runtime.assistant_preferences().map(|preferences| {
                        self.preferences = preferences;
                        self.persisted = true;
                    })
                } else {
                    self.preferences = Preferences::default();
                    self.persisted = false;
                    Ok(())
                }
            }
            Command::Configure(preferences) => {
                self.cancel(runtime.as_deref_mut());
                if shell.policy().locked() {
                    Err(AppError::Locked)
                } else if let Some(runtime) = runtime.as_deref_mut() {
                    if !unlocked {
                        Err(AppError::Locked)
                    } else if !runtime.assistant_preferences_persistent() {
                        self.preferences = preferences;
                        self.persisted = false;
                        Ok(())
                    } else {
                        runtime.save_assistant_preferences(preferences).map(|()| {
                            self.preferences = preferences;
                            self.persisted = true;
                        })
                    }
                } else {
                    self.preferences = preferences;
                    self.persisted = false;
                    Ok(())
                }
            }
            Command::Begin => {
                self.scope = runtime.as_ref().and_then(|runtime| runtime.data_scope());
                let environment = self.environment(shell, unlocked, trusted);
                if let Some(installed) = self.installed.as_mut() {
                    match self.controller.begin_runner(
                        installed.runner.as_mut(),
                        environment,
                        30_000,
                    ) {
                        Ok(ticket) => {
                            self.ticket = Some(ticket);
                            Ok(())
                        }
                        Err(gen_system::Error::Busy)
                            if self.controller.resume_at_ms().is_some() =>
                        {
                            self.starting = Some(environment.now_ms.saturating_add(30_000));
                            Ok(())
                        }
                        Err(error) => Err(map_error(error)),
                    }
                } else {
                    Err(AppError::Unsupported)
                }
            }
        };
        if result == Err(AppError::Storage) {
            return Err(AppError::Storage);
        }
        self.error = result.err().map(public_error);
        let state = self.snapshot(shell, unlocked, trusted);
        self.observed = Some(state);
        Ok(Some(state))
    }
    pub fn poll(
        &mut self,
        runtime: &mut Runtime,
        shell: &Shell,
    ) -> Option<gen_app_contract::actions::ReviewView> {
        if self.current.is_none() || self.installed.is_none() {
            return None;
        }
        if self.scope.is_some() && runtime.data_scope() != self.scope {
            self.cancel(Some(runtime));
            return None;
        }
        if let Some(installed) = self.installed.as_ref()
            && (shell
                .applications()
                .validate_instance(installed.principal)
                .is_err()
                || shell
                    .applications()
                    .by_subject(installed.principal.subject)
                    .is_some_and(|r| !r.builtin && !runtime.publisher_trusted(r.publisher)))
        {
            let id = installed.registration.id;
            self.cancel(Some(runtime));
            self.registry.retire(id);
            return None;
        }
        let environment = self.environment(
            shell,
            runtime.setup_complete() && runtime.unlocked(),
            self.identity_current(shell, Some(runtime)),
        );
        let requirements = self.installed.as_ref().map(|i| i.runner.requirements());
        if !environment.unlocked
            || !environment.consent.enabled
            || requirements.is_none_or(|r| {
                !r.fits(environment.budget) || (r.voice && !environment.consent.microphone)
            })
        {
            self.cancel(Some(runtime));
            return None;
        }
        if let Some(until) = self.starting {
            if environment.now_ms >= until {
                self.cancel(Some(runtime));
                return None;
            }
            if self
                .controller
                .resume_at_ms()
                .is_none_or(|at| environment.now_ms >= at)
            {
                let installed = self.installed.as_mut()?;
                match self.controller.begin_runner(
                    installed.runner.as_mut(),
                    environment,
                    until - environment.now_ms,
                ) {
                    Ok(ticket) => {
                        self.ticket = Some(ticket);
                        self.starting = None;
                    }
                    Err(gen_system::Error::Busy) => return None,
                    Err(error) => {
                        self.error = Some(error);
                        self.cancel(Some(runtime));
                        return None;
                    }
                }
            } else {
                return None;
            }
        }
        if self.review.is_some() {
            if self
                .controller
                .deadline_ms()
                .is_some_and(|at| environment.now_ms >= at)
            {
                self.cancel(Some(runtime));
            }
            return None;
        }
        let ticket = self.ticket?;
        if self
            .controller
            .resume_at_ms()
            .is_some_and(|at| environment.now_ms < at)
            && self
                .controller
                .deadline_ms()
                .is_none_or(|at| environment.now_ms < at)
        {
            return None;
        }
        let installed = self.installed.as_mut()?;
        match self
            .controller
            .poll_runner(installed.runner.as_mut(), ticket, environment)
        {
            Ok(Some(proposal)) => match runtime.propose_assistant_action(
                shell.applications(),
                installed.principal,
                proposal,
                timer::seconds(),
            ) {
                Ok(review) => {
                    self.review = Some(review.id);
                    Some(review)
                }
                Err(error) => {
                    self.error = Some(public_error(error));
                    self.cancel(Some(runtime));
                    None
                }
            },
            Ok(None) | Err(gen_system::Error::Busy) => None,
            Err(error) => {
                self.error = Some(error);
                self.cancel(Some(runtime));
                None
            }
        }
    }
    pub fn finish_review(&mut self, id: u32) {
        if self.review != Some(id) {
            return;
        }
        if let Some(ticket) = self.ticket {
            self.controller.finish_review(ticket);
        }
        self.review = None;
        self.ticket = None;
        self.scope = None;
    }
    pub fn changed(
        &mut self,
        shell: &Shell,
        runtime: Option<&Runtime>,
    ) -> Option<(Request, Snapshot)> {
        let request = self.current?;
        let unlocked = runtime.is_some_and(|r| r.unlocked() && r.setup_complete());
        let state = self.snapshot(shell, unlocked, self.identity_current(shell, runtime));
        if self.observed == Some(state) {
            return None;
        }
        self.observed = Some(state);
        Some((request, state))
    }
    pub fn delay_us(&self) -> Option<u64> {
        let now = timer::milliseconds();
        [
            self.native
                .delay_us()
                .map(|delay| now.saturating_add(delay.div_ceil(1000))),
            self.controller.resume_at_ms(),
            self.controller.deadline_ms(),
            self.starting,
            self.installed
                .as_ref()
                .filter(|_| {
                    self.ticket.is_some()
                        && self.review.is_none()
                        && self.controller.resume_at_ms().is_none()
                })
                .and_then(|installed| installed.runner.next_deadline_ms()),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|at| at.saturating_sub(now).saturating_mul(1_000))
    }
    fn take_fault(&mut self) -> bool {
        if !self.controller.faulted() || self.fault_reported {
            return false;
        }
        self.fault_reported = true;
        true
    }
}
const _: () = assert!(core::mem::size_of::<Assistant>() <= 1024);
fn map_error(error: gen_system::Error) -> AppError {
    match error {
        gen_system::Error::Invalid => AppError::Invalid,
        gen_system::Error::Unavailable => AppError::Unsupported,
        gen_system::Error::Denied => AppError::Denied,
        gen_system::Error::Busy => AppError::Busy,
        gen_system::Error::Capacity => AppError::Capacity,
    }
}
fn public_error(error: AppError) -> gen_system::Error {
    match error {
        AppError::Busy => gen_system::Error::Busy,
        AppError::Capacity => gen_system::Error::Capacity,
        AppError::Unsupported => gen_system::Error::Unavailable,
        AppError::Invalid => gen_system::Error::Invalid,
        _ => gen_system::Error::Denied,
    }
}
impl Service {
    pub(super) fn request_assistant(&mut self, request: Request) {
        if self.project_credentials.active() && request.command != Command::Cancel {
            self.assistant
                .suspend_for_protected_input(self.runtime.as_deref_mut());
            let mut snapshot = self.assistant.snapshot(&self.shell, false, false);
            snapshot.error = Some(gen_system::Error::Denied);
            self.port.send(Event::Assistant(request, snapshot));
            return;
        }
        let review = self.assistant.review;
        let result = self
            .assistant
            .request(request, self.runtime.as_deref_mut(), &self.shell);
        if self.assistant.take_fault() {
            self.fail_closed();
            return;
        }
        if review.is_some() && self.assistant.review.is_none() {
            self.port.send(Event::ActionReview(None));
        }
        match result {
            Ok(Some(state)) => self.port.send(Event::Assistant(request, state)),
            Ok(None) => {}
            Err(_) => self.fail_closed(),
        }
    }
    pub(super) fn request_assistant_intent(
        &mut self,
        request: gen_system::assistant::intent::Request,
        input: Option<gen_system::assistant::intent::Input>,
    ) {
        if self.project_credentials.active()
            && request.command != gen_system::assistant::intent::Command::Cancel
        {
            self.assistant
                .suspend_for_protected_input(self.runtime.as_deref_mut());
            let mut projection = gen_system::assistant::intent::Projection::unavailable(request);
            projection.error = Some(gen_system::Error::Denied);
            self.port.send(Event::AssistantIntent(Box::new(projection)));
            return;
        }
        if let Some(projection) = self.assistant.native.request(
            request,
            input,
            self.runtime.as_deref_mut(),
            &mut self.shell,
            &self.projects,
            self.assistant.preferences,
        ) {
            self.port.send(Event::AssistantIntent(Box::new(projection)));
        }
    }
    /// The platform supplies a backend only after real tool-JSON, isolation and
    /// quota qualification. A preference or model filename never calls this.
    #[allow(
        dead_code,
        reason = "platform integration is conditional on native qualification"
    )]
    pub(crate) fn install_native_assistant(
        &mut self,
        inference: Box<dyn gen_assistant::ports::Inference>,
    ) -> Result<(), AppError> {
        if !self
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.unlocked() && runtime.setup_complete())
        {
            return Err(AppError::Locked);
        }
        self.shell
            .trusted_applications_mut()
            .admit_assistant(timer::seconds())?;
        let principal = self
            .shell
            .trusted_applications_mut()
            .prepare_action(AppId::Assistant)?;
        self.assistant.native.install(inference, principal)
    }
    pub(super) fn poll_assistant(&mut self) {
        if self.project_credentials.active() {
            if self.assistant.current.is_some() || self.assistant.native.has_request() {
                self.assistant
                    .suspend_for_protected_input(self.runtime.as_deref_mut());
            }
            self.assistant.native.poll_retiring();
            if self.assistant.take_fault() || self.assistant.native.fatal() {
                self.fail_closed();
            }
            return;
        }
        let before = self.assistant.review;
        let review = self
            .runtime
            .as_deref_mut()
            .and_then(|runtime| self.assistant.poll(runtime, &self.shell));
        if self.assistant.take_fault() {
            self.fail_closed();
            return;
        }
        if let Some(review) = review {
            self.port.send(Event::ActionReview(Some(Box::new(review))));
        }
        if before.is_some() && self.assistant.review.is_none() {
            self.port.send(Event::ActionReview(None));
        }
        if let Some((request, state)) = self.assistant.changed(&self.shell, self.runtime.as_deref())
        {
            self.port.send(Event::Assistant(request, state));
        }
        if let Some(runtime) = self.runtime.as_deref_mut() {
            self.assistant.native.poll(
                runtime,
                &mut self.shell,
                &mut self.projects,
                &mut self.tasks,
                &mut self.port,
                self.assistant.preferences,
            );
        } else {
            self.assistant.native.poll_retiring();
        }
        if self.assistant.native.fatal() {
            self.fail_closed();
            return;
        }
        if let Some(projection) = self.assistant.native.changed() {
            self.port.send(Event::AssistantIntent(Box::new(projection)));
        }
    }
}
