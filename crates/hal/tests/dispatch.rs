use gen_hal::dispatch::{Context, Dispatcher, Error, Reservation};

fn all_ready() -> Dispatcher {
    let mut dispatch = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    dispatch
        .configure_required(gen_hal::dispatch::RequiredReservations::NONE)
        .unwrap();
    for context in [
        Context::Ui,
        Context::Resident,
        Context::Interactive,
        Context::Background,
    ] {
        dispatch.enable(context);
        dispatch.wake(context).unwrap();
    }
    dispatch
}

fn all_ready_energy() -> Dispatcher {
    let mut d = Dispatcher::new(
        0,
        [Reservation {
            period_us: 20_000,
            budget_us: 1_000,
        }; 3],
    )
    .unwrap();
    d.configure_required(gen_hal::dispatch::RequiredReservations::NONE)
        .unwrap();
    for context in [
        Context::Ui,
        Context::Resident,
        Context::Interactive,
        Context::Background,
    ] {
        d.enable(context);
        d.wake(context).unwrap();
    }
    d
}

#[test]
fn reservations_preempt_ui_without_starving_it() {
    let mut d = all_ready();
    assert_eq!(d.dispatch(0).unwrap().context, Some(Context::Resident));
    assert_eq!(
        d.dispatch(1_000).unwrap().context,
        Some(Context::Interactive)
    );
    assert_eq!(
        d.dispatch(2_000).unwrap().context,
        Some(Context::Background)
    );
    let ui = d.dispatch(3_000).unwrap();
    assert_eq!(ui.context, Some(Context::Ui));
    assert_eq!(ui.deadline_us, Some(5_000));
    assert_eq!(d.dispatch(5_000).unwrap().context, Some(Context::Resident));
    assert_eq!(d.statistics(Context::Ui).cpu_us, 2_000);
}

#[test]
fn sleeping_ui_lends_idle_cpu_and_wakes_without_new_budget() {
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.enable(Context::Ui);
    d.enable(Context::Background);
    d.wake(Context::Background).unwrap();
    assert_eq!(d.dispatch(0).unwrap().context, Some(Context::Background));
    assert_eq!(
        d.dispatch(1_000).unwrap().context,
        Some(Context::Background)
    );
    assert_eq!(d.dispatch(1_500).unwrap().deadline_us, Some(2_500));
    d.wake(Context::Ui).unwrap();
    assert_eq!(d.dispatch(1_501).unwrap().context, Some(Context::Ui));
    assert_eq!(d.statistics(Context::Background).cpu_us, 1_501);
}

#[test]
fn admission_preserves_cpu_capacity_for_ui() {
    assert!(matches!(
        Dispatcher::new(
            0,
            [Reservation {
                budget_us: 1,
                period_us: 3
            }; 3]
        ),
        Err(Error::InvalidReservation)
    ));
    assert!(
        Dispatcher::new(
            0,
            [Reservation {
                budget_us: 1,
                period_us: 4
            }; 3]
        )
        .is_ok()
    );
}

#[test]
fn idle_has_no_added_periodic_deadline() {
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    for c in [
        Context::Ui,
        Context::Resident,
        Context::Interactive,
        Context::Background,
    ] {
        d.enable(c);
    }
    assert_eq!(d.dispatch(1_000_000).unwrap().deadline_us, None);
    d.sleep(Context::Resident, Some(1_100_000), 1_000_000)
        .unwrap();
    assert_eq!(d.dispatch(1_000_001).unwrap().deadline_us, Some(1_100_000));
    assert_eq!(
        d.dispatch(1_100_000).unwrap().context,
        Some(Context::Resident)
    );
    d.sleep(Context::Resident, None, 1_100_010).unwrap();
    assert_eq!(d.dispatch(1_100_010).unwrap().deadline_us, None);
}

#[test]
fn irq_and_other_context_time_do_not_consume_application_cpu() {
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.enable(Context::Background);
    d.wake(Context::Background).unwrap();
    d.dispatch(0).unwrap();
    d.pause(100).unwrap();
    d.dispatch(2_100).unwrap();
    d.pause(2_200).unwrap();
    assert_eq!(d.statistics(Context::Background).cpu_us, 200);
    assert_eq!(d.statistics(Context::Background).overrun_us, 0);
}

