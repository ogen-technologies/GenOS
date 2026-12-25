use crate::{
    context::Context,
    output::{Response, TaskSpec},
    ports::*,
    tools::{Call, Permit, ToolKind, ToolRequest},
    *,
};
use alloc::{collections::VecDeque, vec, vec::Vec};
use gen_system::assistant::{self as admission, Controller, Operation, Runner, Step, WorkLease};
use zeroize::Zeroize;

struct Task {
    id: TaskId,
    role: Role,
    parent: Option<TaskId>,
    depth: u8,
    dependencies: u16,
    state: TaskState,
    goal: Words<512>,
    result: Words<512>,
    purpose: Purpose,
    committed: bool,
}
struct GenerationWork {
    task: TaskId,
    stamp: Stamp,
    ticket: Option<admission::Ticket>,
    id: Option<InferenceId>,
    expires: u64,
}
struct ToolWork {
    stamp: Stamp,
    id: Option<ToolId>,
    review: bool,
    approved: Option<bool>,
}
struct Batch {
    task: TaskId,
    calls: Vec<Call>,
    cursor: usize,
    work: Option<ToolWork>,
}
struct Retiring {
    inference: Option<InferenceId>,
    tool: Option<ToolId>,
    error: Error,
    deadline: u64,
    receipt: Option<(Stamp, ToolKind, Outcome)>,
    failed_task: Option<TaskId>,
    tool_binding: Option<(Stamp, ToolKind)>,
}
/// Owns only bounded prompts, plans and metadata. It contains neither a model
/// nor a device. The backend is borrowed for one service quantum at a time.
pub struct Orchestrator {
    model: Model,
    controller: Controller,
    state: State,
    scope: Option<Scope>,
    domain: Domain,
    serial: u64,
    run: RunId,
    step: u64,
    last_time: Option<u64>,
    deadline: u64,
    generations: u8,
    tools: u8,
    tasks: Vec<Task>,
    context: Option<Context>,
    generation: Option<GenerationWork>,
    batch: Option<Batch>,
    prepared: Option<(TaskId, Response)>,
    dependencies: Vec<Dependency>,
    output: Vec<u8>,
    events: VecDeque<Event>,
    retiring: Option<Retiring>,
    expected_context: Option<Scope>,
    error: Option<Error>,
}
impl Default for Orchestrator {
    fn default() -> Self {
        Self::new(Model::Qwen35TwoBillionQ4Km)
    }
}
impl Orchestrator {
    pub fn new(model: Model) -> Self {
        Self {
            model,
            controller: Controller::default(),
            state: State::Idle,
            scope: None,
            domain: Domain::Both,
            serial: 0,
            run: RunId(0),
            step: 0,
            last_time: None,
            deadline: 0,
            generations: 0,
            tools: 0,
            tasks: Vec::with_capacity(TASKS),
            context: None,
            generation: None,
            batch: None,
            prepared: None,
            dependencies: Vec::with_capacity(TASKS),
            output: vec![0; OUTPUT_BYTES],
            events: VecDeque::with_capacity(EVENTS),
            retiring: None,
            expected_context: None,
            error: None,
        }
    }
    /// Trusted explicit user request. Creating a plan never announces a ready
    /// inference provider and performs no I/O, capture or model loading.
    pub fn begin(
        &mut self,
        context: Context,
        domain: Domain,
        goal: &str,
        now_ms: u64,
    ) -> Result<RunId> {
        self.begin_with_purpose(context, domain, goal, Purpose::Question, now_ms)
    }
    pub fn begin_with_purpose(
        &mut self,
        context: Context,
        domain: Domain,
        goal: &str,
        purpose: Purpose,
        now_ms: u64,
    ) -> Result<RunId> {
        if matches!(
            self.state,
            State::Running | State::Review | State::Context | State::Cancelling
        ) {
            return Err(Error::Busy);
        }
        if self.controller.faulted() {
            return Err(Error::Isolation);
        }
        self.clock(now_ms)?;
        let goal = Words::new(goal)?;
        if goal.is_empty() {
            return Err(Error::Invalid);
        }
        let serial = self.serial.checked_add(1).ok_or(Error::Capacity)?;
        let deadline = now_ms.checked_add(RUN_TIMEOUT_MS).ok_or(Error::Capacity)?;
        self.erase();
        self.events.clear();
        self.error = None;
        self.serial = serial;
        self.run = RunId(serial);
        self.scope = Some(context.scope());
        self.context = Some(context);
        self.domain = domain;
        self.deadline = deadline;
        self.generations = 0;
        self.tools = 0;
        self.expected_context = None;
        self.state = State::Running;
        self.tasks.push(Task {
            id: TaskId(0),
            role: Role::Router,
            parent: None,
            depth: 1,
            dependencies: 0,
            state: TaskState::Queued,
            goal,
            result: Words::default(),
            purpose,
            committed: false,
        });
        self.emit(Event::Started { run: self.run });
        self.task_event(TaskId(0));
        Ok(self.run)
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub const fn run(&self) -> RunId {
        self.run
    }
    pub const fn faulted(&self) -> bool {
        self.controller.faulted()
    }
    pub fn resume_at_ms(&self) -> Option<u64> {
        self.controller.resume_at_ms()
    }
    pub const fn error(&self) -> Option<Error> {
        self.error
    }
    pub const fn scope(&self) -> Option<Scope> {
        self.scope
    }
    pub fn statistics(&self) -> Statistics {
        Statistics {
            tasks: self.tasks.len() as u8,
            generations: self.generations,
            tools: self.tools,
            awaiting_review: self.state == State::Review,
        }
    }
    pub fn take_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    pub fn answer(&self) -> Option<&str> {
        (self.state == State::Complete).then(|| self.tasks[0].result.as_str())
    }
    pub fn task_state(&self, id: TaskId) -> Option<TaskState> {
        self.tasks.get(id.index()).map(|t| t.state)
    }
    pub fn pending_review(&self) -> Option<(ReviewId, &Call)> {
        let batch = self.batch.as_ref()?;
        let work = batch.work.as_ref()?;
        (work.review && work.approved.is_none())
            .then(|| (ReviewId(work.stamp), &batch.calls[batch.cursor]))
    }
    /// Trusted UI path only. No model output is decoded into this decision.
    /// Exact project/context/epoch and opaque step must still be current.
    pub fn confirm(&mut self, id: ReviewId, scope: Scope, approve: bool) -> Result<()> {
        if self.state != State::Review || self.scope != Some(scope) {
            return Err(Error::Stale);
        }
        if approve
            && self
                .pending_review()
                .is_some_and(|(_, call)| !crate::review::describe(&call.tool).complete)
        {
            return Err(Error::Capacity);
        }
        let work = self
            .batch
            .as_mut()
            .and_then(|b| b.work.as_mut())
            .ok_or(Error::Stale)?;
        if work.stamp != id.0
            || work.stamp.scope != scope
            || !work.review
            || work.approved.is_some()
        {
            return Err(Error::Stale);
        }
        work.approved = Some(approve);
        self.state = State::Running;
        Ok(())
    }
    /// A committed edit invalidates old prompts and proposed commands. Resume
    /// only after the host explicitly supplies the exact fresh authorized view.
    pub fn refresh_context(&mut self, context: Context) -> Result<()> {
        if self.state != State::Context || self.expected_context != Some(context.scope()) {
            return Err(Error::Stale);
        }
        self.scope = Some(context.scope());
        self.context = Some(context);
        self.expected_context = None;
        self.state = State::Running;
        Ok(())
    }
    /// At most one real inference quantum or one broker transition per call.
    /// Pending/Review/Context never manufacture a polling timer at rest.
    pub fn advance<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        current: Scope,
        environment: admission::Environment,
    ) -> Result<Advance> {
        match self.progress(inference, broker, current, environment) {
            Err(error) if self.state != State::Cancelling => {
                self.cancel(inference, broker, error, environment.now_ms)
            }
            result => result,
        }
    }
    fn progress<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        current: Scope,
        environment: admission::Environment,
    ) -> Result<Advance> {
        if self.state == State::Cancelling {
            return self.retire(inference, broker, environment.now_ms);
        }
        if !matches!(self.state, State::Running | State::Review | State::Context) {
            return Ok(Advance::Finished);
        }
        let reason = if self.clock(environment.now_ms).is_err() {
            Some(Error::Clock)
        } else if (self.scope != Some(current)
            && !(self.state == State::Context && self.expected_context == Some(current)))
            || environment.security_epoch != current.epoch
        {
            Some(Error::Stale)
        } else if !environment.unlocked || !environment.consent.enabled {
            Some(Error::Denied)
        } else if environment.now_ms >= self.deadline {
            Some(Error::Timeout)
        } else {
            None
        };
        if let Some(reason) = reason {
            return self.cancel(inference, broker, reason, environment.now_ms);
        }
        if self.state == State::Context {
            return Ok(Advance::Waiting);
        }
        if self.events.len() + 4 > EVENTS {
            return Ok(Advance::Backpressure);
        }
        if self.state == State::Review {
            return Ok(Advance::Waiting);
        }
        if let Some((task, response)) = self.prepared.take() {
            let required = match &response {
                Response::Delegate(tasks) => tasks.len() + 2,
                _ => 3,
            };
            if self.events.len() + required > EVENTS {
                self.prepared = Some((task, response));
                return Ok(Advance::Backpressure);
            }
            return match self.apply_response(task, response) {
                Ok(()) => Ok(Advance::Progress),
                Err(e) => self.cancel(inference, broker, e, environment.now_ms),
            };
        }
        if self.batch.is_some() {
            return self.advance_tool(inference, broker, environment.now_ms);
        }
        if self.generation.is_some() {
            return self.advance_generation(inference, broker, environment);
        }
        let task = self.tasks.iter().position(|t| {
            t.state == TaskState::Queued && self.dependencies_complete(t.dependencies)
        });
        if let Some(index) = task {
            if usize::from(self.generations) == GENERATIONS {
                return self.cancel(inference, broker, Error::Capacity, environment.now_ms);
            }
            if inference.loaded_model() != Some(self.model)
                || inference.requirements().memory_bytes < self.model.estimated_file_bytes()
                || !inference.requirements().fits(environment.budget)
                || inference.isolation() != environment.budget.isolation
            {
                return self.cancel(inference, broker, Error::Unavailable, environment.now_ms);
            }
            self.generations += 1;
            self.build_dependencies(index);
            let stamp = self.stamp(self.tasks[index].id)?;
            self.generation = Some(GenerationWork {
                task: self.tasks[index].id,
                stamp,
                ticket: None,
                id: None,
                expires: environment
                    .now_ms
                    .saturating_add(GENERATION_TIMEOUT_MS)
                    .min(self.deadline),
            });
            self.tasks[index].state = TaskState::Generating;
            self.task_event(TaskId(index as u8));
            return self.advance_generation(inference, broker, environment);
        }
        self.cancel(inference, broker, Error::Invalid, environment.now_ms)
    }
    fn advance_generation<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        environment: admission::Environment,
    ) -> Result<Advance> {
        let work = self.generation.as_ref().ok_or(Error::Invalid)?;
        if environment.now_ms >= work.expires {
            return self.cancel(inference, broker, Error::Timeout, environment.now_ms);
        }
        if inference.loaded_model() != Some(self.model) {
            return self.cancel(inference, broker, Error::Unavailable, environment.now_ms);
        }
        if self
            .controller
            .resume_at_ms()
            .is_some_and(|at| environment.now_ms < at)
        {
            return Ok(Advance::Waiting);
        }
        let task = &self.tasks[work.task.index()];
        let generation = Generation {
            policy: crate::context::SYSTEM_POLICY,
            stamp: work.stamp,
            model: self.model,
            role: task.role,
            domain: self.domain,
            purpose: task.purpose,
            may_finish: task.purpose == Purpose::Question || task.committed,
            goal: task.goal.as_str(),
            context: self
                .context
                .as_ref()
                .ok_or(Error::Stale)?
                .view(task.role, self.domain),
            dependencies: &self.dependencies,
            next_task: self.tasks.len() as u8,
            generations_remaining: (GENERATIONS - usize::from(self.generations)) as u8,
            tools_remaining: (TOOLS - usize::from(self.tools)) as u8,
        };
        let work = self.generation.as_mut().ok_or(Error::Invalid)?;
        let mut runner = InferenceStep {
            inference,
            generation: &generation,
            id: &mut work.id,
            output: &mut self.output,
        };
        if let Some(ticket) = work.ticket {
            match self
                .controller
                .poll_runner(&mut runner, ticket, environment)
            {
                Ok(Some(bytes)) => {
                    self.controller.finish_review(ticket);
                    let task = work.task;
                    let scope = work.stamp.scope;
                    let response = output::parse(&self.output[..bytes], scope);
                    self.output.as_mut_slice().zeroize();
                    self.generation = None;
                    self.dependencies.clear();
                    match response {
                        Ok(response) => {
                            self.prepared = Some((task, response));
                            Ok(Advance::Progress)
                        }
                        Err(e) => self.cancel(inference, broker, e, environment.now_ms),
                    }
                }
                Ok(None) | Err(gen_system::Error::Busy) => Ok(Advance::Waiting),
                Err(error) => {
                    let error = if self.controller.faulted() {
                        Error::Isolation
                    } else {
                        from_system(error)
                    };
                    self.cancel(inference, broker, error, environment.now_ms)
                }
            }
        } else {
            match self.controller.begin_runner(
                &mut runner,
                environment,
                work.expires - environment.now_ms,
            ) {
                Ok(ticket) => {
                    work.ticket = Some(ticket);
                    Ok(Advance::Progress)
                }
                Err(gen_system::Error::Busy) if self.controller.resume_at_ms().is_some() => {
                    Ok(Advance::Waiting)
                }
                Err(error) => {
                    let error = if self.controller.faulted() {
                        Error::Isolation
                    } else {
                        from_system(error)
                    };
                    self.cancel(inference, broker, error, environment.now_ms)
                }
            }
        }
    }
    fn apply_response(&mut self, task: TaskId, response: Response) -> Result<()> {
        match response {
            Response::Done(message) => {
                if self.tasks[task.index()].purpose == Purpose::Change
                    && !self.tasks[task.index()].committed
                {
                    return Err(Error::Denied);
                }
                self.tasks[task.index()].result = *message;
                self.tasks[task.index()].state = TaskState::Complete;
                self.task_event(task);
                for i in 0..self.tasks.len() {
                    if self.tasks[i].state == TaskState::Children
                        && self.children_complete(TaskId(i as u8))
                    {
                        self.tasks[i].state = TaskState::Queued;
                        // Only one ancestor can become ready at this point;
                        // all higher ancestors still await that queued task.
                        self.task_event(TaskId(i as u8));
                    }
                }
                if task == TaskId(0) {
                    self.state = State::Complete;
                    self.context = None;
                    self.dependencies.clear();
                    for task in &mut self.tasks {
                        task.goal.clear();
                        if task.id != TaskId(0) {
                            task.result.clear();
                        }
                    }
                    self.emit(Event::Finished {
                        run: self.run,
                        state: self.state,
                        error: None,
                    });
                }
            }
            Response::Delegate(tasks) => self.delegate(task, tasks)?,
            Response::Tools(calls) => {
                let role = self.tasks[task.index()].role;
                if usize::from(self.tools) + calls.len() > TOOLS {
                    return Err(Error::Capacity);
                }
                if calls
                    .iter()
                    .any(|c| !self.domain.allows(c.tool.kind()) || !c.tool.kind().allowed(role))
                {
                    return Err(Error::Denied);
                }
                for call in &calls {
                    call.tool.validate_scope(self.scope.ok_or(Error::Stale)?)?;
                }
                self.tools += calls.len() as u8;
                self.tasks[task.index()].state = TaskState::Tools;
                self.task_event(task);
                self.batch = Some(Batch {
                    task,
                    calls,
                    cursor: 0,
                    work: None,
                });
            }
        }
        Ok(())
    }
    fn delegate(&mut self, parent: TaskId, tasks: Vec<TaskSpec>) -> Result<()> {
        let first = self.tasks.len();
        let count = first.checked_add(tasks.len()).ok_or(Error::Capacity)?;
        if count > TASKS || self.tasks[parent.index()].depth as usize >= DEPTH {
            return Err(Error::Capacity);
        }
        let role = self.tasks[parent.index()].role;
        let inherited_purpose = self.tasks[parent.index()].purpose;
        let mut graph = [0u16; TASKS];
        for task in &self.tasks {
            graph[task.id.index()] = task.dependencies;
        }
        // Waiting parents are dependency vertices too, so a child cannot hide
        // a cycle by depending on its parent or any ancestor.
        for task in &self.tasks {
            if let Some(owner) = task.parent {
                graph[owner.index()] |= 1u16 << task.id.index();
            }
        }
        for (i, task) in tasks.iter().enumerate() {
            if task.id.index() != first + i
                || !role.delegates(task.role)
                || !self.domain.role(task.role)
            {
                return Err(Error::Denied);
            }
            if task.role == Role::Reviewer && task.purpose == Some(Purpose::Change) {
                return Err(Error::Denied);
            }
            graph[parent.index()] |= 1u16 << task.id.index();
            for dependency in &task.after {
                if dependency.index() >= count || *dependency == task.id {
                    return Err(Error::Invalid);
                }
                graph[task.id.index()] |= 1u16 << dependency.index();
            }
        }
        validate_graph(&graph, count)?;
        let depth = self.tasks[parent.index()].depth + 1;
        self.tasks[parent.index()].state = TaskState::Children;
        self.task_event(parent);
        for task in tasks {
            let dependencies = task
                .after
                .iter()
                .fold(0, |mask, id| mask | (1u16 << id.index()));
            self.tasks.push(Task {
                id: task.id,
                role: task.role,
                parent: Some(parent),
                depth,
                dependencies,
                state: TaskState::Queued,
                goal: task.goal,
                result: Words::default(),
                purpose: task.purpose.unwrap_or(if task.role == Role::Reviewer {
                    Purpose::Question
                } else {
                    inherited_purpose
                }),
                committed: false,
            });
            self.task_event(task.id);
        }
        Ok(())
    }
    fn advance_tool<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        now: u64,
    ) -> Result<Advance> {
        if self.batch.as_ref().is_some_and(|b| b.work.is_none()) {
            let task = self.batch.as_ref().ok_or(Error::Invalid)?.task;
            let stamp = self.stamp(task)?;
            let batch = self.batch.as_mut().ok_or(Error::Invalid)?;
            let call = &batch.calls[batch.cursor];
            call.tool.validate_scope(stamp.scope)?;
            let kind = call.tool.kind();
            let label = call.intention.clone();
            let review = kind.mutation();
            batch.work = Some(ToolWork {
                stamp,
                id: None,
                review,
                approved: None,
            });
            self.emit(Event::Intention { stamp, kind, label });
            if review {
                self.state = State::Review;
                self.tasks[task.index()].state = TaskState::Review;
                self.task_event(task);
                self.emit(Event::Review {
                    id: ReviewId(stamp),
                    kind,
                });
                return Ok(Advance::Progress);
            }
        }
        let batch = self.batch.as_mut().ok_or(Error::Invalid)?;
        let work = batch.work.as_mut().ok_or(Error::Invalid)?;
        if work.approved == Some(false) {
            return self.cancel(inference, broker, Error::Denied, now);
        }
        if work.review && work.approved != Some(true) {
            return Ok(Advance::Waiting);
        }
        let call = &batch.calls[batch.cursor];
        let kind = call.tool.kind();
        if let Some(id) = work.id {
            match broker.poll(id) {
                Ok(ToolPoll::Pending) => Ok(Advance::Waiting),
                Ok(ToolPoll::Complete(receipt)) => {
                    if receipt.stamp != work.stamp {
                        return self.cancel(inference, broker, Error::Stale, now);
                    }
                    if !valid_outcome(kind, receipt.outcome) {
                        return self.cancel(inference, broker, Error::Invalid, now);
                    }
                    let stamp = work.stamp;
                    let task = batch.task;
                    batch.work = None;
                    self.emit(Event::Receipt {
                        stamp,
                        kind,
                        outcome: receipt.outcome,
                    });
                    if kind.mutation() && receipt.outcome == Outcome::Committed {
                        let mut owner = Some(task);
                        for _ in 0..DEPTH {
                            let Some(id) = owner else {
                                break;
                            };
                            self.tasks[id.index()].committed = true;
                            owner = self.tasks[id.index()].parent;
                        }
                    }
                    match receipt.outcome {
                        Outcome::Failed(error) => {
                            return self.cancel(inference, broker, error, now);
                        }
                        Outcome::Indeterminate => {
                            return self.cancel(inference, broker, Error::Indeterminate, now);
                        }
                        _ => {}
                    }
                    self.tasks[task.index()].result = Words::new(receipt.summary.as_str())?;
                    if let Some(changed) = receipt.changed {
                        self.validate_change(stamp.scope, changed, kind)?;
                        self.context = None;
                        self.batch = None;
                        self.dependencies.clear();
                        self.tasks[task.index()].state = TaskState::Queued;
                        self.expected_context = Some(changed);
                        self.state = State::Context;
                        self.emit(Event::ContextRequired {
                            run: self.run,
                            scope: changed,
                        });
                    } else {
                        if kind == ToolKind::StudioPatch {
                            return self.cancel(inference, broker, Error::Stale, now);
                        }
                        let batch = self.batch.as_mut().ok_or(Error::Invalid)?;
                        batch.cursor += 1;
                        if batch.cursor == batch.calls.len() {
                            self.batch = None;
                            self.tasks[task.index()].state = TaskState::Queued;
                            self.task_event(task);
                        }
                    }
                    Ok(Advance::Progress)
                }
                Err(e) => self.cancel(inference, broker, e, now),
            }
        } else {
            let request = ToolRequest {
                stamp: work.stamp,
                call,
            };
            let permit = Permit::issue(work.stamp, work.review);
            match broker.submit(request, permit) {
                Ok(id) if id.0 != 0 => {
                    work.id = Some(id);
                    Ok(Advance::Progress)
                }
                Ok(_) => self.cancel(inference, broker, Error::Invalid, now),
                Err(e) => self.cancel(inference, broker, e, now),
            }
        }
    }
    fn validate_change(&self, old: Scope, new: Scope, kind: ToolKind) -> Result<()> {
        new.validate()?;
        if new.epoch != old.epoch
            || new.session != old.session
            || new.context_revision <= old.context_revision
        {
            return Err(Error::Stale);
        }
        if kind == ToolKind::StudioPatch {
            let (a, b) = (
                old.project.ok_or(Error::Stale)?,
                new.project.ok_or(Error::Stale)?,
            );
            if a.project != b.project
                || a.revision.checked_add(1) != Some(b.revision)
                || a.source_digest == b.source_digest
            {
                return Err(Error::Stale);
            }
        } else if new.project != old.project {
            return Err(Error::Stale);
        }
        Ok(())
    }
    /// Stop/retire on the service owner. No stale result or uncertainty causes a
    /// retry. Cancellation keeps CPU debt and waits for real quiescence.
    pub fn cancel<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        error: Error,
        now: u64,
    ) -> Result<Advance> {
        if self.state == State::Cancelling {
            return self.retire(inference, broker, now);
        }
        let inference_id = self.generation.as_ref().and_then(|g| g.id);
        let failed_task = self
            .generation
            .as_ref()
            .map(|g| g.task)
            .or_else(|| self.batch.as_ref().map(|b| b.task))
            .or_else(|| self.prepared.as_ref().map(|(task, _)| *task));
        let tool_binding = self.batch.as_ref().and_then(|batch| {
            batch
                .work
                .as_ref()
                .map(|work| (work.stamp, batch.calls[batch.cursor].tool.kind()))
        });
        let receipt = self
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Receipt {
                    stamp,
                    kind,
                    outcome: Outcome::Indeterminate,
                } if error == Error::Indeterminate => Some((*stamp, *kind, Outcome::Indeterminate)),
                Event::Receipt {
                    stamp,
                    kind,
                    outcome: Outcome::Failed(reason),
                } if *reason == error => Some((*stamp, *kind, Outcome::Failed(*reason))),
                _ => None,
            })
            .or_else(|| {
                (error == Error::Indeterminate)
                    .then_some(tool_binding)
                    .flatten()
                    .map(|(stamp, kind)| (stamp, kind, Outcome::Indeterminate))
            });
        let tool_id = self
            .batch
            .as_ref()
            .and_then(|b| b.work.as_ref())
            .and_then(|w| w.id);
        self.erase();
        self.events.clear();
        self.state = State::Cancelling;
        self.error = Some(error);
        let mut pending = Retiring {
            inference: None,
            tool: None,
            error,
            deadline: now.saturating_add(CANCEL_TIMEOUT_MS),
            receipt,
            failed_task,
            tool_binding,
        };
        if let Some(id) = inference_id {
            match inference.cancel(id) {
                Ok(Cancellation::Complete) => {}
                Ok(Cancellation::Pending) => pending.inference = Some(id),
                Ok(Cancellation::Indeterminate) | Err(_) => {
                    pending.inference = Some(id);
                    pending.error = Error::Isolation;
                }
            }
        }
        if let Some(id) = tool_id {
            match broker.cancel(id) {
                Ok(Cancellation::Complete) => {}
                Ok(Cancellation::Pending) => pending.tool = Some(id),
                Ok(Cancellation::Indeterminate) | Err(_) => {
                    pending.error = Error::Indeterminate;
                    pending.receipt =
                        tool_binding.map(|(stamp, kind)| (stamp, kind, Outcome::Indeterminate));
                }
            }
        }
        self.retiring = Some(pending);
        self.retire(inference, broker, now)
    }
    fn retire<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &mut self,
        inference: &mut I,
        broker: &mut B,
        now: u64,
    ) -> Result<Advance> {
        let pending = self.retiring.as_mut().ok_or(Error::Invalid)?;
        if let Some(id) = pending.inference {
            match inference.poll_cancel(id) {
                Ok(Cancellation::Complete) => pending.inference = None,
                Ok(Cancellation::Pending) => {}
                _ => pending.error = Error::Isolation,
            }
        }
        if let Some(id) = pending.tool {
            match broker.poll_cancel(id) {
                Ok(Cancellation::Complete) => pending.tool = None,
                Ok(Cancellation::Pending) => {}
                _ => {
                    pending.tool = None;
                    pending.error = Error::Indeterminate;
                    pending.receipt = pending
                        .tool_binding
                        .map(|(stamp, kind)| (stamp, kind, Outcome::Indeterminate));
                }
            }
        }
        if pending.inference.is_some() || pending.tool.is_some() {
            if now >= pending.deadline {
                self.error = Some(Error::Isolation);
                return Err(Error::Isolation);
            }
            return Ok(Advance::Waiting);
        }
        // A retired adapter reports no remaining model job. This clears active
        // admission, not its metered CPU debt or permanent fault latch.
        let mut empty = RetiredStep { inference };
        self.controller.cancel_runner(&mut empty);
        let error = pending.error;
        let receipt = pending.receipt;
        let failed_task = pending.failed_task;
        self.retiring = None;
        self.error = Some(error);
        self.state = if error == Error::Cancelled {
            State::Cancelled
        } else {
            State::Failed
        };
        for index in 0..self.tasks.len() {
            if self.tasks[index].state != TaskState::Complete {
                self.tasks[index].state =
                    if failed_task == Some(self.tasks[index].id) && error != Error::Cancelled {
                        TaskState::Failed
                    } else {
                        TaskState::Cancelled
                    };
                self.task_event(TaskId(index as u8));
            }
        }
        if let Some((stamp, kind, outcome)) = receipt {
            self.emit(Event::Receipt {
                stamp,
                kind,
                outcome,
            });
        }
        self.emit(Event::Finished {
            run: self.run,
            state: self.state,
            error: Some(error),
        });
        Ok(Advance::Finished)
    }
    pub fn next_deadline_ms<I: Inference + ?Sized, B: ToolBroker + ?Sized>(
        &self,
        inference: &I,
        broker: &B,
    ) -> Option<u64> {
        match self.state {
            State::Cancelling => [
                self.retiring.as_ref().map(|r| r.deadline),
                inference.next_deadline_ms(),
                broker.next_deadline_ms(),
            ]
            .into_iter()
            .flatten()
            .min(),
            State::Running | State::Review | State::Context => {
                let actual = if self.generation.is_some() {
                    self.controller
                        .resume_at_ms()
                        .or_else(|| inference.next_deadline_ms())
                } else if self
                    .batch
                    .as_ref()
                    .is_some_and(|b| b.work.as_ref().is_some_and(|w| w.id.is_some()))
                {
                    broker.next_deadline_ms()
                } else {
                    None
                };
                [
                    Some(self.deadline),
                    self.generation.as_ref().map(|g| g.expires),
                    actual,
                    self.has_local_work().then_some(self.last_time.unwrap_or(0)),
                ]
                .into_iter()
                .flatten()
                .min()
            }
            _ => None,
        }
    }
    /// Only already-owned transitions are runnable here. Waiting on a model,
    /// a broker, user review, a refreshed context or a full event queue does
    /// not create an idle polling clock.
    pub fn has_local_work(&self) -> bool {
        if self.state != State::Running {
            return false;
        }
        let required = match self.prepared.as_ref().map(|(_, response)| response) {
            Some(Response::Delegate(tasks)) => tasks.len() + 2,
            _ => 4,
        };
        if self.events.len() + required > EVENTS {
            return false;
        }
        self.prepared.is_some()
            || self.batch.as_ref().is_some_and(|batch| {
                batch.work.as_ref().is_none_or(|work| {
                    work.id.is_none() && (!work.review || work.approved.is_some())
                })
            })
            || (self.generation.is_none()
                && self.batch.is_none()
                && self.tasks.iter().any(|task| {
                    task.state == TaskState::Queued && self.dependencies_complete(task.dependencies)
                }))
    }
    fn erase(&mut self) {
        self.context = None;
        self.generation = None;
        self.batch = None;
        self.prepared = None;
        self.dependencies.clear();
        self.output.as_mut_slice().zeroize();
        for task in &mut self.tasks {
            task.goal.clear();
            task.result.clear();
        }
        if !matches!(
            self.state,
            State::Running | State::Review | State::Context | State::Cancelling
        ) {
            self.tasks.clear();
        }
    }
    fn clock(&mut self, now: u64) -> Result<()> {
        if self.last_time.is_some_and(|old| now < old) {
            return Err(Error::Clock);
        }
        self.last_time = Some(now);
        Ok(())
    }
    fn stamp(&mut self, task: TaskId) -> Result<Stamp> {
        self.step = self.step.checked_add(1).ok_or(Error::Capacity)?;
        Ok(Stamp {
            run: self.run,
            task,
            step: StepId(self.step),
            scope: self.scope.ok_or(Error::Stale)?,
        })
    }
    fn emit(&mut self, event: Event) {
        assert!(self.events.len() < EVENTS, "bounded event admission");
        self.events.push_back(event);
    }
    fn task_event(&mut self, task: TaskId) {
        self.emit(Event::Task {
            run: self.run,
            task,
            state: self.tasks[task.index()].state,
        });
    }
    fn dependencies_complete(&self, mask: u16) -> bool {
        self.tasks
            .iter()
            .all(|t| mask & (1u16 << t.id.index()) == 0 || t.state == TaskState::Complete)
    }
    fn children_complete(&self, parent: TaskId) -> bool {
        self.tasks
            .iter()
            .filter(|t| t.parent == Some(parent))
            .all(|t| t.state == TaskState::Complete)
    }
    fn build_dependencies(&mut self, index: usize) {
        self.dependencies.clear();
        let task = &self.tasks[index];
        for candidate in &self.tasks {
            if task.dependencies & (1u16 << candidate.id.index()) != 0
                || candidate.parent == Some(task.id)
                || (candidate.id == task.id && !candidate.result.is_empty())
            {
                self.dependencies.push(Dependency {
                    task: candidate.id,
                    summary: candidate.result.clone(),
                });
            }
        }
    }
}
impl Drop for Orchestrator {
    fn drop(&mut self) {
        self.erase();
        self.events.clear();
    }
}

