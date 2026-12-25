use gen_system::{Error, assistant::*};
const REQUIREMENTS: Requirements = Requirements {
    memory_bytes: 16 * 1024 * 1024,
    cpu_millis_per_second: 100,
    execution: Execution::Cpu,
    voice: true,
    max_step_us: 1_000,
};
const BUDGET: Budget = Budget {
    memory_bytes: 32 * 1024 * 1024,
    cpu_millis_per_second: 200,
    accelerator: false,
    microphone: true,
    isolation: Isolation::UserTask,
    max_step_us: 1_000,
};
const CONSENT: Consent = Consent {
    enabled: true,
    microphone: true,
};
fn environment(now_ms: u64) -> Environment {
    Environment {
        budget: BUDGET,
        consent: CONSENT,
        unlocked: true,
        security_epoch: 4,
        now_ms,
    }
}
/// Host contract instrument, not a production isolated executor or vocal engine.
struct TestExecutor {
    cpu: u64,
    cost: u64,
    pending: bool,
    fail_stop: bool,
    suspends: u32,
}
impl Default for TestExecutor {
    fn default() -> Self {
        Self {
            cpu: 0,
            cost: 100,
            pending: false,
            fail_stop: false,
            suspends: 0,
        }
    }
}
impl Executor for TestExecutor {
    fn isolation(&self) -> Isolation {
        Isolation::UserTask
    }
    fn cpu_time_us(&self) -> u64 {
        self.cpu
    }
    fn execute<P: Provider>(
        &mut self,
        provider: &mut P,
        operation: Operation,
        lease: WorkLease,
    ) -> Result<Step<P::Proposal>, Error> {
        assert!(lease.limit_us() <= MAX_STEP_US);
        self.cpu += self.cost;
        match operation {
            Operation::Begin => {
                provider.begin(lease.ticket())?;
                Ok(Step::Begun)
            }
            Operation::Poll => {
                if self.pending {
                    Ok(Step::Pending)
                } else {
                    Ok(provider
                        .poll(lease.ticket())?
                        .map_or(Step::Pending, Step::Proposal))
                }
            }
        }
    }
    fn suspend<P: Provider>(&mut self, _: &mut P) -> Result<(), Error> {
        self.suspends += 1;
        Ok(())
    }
    fn stop<P: Provider>(&mut self, provider: &mut P) -> Result<(), Error> {
        provider.cancel();
        if self.fail_stop {
            Err(Error::Unavailable)
        } else {
            Ok(())
        }
    }
}
#[derive(Default)]
struct Model {
    begins: usize,
    polls: usize,
    cancels: usize,
}
impl Provider for Model {
    type Proposal = u32;
    fn requirements(&self) -> Requirements {
        REQUIREMENTS
    }
    fn begin(&mut self, _: Ticket) -> Result<(), Error> {
        self.begins += 1;
        Ok(())
    }
    fn poll(&mut self, _: Ticket) -> Result<Option<u32>, Error> {
        self.polls += 1;
        Ok(Some(7))
    }
    fn cancel(&mut self) {
        self.cancels += 1;
    }
}
#[test]
fn hardware_and_voice_consent_are_separate_from_the_engine_name() {
    let controller = Controller::default();
    assert_eq!(
        controller.projection(None, BUDGET, CONSENT, true),
        Projection::UNAVAILABLE
    );
    assert_eq!(
        controller.projection(Some(REQUIREMENTS), BUDGET, CONSENT, false),
        Projection::UNAVAILABLE
    );
    assert!(
        !Requirements {
            execution: Execution::Accelerator,
            ..REQUIREMENTS
        }
        .fits(BUDGET)
    );
    assert!(!REQUIREMENTS.fits(Budget {
        memory_bytes: 1,
        ..BUDGET
    }));
    let missing = Consent {
        microphone: false,
        ..CONSENT
    };
    let projection = controller.projection(Some(REQUIREMENTS), BUDGET, missing, true);
    assert_eq!(projection.availability, Availability::NeedsConsent);
    assert!(!projection.replaces_home_search());
}
#[test]
fn a_proposal_stops_capture_and_needs_the_separate_action_review() {
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor::default();
    let ticket = controller
        .begin(&mut model, &mut executor, environment(0), 1000)
        .unwrap();
    assert_eq!(
        controller.poll(&mut model, &mut executor, ticket, environment(1)),
        Ok(Some(7))
    );
    assert_eq!(model.cancels, 1);
    assert_eq!(
        controller.poll(&mut model, &mut executor, ticket, environment(2)),
        Err(Error::Busy)
    );
    assert_eq!(model.polls, 1);
    controller.cancel(&mut model, &mut executor);
    assert_eq!(
        controller
            .projection(Some(REQUIREMENTS), BUDGET, CONSENT, true)
            .availability,
        Availability::Ready
    );
}
#[test]
fn lock_epoch_change_timeout_and_clock_rollback_revoke_without_polling_the_provider() {
    for (epoch, unlocked, now) in [(8, true, 1), (4, false, 1), (4, true, 1000)] {
        let mut controller = Controller::default();
        let mut model = Model::default();
        let mut executor = TestExecutor::default();
        let ticket = controller
            .begin(&mut model, &mut executor, environment(0), 1000)
            .unwrap();
        assert_eq!(
            controller.poll(
                &mut model,
                &mut executor,
                ticket,
                Environment {
                    security_epoch: epoch,
                    unlocked,
                    ..environment(now)
                }
            ),
            Err(Error::Denied)
        );
        assert_eq!(model.polls, 0);
        assert_eq!(model.cancels, 1);
    }
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor::default();
    let ticket = controller
        .begin(&mut model, &mut executor, environment(10), 1000)
        .unwrap();
    assert_eq!(
        controller.poll(&mut model, &mut executor, ticket, environment(9)),
        Err(Error::Denied)
    );
    assert_eq!(model.polls, 0);
}
#[test]
fn a_late_old_ticket_does_not_cancel_the_current_request() {
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor::default();
    let old = controller
        .begin(&mut model, &mut executor, environment(0), 1000)
        .unwrap();
    controller.cancel(&mut model, &mut executor);
    let current = controller
        .begin(&mut model, &mut executor, environment(1), 1000)
        .unwrap();
    assert_eq!(
        controller.poll(&mut model, &mut executor, old, environment(2)),
        Err(Error::Denied)
    );
    assert_eq!(model.cancels, 1);
    assert_eq!(
        controller.poll(&mut model, &mut executor, current, environment(3)),
        Ok(Some(7))
    );
}