#[test]
fn wake_does_not_replenish_exhausted_credit() {
    let mut d = all_ready();
    d.dispatch(0).unwrap();
    d.sleep(Context::Resident, None, 1_000).unwrap();
    d.wake(Context::Resident).unwrap();
    assert_eq!(
        d.dispatch(1_000).unwrap().context,
        Some(Context::Interactive)
    );
}

#[test]
fn late_dispatch_accounts_across_many_windows_without_iteration() {
    let mut d = all_ready();
    d.dispatch(0).unwrap();
    let decision = d.dispatch(51_200).unwrap();
    assert_eq!(decision.context, Some(Context::Interactive));
    assert_eq!(d.statistics(Context::Resident).cpu_us, 51_200);
    assert_eq!(d.statistics(Context::Resident).overrun_us, 40_200);
}

#[test]
fn heap_owner_excludes_only_other_heap_context() {
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    for c in [
        Context::Ui,
        Context::Resident,
        Context::Interactive,
        Context::Background,
    ] {
        d.enable(c);
    }
    d.wake(Context::Background).unwrap();
    d.dispatch(0).unwrap();
    assert!(d.pin_heap(Context::Background));
    d.wake(Context::Ui).unwrap();
    d.wake(Context::Resident).unwrap();
    assert_eq!(d.dispatch(100).unwrap().context, Some(Context::Resident));
    assert_eq!(
        d.dispatch(1_100).unwrap().context,
        Some(Context::Background)
    );
    assert!(d.unpin_heap(Context::Background));
    assert_eq!(d.dispatch(2_000).unwrap().context, Some(Context::Ui));
}

#[test]
fn invalid_clock_and_disabled_contexts_fail_closed() {
    let mut d = all_ready();
    d.dispatch(10).unwrap();
    assert_eq!(d.dispatch(9), Err(Error::TimeRegressed));
    d.disable(Context::Resident, 10).unwrap();
    assert_eq!(d.wake(Context::Resident), Err(Error::Disabled));
    assert_eq!(d.dispatch(11).unwrap().context, Some(Context::Interactive));
    assert!(matches!(
        Dispatcher::new(
            0,
            [Reservation {
                period_us: 1,
                budget_us: 1
            }; 3]
        ),
        Err(Error::InvalidReservation)
    ));
}

#[test]
fn energy_aggregate_caps_all_normal_contexts_and_wake_cannot_reset_credit() {
    let mut d = all_ready_energy();
    d.set_energy_saver(true, 0).unwrap();
    d.dispatch(0).unwrap();
    let exhausted = d.dispatch(30_000).unwrap();
    assert_eq!(exhausted.context, None);
    assert_eq!(exhausted.deadline_us, Some(100_000));
    for c in [
        Context::Ui,
        Context::Resident,
        Context::Interactive,
        Context::Background,
    ] {
        d.wake(c).unwrap();
    }
    d.set_energy_saver(true, 40_000).unwrap();
    assert_eq!(d.dispatch(40_000).unwrap().context, None);
    assert_eq!(d.admit_ui(99_999).unwrap(), Some(100_000));
    assert!(d.dispatch(100_000).unwrap().context.is_some());
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 30_000);
}

#[test]
fn energy_excludes_irq_idle_and_keeps_heap_completion_and_clock_failure_safe() {
    let mut d = all_ready_energy();
    d.set_energy_saver(true, 0).unwrap();
    d.dispatch(0).unwrap();
    d.pause(500).unwrap();
    d.dispatch(10_500).unwrap();
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 500);
    d.set_energy_saver(false, 10_500).unwrap();
    assert!(d.energy_statistics().is_none());

    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.enable(Context::Background);
    d.enable(Context::Ui);
    d.configure_required(gen_hal::dispatch::RequiredReservations::NONE)
        .unwrap();
    d.wake(Context::Background).unwrap();
    d.set_energy_saver(true, 0).unwrap();
    d.dispatch(0).unwrap();
    assert!(d.pin_heap(Context::Background));
    assert_eq!(
        d.dispatch(31_000).unwrap().context,
        Some(Context::Background)
    );
    assert!(d.unpin_heap(Context::Background));
    assert_eq!(d.dispatch(31_000).unwrap().context, None);
    assert_eq!(d.energy_statistics().unwrap().overrun_us, 1_000);
    assert_eq!(d.admit_ui(30_000), Err(Error::TimeRegressed));
}

