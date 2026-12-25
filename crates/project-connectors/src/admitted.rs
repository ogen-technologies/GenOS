//! Supervisor queue and consent boundary, separate from deterministic preview.
use crate::transport::{Credentials, Driver, Error, Port};
use alloc::{boxed::Box, collections::VecDeque};
use core::task::Poll;
use gen_app_contract::{AppId, AppInstanceId, Text};
use gen_project_runtime::{Cancellation, Effect, Failure, Ticket};
use gen_studio::{Connection, Project, Request, Value};
use zeroize::{Zeroize, Zeroizing};
pub const QUEUED: usize = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub application: AppId,
    pub instance: AppInstanceId,
    pub epoch: u64,
    pub session: u64,
    pub project: [u8; 32],
    pub revision: u64,
}
pub struct Open<P: Port> {
    pub port: P,
    pub credentials: Credentials,
    pub seed: Zeroizing<[u8; 32]>,
}
/// Only trusted service composition implements these checks. A binding/resolver
/// is not part of the project; it cannot be substituted through an app value.
pub trait Backend<P: Port> {
    fn current(&mut self, scope: Scope) -> bool;
    fn request_current(&mut self, scope: Scope) -> bool {
        self.current(scope)
    }
    fn open(&mut self, scope: Scope, connection: &Connection) -> Result<Open<P>, Failure>;
    fn notification(&mut self, scope: Scope, command: Notification<'_>) -> Result<u64, Failure>;
    fn notification_status(&mut self, scope: Scope, ticket: u64) -> Poll<Result<(), Failure>>;
}
pub enum Notification<'a> {
    Register,
    Publish {
        title: &'a str,
        body: &'a str,
        sequence: u64,
    },
}
pub struct Completion {
    pub scope: Scope,
    pub ticket: Ticket,
    pub result: Result<Value, Failure>,
}
pub struct Review<'a> {
    pub scope: Scope,
    pub ticket: Ticket,
    pub connection: &'a Connection,
    pub request: &'a Request,
    pub input: &'a Value,
}
enum Work {
    Request {
        connection: Box<Connection>,
        request: Box<Request>,
        input: Value,
        approved: bool,
    },
    Notify {
        title: Text<48>,
        body: Value,
    },
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Self::Notify { title, .. } = self {
            title.clear();
        }
    }
}
enum Stage<P: Port> {
    Queued,
    Running(Driver<P>),
    Notification { ticket: u64, publishing: bool },
}
struct Pending<P: Port> {
    scope: Scope,
    ticket: Ticket,
    work: Work,
    stage: Stage<P>,
    admitted: u64,
    deadline: u64,
}
pub struct Io<P: Port> {
    queue: VecDeque<Pending<P>>,
    receipts: VecDeque<Completion>,
    now: u64,
}
impl<P: Port> Default for Io<P> {
    fn default() -> Self {
        Self::new()
    }
}
impl<P: Port> Io<P> {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::with_capacity(QUEUED),
            receipts: VecDeque::with_capacity(QUEUED),
            now: 0,
        }
    }
    pub fn host<'a>(
        &'a mut self,
        scope: Scope,
        project: &'a Project,
        now_ms: u64,
    ) -> Result<Host<'a, P>, Failure> {
        if now_ms < self.now {
            return Err(Failure::Denied);
        }
        self.now = now_ms;
        Ok(Host {
            io: self,
            scope,
            project,
        })
    }
    pub fn pending(&self) -> usize {
        self.queue.len()
    }
    pub fn review(&self) -> Option<Review<'_>> {
        self.queue.iter().find_map(|p| match &p.work {
            Work::Request {
                connection,
                request,
                input,
                approved: false,
            } if request.mutation() && matches!(p.stage, Stage::Queued) => Some(Review {
                scope: p.scope,
                ticket: p.ticket,
                connection,
                request,
                input,
            }),
            _ => None,
        })
    }
    /// Called only from the trusted, exact review completion. The queued effect
    /// cannot be changed after review. No grant survives a new scope or revision.
    pub fn approve(&mut self, scope: Scope, ticket: Ticket) -> Result<(), Failure> {
        let p = self
            .queue
            .iter_mut()
            .find(|p| p.scope == scope && p.ticket == ticket)
            .ok_or(Failure::Denied)?;
        let Work::Request {
            request, approved, ..
        } = &mut p.work
        else {
            return Err(Failure::Denied);
        };
        if !request.mutation() || !matches!(p.stage, Stage::Queued) || *approved {
            return Err(Failure::Denied);
        }
        *approved = true;
        Ok(())
    }
    pub fn deny(&mut self, scope: Scope, ticket: Ticket) -> Result<(), Failure> {
        let at = self
            .queue
            .iter()
            .position(|p| p.scope == scope && p.ticket == ticket)
            .ok_or(Failure::Denied)?;
        self.retire(at, Failure::Denied);
        Ok(())
    }
    pub fn retire_scope(&mut self, scope: Scope) {
        let mut i = 0;
        while i < self.queue.len() {
            if self.queue[i].scope == scope {
                self.retire(i, Failure::Denied);
            } else {
                i += 1;
            }
        }
    }
    fn retire(&mut self, index: usize, failure: Failure) {
        if let Some(mut pending) = self.queue.remove(index) {
            let result = if let Stage::Running(driver) = &mut pending.stage {
                Err(if driver.cancel() == Error::Indeterminate {
                    Failure::Indeterminate
                } else {
                    failure
                })
            } else if matches!(pending.stage, Stage::Notification { .. }) {
                Err(Failure::Indeterminate)
            } else {
                Err(failure)
            };
            self.receipts.push_back(Completion {
                scope: pending.scope,
                ticket: pending.ticket,
                result,
            });
        }
    }
    pub fn cancel_scoped(&mut self, scope: Scope, ticket: Ticket) -> Cancellation {
        if let Some(index) = self
            .queue
            .iter()
            .position(|p| p.scope == scope && p.ticket == ticket)
        {
            let outcome = match &mut self.queue[index].stage {
                Stage::Running(driver) => {
                    if driver.cancel() == Error::Indeterminate {
                        Cancellation::Indeterminate
                    } else {
                        Cancellation::Cancelled
                    }
                }
                Stage::Notification { .. } => Cancellation::Indeterminate,
                Stage::Queued => Cancellation::Cancelled,
            };
            self.retire(
                index,
                if outcome == Cancellation::Indeterminate {
                    Failure::Indeterminate
                } else {
                    Failure::Denied
                },
            );
            outcome
        } else {
            Cancellation::Cancelled
        }
    }
    pub fn next_deadline_ms(&self) -> Option<u64> {
        if !self.receipts.is_empty() {
            return Some(self.now);
        }
        self.queue.iter().map(|p|match &p.stage{Stage::Running(driver)=>driver.next_deadline_ms().unwrap_or(p.deadline).min(p.deadline),Stage::Queued=>if matches!(&p.work,Work::Request{request,approved:false,..}if request.mutation()){p.deadline}else{self.now},Stage::Notification{..}=>self.now.saturating_add(1)}).min()
    }
    pub fn poll(&mut self, now: u64, backend: &mut impl Backend<P>) -> Option<Completion> {
        if let Some(receipt) = self.receipts.pop_front() {
            return Some(receipt);
        }
        if now < self.now {
            while !self.queue.is_empty() {
                self.retire(0, Failure::Denied);
            }
            self.now = now;
            return self.receipts.pop_front();
        }
        self.now = now;
        let mut pending = self.queue.pop_front()?;
        if !backend.current(pending.scope)
            || matches!(&pending.work, Work::Request { .. })
                && !backend.request_current(pending.scope)
            || pending.admitted > now
            || pending.deadline <= now
        {
            let failure = if pending.deadline <= now {
                Failure::Timeout
            } else {
                Failure::Denied
            };
            if let Stage::Running(driver) = &mut pending.stage {
                let failure = if driver.cancel() == Error::Indeterminate {
                    Failure::Indeterminate
                } else {
                    failure
                };
                return Some(Completion {
                    scope: pending.scope,
                    ticket: pending.ticket,
                    result: Err(failure),
                });
            }
            return Some(Completion {
                scope: pending.scope,
                ticket: pending.ticket,
                result: Err(failure),
            });
        }
        let result = (|| match &mut pending.stage {
            Stage::Queued => match &pending.work {
                Work::Request {
                    connection,
                    request,
                    input,
                    approved,
                } => {
                    if request.mutation() && !*approved {
                        return Ok(None);
                    }
                    let Open {
                        port,
                        credentials,
                        mut seed,
                    } = backend.open(pending.scope, connection)?;
                    if !backend.current(pending.scope) {
                        let mut port = port;
                        port.close();
                        seed.zeroize();
                        return Err(Failure::Denied);
                    }
                    let driver = Driver::new(
                        connection,
                        request,
                        input,
                        credentials,
                        now,
                        port,
                        &mut seed,
                    )
                    .map_err(map)?;
                    pending.stage = Stage::Running(driver);
                    Ok(None)
                }
                Work::Notify { .. } => {
                    let ticket = backend.notification(pending.scope, Notification::Register)?;
                    pending.stage = Stage::Notification {
                        ticket,
                        publishing: false,
                    };
                    Ok(None)
                }
            },
            Stage::Running(driver) => match driver.poll(now) {
                Poll::Pending => Ok(None),
                Poll::Ready(value) => value.map(Some).map_err(map),
            },
            Stage::Notification { ticket, publishing } => {
                match backend.notification_status(pending.scope, *ticket) {
                    Poll::Pending => Ok(None),
                    Poll::Ready(Err(e)) => Err(e),
                    Poll::Ready(Ok(())) => {
                        if *publishing {
                            Ok(Some(Value::Boolean(true)))
                        } else {
                            let Work::Notify { title, body } = &pending.work else {
                                return Err(Failure::Invalid);
                            };
                            let text = notification_text(body)?;
                            *ticket = backend.notification(
                                pending.scope,
                                Notification::Publish {
                                    title: title.as_str(),
                                    body: text,
                                    sequence: pending.ticket.operation,
                                },
                            )?;
                            *publishing = true;
                            Ok(None)
                        }
                    }
                }
            }
        })();
        match result {
            Ok(None) => {
                self.queue.push_back(pending);
                None
            }
            result => {
                let result = result.and_then(|value| value.ok_or(Failure::Invalid));
                if !backend.current(pending.scope) {
                    return Some(Completion {
                        scope: pending.scope,
                        ticket: pending.ticket,
                        result: Err(if let Stage::Running(driver) = &mut pending.stage {
                            map(driver.cancel())
                        } else {
                            Failure::Denied
                        }),
                    });
                }
                Some(Completion {
                    scope: pending.scope,
                    ticket: pending.ticket,
                    result,
                })
            }
        }
    }
}
fn notification_text(value: &Value) -> Result<&str, Failure> {
    match value {
        Value::Text(s) if s.len() <= 160 => Ok(s),
        _ => Err(Failure::Invalid),
    }
}
pub struct Host<'a, P: Port> {
    io: &'a mut Io<P>,
    scope: Scope,
    project: &'a Project,
}
impl<P: Port> gen_project_runtime::Host for Host<'_, P> {
    fn submit(&mut self, ticket: Ticket, effect: Effect) -> Result<(), Failure> {
        if ticket.session != self.scope.session
            || ticket.epoch != self.scope.epoch
            || ticket.operation == 0
            || self.scope.project != self.project.id
            || self.scope.revision != self.project.revision
            || self.io.queue.len() + self.io.receipts.len() >= QUEUED
            || self
                .io
                .queue
                .iter()
                .any(|p| p.scope == self.scope && p.ticket == ticket)
            || self
                .io
                .receipts
                .iter()
                .any(|p| p.scope == self.scope && p.ticket == ticket)
        {
            return Err(Failure::Denied);
        }
        let (work, timeout) = match effect {
            Effect::Request {
                request,
                input,
                mutation,
            } => {
                let definition = self
                    .project
                    .requests
                    .iter()
                    .find(|r| r.id == request)
                    .ok_or(Failure::Invalid)?;
                if definition.mutation() != mutation {
                    return Err(Failure::Denied);
                }
                let connection = self
                    .project
                    .connections
                    .iter()
                    .find(|c| c.id == definition.connection)
                    .ok_or(Failure::Invalid)?;
                input.validate().map_err(|_| Failure::Invalid)?;
                (
                    Work::Request {
                        connection: Box::new(connection.clone()),
                        request: Box::new(definition.clone()),
                        input,
                        approved: false,
                    },
                    u64::from(definition.timeout_ms),
                )
            }
            Effect::Notify { title, body } => {
                notification_text(&body)?;
                if title.is_empty() {
                    return Err(Failure::Invalid);
                }
                (Work::Notify { title, body }, 10000)
            }
        };
        if timeout == 0 || timeout > 60000 {
            return Err(Failure::Invalid);
        }
        let deadline = self.io.now.checked_add(timeout).ok_or(Failure::Invalid)?;
        self.io.queue.push_back(Pending {
            scope: self.scope,
            ticket,
            work,
            stage: Stage::Queued,
            admitted: self.io.now,
            deadline,
        });
        Ok(())
    }
    fn cancel(&mut self, ticket: Ticket) -> Cancellation {
        if ticket.session == self.scope.session && ticket.epoch == self.scope.epoch {
            self.io.cancel_scoped(self.scope, ticket)
        } else {
            Cancellation::Cancelled
        }
    }
}
fn map(error: Error) -> Failure {
    match error {
        Error::Denied => Failure::Denied,
        Error::Invalid | Error::Protocol => Failure::Invalid,
        Error::Capacity => Failure::Busy,
        Error::Unavailable => Failure::Unavailable,
        Error::Timeout => Failure::Timeout,
        Error::Indeterminate => Failure::Indeterminate,
        Error::Closed | Error::Transport => Failure::Transport,
    }
}
