use core::task::Poll;
use gen_app_contract::{AppId, AppInstanceId, Text};
use gen_project_connectors::{
    admitted::{Backend, Io, Notification, Open, Scope},
    transport::{Credentials, Error, Port},
};
use gen_project_runtime::{Cancellation, Effect, Failure, Host as _, Ticket};
use gen_studio::{
    Authentication, Binding, Connection, Id, Method, Project, Request, RequestKind, Transport,
    Value,
};
use std::{cell::RefCell, rc::Rc};
use zeroize::Zeroizing;
#[derive(Default)]
struct State {
    opens: usize,
    writes: usize,
    closed: usize,
    notifications: usize,
    registered: bool,
    published: bool,
}
struct Peer(Rc<RefCell<State>>);
impl Port for Peer {
    fn poll_open(&mut self) -> Poll<Result<(), Error>> {
        Poll::Ready(Ok(()))
    }
    fn poll_write(&mut self, b: &[u8]) -> Poll<Result<usize, Error>> {
        self.0.borrow_mut().writes += b.len();
        Poll::Ready(Ok(b.len()))
    }
    fn poll_read(&mut self, _: &mut [u8]) -> Poll<Result<usize, Error>> {
        Poll::Pending
    }
    fn close(&mut self) {
        self.0.borrow_mut().closed += 1;
    }
    fn encrypted(&self) -> bool {
        true
    }
    fn binding(&self) -> (&str, u16) {
        ("test.example", 443)
    }
}
struct Services {
    state: Rc<RefCell<State>>,
    scope: Scope,
    current: bool,
    notify_ready: bool,
}
impl Backend<Peer> for Services {
    fn current(&mut self, s: Scope) -> bool {
        self.current && s == self.scope
    }
    fn open(&mut self, s: Scope, _: &Connection) -> Result<Open<Peer>, Failure> {
        if !self.current(s) {
            return Err(Failure::Denied);
        }
        self.state.borrow_mut().opens += 1;
        Ok(Open {
            port: Peer(self.state.clone()),
            credentials: Credentials::None,
            seed: Zeroizing::new([3; 32]),
        })
    }
    fn notification(&mut self, _: Scope, command: Notification<'_>) -> Result<u64, Failure> {
        let mut state = self.state.borrow_mut();
        state.notifications += 1;
        match command {
            Notification::Register => state.registered = true,
            Notification::Publish { .. } => {
                assert!(state.registered);
                state.published = true;
            }
        }
        Ok(state.notifications as u64)
    }
    fn notification_status(&mut self, _: Scope, _: u64) -> Poll<Result<(), Failure>> {
        if self.notify_ready {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }
}
fn setup(method: Method) -> (Io<Peer>, Project, Services, Ticket) {
    let mut project = Project::new([2; 32], "test.project", "Fixture").unwrap();
    project.connections.push(Connection {
        id: Id(3),
        provider: Id(2),
        name: Text::literal("API"),
        transport: Transport::Http,
        host: Text::literal("test.example"),
        port: 443,
        tls: true,
        allow_cleartext: false,
        authentication: Authentication::None,
    });
    project.requests.push(Request {
        id: Id(4),
        connection: Id(3),
        kind: RequestKind::Http {
            method,
            path: Text::literal("/io"),
        },
        input: Binding::Constant(Value::Null),
        output: None,
        timeout_ms: 1000,
    });
    let scope = Scope {
        application: AppId::Notes,
        instance: AppInstanceId {
            subject: AppId::Notes.subject().unwrap(),
            generation: 1,
        },
        epoch: 3,
        session: 4,
        project: project.id,
        revision: project.revision,
    };
    let services = Services {
        state: Rc::new(RefCell::new(State::default())),
        scope,
        current: true,
        notify_ready: false,
    };
    (
        Io::new(),
        project,
        services,
        Ticket {
            session: 4,
            epoch: 3,
            operation: 1,
        },
    )
}
fn submit(io: &mut Io<Peer>, project: &Project, s: Scope, ticket: Ticket, mutation: bool) {
    io.host(s, project, 5000)
        .unwrap()
        .submit(
            ticket,
            Effect::Request {
                request: Id(4),
                input: Value::Null,
                mutation,
            },
        )
        .unwrap();
}
#[test]
fn queue_admission_does_no_io_and_mutation_needs_exact_review() {
    let (mut io, p, mut backend, t) = setup(Method::Post);
    let s = backend.scope;
    submit(&mut io, &p, s, t, true);
    for now in 5000..5004 {
        assert!(io.poll(now, &mut backend).is_none());
    }
    assert_eq!(backend.state.borrow().opens, 0);
    let review = io.review().unwrap();
    assert_eq!(review.ticket, t);
    assert_eq!(review.request.id, Id(4));
    let mut stale = s;
    stale.revision += 1;
    assert_eq!(io.approve(stale, t), Err(Failure::Denied));
    io.approve(s, t).unwrap();
    assert!(io.approve(s, t).is_err());
    io.poll(5005, &mut backend);
    assert_eq!(backend.state.borrow().opens, 1);
    io.poll(5006, &mut backend);
    assert!(backend.state.borrow().writes > 0);
    assert_eq!(io.cancel_scoped(s, t), Cancellation::Indeterminate);
    assert!(matches!(
        io.poll(5007, &mut backend).unwrap().result,
        Err(Failure::Indeterminate)
    ));
    let writes = backend.state.borrow().writes;
    io.poll(5100, &mut backend);
    assert_eq!(backend.state.borrow().writes, writes);
}
#[test]
fn stale_epoch_or_project_cannot_open_a_port_after_queueing() {
    let (mut io, p, mut backend, t) = setup(Method::Get);
    submit(&mut io, &p, backend.scope, t, false);
    backend.current = false;
    assert!(matches!(
        io.poll(5001, &mut backend).unwrap().result,
        Err(Failure::Denied)
    ));
    assert_eq!(backend.state.borrow().opens, 0);
}
#[test]
fn four_slots_are_shared_by_jobs_and_unconsumed_receipts() {
    let (mut io, p, mut backend, t) = setup(Method::Get);
    for operation in 1..=4 {
        submit(&mut io, &p, backend.scope, Ticket { operation, ..t }, false);
    }
    assert!(
        io.host(backend.scope, &p, 5000)
            .unwrap()
            .submit(
                Ticket { operation: 5, ..t },
                Effect::Request {
                    request: Id(4),
                    input: Value::Null,
                    mutation: false
                }
            )
            .is_err()
    );
    for operation in 1..=4 {
        assert_eq!(
            io.cancel_scoped(backend.scope, Ticket { operation, ..t }),
            Cancellation::Cancelled
        );
    }
    assert!(
        io.host(backend.scope, &p, 5000)
            .unwrap()
            .submit(
                Ticket { operation: 5, ..t },
                Effect::Request {
                    request: Id(4),
                    input: Value::Null,
                    mutation: false
                }
            )
            .is_err()
    );
    for _ in 0..4 {
        assert!(io.poll(5000, &mut backend).is_some());
    }
    submit(
        &mut io,
        &p,
        backend.scope,
        Ticket { operation: 5, ..t },
        false,
    );
}
#[test]
fn notification_completion_requires_register_and_publish_commit() {
    let (mut io, p, mut backend, t) = setup(Method::Get);
    io.host(backend.scope, &p, 5000)
        .unwrap()
        .submit(
            t,
            Effect::Notify {
                title: Text::literal("Notice"),
                body: Value::Text("Ready".into()),
            },
        )
        .unwrap();
    assert_eq!(backend.state.borrow().notifications, 0);
    assert!(io.poll(5001, &mut backend).is_none());
    assert!(io.poll(5002, &mut backend).is_none());
    backend.notify_ready = true;
    assert!(io.poll(5003, &mut backend).is_none());
    assert!(backend.state.borrow().published);
    assert_eq!(
        io.poll(5004, &mut backend).unwrap().result,
        Ok(Value::Boolean(true))
    );
}
#[test]
fn clock_and_mutation_flags_are_fenced_before_admission() {
    let (mut io, p, backend, t) = setup(Method::Post);
    assert!(
        io.host(backend.scope, &p, 5000)
            .unwrap()
            .submit(
                t,
                Effect::Request {
                    request: Id(4),
                    input: Value::Null,
                    mutation: false
                }
            )
            .is_err()
    );
    assert!(io.host(backend.scope, &p, 4999).is_err());
    assert_eq!(io.pending(), 0);
}

#[test]
fn identical_tickets_from_other_instances_never_cancel_or_deny_each_other() {
    let (mut io, p, mut backend, t) = setup(Method::Get);
    let first = backend.scope;
    let mut second = first;
    second.instance.generation += 1;
    submit(&mut io, &p, first, t, false);
    submit(&mut io, &p, second, t, false);
    assert_eq!(io.pending(), 2);
    let mut stale = first;
    stale.revision += 1;
    assert_eq!(io.cancel_scoped(stale, t), Cancellation::Cancelled);
    assert_eq!(io.pending(), 2);
    assert_eq!(io.cancel_scoped(second, t), Cancellation::Cancelled);
    assert_eq!(io.pending(), 1);
    let receipt = io.poll(5000, &mut backend).unwrap();
    assert_eq!(receipt.scope, second);
    assert!(io.poll(5001, &mut backend).is_none());
    assert_eq!(backend.state.borrow().opens, 1);
}