#[test]
fn energy_idle_never_adds_a_replenishment_wakeup_without_work() {
    println!(
        "ENERGY_DISPATCHER bytes={}",
        core::mem::size_of::<Dispatcher>()
    );
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.enable(Context::Ui);
    d.configure_required(gen_hal::dispatch::RequiredReservations::NONE)
        .unwrap();
    d.set_energy_saver(true, 0).unwrap();
    assert_eq!(d.dispatch(1_000_000).unwrap().deadline_us, None);
}

#[test]
fn energy_late_work_debt_survives_multiple_windows_without_hidden_credit() {
    let mut d = all_ready_energy();
    d.set_energy_saver(true, 0).unwrap();
    d.dispatch(0).unwrap();
    // A deliberately late safe point consumes 200ms. Only 60ms of quota has
    // elapsed, so the excess cannot be forgotten at the next 100ms boundary.
    assert_eq!(d.dispatch(200_000).unwrap().context, None);
    assert_eq!(d.admit_ui(300_000).unwrap(), Some(600_000));
    assert_eq!(d.admit_ui(599_999).unwrap(), Some(600_000));
    assert_eq!(d.admit_ui(600_000).unwrap(), None);
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 200_000);
    assert_eq!(d.energy_statistics().unwrap().overrun_us, 110_000);
}

#[test]
fn energy_admission_refuses_unknown_or_unschedulable_critical_reservations() {
    use gen_hal::dispatch::{EnergyDenial, RequiredReservations};
    assert_eq!(
        RequiredReservations::Unspecified.admit(),
        Err(EnergyDenial::Unspecified)
    );
    assert_eq!(RequiredReservations::NONE.admit(), Ok(0));
    let critical = Reservation {
        period_us: 5_000,
        budget_us: 1_000,
    };
    assert_eq!(
        RequiredReservations::Declared([Some(critical), None, None]).admit(),
        Ok(200_000)
    );
    assert_eq!(
        RequiredReservations::Declared([Some(critical), Some(critical), None]).admit(),
        Err(EnergyDenial::InsufficientCapacity)
    );
    assert_eq!(
        RequiredReservations::Declared([
            Some(Reservation {
                period_us: 0,
                budget_us: 0
            }),
            None,
            None
        ])
        .admit(),
        Err(EnergyDenial::Invalid)
    );
}

#[test]
fn irq_continuations_are_charged_until_the_safe_point_and_idle_has_no_cpu_debt() {
    let mut d = all_ready_energy();
    d.set_energy_saver(true, 0).unwrap();
    d.resume_continuation(Context::Ui, 0).unwrap();
    d.pause(30_000).unwrap();
    assert_eq!(
        d.schedule(30_020, false, false).unwrap().context,
        Some(Context::Ui)
    );
    // This is the kernel IRQ -> interrupted UI continuation path, including
    // actual time after quota exhaustion rather than a single late model poll.
    d.pause(90_020).unwrap();
    assert_eq!(d.admit_ui(90_020).unwrap(), Some(300_000));
    d.sleep(Context::Ui, Some(300_000), 90_020).unwrap();
    assert_eq!(
        d.schedule(90_020, true, false).unwrap().context,
        Some(Context::Idle)
    );
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 90_000);
    assert_eq!(d.energy_statistics().unwrap().overrun_us, 60_000);
    // Idle is never admitted and cannot acquire work or fresh CPU credit.
    d.enable(Context::Idle);
    assert_eq!(d.wake(Context::Idle), Err(Error::Disabled));
    assert_eq!(
        d.resume_continuation(Context::Idle, 90_020),
        Err(Error::Disabled)
    );
    d.pause(299_999).unwrap();
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 90_000);
    assert_eq!(d.admit_ui(299_999).unwrap(), Some(300_000));
    assert_eq!(d.admit_ui(300_000).unwrap(), None);
}