fn validate_graph(graph: &[u16; TASKS], count: usize) -> Result<()> {
    let (mut done, mut depth) = (0u16, [0u8; TASKS]);
    for _ in 0..count {
        let old = done;
        for i in 0..count {
            if done & (1u16 << i) == 0 && graph[i] & !done == 0 {
                let longest = (0..count)
                    .filter(|j| graph[i] & (1u16 << j) != 0)
                    .map(|j| depth[j])
                    .max()
                    .unwrap_or(0)
                    + 1;
                if usize::from(longest) > DEPTH {
                    return Err(Error::Capacity);
                }
                depth[i] = longest;
                done |= 1u16 << i;
            }
        }
        if done == old {
            return Err(Error::Invalid);
        }
        if done.count_ones() as usize == count {
            return Ok(());
        }
    }
    Err(Error::Invalid)
}
fn valid_outcome(kind: ToolKind, outcome: Outcome) -> bool {
    match outcome {
        Outcome::Failed(_) | Outcome::Indeterminate => true,
        Outcome::Committed => kind.mutation(),
        Outcome::Navigated => matches!(kind, ToolKind::OsNavigate | ToolKind::StudioNavigate),
        Outcome::Read => {
            !kind.mutation() && !matches!(kind, ToolKind::OsNavigate | ToolKind::StudioNavigate)
        }
    }
}
fn from_system(error: gen_system::Error) -> Error {
    match error {
        gen_system::Error::Busy => Error::Busy,
        gen_system::Error::Capacity => Error::Capacity,
        gen_system::Error::Unavailable => Error::Unavailable,
        gen_system::Error::Invalid => Error::Invalid,
        gen_system::Error::Denied => Error::Denied,
    }
}

