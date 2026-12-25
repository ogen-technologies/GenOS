//! Deterministic project execution. The host owns permissions, I/O and receipts.
//! Preview and installed applications use this exact engine.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod layout;
pub mod persistence;
mod presentation;
pub mod protocol;
use alloc::{collections::VecDeque, vec::Vec};
use gen_studio::{compile::Program, *};

pub const JOBS: usize = 16;
pub const EVENTS: usize = 64;
pub const POLL_WORK: usize = 8;
pub const JOB_STEPS: usize = 1024;
pub const EFFECTS: usize = 4;
pub const DEADLINE_MS: u64 = 120_000;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quality {
    Initial,
    Good,
    Stale,
    Error,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedValue {
    pub id: Id,
    pub value: Value,
    pub revision: u64,
    pub observed_ms: u64,
    pub quality: Quality,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub session: u64,
    pub epoch: u64,
    pub operation: u64,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Effect {
    Request {
        request: Id,
        input: Value,
        mutation: bool,
    },
    Notify {
        title: gen_app_contract::Text<48>,
        body: Value,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Denied,
    Busy,
    Unavailable,
    Transport,
    Timeout,
    Indeterminate,
    Invalid,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancellation {
    Cancelled,
    Pending,
    Indeterminate,
}
pub trait Host {
    /// Non-blocking admission only. Mutation requires trusted, exact review;
    /// the model, project and runtime cannot manufacture this approval.
    fn submit(&mut self, ticket: Ticket, effect: Effect) -> core::result::Result<(), Failure>;
    /// Stops uncommitted work. A committed/uncertain effect remains uncertain.
    fn cancel(&mut self, ticket: Ticket) -> Cancellation;
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Value { id: Id, revision: u64 },
    Page(Id),
    Started(Id),
    Completed(Id),
    Failed { controller: Id, failure: Failure },
    Suspended,
}
#[derive(Clone)]
enum Op {
    Set(Id, Binding),
    Request(Id),
    Call(Id),
    Page(Id),
    Notify(gen_app_contract::Text<48>, Binding),
    Delay(u32),
    Branch(Binding, usize),
    Jump(usize),
    Parallel(Vec<Op>),
}
struct Procedure {
    id: Id,
    code: Vec<Op>,
}
struct Frame {
    procedure: usize,
    pc: usize,
}
struct Waiting {
    ticket: Ticket,
    request: Option<Id>,
    deadline: u64,
    mutation: bool,
}
struct Job {
    controller: Id,
    frames: Vec<Frame>,
    waiting: Vec<Waiting>,
    wake: u64,
    deadline: u64,
    steps: usize,
    failure: Option<Failure>,
}
pub struct Session {
    program: Program,
    procedures: Vec<Procedure>,
    values: Vec<ObservedValue>,
    jobs: Vec<Job>,
    events: VecDeque<Event>,
    page: Id,
    session: u64,
    epoch: u64,
    operation: u64,
    now: u64,
    active: bool,
    preview: bool,
    plan: Option<layout::Plan>,
    projection: Vec<gen_app_contract::scene::Node>,
    projection_viewport: Option<gen_app_contract::scene::ViewportMetrics>,
    projection_dirty: bool,
    projection_windows: Vec<presentation::Window>,
    projection_scroll_offset: u32,
    projection_scroll: Option<gen_app_contract::scene::ScrollWindow>,
    accounting: persistence::Accounting,
}
impl Session {
    pub fn new(program: Program, session: u64, epoch: u64, preview: bool) -> Result<Self> {
        if session == 0 || epoch == 0 {
            return Err(Error::Invalid);
        }
        if program.owned_bytes() > persistence::SESSION_BYTES {
            return Err(Error::Capacity);
        }
        fn emit(steps: &[Step], code: &mut Vec<Op>) {
            for s in steps {
                match s {
                    Step::Set { memory, value } => code.push(Op::Set(*memory, value.clone())),
                    Step::Request(id) => code.push(Op::Request(*id)),
                    Step::Call(id) => code.push(Op::Call(*id)),
                    Step::Navigate(id) => code.push(Op::Page(*id)),
                    Step::Notify { title, body } => code.push(Op::Notify(*title, body.clone())),
                    Step::Delay(ms) => code.push(Op::Delay(*ms)),
                    Step::Condition {
                        value,
                        when_true,
                        when_false,
                    } => {
                        let branch = code.len();
                        code.push(Op::Branch(value.clone(), 0));
                        emit(when_true, code);
                        let jump = code.len();
                        code.push(Op::Jump(0));
                        let otherwise = code.len();
                        emit(when_false, code);
                        let end = code.len();
                        code[branch] = Op::Branch(value.clone(), otherwise);
                        code[jump] = Op::Jump(end);
                    }
                    Step::Parallel(steps) => {
                        let mut ops = Vec::new();
                        emit(steps, &mut ops);
                        code.push(Op::Parallel(ops));
                    }
                }
            }
        }
        let procedures = program
            .project()
            .controllers
            .iter()
            .map(|c| {
                let mut code = Vec::new();
                emit(&c.steps, &mut code);
                Procedure { id: c.id, code }
            })
            .collect();
        let values = program
            .project()
            .memories
            .iter()
            .map(|m| ObservedValue {
                id: m.id,
                value: m.initial.clone(),
                revision: 1,
                observed_ms: 0,
                quality: Quality::Initial,
            })
            .collect();
        let page = program.project().entry;
        let mut session = Self {
            program,
            procedures,
            values,
            jobs: Vec::new(),
            events: VecDeque::new(),
            page,
            session,
            epoch,
            operation: 0,
            now: 0,
            active: true,
            preview,
            plan: None,
            projection: Vec::new(),
            projection_viewport: None,
            projection_dirty: true,
            projection_windows: Vec::new(),
            projection_scroll_offset: 0,
            projection_scroll: None,
            accounting: Default::default(),
        };
        session.accounting = persistence::Accounting::prepare(&session)?;
        Ok(session)
    }
    pub fn program(&self) -> &Program {
        &self.program
    }
    /// Public correlation metadata. These numbers confer no host authority.
    pub fn identity(&self) -> (u64, u64) {
        (self.session, self.epoch)
    }
    pub fn page(&self) -> Id {
        self.page
    }
    pub fn values(&self) -> &[ObservedValue] {
        &self.values
    }
    pub fn value(&self, id: Id) -> Result<&ObservedValue> {
        self.values
            .iter()
            .find(|v| v.id == id)
            .ok_or(Error::Missing(id))
    }
    pub fn pending(&self) -> usize {
        self.jobs.len()
    }
    pub fn take_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    pub fn binding(&self, binding: &Binding) -> Result<Value> {
        match binding {
            Binding::Constant(value) => Ok(value.clone()),
            Binding::Formula(source) => self
                .program
                .expression(source)
                .ok_or(Error::Invalid)?
                .evaluate(|id| Ok(self.value(id)?.value.clone())),
            Binding::Source { memory, path } => {
                let mut value = &self.value(*memory)?.value;
                for key in path {
                    value = match value {
                        Value::Object(v) => {
                            &v.iter()
                                .find(|(k, _)| k == key)
                                .ok_or(Error::Missing(*memory))?
                                .1
                        }
                        Value::Array(v) => v
                            .get(key.parse::<usize>().map_err(|_| Error::Type)?)
                            .ok_or(Error::Missing(*memory))?,
                        _ => return Err(Error::Type),
                    };
                }
                Ok(value.clone())
            }
        }
    }
    fn event(&mut self, event: Event) -> Result<()> {
        if self.events.len() == EVENTS {
            return Err(Error::Capacity);
        }
        self.events.push_back(event);
        Ok(())
    }
    pub fn set(&mut self, id: Id, value: Value, now: u64) -> Result<bool> {
        self.clock(now)?;
        if !self.active {
            return Err(Error::Denied);
        }
        value.validate()?;
        let definition = self
            .program
            .project()
            .memories
            .iter()
            .find(|v| v.id == id)
            .ok_or(Error::Missing(id))?;
        if !definition.kind.accepts(&value) {
            return Err(Error::Type);
        }
        let accounting = self.accounting.replacing(self, id, &value)?;
        let current = self
            .values
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or(Error::Missing(id))?;
        if current.value == value && current.quality == Quality::Good {
            return Ok(false);
        }
        if self.events.len() == EVENTS {
            return Err(Error::Capacity);
        }
        let revision = current.revision.checked_add(1).ok_or(Error::Capacity)?;
        current.value.erase();
        *current = ObservedValue {
            id,
            value,
            revision,
            observed_ms: now,
            quality: Quality::Good,
        };
        self.accounting = accounting;
        self.event(Event::Value { id, revision })?;
        self.projection_dirty = true;
        Ok(true)
    }
    pub fn start(&mut self, controller: Id, now: u64) -> Result<()> {
        self.clock(now)?;
        if !self.active {
            return Err(Error::Denied);
        }
        if self.jobs.len() == JOBS || self.jobs.iter().any(|j| j.controller == controller) {
            return Err(Error::Busy);
        }
        if self.events.len() == EVENTS {
            return Err(Error::Capacity);
        }
        let procedure = self
            .procedures
            .iter()
            .position(|p| p.id == controller)
            .ok_or(Error::Missing(controller))?;
        let deadline = now.checked_add(DEADLINE_MS).ok_or(Error::Capacity)?;
        self.jobs.push(Job {
            controller,
            frames: alloc::vec![Frame { procedure, pc: 0 }],
            waiting: Vec::new(),
            wake: now,
            deadline,
            steps: 0,
            failure: None,
        });
        self.event(Event::Started(controller))
    }
    fn clock(&mut self, now: u64) -> Result<()> {
        if now < self.now {
            return Err(Error::Stale);
        }
        self.now = now;
        Ok(())
    }
    fn ticket(&mut self) -> Result<Ticket> {
        self.operation = self.operation.checked_add(1).ok_or(Error::Capacity)?;
        Ok(Ticket {
            session: self.session,
            epoch: self.epoch,
            operation: self.operation,
        })
    }
    fn external(&mut self, op: Op, job: &mut Job, host: &mut impl Host, now: u64) -> Result<()> {
        if job.waiting.len() >= EFFECTS {
            return Err(Error::Capacity);
        }
        let (effect, request, timeout) = match op {
            Op::Request(id) => {
                let r = self
                    .program
                    .project()
                    .requests
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or(Error::Missing(id))?;
                if self.preview && r.mutation() {
                    return Err(Error::Denied);
                }
                let input = self.binding(&r.input)?;
                (
                    Effect::Request {
                        request: id,
                        input,
                        mutation: r.mutation(),
                    },
                    Some(id),
                    u64::from(r.timeout_ms),
                )
            }
            Op::Notify(title, body) => {
                if self.preview {
                    return Err(Error::Denied);
                }
                let body = self.binding(&body)?;
                (Effect::Notify { title, body }, None, 10_000)
            }
            _ => return Err(Error::Invalid),
        };
        let deadline = now.checked_add(timeout).ok_or(Error::Capacity)?;
        let mutation = match &effect {
            Effect::Request { mutation, .. } => *mutation,
            Effect::Notify { .. } => true,
        };
        let ticket = self.ticket()?;
        host.submit(ticket, effect).map_err(|failure| {
            job.failure = Some(failure);
            Error::Denied
        })?;
        job.waiting.push(Waiting {
            ticket,
            request,
            deadline,
            mutation,
        });
        Ok(())
    }
    /// Bounded service work; never called by paint/gesture/IRQ. Host adapters
    /// must queue immediately and revalidate permission at actual dispatch.
    pub fn poll(&mut self, now: u64, epoch: u64, host: &mut impl Host) -> Result<usize> {
        if now < self.now || epoch != self.epoch {
            self.suspend(host);
            return Err(Error::Stale);
        }
        self.clock(now)?;
        if !self.active {
            return Ok(0);
        }
        let mut work = 0;
        let mut cursor = 0;
        while cursor < self.jobs.len() && work < POLL_WORK && self.events.len() < EVENTS {
            let mut job = self.jobs.remove(cursor);
            if job.failure.is_none()
                && (job.deadline <= now || job.waiting.iter().any(|w| w.deadline <= now))
            {
                job.failure = Some(Failure::Timeout);
            }
            if let Some(mut failure) = job.failure {
                for pending in job.waiting {
                    if host.cancel(pending.ticket) != Cancellation::Cancelled && pending.mutation {
                        failure = Failure::Indeterminate;
                    }
                }
                self.event(Event::Failed {
                    controller: job.controller,
                    failure,
                })?;
                work += 1;
                continue;
            }
            if job.wake > now || !job.waiting.is_empty() {
                self.jobs.insert(cursor, job);
                cursor += 1;
                continue;
            }
            while job
                .frames
                .last()
                .is_some_and(|f| f.pc == self.procedures[f.procedure].code.len())
            {
                job.frames.pop();
            }
            if job.frames.is_empty() {
                self.event(Event::Completed(job.controller))?;
                work += 1;
                continue;
            }
            job.steps += 1;
            work += 1;
            let result = (|| {
                if job.steps > JOB_STEPS {
                    return Err(Error::Capacity);
                }
                let frame = job.frames.last_mut().ok_or(Error::Invalid)?;
                let op = self.procedures[frame.procedure]
                    .code
                    .get(frame.pc)
                    .ok_or(Error::Invalid)?
                    .clone();
                frame.pc += 1;
                match op {
                    Op::Set(id, value) => {
                        let v = self.binding(&value)?;
                        self.set(id, v, now)?;
                    }
                    Op::Page(id) => {
                        if self.events.len() == EVENTS {
                            return Err(Error::Capacity);
                        }
                        self.page = id;
                        self.projection_scroll_offset = 0;
                        self.projection_dirty = true;
                        self.event(Event::Page(id))?;
                    }
                    Op::Call(id) => {
                        if job.frames.len() == DEPTH_LIMIT {
                            return Err(Error::Capacity);
                        }
                        let procedure = self
                            .procedures
                            .iter()
                            .position(|p| p.id == id)
                            .ok_or(Error::Missing(id))?;
                        job.frames.push(Frame { procedure, pc: 0 });
                    }
                    Op::Delay(ms) => {
                        job.wake = now.checked_add(u64::from(ms)).ok_or(Error::Capacity)?
                    }
                    Op::Branch(value, to) => match self.binding(&value)? {
                        Value::Boolean(false) => {
                            job.frames.last_mut().ok_or(Error::Invalid)?.pc = to
                        }
                        Value::Boolean(true) => {}
                        _ => return Err(Error::Type),
                    },
                    Op::Jump(to) => job.frames.last_mut().ok_or(Error::Invalid)?.pc = to,
                    Op::Parallel(ops) => {
                        for op in ops {
                            self.external(op, &mut job, host, now)?;
                        }
                    }
                    op => self.external(op, &mut job, host, now)?,
                }
                Ok(())
            })();
            if let Err(error) = result {
                job.failure = Some(job.failure.unwrap_or(if error == Error::Denied {
                    Failure::Denied
                } else {
                    Failure::Invalid
                }));
            }
            self.jobs.push(job);
        }
        Ok(work)
    }
    pub fn complete(
        &mut self,
        ticket: Ticket,
        result: core::result::Result<Value, Failure>,
        now: u64,
    ) -> Result<()> {
        if !self.active || ticket.session != self.session || ticket.epoch != self.epoch {
            return Err(Error::Stale);
        }
        let (j, w) = self
            .jobs
            .iter()
            .enumerate()
            .find_map(|(j, job)| {
                job.waiting
                    .iter()
                    .position(|w| w.ticket == ticket)
                    .map(|w| (j, w))
            })
            .ok_or(Error::Stale)?;
        self.clock(now)?;
        let waiting = self.jobs[j].waiting.remove(w);
        if waiting.deadline <= now {
            self.jobs[j].failure = Some(match result {
                Err(failure) => failure,
                Ok(_) => Failure::Timeout,
            });
            return Err(Error::Stale);
        }
        match result {
            Ok(value) => {
                if let Some(id) = waiting.request.and_then(|id| {
                    self.program
                        .project()
                        .requests
                        .iter()
                        .find(|r| r.id == id)
                        .and_then(|r| r.output)
                }) && let Err(error) = self.set(id, value, now)
                {
                    self.jobs[j].failure = Some(Failure::Invalid);
                    return Err(error);
                }
            }
            Err(failure) => self.jobs[j].failure = Some(failure),
        }
        Ok(())
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.jobs
            .iter()
            .map(|j| {
                j.waiting
                    .iter()
                    .map(|w| w.deadline)
                    .min()
                    .unwrap_or(j.wake)
                    .min(j.deadline)
            })
            .min()
    }
    pub fn suspend(&mut self, host: &mut impl Host) {
        // Retire jobs without forgetting an external write's uncertain result.
        // Terminal metadata stays bounded and survives a fresh execution scope.
        self.events.retain(|event| {
            matches!(
                event,
                Event::Failed {
                    failure: Failure::Indeterminate,
                    ..
                }
            )
        });
        for job in self.jobs.drain(..) {
            let mut uncertain = job.failure == Some(Failure::Indeterminate);
            for waiting in job.waiting {
                let cancellation = host.cancel(waiting.ticket);
                uncertain |= waiting.mutation && cancellation != Cancellation::Cancelled;
            }
            if uncertain && self.events.len() < EVENTS - 1 {
                self.events.push_back(Event::Failed {
                    controller: job.controller,
                    failure: Failure::Indeterminate,
                });
            }
        }
        self.active = false;
        self.clear_projection();
        if self.events.len() < EVENTS {
            self.events.push_back(Event::Suspended);
        }
    }
    pub fn resume(&mut self, epoch: u64) -> Result<()> {
        if epoch != self.epoch {
            return Err(Error::Stale);
        }
        self.active = true;
        self.projection_dirty = true;
        Ok(())
    }
    /// A trusted owner may bind future work to a fresh scope after retiring all
    /// old jobs. Memory remains local; no old controller or effect is resumed.
    pub fn rebind(&mut self, session: u64, epoch: u64) -> Result<()> {
        if self.active || !self.jobs.is_empty() || session <= self.session || epoch != self.epoch {
            return Err(Error::Denied);
        }
        self.session = session;
        self.operation = 0;
        self.events.retain(|event| {
            matches!(
                event,
                Event::Failed {
                    failure: Failure::Indeterminate,
                    ..
                }
            )
        });
        self.active = true;
        self.clear_projection();
        Ok(())
    }
    pub fn revoke(&mut self, host: &mut impl Host) {
        self.suspend(host);
        for value in &mut self.values {
            value.value.erase();
            value.quality = Quality::Stale;
        }
        self.accounting.cleared_values(
            self.program
                .project()
                .memories
                .iter()
                .filter(|m| m.persistent)
                .count(),
        );
        self.events.clear();
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.clear_projection();
        for value in &mut self.values {
            value.value.erase();
        }
    }
}