#[test]
fn absence_of_an_isolated_executor_and_unbounded_steps_never_admit_a_model() {
    assert!(!REQUIREMENTS.fits(Budget {
        isolation: Isolation::Unavailable,
        ..BUDGET
    }));
    assert!(!REQUIREMENTS.fits(Budget {
        max_step_us: MAX_STEP_US + 1,
        ..BUDGET
    }));
    assert!(
        !Requirements {
            max_step_us: 0,
            ..REQUIREMENTS
        }
        .fits(BUDGET)
    );
    assert!(
        !Requirements {
            max_step_us: 1_001,
            ..REQUIREMENTS
        }
        .fits(BUDGET)
    );
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor::default();
    assert_eq!(
        controller.begin(
            &mut model,
            &mut executor,
            Environment {
                budget: Budget {
                    isolation: Isolation::Unavailable,
                    ..BUDGET
                },
                ..environment(0)
            },
            1000
        ),
        Err(Error::Invalid)
    );
    assert_eq!(model.begins, 0);
    assert_eq!(executor.cpu, 0);
}

#[test]
fn actual_cpu_cost_suspends_without_polling_and_cancel_or_rebegin_cannot_reset_credit() {
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor {
        cost: 1_000,
        pending: true,
        ..TestExecutor::default()
    };
    let ticket = controller
        .begin(&mut model, &mut executor, environment(0), 10_000)
        .unwrap();
    for now in 1..100 {
        assert_eq!(
            controller.poll(&mut model, &mut executor, ticket, environment(now)),
            Ok(None)
        );
    }
    assert_eq!(executor.cpu, 100_000);
    assert_eq!(
        controller.poll(&mut model, &mut executor, ticket, environment(100)),
        Err(Error::Busy)
    );
    assert_eq!(executor.cpu, 100_000);
    assert_eq!(executor.suspends, 1);
    assert_eq!(controller.resume_at_ms(), Some(1_000));
    assert_eq!(
        controller
            .projection(Some(REQUIREMENTS), BUDGET, CONSENT, true)
            .phase,
        Phase::SuspendedBudget
    );
    controller.cancel(&mut model, &mut executor);
    assert_eq!(
        controller.resume_at_ms(),
        None,
        "cancelled work has no idle wake, while CPU debt survives"
    );
    assert_eq!(
        controller.begin(&mut model, &mut executor, environment(101), 10_000),
        Err(Error::Busy)
    );
    assert_eq!(model.begins, 1);
    assert_eq!(executor.cpu, 100_000);
    controller
        .begin(&mut model, &mut executor, environment(1_000), 10_000)
        .unwrap();
    assert_eq!(executor.cpu, 101_000);
}