struct InferenceStep<'a, I: Inference + ?Sized> {
    inference: &'a mut I,
    generation: &'a Generation<'a>,
    id: &'a mut Option<InferenceId>,
    output: &'a mut [u8],
}
impl<I: Inference + ?Sized> Runner for InferenceStep<'_, I> {
    type Proposal = usize;
    fn requirements(&self) -> admission::Requirements {
        self.inference.requirements()
    }
    fn isolation(&self) -> admission::Isolation {
        self.inference.isolation()
    }
    fn cpu_time_us(&self) -> u64 {
        self.inference.cpu_time_us()
    }
    fn execute(
        &mut self,
        operation: Operation,
        lease: WorkLease,
    ) -> core::result::Result<Step<usize>, gen_system::Error> {
        match operation {
            Operation::Begin => {
                let id = self
                    .inference
                    .submit(self.generation, lease)
                    .map_err(system_error)?;
                if id.0 == 0 {
                    return Err(gen_system::Error::Invalid);
                }
                *self.id = Some(id);
                Ok(Step::Begun)
            }
            Operation::Poll => match self
                .inference
                .poll(
                    self.id.ok_or(gen_system::Error::Invalid)?,
                    lease,
                    self.output,
                )
                .map_err(system_error)?
            {
                InferencePoll::Pending => Ok(Step::Pending),
                InferencePoll::Complete { stamp, bytes } => {
                    if stamp != self.generation.stamp || bytes == 0 || bytes > self.output.len() {
                        return Err(gen_system::Error::Invalid);
                    }
                    Ok(Step::Proposal(bytes))
                }
            },
        }
    }
    fn suspend(&mut self) -> core::result::Result<(), gen_system::Error> {
        if let Some(id) = *self.id {
            self.inference.suspend(id).map_err(system_error)?;
        }
        Ok(())
    }
    fn stop(&mut self) -> core::result::Result<(), gen_system::Error> {
        if let Some(id) = *self.id {
            match self.inference.cancel(id) {
                Ok(Cancellation::Complete) => {
                    *self.id = None;
                }
                _ => return Err(gen_system::Error::Unavailable),
            }
        }
        Ok(())
    }
}
struct RetiredStep<'a, I: Inference + ?Sized> {
    inference: &'a mut I,
}
impl<I: Inference + ?Sized> Runner for RetiredStep<'_, I> {
    type Proposal = usize;
    fn requirements(&self) -> admission::Requirements {
        self.inference.requirements()
    }
    fn isolation(&self) -> admission::Isolation {
        self.inference.isolation()
    }
    fn cpu_time_us(&self) -> u64 {
        self.inference.cpu_time_us()
    }
    fn execute(
        &mut self,
        _: Operation,
        _: WorkLease,
    ) -> core::result::Result<Step<usize>, gen_system::Error> {
        Err(gen_system::Error::Unavailable)
    }
    fn suspend(&mut self) -> core::result::Result<(), gen_system::Error> {
        Ok(())
    }
    fn stop(&mut self) -> core::result::Result<(), gen_system::Error> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    fn context() -> Context {
        Context::new(Scope {
            epoch: 1,
            session: 1,
            context_revision: 1,
            project: None,
        })
        .unwrap()
    }
    #[test]
    fn counters_never_wrap_and_erasure_keeps_the_preallocated_output_available() {
        let mut engine = Orchestrator::default();
        engine.serial = u64::MAX;
        assert_eq!(
            engine.begin(context(), Domain::Os, "overflow", 0),
            Err(Error::Capacity)
        );
        assert_eq!(engine.state(), State::Idle);
        let mut engine = Orchestrator::default();
        engine
            .begin(context(), Domain::Os, "private goal", 0)
            .unwrap();
        engine.step = u64::MAX;
        assert_eq!(engine.stamp(TaskId(0)), Err(Error::Capacity));
        engine.output[..16].copy_from_slice(b"private reply123");
        engine.tasks[0].result = Words::new("private result").unwrap();
        engine.erase();
        assert!(engine.tasks[0].goal.is_empty());
        assert!(engine.tasks[0].result.is_empty());
        assert_eq!(engine.output.len(), OUTPUT_BYTES);
        assert_eq!(engine.output.capacity(), OUTPUT_BYTES);
        assert!(engine.output.iter().all(|byte| *byte == 0));
        assert!(engine.context.is_none());
    }
    #[test]
    fn fixed_owner_capacities_are_accounted_separately_from_model_and_decode_scratch() {
        let fixed = core::mem::size_of::<Orchestrator>()
            + core::mem::size_of::<Task>() * TASKS
            + core::mem::size_of::<Event>() * EVENTS
            + core::mem::size_of::<Dependency>() * TASKS
            + core::mem::size_of::<crate::context::Fact>() * CONTEXT_FACTS
            + OUTPUT_BYTES;
        assert!(fixed <= 96 * 1024, "fixed assistant owner: {fixed}");
        std::eprintln!(
            "assistant fixed owner={fixed}; task={}; event={}; metadata={}",
            core::mem::size_of::<Task>(),
            core::mem::size_of::<Event>(),
            core::mem::size_of::<Orchestrator>()
        );
        assert!(core::mem::size_of::<Response>() <= 64);
    }
}
