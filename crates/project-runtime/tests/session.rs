use gen_app_contract::Text;
use gen_project_runtime::{Cancellation, Effect, Event, Failure, Host, POLL_WORK, Session, Ticket};
use gen_studio::*;
#[derive(Default)]
struct Adapter {
    pending: Vec<(Ticket, Effect)>,
    cancelled: Vec<Ticket>,
    uncertain: bool,
}
impl Host for Adapter {
    fn submit(&mut self, ticket: Ticket, effect: Effect) -> core::result::Result<(), Failure> {
        self.pending.push((ticket, effect));
        Ok(())
    }
    fn cancel(&mut self, ticket: Ticket) -> Cancellation {
        self.cancelled.push(ticket);
        if self.uncertain {
            Cancellation::Pending
        } else {
            Cancellation::Cancelled
        }
    }
}
fn project(mutation: bool) -> Project {
    let mut p = Project::new([3; 32], "org.test.session", "Session").unwrap();
    p.serial = 8;
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Résultat"),
        kind: ValueType::Integer,
        initial: Value::Integer(0),
        persistent: false,
    });
    p.connections.push(Connection {
        id: Id(5),
        provider: Id(3),
        name: Text::literal("Fixture"),
        transport: Transport::Http,
        host: Text::literal("192.0.2.1"),
        port: 80,
        tls: false,
        allow_cleartext: true,
        authentication: Authentication::None,
    });
    p.requests.push(Request {
        id: Id(6),
        connection: Id(5),
        kind: RequestKind::Http {
            method: if mutation { Method::Post } else { Method::Get },
            path: Text::literal("/fixture"),
        },
        input: Binding::Constant(Value::Null),
        output: Some(Id(4)),
        timeout_ms: 2000,
    });
    p.controllers.push(Controller {
        id: Id(8),
        provider: Id(3),
        name: Text::literal("Charger"),
        steps: vec![
            Step::Request(Id(6)),
            Step::Set {
                memory: Id(4),
                value: Binding::Formula("$4+1".into()),
            },
        ],
    });
    p
}
fn new_session(mutation: bool, preview: bool) -> Session {
    Session::new(Program::compile(project(mutation)).unwrap(), 11, 7, preview).unwrap()
}
#[test]
fn asynchronous_receipts_are_instance_bound_and_do_not_accept_queue_admission_as_success() {
    let mut session = new_session(false, false);
    let mut host = Adapter::default();
    session.start(Id(8), 0).unwrap();
    assert!(session.poll(0, 7, &mut host).unwrap() <= POLL_WORK);
    assert_eq!(session.pending(), 1);
    assert_eq!(session.value(Id(4)).unwrap().value, Value::Integer(0));
    let ticket = host.pending[0].0;
    assert_eq!(
        session.complete(
            Ticket {
                session: 99,
                ..ticket
            },
            Ok(Value::Integer(12)),
            999999
        ),
        Err(Error::Stale)
    );
    session.complete(ticket, Ok(Value::Integer(5)), 1).unwrap();
    assert_eq!(
        session.complete(ticket, Ok(Value::Integer(99)), 1),
        Err(Error::Stale)
    );
    session.poll(1, 7, &mut host).unwrap();
    assert_eq!(session.value(Id(4)).unwrap().value, Value::Integer(6));
    let events: Vec<_> = core::iter::from_fn(|| session.take_event()).collect();
    assert!(events.contains(&Event::Completed(Id(8))));
}
#[test]
fn pending_mutation_cancellation_and_late_uncertainty_are_never_reported_as_plain_timeout() {
    let mut session = new_session(true, false);
    let mut host = Adapter {
        uncertain: true,
        ..Adapter::default()
    };
    session.start(Id(8), 0).unwrap();
    session.poll(0, 7, &mut host).unwrap();
    session.poll(2000, 7, &mut host).unwrap();
    let events: Vec<_> = core::iter::from_fn(|| session.take_event()).collect();
    assert!(events.contains(&Event::Failed {
        controller: Id(8),
        failure: Failure::Indeterminate
    }));
    assert_eq!(host.cancelled.len(), 1);
    let mut session = new_session(true, false);
    let mut host = Adapter::default();
    session.start(Id(8), 0).unwrap();
    session.poll(0, 7, &mut host).unwrap();
    let ticket = host.pending[0].0;
    assert_eq!(
        session.complete(ticket, Err(Failure::Indeterminate), 2001),
        Err(Error::Stale)
    );
    session.poll(2001, 7, &mut host).unwrap();
    assert_eq!(session.value(Id(4)).unwrap().value, Value::Integer(0));
    assert!(core::iter::from_fn(|| session.take_event()).any(|e| e
        == Event::Failed {
            controller: Id(8),
            failure: Failure::Indeterminate
        }));
}
#[test]
fn preview_mutations_are_denied_and_epoch_revocation_cancels_and_erases_private_values() {
    let mut preview = new_session(true, true);
    let mut host = Adapter::default();
    preview.start(Id(8), 0).unwrap();
    preview.poll(0, 7, &mut host).unwrap();
    assert!(host.pending.is_empty());
    assert!(core::iter::from_fn(|| preview.take_event()).any(|e| e
        == Event::Failed {
            controller: Id(8),
            failure: Failure::Denied
        }));
    let mut session = new_session(false, false);
    session.start(Id(8), 0).unwrap();
    session.poll(0, 7, &mut host).unwrap();
    let ticket = host.pending[0].0;
    assert_eq!(session.poll(1, 8, &mut host), Err(Error::Stale));
    assert_eq!(host.cancelled, vec![ticket]);
    assert_eq!(
        session.complete(ticket, Ok(Value::Integer(3)), 1),
        Err(Error::Stale)
    );
    session.revoke(&mut host);
    assert_eq!(session.value(Id(4)).unwrap().value, Value::Null);
    assert_eq!(session.resume(8), Err(Error::Stale));
}

#[test]
fn suspended_write_keeps_uncertainty_through_rebind_without_replay() {
    let mut session = new_session(true, false);
    let mut host = Adapter {
        uncertain: true,
        ..Adapter::default()
    };
    session.start(Id(8), 0).unwrap();
    session.poll(0, 7, &mut host).unwrap();
    let old = host.pending[0].0;
    session.suspend(&mut host);
    assert_eq!(host.cancelled, vec![old]);
    assert_eq!(session.pending(), 0);
    session.rebind(12, 7).unwrap();
    assert_eq!(
        session.complete(old, Ok(Value::Integer(100)), 1),
        Err(Error::Stale)
    );
    session.poll(1, 7, &mut host).unwrap();
    assert_eq!(
        host.pending.len(),
        1,
        "suspension never replays a submitted write"
    );
    assert_eq!(session.value(Id(4)).unwrap().value, Value::Integer(0));
    assert!(
        core::iter::from_fn(|| session.take_event()).any(|event| event
            == Event::Failed {
                controller: Id(8),
                failure: Failure::Indeterminate
            })
    );
    let mut read = new_session(false, false);
    let mut host = Adapter {
        uncertain: true,
        ..Adapter::default()
    };
    read.start(Id(8), 0).unwrap();
    read.poll(0, 7, &mut host).unwrap();
    read.suspend(&mut host);
    assert!(
        !core::iter::from_fn(|| read.take_event()).any(|event| matches!(
            event,
            Event::Failed {
                failure: Failure::Indeterminate,
                ..
            }
        )),
        "an interrupted read is not an uncertain mutation"
    );
}