#[test]
fn registry_and_private_preferences_are_bounded_and_do_not_provide_execution_authority() {
    let mut registry = Registry::default();
    assert!(registry.is_empty());
    assert_eq!(
        registry.register(ProviderId([0; 16]), REQUIREMENTS, BUDGET),
        Err(Error::Invalid)
    );
    assert_eq!(
        registry.register(ProviderId([1; 16]), REQUIREMENTS, Budget::UNAVAILABLE),
        Err(Error::Unavailable)
    );
    let first = registry
        .register(ProviderId([1; 16]), REQUIREMENTS, BUDGET)
        .unwrap();
    let current = registry
        .register(ProviderId([1; 16]), REQUIREMENTS, BUDGET)
        .unwrap();
    assert!(!registry.current(first));
    assert!(registry.current(current));
    for n in 2..=4 {
        registry
            .register(ProviderId([n; 16]), REQUIREMENTS, BUDGET)
            .unwrap();
    }
    assert_eq!(registry.len(), PROVIDER_CAPACITY);
    assert_eq!(
        registry.register(ProviderId([5; 16]), REQUIREMENTS, BUDGET),
        Err(Error::Capacity)
    );
    registry.retire(first.id);
    assert!(!registry.current(current));
    assert_eq!(registry.len(), 3);
    assert_eq!(
        Controller::default().projection(None, BUDGET, CONSENT, true),
        Projection::UNAVAILABLE
    );
    for enabled in [false, true] {
        for voice in [false, true] {
            let preferences = Preferences { enabled, voice };
            assert_eq!(Preferences::decode(&preferences.encode()), Ok(preferences));
        }
    }
    let mut invalid = Preferences::default().encode();
    invalid[5] = 4;
    assert_eq!(Preferences::decode(&invalid), Err(Error::Invalid));
    invalid = Preferences::default().encode();
    invalid[15] = 1;
    assert_eq!(Preferences::decode(&invalid), Err(Error::Invalid));
    assert!(core::mem::size_of::<Registry>() <= 256);
}

