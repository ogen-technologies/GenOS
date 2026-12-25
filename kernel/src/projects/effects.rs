//! Memory-only staging between the interpreter and its admitted I/O owner.
//! Splitting execution from dispatch avoids borrowing/copying a whole project
//! while mutating its session. There is one bounded, retained four-effect queue.
use super::io::Io;
use alloc::vec::Vec;
use gen_app_contract::scene::AppEvent;
use gen_project_connectors::admitted::Scope;
use gen_project_runtime::{Cancellation, Effect, Failure, Host, Session, Ticket};
pub(crate) struct Effects {
    pending: Vec<(Ticket, Effect)>,
    scope: Option<Scope>,
}
impl Effects {
    pub fn new() -> Self {
        Self {
            pending: Vec::with_capacity(gen_project_runtime::EFFECTS),
            scope: None,
        }
    }
    pub fn run(
        &mut self,
        session: &mut Session,
        event: Option<AppEvent>,
        scope: Scope,
        io: &mut Io,
        now: u64,
    ) -> gen_studio::Result<()> {
        if self.scope.is_some_and(|old| old != scope) {
            self.revoke(session, io);
            return Err(gen_studio::Error::Stale);
        }
        self.scope = Some(scope);
        let result = {
            let mut host = Staging { effects: self, io };
            if let Some(event) = event {
                session.on_event(event, now, &mut host)
            } else {
                session.poll(now, scope.epoch, &mut host).map(|_| ())
            }
        };
        if let Err(error) = result {
            self.revoke(session, io);
            return Err(error);
        }
        let mut failed = [None; gen_project_runtime::EFFECTS];
        let mut failures = 0;
        {
            let mut host = io
                .host(scope, session.program().project(), now)
                .map_err(|_| gen_studio::Error::Denied)?;
            for (ticket, effect) in self.pending.drain(..) {
                if let Err(error) = host.submit(ticket, effect) {
                    failed[failures] = Some((ticket, error));
                    failures += 1;
                }
            }
        }
        for (ticket, error) in failed.into_iter().flatten() {
            let _ = session.complete(ticket, Err(error), now);
        }
        Ok(())
    }
    pub fn revoke(&mut self, session: &mut Session, io: &mut Io) {
        session.revoke(&mut Staging { effects: self, io });
        self.pending.clear();
        self.scope = None;
    }
    pub fn suspend(&mut self, session: &mut Session, io: &mut Io) {
        session.suspend(&mut Staging { effects: self, io });
        self.pending.clear();
        self.scope = None;
    }
}
struct Staging<'a> {
    effects: &'a mut Effects,
    io: &'a mut Io,
}
impl Host for Staging<'_> {
    fn submit(&mut self, ticket: Ticket, effect: Effect) -> Result<(), Failure> {
        if self.effects.pending.len() + self.io.pending() >= gen_project_runtime::EFFECTS {
            return Err(Failure::Busy);
        }
        self.effects.pending.push((ticket, effect));
        Ok(())
    }
    fn cancel(&mut self, ticket: Ticket) -> Cancellation {
        if let Some(i) = self.effects.pending.iter().position(|(t, _)| *t == ticket) {
            self.effects.pending.remove(i);
            Cancellation::Cancelled
        } else if let Some(scope) = self.effects.scope {
            self.io.cancel_scoped(scope, ticket)
        } else {
            Cancellation::Indeterminate
        }
    }
}
