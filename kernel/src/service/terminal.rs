//! The service actor is the only shell host. No serial input or EL0 command bridge.
use super::*;
use gen_runtime::{
    authorization::{Challenge, Context},
    filesystem::Volatile,
};
use gen_terminal::{Error, Host, Output, Session, Step, Text, empty, text};
use tty::{Environment, Input, Navigation, Response as Reply, Ticket};
mod host;

struct Slot {
    shell: Session,
    ticket: Ticket,
    environment: Environment,
    active: bool,
    output: Option<(Text, usize)>,
    review: Option<Challenge>,
}
impl Slot {
    fn new(ticket: Ticket, environment: Environment) -> Self {
        Self {
            shell: Session::default(),
            ticket,
            environment,
            active: false,
            output: None,
            review: None,
        }
    }
    fn stop(&mut self, code: i32) {
        self.output = None;
        self.review = None;
        self.shell.stop(code);
        self.active = false;
    }
}
pub(super) struct Sessions {
    tabs: [Option<Slot>; tty::TABS],
    next: usize,
    epoch: u64,
    tmp: Volatile,
    guest: Option<Volatile>,
}
impl Sessions {
    pub fn new() -> Self {
        Self {
            tabs: core::array::from_fn(|_| None),
            epoch: epoch(),
            next: 0,
            tmp: Volatile::new(false),
            guest: None,
        }
    }
    pub fn delay_us(&self) -> Option<u64> {
        self.tabs
            .iter()
            .flatten()
            .filter_map(|s| {
                if s.active {
                    Some(1000)
                } else {
                    s.review.as_ref().map(|c| {
                        c.deadline()
                            .saturating_mul(1_000_000)
                            .saturating_sub(timer::microseconds())
                    })
                }
            })
            .min()
    }
}
struct Adapter<'a> {
    service: &'a mut Service,
    env: Environment,
}
impl Service {
    fn terminal_context(&self, ticket: Ticket) -> Context {
        Context {
            ticket,
            epoch: self.port.epoch,
            registry_revision: self.shell.applications().revision(),
        }
    }
    fn tty_send(&mut self, t: Ticket, r: Reply, s: Text) {
        self.port.send(Event::Terminal(t, r, s));
    }
    fn tty_finish(&mut self, s: &mut Slot, code: i32) {
        s.stop(code);
        self.tty_send(s.ticket, Reply::Done(code), text(s.shell.cwd()));
    }
    fn tty_fail(&mut self, s: &mut Slot, err: Error) {
        self.tty_send(s.ticket, Reply::Error, text(err.message()));
        self.tty_finish(s, 1);
    }
    pub(super) fn terminal_command(&mut self, request: tty::Request, environment: Environment) {
        if !operation_current() {
            return;
        }
        if self.terminal.epoch != self.port.epoch {
            self.terminal = Sessions::new()
        }
        let t = request.ticket;
        let i = usize::from(t.tab);
        if i >= tty::TABS || t.session == 0 {
            return;
        }
        let old = self.terminal.tabs[i].take();
        if old.as_ref().is_some_and(|s| {
            s.ticket.session > t.session
                || s.ticket.session == t.session && s.ticket.command > t.command
        }) {
            self.terminal.tabs[i] = old;
            return;
        }
        let mut slot = old
            .filter(|s| s.ticket.session == t.session)
            .unwrap_or_else(|| Slot::new(t, environment));
        match request.input {
            Input::Close => return,
            Input::Cancel => {
                if slot.ticket == t {
                    self.tty_finish(&mut slot, 130)
                }
            }
            Input::Authorize(secret) => {
                if slot.ticket == t {
                    let ctx = self.terminal_context(t);
                    let op = slot.review.take().ok_or(AppError::Denied).and_then(|c| {
                        let runtime = self.runtime.as_deref_mut().ok_or(AppError::Locked)?;
                        let grant = runtime.verify_admin(c, ctx, secret, timer::seconds())?;
                        grant.consume(runtime, ctx, timer::seconds())
                    });
                    match op {
                        Ok(op) => {
                            let result = Adapter {
                                service: self,
                                env: environment,
                            }
                            .apply_admin(op);
                            match result {
                                Ok(Output::Navigate(nav)) => {
                                    slot.stop(0);
                                    self.tty_send(t, Reply::Navigate(nav), empty())
                                }
                                Ok(Output::Text(msg)) => {
                                    self.tty_send(t, Reply::Output, msg);
                                    self.tty_finish(&mut slot, 0)
                                }
                                _ => self.tty_fail(&mut slot, Error::Unavailable),
                            }
                        }
                        Err(reason) => {
                            let msg = match reason {
                                AppError::Authentication => {
                                    "Accès refusé. Vérifiez le secret local."
                                }
                                AppError::StaleInstance => "Demande périmée. Relancez la commande.",
                                AppError::Busy => "Authentification temporairement bloquée.",
                                AppError::Locked => "Coffre verrouillé.",
                                AppError::Storage => "Coffre indisponible.",
                                _ => "Autorisation refusée.",
                            };
                            self.tty_send(t, Reply::Error, text(msg));
                            self.tty_finish(&mut slot, 126);
                        }
                    }
                }
            }
            cmd => {
                slot.ticket = t;
                slot.environment = environment;
                if slot.active || slot.review.is_some() {
                    self.tty_fail(&mut slot, Error::Busy)
                } else if let Input::Execute(line) = cmd {
                    let start = core::str::from_utf8(line.as_bytes())
                        .map_err(|_| Error::Syntax)
                        .and_then(|s| slot.shell.start(s));
                    match start {
                        Ok(()) => slot.active = true,
                        Err(e) => self.tty_fail(&mut slot, e),
                    }
                } else if let Input::Complete(line) = cmd {
                    let result = core::str::from_utf8(line.as_bytes())
                        .map_err(|_| Error::Syntax)
                        .and_then(|s| {
                            slot.shell.complete(
                                s,
                                &mut Adapter {
                                    service: self,
                                    env: environment,
                                },
                            )
                        });
                    match result {
                        Ok(v) => {
                            if v.contains('\n') {
                                slot.output = Some((v, 0));
                                slot.active = true
                            } else {
                                self.tty_send(t, Reply::Completion, v);
                                self.tty_finish(&mut slot, 0)
                            }
                        }
                        Err(e) => self.tty_fail(&mut slot, e),
                    }
                }
            }
        }
        self.terminal.tabs[i] = Some(slot)
    }
    /// At most one stage or UTF-8 output fragment between scheduler checks.
    pub(super) fn poll_terminal(&mut self) {
        if self.terminal.epoch != self.port.epoch {
            self.terminal = Sessions::new()
        }
        if !operation_current()
            || self.shell.policy().locked()
            || self.runtime.as_ref().is_some_and(|r| !r.unlocked())
        {
            return;
        }
        for _ in 0..tty::TABS {
            let i = self.terminal.next;
            self.terminal.next = (i + 1) % tty::TABS;
            let Some(mut slot) = self.terminal.tabs[i].take() else {
                continue;
            };
            let pending = slot.active
                || slot
                    .review
                    .as_ref()
                    .is_some_and(|c| timer::seconds() >= c.deadline());
            if pending {
                self.tty_step(&mut slot)
            }
            self.terminal.tabs[i] = Some(slot);
            if pending {
                break;
            }
        }
    }
    fn tty_step(&mut self, s: &mut Slot) {
        let t = s.ticket;
        if s.review.is_some() {
            self.tty_fail(s, Error::Cancelled);
            return;
        }
        if let Some((buf, start)) = &mut s.output {
            let end = buf.floor_char_boundary((*start + tty::CHUNK).min(buf.len()));
            self.tty_send(t, Reply::Output, text(&buf[*start..end]));
            *start = end;
            if end == buf.len() {
                s.output = None
            }
            return;
        }
        match s.shell.step(&mut Adapter {
            service: self,
            env: s.environment,
        }) {
            Step::Pending => (),
            Step::Error(e) => self.tty_send(t, Reply::Error, text(e.message())),
            Step::Done(code) => self.tty_finish(s, code),
            Step::Output(Output::Clear) => self.tty_send(t, Reply::Clear, empty()),
            Step::Output(Output::Text(buf)) => s.output = Some((buf, 0)),
            Step::Output(Output::Navigate(n)) => {
                s.stop(0);
                self.tty_send(t, Reply::Navigate(n), empty());
            }
            Step::Output(Output::Review(op)) => {
                let ctx = self.terminal_context(t);
                s.review = self
                    .runtime
                    .as_deref_mut()
                    .and_then(|r| r.admin_challenge(ctx, op, timer::seconds()).ok());
                if s.review.is_some() {
                    s.active = false;
                    self.tty_send(t, Reply::Review, empty());
                } else {
                    self.tty_fail(s, Error::Denied)
                }
            }
        }
    }
}
