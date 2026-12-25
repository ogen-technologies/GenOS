//! Optional native orchestration. A provider is installed only by a trusted
//! platform after real model/ISA/quota qualification, never by UI preference.
use super::super::*;
use super::broker::{self, Broker};
use gen_assistant::{
    self as a,
    context::{Context, Fact, Origin},
    ports::Inference,
    tools::ToolKind,
};
use gen_system::assistant::{self as admission, Preferences, intent};
struct Engine {
    inference: Box<dyn Inference>,
    orchestrator: Box<a::Orchestrator>,
    broker: Broker,
    principal: gen_app_contract::AppInstanceId,
    scope: Option<a::Scope>,
}
pub(super) struct Orchestration {
    engine: Option<Engine>,
    projection: intent::Projection,
    current: Option<intent::Request>,
    source: intent::Source,
    context_revision: u64,
    input: bool,
    changed: bool,
}
impl Orchestration {
    pub fn new() -> Self {
        Self {
            engine: None,
            projection: intent::Projection::unavailable(intent::Request {
                generation: 0,
                epoch: 0,
                command: intent::Command::Refresh,
            }),
            current: None,
            source: intent::Source::Home,
            context_revision: 0,
            input: false,
            changed: false,
        }
    }
    pub fn has_request(&self) -> bool {
        self.current.is_some()
    }
    /// loaded_model means measured qualification for this exact native adapter,
    /// not simply a known GGUF on disk. The platform must supply real isolation.
    pub fn install(
        &mut self,
        inference: Box<dyn Inference>,
        principal: gen_app_contract::AppInstanceId,
    ) -> Result<(), AppError> {
        if self.engine.is_some() {
            return Err(AppError::Busy);
        }
        let model = inference.loaded_model().ok_or(AppError::Unsupported)?;
        let requirements = inference.requirements();
        let budget = scheduler::assistant_budget();
        if !requirements.fits(budget)
            || inference.isolation() != budget.isolation
            || requirements.memory_bytes < model.estimated_file_bytes()
        {
            return Err(AppError::Unsupported);
        }
        self.engine = Some(Engine {
            inference,
            orchestrator: Box::new(a::Orchestrator::new(model)),
            broker: Broker::new(),
            principal,
            scope: None,
        });
        self.changed = true;
        Ok(())
    }
    fn available(&self, runtime: &Runtime, shell: &Shell, preferences: Preferences) -> bool {
        preferences.enabled
            && runtime.assistant_preferences_persistent()
            && runtime.unlocked()
            && runtime.setup_complete()
            && !shell.policy().locked()
            && !shell.policy().killed(Resource::DataShare)
            && shell.policy().time_valid(timer::seconds())
            && self.engine.as_ref().is_some_and(|engine| {
                engine.inference.loaded_model().is_some()
                    && engine
                        .inference
                        .requirements()
                        .fits(scheduler::assistant_budget())
                    && !engine.orchestrator.faulted()
                    && shell
                        .applications()
                        .validate_instance(engine.principal)
                        .is_ok_and(|record| {
                            record.id == AppId::Assistant
                                && record.builtin
                                && record.kind == gen_apps::ApplicationKind::Native
                        })
            })
    }
    pub fn cancel(&mut self) {
        if let Some(engine) = self.engine.as_mut() {
            let _ = engine.orchestrator.cancel(
                engine.inference.as_mut(),
                &mut engine.broker,
                a::Error::Cancelled,
                timer::milliseconds(),
            );
            if engine.orchestrator.state() != a::State::Cancelling {
                engine.scope = None;
            }
        }
        self.projection.clear();
        self.input = false;
        self.changed = true;
    }
    pub fn retire(&mut self) {
        self.cancel();
        self.abandon_request();
    }
    pub fn abandon_request(&mut self) {
        self.current = None;
        self.source = intent::Source::Home;
    }
    pub fn request(
        &mut self,
        request: intent::Request,
        input: Option<intent::Input>,
        runtime: Option<&mut Runtime>,
        shell: &mut Shell,
        projects: &crate::projects::Projects,
        preferences: Preferences,
    ) -> Option<intent::Projection> {
        if request.validate().is_err()
            || self.current.is_some_and(|old| {
                old.epoch > request.epoch
                    || (old.epoch == request.epoch && old.generation >= request.generation)
            })
        {
            return None;
        }
        self.current = Some(request);
        self.projection.request = request;
        self.projection.error = None;
        let available = runtime
            .as_deref()
            .is_some_and(|runtime| self.available(runtime, shell, preferences));
        self.projection.available = available;
        let result = (|| -> Result<(), AppError> {
            if request.command == intent::Command::Cancel {
                self.cancel();
                self.projection.request = request;
                self.projection.available = available;
                return Ok(());
            }
            if let intent::Command::Open(source) = request.command {
                self.cancel();
                self.current = Some(request);
                self.source = source;
                self.projection.request = request;
                self.projection.source = source;
                self.projection.available = available;
                self.input = true;
                self.projection.phase = if available {
                    intent::Phase::Input
                } else {
                    intent::Phase::Unavailable
                };
                if available {
                    self.validate_source(
                        runtime.as_deref().ok_or(AppError::Locked)?,
                        shell,
                        projects,
                    )?;
                    self.projection.phase = intent::Phase::Input;
                }
                return Ok(());
            }
            if request.command == intent::Command::Refresh {
                if !available {
                    self.cancel();
                    self.projection.request = request;
                    self.projection.phase = intent::Phase::Unavailable;
                }
                return Ok(());
            }
            if !available {
                return Err(AppError::Unsupported);
            }
            let runtime = runtime.ok_or(AppError::Locked)?;
            match request.command {
                intent::Command::Submit => {
                    self.validate_source(runtime, shell, projects)?;
                    // A native prompt/projection can contain user-selected
                    // private text without a standing application lease. Mark
                    // provenance before exposing it so a later DataShare kill
                    // takes the same immediate private-pixel retirement path.
                    let policy = shell.trusted_applications_mut().trusted_policy_mut();
                    policy
                        .observe_time(timer::seconds())
                        .map_err(|_| AppError::Denied)?;
                    policy
                        .note_system_read(Resource::DataShare)
                        .map_err(|_| AppError::Denied)?;
                    self.context_revision = self
                        .context_revision
                        .checked_add(1)
                        .ok_or(AppError::Capacity)?;
                    let scope = scope(runtime, projects, self.source, self.context_revision)?;
                    let context = context(scope, projects, self.source)?;
                    let input = input.ok_or(AppError::Invalid)?;
                    let engine = self.engine.as_mut().ok_or(AppError::Unsupported)?;
                    engine
                        .orchestrator
                        .begin_with_purpose(
                            context,
                            if scope.project.is_some() {
                                a::Domain::Studio
                            } else {
                                a::Domain::Os
                            },
                            input.as_str().trim(),
                            input.purpose(),
                            timer::milliseconds(),
                        )
                        .map_err(map)?;
                    engine.scope = Some(scope);
                    self.input = false;
                    self.projection.answer.clear();
                    self.projection.rows.fill_with(|| None);
                    self.projection.review = None;
                }
                intent::Command::Confirm {
                    run,
                    step,
                    approved,
                } => {
                    let engine = self.engine.as_mut().ok_or(AppError::Unsupported)?;
                    let scope = engine.scope.ok_or(AppError::StaleInstance)?;
                    let (id, _) = engine
                        .orchestrator
                        .pending_review()
                        .ok_or(AppError::StaleInstance)?;
                    if id.stamp().run().get() != run || id.stamp().step().get() != step {
                        return Err(AppError::StaleInstance);
                    }
                    engine
                        .orchestrator
                        .confirm(id, scope, approved)
                        .map_err(map)?;
                }
                intent::Command::Refresh | intent::Command::Open(_) | intent::Command::Cancel => {}
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.projection.error = Some(super::public_error(error));
            if error == AppError::Unsupported {
                self.projection.phase = intent::Phase::Unavailable;
            }
        }
        self.sync();
        self.bump();
        Some(self.projection.clone())
    }
    fn validate_source(
        &self,
        runtime: &Runtime,
        shell: &Shell,
        projects: &crate::projects::Projects,
    ) -> Result<(), AppError> {
        runtime.assistant_session_generation()?;
        if shell.policy().locked() {
            return Err(AppError::Locked);
        }
        if let intent::Source::Studio { project, revision } = self.source {
            let (instance, selected) = projects.assistant_project().ok_or(AppError::NotFound)?;
            if selected.id != project
                || selected.revision != revision
                || shell.applications().validate_instance(instance).is_err()
            {
                return Err(AppError::StaleInstance);
            }
        }
        Ok(())
    }
    pub fn poll_retiring(&mut self) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            return false;
        };
        if engine.orchestrator.state() != a::State::Cancelling {
            return false;
        }
        if engine
            .orchestrator
            .next_deadline_ms(engine.inference.as_ref(), &engine.broker)
            .is_some_and(|at| timer::milliseconds() < at)
        {
            return true;
        }
        let Some(scope) = engine.orchestrator.scope() else {
            return true;
        };
        let _ = engine.orchestrator.advance(
            engine.inference.as_mut(),
            &mut engine.broker,
            scope,
            admission::Environment {
                budget: admission::Budget::UNAVAILABLE,
                consent: admission::Consent {
                    enabled: false,
                    microphone: false,
                },
                unlocked: false,
                security_epoch: epoch(),
                now_ms: timer::milliseconds(),
            },
        );
        while engine.orchestrator.take_event().is_some() {}
        self.changed = true;
        self.sync();
        true
    }
    pub fn poll(
        &mut self,
        runtime: &mut Runtime,
        shell: &mut Shell,
        projects: &mut crate::projects::Projects,
        tasks: &mut Tasks,
        port: &mut Port,
        preferences: Preferences,
    ) {
        if self.poll_retiring() || self.current.is_none() {
            return;
        }
        // Closing the vault retires application instances. Readmit only this
        // genuine optional builtin after cancellation has quiesced; never reuse
        // its former instance or acquire foreground/microphone authority.
        if preferences.enabled
            && runtime.assistant_preferences_persistent()
            && !shell.policy().locked()
            && let Some(engine) = self.engine.as_mut()
            && engine.orchestrator.state() != a::State::Cancelling
            && !engine.orchestrator.faulted()
            && shell
                .applications()
                .validate_instance(engine.principal)
                .is_err()
        {
            let manager = shell.trusted_applications_mut();
            if manager.admit_assistant(timer::seconds()).is_ok()
                && let Ok(principal) = manager.prepare_action(AppId::Assistant)
            {
                engine.principal = principal;
            }
        }
        let available = self.available(runtime, shell, preferences);
        if !available {
            let active = self.engine.as_ref().is_some_and(|engine| {
                matches!(
                    engine.orchestrator.state(),
                    a::State::Running | a::State::Review | a::State::Context
                )
            });
            if active {
                self.cancel();
            }
            if self.projection.available {
                self.changed = true;
            }
            self.projection.available = false;
            self.sync();
            return;
        }
        if !self.projection.available {
            self.projection.available = true;
            self.changed = true;
            self.sync();
        }
        let Some(engine) = self.engine.as_mut() else {
            return;
        };
        let Some(current) = self.current else {
            return;
        };
        let Some(mut current_scope) = engine.scope else {
            return;
        };
        if current_scope.epoch != epoch()
            || runtime.assistant_session_generation().ok() != Some(current_scope.session)
        {
            self.cancel();
            return;
        }
        // The selected project may change only through an exact fresh context
        // receipt. Manual edits invalidate an older pending proposal.
        if let Some(project) = current_scope.project
            && projects.assistant_project().is_none_or(|(_, selected)| {
                selected.id != project.project || selected.revision != project.revision
            })
            && engine.orchestrator.state() != a::State::Context
            && engine.broker.changed_scope().is_none()
        {
            let _ = engine.orchestrator.cancel(
                engine.inference.as_mut(),
                &mut engine.broker,
                a::Error::Stale,
                timer::milliseconds(),
            );
        }
        let environment = admission::Environment {
            budget: scheduler::assistant_budget(),
            consent: admission::Consent {
                enabled: available,
                microphone: false,
            },
            unlocked: true,
            security_epoch: epoch(),
            now_ms: timer::milliseconds(),
        };
        if let Err(error) = engine.orchestrator.advance(
            engine.inference.as_mut(),
            &mut engine.broker,
            current_scope,
            environment,
        ) {
            self.projection.error = Some(public(error));
        }
        engine.broker.execute(broker::Host {
            runtime,
            shell,
            projects,
            tasks,
            port,
            principal: engine.principal,
            request: current,
            source: intent::SourceContextScoped {
                source: self.source,
                epoch: current_scope.epoch,
                session: current_scope.session,
                context_revision: current_scope.context_revision,
            },
            scope: current_scope,
        });
        while let Some(event) = engine.orchestrator.take_event() {
            match event {
                a::Event::Intention { stamp, kind, label } => {
                    if self.projection.rows.iter().all(Option::is_some) {
                        self.projection.rows.rotate_left(1);
                        self.projection.rows[intent::PROGRESS_ROWS - 1] = None;
                    }
                    if let Some(row) = self.projection.rows.iter_mut().find(|row| row.is_none()) {
                        *row = Some(intent::Row {
                            step: stamp.step().get(),
                            tool: tool(kind),
                            label: intent::Text::new(label.as_str()).unwrap_or_default(),
                            receipt: None,
                        });
                    }
                    self.changed = true;
                }
                a::Event::Receipt { stamp, outcome, .. } => {
                    if let Some(row) = self
                        .projection
                        .rows
                        .iter_mut()
                        .flatten()
                        .find(|row| row.step == stamp.step().get())
                    {
                        row.receipt = Some(receipt(outcome));
                    }
                    self.changed = true;
                }
                a::Event::ContextRequired {
                    scope: new_scope, ..
                } => {
                    if let Some(reference) = new_scope.project {
                        let source = intent::Source::Studio {
                            project: reference.project,
                            revision: reference.revision,
                        };
                        match context(new_scope, projects, source).and_then(|context| {
                            engine.orchestrator.refresh_context(context).map_err(map)
                        }) {
                            Ok(()) => {
                                engine.scope = Some(new_scope);
                                current_scope = new_scope;
                                self.source = source;
                                self.context_revision = new_scope.context_revision;
                            }
                            Err(_) => {
                                let _ = engine.orchestrator.cancel(
                                    engine.inference.as_mut(),
                                    &mut engine.broker,
                                    a::Error::Stale,
                                    timer::milliseconds(),
                                );
                            }
                        }
                    }
                    self.changed = true;
                }
                a::Event::Started { .. }
                | a::Event::Task { .. }
                | a::Event::Review { .. }
                | a::Event::Finished { .. } => self.changed = true,
            }
        }
        // current_scope intentionally follows only a verified committed receipt.
        let _ = current_scope;
        self.sync();
    }
    fn sync(&mut self) {
        let Some(engine) = self.engine.as_ref() else {
            return;
        };
        let stats = engine.orchestrator.statistics();
        self.projection.task_count = stats.tasks;
        self.projection.generations = stats.generations;
        self.projection.tools = stats.tools;
        self.projection.run = engine.orchestrator.run().get();
        self.projection.source = self.source;
        self.projection.completed = (0..stats.tasks)
            .filter(|id| {
                engine
                    .orchestrator
                    .task_state(a::TaskId::new(*id).expect("bounded task"))
                    .is_some_and(|state| state == a::TaskState::Complete)
            })
            .count() as u8;
        self.projection.phase = match engine.orchestrator.state() {
            a::State::Idle => {
                if self.projection.available {
                    intent::Phase::Input
                } else {
                    intent::Phase::Unavailable
                }
            }
            a::State::Running => intent::Phase::Working,
            a::State::Review => intent::Phase::Review,
            a::State::Context => intent::Phase::AwaitingContext,
            a::State::Cancelling => intent::Phase::Cancelling,
            a::State::Complete => intent::Phase::Complete,
            a::State::Failed => intent::Phase::Failed,
            a::State::Cancelled => intent::Phase::Closed,
        };
        if !self.projection.available
            && engine.orchestrator.state() != a::State::Cancelling
            && self
                .current
                .is_none_or(|request| request.command != intent::Command::Cancel)
        {
            self.projection.phase = intent::Phase::Unavailable;
        }
        if self.input && engine.orchestrator.state() != a::State::Cancelling {
            self.projection.phase = if self.projection.available {
                intent::Phase::Input
            } else {
                intent::Phase::Unavailable
            };
            self.projection.run = 0;
        } else if engine.orchestrator.state() == a::State::Running
            && engine
                .orchestrator
                .resume_at_ms()
                .is_some_and(|at| timer::milliseconds() < at)
        {
            self.projection.phase = intent::Phase::SuspendedBudget;
        }
        if let Some((id, call)) = engine.orchestrator.pending_review() {
            let description = a::review::describe(&call.tool);
            self.projection.answer =
                intent::Text::new(description.text.as_str()).unwrap_or_default();
            self.projection.review = Some(intent::Review {
                run: id.stamp().run().get(),
                step: id.stamp().step().get(),
                tool: tool(call.tool.kind()),
                label: intent::Text::new(call.intention.as_str()).unwrap_or_default(),
                complete: description.complete,
            });
        } else {
            self.projection.review = None;
            if let Some(answer) = engine.orchestrator.answer() {
                self.projection.answer = intent::Text::new(answer).unwrap_or_default();
            } else {
                self.projection.answer.clear();
            }
        }
    }
    fn bump(&mut self) {
        if let Some(next) = self.projection.revision.checked_add(1) {
            self.projection.revision = next;
        } else {
            self.projection.clear();
            self.projection.error = Some(gen_system::Error::Capacity);
        }
        self.changed = false;
    }
    pub fn changed(&mut self) -> Option<intent::Projection> {
        if !self.changed {
            return None;
        }
        self.bump();
        Some(self.projection.clone())
    }
    pub fn fatal(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.broker.fatal() || engine.orchestrator.faulted())
    }
    pub fn delay_us(&self) -> Option<u64> {
        let engine = self.engine.as_ref()?;
        engine
            .orchestrator
            .next_deadline_ms(engine.inference.as_ref(), &engine.broker)
            .map(|at| {
                at.saturating_sub(timer::milliseconds())
                    .saturating_mul(1000)
            })
    }
}
fn scope(
    runtime: &mut Runtime,
    projects: &crate::projects::Projects,
    source: intent::Source,
    revision: u64,
) -> Result<a::Scope, AppError> {
    let project = if let intent::Source::Studio { project, revision } = source {
        Some(
            runtime
                .projects()?
                .into_iter()
                .find(|p| p.id == project && p.revision == revision)
                .map(|p| gen_app_contract::authoring::ports::ProjectRevision {
                    project: p.id,
                    revision: p.revision,
                    source_digest: p.digest,
                })
                .ok_or(AppError::StaleInstance)?,
        )
    } else {
        None
    };
    if let Some(reference) = project
        && projects.assistant_project().is_none_or(|(_, project)| {
            project.id != reference.project || project.revision != reference.revision
        })
    {
        return Err(AppError::StaleInstance);
    }
    Ok(a::Scope {
        epoch: epoch(),
        session: runtime.assistant_session_generation()?,
        context_revision: revision,
        project,
    })
}
fn context(
    scope: a::Scope,
    projects: &crate::projects::Projects,
    source: intent::Source,
) -> Result<Context, AppError> {
    let mut context = Context::new(scope).map_err(map)?;
    context.push(Fact{domain:a::Domain::Os,origin:Origin::PublicMetadata,key:a::Words::new("system").map_err(map)?,value:a::Words::new("OGEN local. Navigation Home, Applications, Supervision, Settings, Communication. Contrôles OS énergie et autorisations radio. Aucun microphone ni réseau modèle.").map_err(map)?}).map_err(map)?;
    if let intent::Source::Studio { project, revision } = source {
        let (_, selected) = projects.assistant_project().ok_or(AppError::NotFound)?;
        if selected.id != project || selected.revision != revision {
            return Err(AppError::StaleInstance);
        }
        context
            .push(Fact {
                domain: a::Domain::Studio,
                origin: Origin::UserSelected,
                key: a::Words::new("selected-project").map_err(map)?,
                value: a::Words::new(selected.name.as_str()).map_err(map)?,
            })
            .map_err(map)?;
    }
    Ok(context)
}
fn map(error: a::Error) -> AppError {
    match error {
        a::Error::Capacity => AppError::Capacity,
        a::Error::Busy => AppError::Busy,
        a::Error::Unavailable => AppError::Unsupported,
        a::Error::Invalid => AppError::Invalid,
        a::Error::Stale => AppError::StaleInstance,
        _ => AppError::Denied,
    }
}
fn public(error: a::Error) -> gen_system::Error {
    super::public_error(map(error))
}
fn tool(kind: ToolKind) -> intent::Tool {
    match kind {
        ToolKind::OsInspect => intent::Tool::OsInspect,
        ToolKind::OsNavigate => intent::Tool::OsNavigate,
        ToolKind::OsControl => intent::Tool::OsControl,
        ToolKind::OsAction => intent::Tool::OsAction,
        ToolKind::StudioInspect => intent::Tool::StudioInspect,
        ToolKind::StudioValidate => intent::Tool::StudioValidate,
        ToolKind::StudioNavigate => intent::Tool::StudioNavigate,
        ToolKind::StudioPatch => intent::Tool::StudioPatch,
        ToolKind::StudioAuthoring => intent::Tool::StudioAuthoring,
    }
}
fn receipt(outcome: a::Outcome) -> intent::Receipt {
    match outcome {
        a::Outcome::Read => intent::Receipt::Read,
        a::Outcome::Navigated => intent::Receipt::Navigated,
        a::Outcome::Committed => intent::Receipt::Committed,
        a::Outcome::Indeterminate => intent::Receipt::Indeterminate,
        a::Outcome::Failed(a::Error::Cancelled) => intent::Receipt::Cancelled,
        a::Outcome::Failed(a::Error::Denied) => intent::Receipt::Denied,
        a::Outcome::Failed(_) => intent::Receipt::Failed,
    }
}