#[test]
fn owner_registry_binds_runtime_critical_admission_and_preserves_deadlines_with_debt() {
    use gen_hal::dispatch::{EnergyDenial, RequiredReservations};
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.enable(Context::Ui);
    assert_eq!(
        d.set_energy_saver(true, 0),
        Err(Error::EnergyDenied(EnergyDenial::Unspecified))
    );
    let critical = Reservation {
        period_us: 10_000,
        budget_us: 1_000,
    };
    d.configure_required(RequiredReservations::Declared([Some(critical), None, None]))
        .unwrap();
    assert_eq!(
        d.install(Context::Resident, critical, false, 0),
        Err(Error::EnergyDenied(EnergyDenial::OwnerMismatch))
    );
    assert_eq!(
        d.install(
            Context::Resident,
            Dispatcher::DEFAULT_RESERVATIONS[0],
            true,
            0
        ),
        Err(Error::EnergyDenied(EnergyDenial::OwnerMismatch))
    );
    d.install(Context::Resident, critical, true, 0).unwrap();
    assert!(d.owner_reservation(Context::Resident).unwrap().critical);
    assert_eq!(
        d.install(Context::Resident, critical, true, 0),
        Err(Error::AlreadyInstalled)
    );
    d.set_energy_saver(true, 0).unwrap();
    assert_eq!(
        d.install(Context::Interactive, critical, true, 0),
        Err(Error::EnergyDenied(EnergyDenial::OwnerMismatch))
    );
    d.wake(Context::Ui).unwrap();
    d.dispatch(0).unwrap();
    d.pause(30_000).unwrap();
    d.wake(Context::Resident).unwrap();
    // A declared hardware owner still receives its bounded 1ms. Its cost is
    // charged to the common envelope and repaid before further ordinary UI.
    assert_eq!(d.dispatch(30_000).unwrap().context, Some(Context::Resident));
    assert_eq!(d.dispatch(31_000).unwrap().context, None);
    assert_eq!(d.energy_statistics().unwrap().cpu_us, 31_000);
    assert_eq!(d.energy_statistics().unwrap().overrun_us, 1_000);
    assert_eq!(d.dispatch(39_999).unwrap().context, None);
    assert_eq!(d.dispatch(40_000).unwrap().context, Some(Context::Resident));
    assert_eq!(
        d.configure_required(RequiredReservations::NONE),
        Err(Error::AlreadyInstalled)
    );
    d.disable(Context::Resident, 40_000).unwrap();
    assert_eq!(
        d.install(Context::Resident, critical, true, 40_000),
        Err(Error::AlreadyInstalled)
    );
}

#[test]
fn normal_mode_can_admit_real_critical_owners_whose_needs_refuse_economy() {
    use gen_hal::dispatch::{EnergyDenial, RequiredReservations};
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    let critical = Reservation {
        period_us: 5_000,
        budget_us: 1_000,
    };
    d.configure_required(RequiredReservations::Declared([
        Some(critical),
        Some(critical),
        None,
    ]))
    .unwrap();
    d.install(Context::Resident, critical, true, 0).unwrap();
    d.install(Context::Interactive, critical, true, 0).unwrap();
    assert_eq!(
        d.set_energy_saver(true, 0),
        Err(Error::EnergyDenied(EnergyDenial::InsufficientCapacity))
    );
    d.wake(Context::Resident).unwrap();
    assert_eq!(d.dispatch(0).unwrap().context, Some(Context::Resident));
}

#[test]
fn effective_best_effort_reservations_must_also_leave_capacity_for_ui() {
    use gen_hal::dispatch::EnergyDenial;
    let mut d = all_ready();
    assert_eq!(
        d.set_energy_saver(true, 0),
        Err(Error::EnergyDenied(EnergyDenial::InsufficientCapacity))
    );
    let mut d = Dispatcher::new(0, Dispatcher::DEFAULT_RESERVATIONS).unwrap();
    d.configure_required(gen_hal::dispatch::RequiredReservations::NONE)
        .unwrap();
    d.enable(Context::Ui);
    d.install(
        Context::Background,
        Dispatcher::DEFAULT_RESERVATIONS[2],
        false,
        0,
    )
    .unwrap();
    assert_eq!(d.energy_admission(), Ok(100_000));
    d.set_energy_saver(true, 0).unwrap();
    assert_eq!(
        d.install(
            Context::Resident,
            Dispatcher::DEFAULT_RESERVATIONS[0],
            false,
            0
        ),
        Err(Error::EnergyDenied(EnergyDenial::InsufficientCapacity))
    );
    assert_eq!(d.wake(Context::Resident), Err(Error::Disabled));
    assert!(!d.enable(Context::Resident));
}
