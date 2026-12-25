use ogen_t40_port::scanout::update::{
    BASE, Error, FRAME_BYTES, ORIGINAL, Progress, Register, SPARE, UpdateLease,
};

#[path = "support/display_model.rs"]
mod display_model;
use display_model::topology;

#[path = "support/scanout_bus.rs"]
mod scanout_bus;
use scanout_bus::{Bus, IDLE, RUNNING};

fn lease() -> UpdateLease {
    UpdateLease::new(topology(None, None).unwrap(), 100).unwrap()
}
fn ready() -> (UpdateLease, Bus) {
    let (mut l, mut b) = (lease(), Bus::default());
    l.verify(&mut b).unwrap();
    (l, b)
}
fn drain(l: &mut UpdateLease, b: &mut Bus, tick: u64) {
    b.flow = IDLE;
    b.running = false;
    assert_eq!(l.poll_idle(b, tick), Ok(false));
    assert_eq!(l.poll_idle(b, tick + 1), Ok(true));
}
fn complete(l: &mut UpdateLease, b: &mut Bus, tick: u64) {
    assert_eq!(l.frame(b, 0x4003, tick), Ok(Progress::Pending));
    assert!(matches!(
        l.frame(b, 0x4003, tick + 1),
        Ok(Progress::Resumed(_))
    ));
}
fn switch(l: &mut UpdateLease, b: &mut Bus, tick: u64) {
    l.select_spare(b, tick).unwrap();
    drain(l, b, tick + 1);
    l.publish(b, tick + 3).unwrap();
}
fn restore(l: &mut UpdateLease, b: &mut Bus, tick: u64) {
    if l.addresses_may_have_changed() {
        l.restore_addresses(b, tick).unwrap();
        drain(l, b, tick + 1);
        l.publish(b, tick + 3).unwrap();
    } else {
        l.resume_unchanged(b, tick + 3).unwrap();
    }
    assert!(!l.safe());
    complete(l, b, tick + 4);
    assert!(l.safe());
    assert_eq!(b.addresses, ORIGINAL);
    assert_eq!(b.enable, 1);
}
#[test]
fn both_readers_drain_before_publication_then_two_fresh_frames_are_required() {
    let (mut l, mut b) = ready();
    l.select_spare(&mut b, 10).unwrap();
    for tick in 11..15 {
        assert_eq!(l.poll_idle(&mut b, tick), Ok(false));
        assert_eq!(b.addresses, ORIGINAL);
    }
    drain(&mut l, &mut b, 15);
    assert_eq!(b.addresses, ORIGINAL);
    l.publish(&mut b, 17).unwrap();
    assert_eq!(b.addresses, [SPARE; 2]);
    complete(&mut l, &mut b, 18);
    assert!(!l.safe());
    restore(&mut l, &mut b, 30);
    assert!(core::mem::size_of::<UpdateLease>() <= 96);
}
#[test]
fn unknown_topology_and_foreign_addresses_are_refused_before_writes() {
    for n in [2, 3, 4, 5, 7, 8, 9, 10, 11, 22, 23, 24, 25, 26] {
        assert!(topology(Some(n), None).is_err());
    }
    for n in [
        0, 1, 4, 5, 6, 7, 8, 9, 10, 13, 14, 18, 19, 20, 21, 22, 23, 24, 37,
    ] {
        assert!(topology(None, Some(n)).is_err());
    }
    for field in 0..4 {
        let (mut l, mut b) = (lease(), Bus::default());
        match field {
            0 => b.addresses[0] = SPARE,
            1 => b.enable = 3,
            2 => b.irq = 2,
            _ => b.bad_config = true,
        }
        assert!(l.verify(&mut b).is_err());
        assert!(b.writes.is_empty());
        assert!(l.safe());
    }
}
#[test]
fn idle_fsm_without_drained_rdmas_cannot_publish() {
    let (mut l, mut b) = ready();
    l.select_spare(&mut b, 10).unwrap();
    for (i, flow) in [1, 2, 0xf0000, 0xf0003, 0x60001, 0xe0001, 0x70002, RUNNING]
        .into_iter()
        .enumerate()
    {
        b.flow = flow;
        assert_eq!(l.poll_idle(&mut b, 11 + i as u64), Ok(false));
    }
    assert_eq!(b.addresses, ORIGINAL);
    assert_eq!(l.publish(&mut b, 20), Err(Error::Ownership));
    restore(&mut l, &mut b, 30);
}
#[test]
fn duplicate_idle_ticks_and_aba_idle_do_not_complete_stop() {
    let (mut l, mut b) = ready();
    l.select_spare(&mut b, 10).unwrap();
    b.flow = IDLE;
    b.running = false;
    assert_eq!(l.poll_idle(&mut b, 11), Ok(false));
    assert_eq!(l.poll_idle(&mut b, 11), Ok(false));
    b.flow = RUNNING;
    assert_eq!(l.poll_idle(&mut b, 12), Ok(false));
    b.flow = IDLE;
    assert_eq!(l.poll_idle(&mut b, 13), Ok(false));
    assert_eq!(l.poll_idle(&mut b, 14), Ok(true));
}
#[test]
fn elapsed_stop_deadline_and_reversed_clock_latch_failure() {
    for tick in [9, 110, u64::MAX] {
        let (mut l, mut b) = ready();
        l.select_spare(&mut b, 10).unwrap();
        assert!(l.poll_idle(&mut b, tick).is_err());
        b.flow = IDLE;
        assert_eq!(l.poll_idle(&mut b, 11), Err(Error::Ownership));
        assert_eq!(b.addresses, ORIGINAL);
        restore(&mut l, &mut b, 200);
    }
}
#[test]
fn frames_cannot_complete_before_restart_or_with_stale_time() {
    for tick in [9, 10, 13, 110, u64::MAX] {
        let (mut l, mut b) = ready();
        switch(&mut l, &mut b, 10);
        assert!(l.frame(&mut b, 2, tick).is_err());
        assert_eq!(l.frame(&mut b, 2, 14), Err(Error::Ownership));
        restore(&mut l, &mut b, 200);
    }
    let (mut l, mut b) = ready();
    l.select_spare(&mut b, 10).unwrap();
    assert_eq!(l.frame(&mut b, 2, 11), Err(Error::Ownership));
    assert_eq!(b.addresses, ORIGINAL);
}
#[test]
fn all_frame_errors_latch_even_if_next_event_is_clean() {
    for bit in [2, 5, 6, 7, 8, 9, 10, 11, 12, 13] {
        let (mut l, mut b) = ready();
        switch(&mut l, &mut b, 10);
        assert_eq!(l.frame(&mut b, 2 | (1 << bit), 14), Err(Error::Frame));
        assert_eq!(l.frame(&mut b, 2, 15), Err(Error::Ownership));
        restore(&mut l, &mut b, 30);
    }
}
#[test]
fn partial_and_lost_write_acknowledgements_keep_restoration_intent() {
    for before in [false, true] {
        for failed in 1..=5 {
            let (mut l, mut b) = ready();
            b.fail_at = Some(failed);
            b.fail_before = before;
            let result = l.select_spare(&mut b, 10).and_then(|()| {
                drain(&mut l, &mut b, 11);
                l.publish(&mut b, 13)
            });
            assert_eq!(result, Err(Error::Transport));
            assert!(!l.safe());
            b.fail_at = None;
            restore(&mut l, &mut b, 30);
        }
    }
}
#[test]
fn ignored_stop_address_or_resume_writes_cannot_pass() {
    for ignored in [1, 3, 4, 5] {
        let (mut l, mut b) = ready();
        b.ignore_at = Some(ignored);
        let result = l.select_spare(&mut b, 10).and_then(|()| {
            drain(&mut l, &mut b, 11);
            l.publish(&mut b, 13)
        });
        assert_eq!(result, Err(Error::Readback));
        assert!(!l.safe());
        b.ignore_at = None;
        restore(&mut l, &mut b, 30);
    }
}
#[test]
fn restore_failure_stays_unsafe_until_confirmed_resumed_original_frames() {
    for failed in 6..=10 {
        let (mut l, mut b) = ready();
        switch(&mut l, &mut b, 10);
        complete(&mut l, &mut b, 14);
        b.fail_at = Some(failed);
        let result = l.restore_addresses(&mut b, 30).and_then(|()| {
            drain(&mut l, &mut b, 31);
            l.publish(&mut b, 33)
        });
        assert_eq!(result, Err(Error::Transport));
        assert!(!l.safe());
        b.fail_at = None;
        restore(&mut l, &mut b, 50);
    }
}
#[test]
fn restart_only_cleanup_is_forbidden_after_any_address_write() {
    let (mut l, mut b) = ready();
    switch(&mut l, &mut b, 10);
    assert_eq!(l.resume_unchanged(&mut b, 20), Err(Error::Ownership));
    assert!(!l.safe());
    restore(&mut l, &mut b, 30);
}
#[test]
fn ownership_changes_during_idle_and_resume_are_rejected() {
    for field in 0..4 {
        let (mut l, mut b) = ready();
        l.select_spare(&mut b, 10).unwrap();
        drain(&mut l, &mut b, 11);
        match field {
            0 => b.flow = RUNNING,
            1 => b.enable = 1,
            2 => b.addresses[0] = 0xdead0000,
            _ => b.status = 4,
        }
        let writes = b.writes.len();
        assert!(l.publish(&mut b, 13).is_err());
        assert_eq!(b.writes.len(), writes);
        assert!(!l.safe());
    }
    let (mut l, mut b) = ready();
    switch(&mut l, &mut b, 10);
    b.addresses[0] = 0xdead0000;
    let n = b.writes.len();
    assert!(l.restore_addresses(&mut b, 30).is_err());
    assert_eq!(b.writes.len(), n);
    assert!(!l.safe());
}
#[test]
fn stop_errors_are_not_acknowledged_as_success() {
    let (mut l, mut b) = ready();
    b.status = 4;
    assert_eq!(l.select_spare(&mut b, 10), Err(Error::Frame));
    assert_eq!(b.status, 4);
    assert_eq!(b.addresses, ORIGINAL);
    assert!(!l.safe());
}
#[test]
fn register_scope_forbids_clock_mutex_reset_shadow_and_foreign_memory() {
    for r in [
        Register::InterruptEnable,
        Register::ClockConfiguration,
        Register::Enable,
        Register::Request,
        Register::Reset,
        Register::Sof,
        Register::Modules,
        Register::Sources,
        Register::Flow,
    ] {
        for v in [0, 1, 3, u32::MAX] {
            assert!(!r.writable(v));
        }
    }
    for v in [2, 1 | (1 << 20), 1 | (1 << 21), 1 | (1 << 22), u32::MAX] {
        assert!(!Register::DisplayEnable.writable(v));
    }
    for v in [1, u32::MAX] {
        assert!(!Register::InterruptStatus.writable(v));
    }
    for v in [0, BASE + 4, SPARE + FRAME_BYTES, u32::MAX] {
        assert!(!Register::Layer0.writable(v));
    }
    assert!(UpdateLease::new(topology(None, None).unwrap(), 0).is_err());
    assert!(UpdateLease::new(topology(None, None).unwrap(), u64::MAX).is_err());
}