struct OwnedRunner {
    model: Model,
    executor: TestExecutor,
}
impl Runner for OwnedRunner {
    type Proposal = u32;
    fn requirements(&self) -> Requirements {
        self.model.requirements()
    }
    fn isolation(&self) -> Isolation {
        self.executor.isolation()
    }
    fn cpu_time_us(&self) -> u64 {
        self.executor.cpu_time_us()
    }
    fn execute(&mut self, operation: Operation, lease: WorkLease) -> Result<Step<u32>, Error> {
        self.executor.execute(&mut self.model, operation, lease)
    }
    fn suspend(&mut self) -> Result<(), Error> {
        self.executor.suspend(&mut self.model)
    }
    fn stop(&mut self) -> Result<(), Error> {
        self.executor.stop(&mut self.model)
    }
}
#[test]
fn object_safe_service_runner_stops_before_review_and_old_completion_cannot_resume_it() {
    let mut runner: Box<dyn Runner<Proposal = u32>> = Box::new(OwnedRunner {
        model: Model::default(),
        executor: TestExecutor::default(),
    });
    let mut controller = Controller::default();
    let ticket = controller
        .begin_runner(runner.as_mut(), environment(0), 1000)
        .unwrap();
    assert_eq!(
        controller.poll_runner(runner.as_mut(), ticket, environment(1)),
        Ok(Some(7))
    );
    assert_eq!(
        controller
            .projection(Some(REQUIREMENTS), BUDGET, CONSENT, true)
            .phase,
        Phase::Review
    );
    assert_eq!(controller.resume_at_ms(), None);
    assert!(!controller.finish_review(Ticket {
        generation: ticket.generation + 1,
        ..ticket
    }));
    assert!(controller.finish_review(ticket));
    assert_eq!(controller.deadline_ms(), None);
    assert_eq!(
        controller
            .projection(Some(REQUIREMENTS), BUDGET, CONSENT, true)
            .phase,
        Phase::Idle
    );
    assert_eq!(runner.next_deadline_ms(), None);
}

#[test]
fn an_executor_overrun_or_failed_private_retirement_withdraws_readiness() {
    for fail_stop in [false, true] {
        let mut controller = Controller::default();
        let mut model = Model::default();
        let mut executor = TestExecutor {
            fail_stop,
            ..TestExecutor::default()
        };
        let ticket = controller
            .begin(&mut model, &mut executor, environment(0), 10_000)
            .unwrap();
        executor.cost = if fail_stop { 100 } else { 1_001 };
        assert_eq!(
            controller.poll(&mut model, &mut executor, ticket, environment(1)),
            Err(if fail_stop {
                Error::Unavailable
            } else {
                Error::Denied
            })
        );
        assert_eq!(
            controller.projection(Some(REQUIREMENTS), BUDGET, CONSENT, true),
            Projection::UNAVAILABLE
        );
        assert!(controller.faulted());
        assert_eq!(
            controller.begin(&mut model, &mut executor, environment(2), 10_000),
            Err(Error::Denied)
        );
        controller.cancel(&mut model, &mut executor);
        assert!(
            controller.faulted(),
            "cancellation cannot clear containment"
        );
    }
}

#[test]
fn a_live_resource_or_microphone_revocation_stops_before_any_next_step() {
    for revoke_microphone in [false, true] {
        let mut controller = Controller::default();
        let mut model = Model::default();
        let mut executor = TestExecutor::default();
        let ticket = controller
            .begin(&mut model, &mut executor, environment(0), 10_000)
            .unwrap();
        let mut next = environment(1);
        if revoke_microphone {
            next.consent.microphone = false;
        } else {
            next.budget.cpu_millis_per_second = 99;
        }
        assert_eq!(
            controller.poll(&mut model, &mut executor, ticket, next),
            Err(Error::Denied)
        );
        assert_eq!(executor.cpu, 100);
        assert_eq!(model.polls, 0);
        assert_eq!(model.cancels, 1);
    }
}

#[test]
fn an_executor_clock_reset_cannot_reopen_cpu_credit_or_reuse_the_active_request() {
    let mut controller = Controller::default();
    let mut model = Model::default();
    let mut executor = TestExecutor::default();
    let ticket = controller
        .begin(&mut model, &mut executor, environment(0), 1_000)
        .unwrap();
    executor.cpu = 0;
    assert_eq!(
        controller.poll(&mut model, &mut executor, ticket, environment(1)),
        Err(Error::Denied)
    );
    assert_eq!(model.polls, 0);
    assert_eq!(
        controller.projection(Some(REQUIREMENTS), BUDGET, CONSENT, true),
        Projection::UNAVAILABLE
    );
}
