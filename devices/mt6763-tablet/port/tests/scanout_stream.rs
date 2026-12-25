use gen_graphics::{
    FrameToken,
    submission::{FrameEvent, FrameLease, FrameQueue, ScanoutEvent},
};
use ogen_t40_port::scanout::{
    stream::{Completion, Stream},
    update::{BASE, Error, FRAME_BYTES, ORIGINAL, Register, SPARE},
};

#[path = "support/display_model.rs"]
mod display_model;
#[path = "support/scanout_bus.rs"]
mod scanout_bus;
use scanout_bus::{Bus, IDLE};

const GENERATION: u64 = 17;
fn lease(output: usize, sequence: u64, epoch: u64) -> FrameLease {
    FrameLease {
        output,
        token: FrameToken {
            sequence,
            epoch,
            generation: GENERATION,
        },
    }
}
fn new() -> (Stream, Bus) {
    (
        Stream::new(
            display_model::topology(None, None).unwrap(),
            100,
            GENERATION,
        )
        .unwrap(),
        Bus::default(),
    )
}
fn idle(s: &mut Stream, b: &mut Bus, t: u64) -> Option<Completion> {
    b.flow = IDLE;
    b.running = false;
    assert_eq!(s.poll(b, t), Ok(None));
    s.poll(b, t + 1).unwrap()
}
fn accept(s: &mut Stream, b: &mut Bus, t: u64) -> Completion {
    assert!(s.awaiting_frames());
    assert_eq!(s.frame(b, 2, t), Ok(None));
    s.frame(b, 2, t + 1).unwrap().unwrap()
}
fn primed() -> (Stream, Bus) {
    let (mut s, mut b) = new();
    assert_eq!(s.writable_mask(), 0);
    s.prime(&mut b, 1).unwrap();
    assert_eq!(idle(&mut s, &mut b, 2), None);
    assert_eq!(s.writable_mask(), 0);
    assert!(matches!(accept(&mut s, &mut b, 4), Completion::Primed(_)));
    assert_eq!(b.addresses, [SPARE; 2]);
    assert_eq!(s.writable_mask(), 3);
    (s, b)
}
fn stopped(s: &mut Stream, b: &mut Bus, t: u64) {
    let writes = b.writes.len();
    assert_eq!(idle(s, b, t), Some(Completion::Stopped));
    assert_eq!(b.writes.len(), writes, "stop must not restart or republish");
    assert_eq!(b.enable, 0);
    assert_eq!(s.writable_mask(), 7);
}

#[test]
fn bounded_owner_primes_once_and_idle_period_never_accesses_registers() {
    assert!(Stream::new(display_model::topology(None, None).unwrap(), 100, 0).is_err());
    let (mut s, mut b) = primed();
    let counts = (b.reads, b.writes.len());
    for t in [6, 10, 100, u64::MAX] {
        assert_eq!(s.poll(&mut b, t), Ok(None));
    }
    assert_eq!(s.prime(&mut b, 10), Err(Error::Ownership));
    assert_eq!((b.reads, b.writes.len()), counts);
    assert!(core::mem::size_of::<Stream>() <= 192);
}

#[test]
fn queue_reuses_only_retired_outputs_over_a_thousand_frames() {
    let (mut s, mut b) = primed();
    let mut q = FrameQueue::new(GENERATION);
    let mut seen = 0;
    for i in 0..1000 {
        let t = 10 + i * 10;
        let l = q.reserve(0).unwrap();
        assert_ne!(s.writable_mask() & (1 << l.output), 0);
        seen |= 1 << l.output;
        // Render fence and cache publication precede display publication.
        q.publish(l).unwrap();
        q.event(FrameEvent {
            token: l.token,
            rendered: true,
            scanout: ScanoutEvent::None,
        })
        .unwrap();
        s.submit(&mut b, l, t).unwrap();
        assert_eq!(s.writable_mask(), 0);
        assert_eq!(q.completed(), None);
        assert_eq!(idle(&mut s, &mut b, t + 1), None);
        let Completion::Accepted { lease, receipt } = accept(&mut s, &mut b, t + 3) else {
            panic!()
        };
        assert_eq!(lease, l);
        assert_eq!((receipt.idle_samples, receipt.frames), (2, 2));
        assert_eq!(b.addresses, [BASE + l.output as u32 * FRAME_BYTES; 2]);
        q.event(FrameEvent {
            token: l.token,
            rendered: false,
            scanout: ScanoutEvent::Accepted,
        })
        .unwrap();
        assert_eq!(q.completed(), Some(l.token));
        assert_eq!(
            q.last_presented_us, None,
            "retirement is not physical presentation feedback"
        );
        assert_eq!(s.writable_mask() & (1 << l.output), 0);
    }
    assert_eq!(seen, 3); // shared queue naturally alternates the first two slots
}

#[test]
fn stale_generation_epoch_sequence_front_and_busy_reject_without_io() {
    let (mut s, mut b) = primed();
    let mut foreign = lease(0, 1, 0);
    foreign.token.generation += 1;
    let counts = (b.reads, b.writes.len());
    for l in [
        foreign,
        lease(0, 1, 1),
        lease(0, 0, 0),
        lease(2, 1, 0),
        lease(3, 1, 0),
        lease(usize::MAX, 1, 0),
    ] {
        assert_eq!(s.submit(&mut b, l, 10), Err(Error::Ownership));
        assert!(!s.faulted());
    }
    assert_eq!((b.reads, b.writes.len()), counts);
    s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
    let counts = (b.reads, b.writes.len());
    assert_eq!(s.submit(&mut b, lease(1, 2, 0), 11), Err(Error::Ownership));
    assert_eq!((b.reads, b.writes.len()), counts);
    idle(&mut s, &mut b, 11);
    accept(&mut s, &mut b, 13);
    let counts = (b.reads, b.writes.len());
    assert_eq!(s.submit(&mut b, lease(1, 1, 0), 20), Err(Error::Ownership));
    assert_eq!((b.reads, b.writes.len()), counts);
}

#[test]
fn native_campaign_pattern_rotates_three_public_surfaces_across_an_epoch_stop() {
    let (mut s, mut b) = primed();
    let mut mask = 0;
    for i in 0..60 {
        let t = 10 + i * 10;
        let l = lease(i as usize % 3, i + 1, s.epoch());
        s.submit(&mut b, l, t).unwrap();
        idle(&mut s, &mut b, t + 1);
        let Completion::Accepted {
            lease: observed, ..
        } = accept(&mut s, &mut b, t + 3)
        else {
            panic!()
        };
        assert_eq!(observed, l);
        mask |= 1 << observed.output;
        if i == 29 {
            s.invalidate(&mut b, 1, t + 5).unwrap();
            stopped(&mut s, &mut b, t + 6);
        }
    }
    assert_eq!(mask, 7);
    assert_eq!(s.epoch(), 1);
    s.stop(&mut b, 610).unwrap();
    stopped(&mut s, &mut b, 611);
    s.restore_original(&mut b, 620).unwrap();
    idle(&mut s, &mut b, 621);
    assert!(matches!(
        accept(&mut s, &mut b, 623),
        Completion::Restored(_)
    ));
    assert_eq!(b.addresses, ORIGINAL);
}

#[test]
fn stale_or_duplicate_irqs_cannot_retire_a_current_frame() {
    let (mut s, mut b) = primed();
    s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
    assert_eq!(s.frame(&mut b, 2, 11), Ok(None));
    idle(&mut s, &mut b, 11);
    for t in [0, 10, 12] {
        assert_eq!(s.frame(&mut b, 2, t), Ok(None));
    }
    assert_eq!(s.frame(&mut b, 2, 13), Ok(None));
    assert_eq!(s.poll(&mut b, 16), Ok(None)); // queued event may predate a deadline check
    for t in [12, 13] {
        assert_eq!(s.frame(&mut b, 2, t), Ok(None));
    }
    assert_eq!(s.writable_mask(), 0);
    assert!(matches!(
        s.frame(&mut b, 2, 14),
        Ok(Some(Completion::Accepted { .. }))
    ));
}

#[test]
fn missing_irq_or_idle_has_a_deadline_and_late_completion_cannot_heal_it() {
    for with_publish in [false, true] {
        let (mut s, mut b) = primed();
        s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
        if with_publish {
            idle(&mut s, &mut b, 11);
        }
        assert_eq!(s.poll(&mut b, 110), Err(Error::Timeout));
        assert!(s.faulted());
        assert_eq!(s.writable_mask(), 0);
        assert_eq!(s.frame(&mut b, 2, 111), Ok(None));
        assert_eq!(s.poll(&mut b, 112), Err(Error::Ownership));
        s.stop(&mut b, 120).unwrap();
        stopped(&mut s, &mut b, 121);
    }
}

#[test]
fn invalidation_at_every_publication_phase_stops_without_restart() {
    for phase in 0..5 {
        let (mut s, mut b) = primed();
        if phase > 0 {
            s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
        }
        if phase > 1 {
            idle(&mut s, &mut b, 11);
        }
        if phase > 2 {
            assert_eq!(s.frame(&mut b, 2, 13), Ok(None));
        }
        if phase > 3 {
            assert!(s.frame(&mut b, 2, 14).unwrap().is_some());
        }
        s.invalidate(&mut b, 1, 20).unwrap();
        assert_eq!(s.epoch(), 1);
        assert_eq!(s.writable_mask(), 0);
        assert_eq!(s.frame(&mut b, 2, 21), Ok(None));
        let writes = b.writes.len();
        s.invalidate(&mut b, 2, 21).unwrap(); // coalesce without resetting timeout
        assert_eq!(b.writes.len(), writes);
        stopped(&mut s, &mut b, 22);
        assert_eq!(s.submit(&mut b, lease(1, 2, 0), 30), Err(Error::Ownership));
        assert_eq!(s.submit(&mut b, lease(1, 2, 1), 30), Err(Error::Ownership));
        // Simulated renderer separately retired GPU DMA, erased private data
        // and published a public cover. Only then is this new lease eligible.
        s.submit(&mut b, lease(1, 2, 2), 30).unwrap();
        idle(&mut s, &mut b, 31);
        assert!(matches!(
            accept(&mut s, &mut b, 33),
            Completion::Accepted { .. }
        ));
    }
}

#[test]
fn revocation_epoch_survives_failed_stop_and_no_output_is_reused() {
    let (mut s, mut b) = primed();
    b.fail_at = Some(b.writes.len() + 1);
    assert_eq!(s.invalidate(&mut b, 3, 10), Err(Error::Transport));
    assert_eq!(s.epoch(), 3);
    assert!(s.faulted());
    assert_eq!(s.writable_mask(), 0);
    let counts = (b.reads, b.writes.len());
    assert_eq!(s.invalidate(&mut b, 3, 11), Err(Error::Ownership));
    assert_eq!(s.submit(&mut b, lease(0, 1, 3), 11), Err(Error::Ownership));
    assert_eq!((b.reads, b.writes.len()), counts);
    b.fail_at = None;
    s.stop(&mut b, 20).unwrap();
    stopped(&mut s, &mut b, 21);
}

#[test]
fn every_write_failure_before_or_after_effect_requires_explicit_stop() {
    for before in [false, true] {
        for write in 1..=5 {
            let (mut s, mut b) = primed();
            b.fail_at = Some(b.writes.len() + write);
            b.fail_before = before;
            let r = s.submit(&mut b, lease(0, 1, 0), 10).and_then(|()| {
                b.flow = IDLE;
                b.running = false;
                s.poll(&mut b, 11)?;
                s.poll(&mut b, 12).map(|_| ())
            });
            assert_eq!(r, Err(Error::Transport));
            assert_eq!(s.writable_mask(), 0);
            assert!(s.faulted());
            b.fail_at = None;
            s.stop(&mut b, 20).unwrap();
            stopped(&mut s, &mut b, 21);
        }
    }
}

#[test]
fn ignored_writes_and_foreign_path_changes_cannot_qualify_a_frame() {
    for ignored in [1, 3, 4, 5] {
        let (mut s, mut b) = primed();
        b.ignore_at = Some(b.writes.len() + ignored);
        let r = s.submit(&mut b, lease(0, 1, 0), 10).and_then(|()| {
            b.flow = IDLE;
            b.running = false;
            s.poll(&mut b, 11)?;
            s.poll(&mut b, 12).map(|_| ())
        });
        assert_eq!(r, Err(Error::Readback));
        assert_eq!(s.writable_mask(), 0);
    }
    for field in 0..3 {
        let (mut s, mut b) = primed();
        s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
        idle(&mut s, &mut b, 11);
        match field {
            0 => b.addresses[0] = 0xdead0000,
            1 => b.bad_config = true,
            _ => b.enable = 0,
        }
        assert!(s.frame(&mut b, 2, 13).is_err());
        assert_eq!(s.writable_mask(), 0);
        if field == 0 {
            let writes = b.writes.len();
            assert_eq!(s.restore_original(&mut b, 20), Err(Error::Configuration));
            assert_eq!(b.writes.len(), writes);
        }
    }
}

#[test]
fn display_errors_always_quarantine_even_for_stale_or_idle_events() {
    for (raw, at) in [(6, 0), (6, 6), (6, u64::MAX)] {
        let (mut s, mut b) = primed();
        assert_eq!(s.frame(&mut b, raw, at), Err(Error::Frame));
        assert_eq!(s.writable_mask(), 0);
        assert!(s.faulted());
    }
}

#[test]
fn explicit_diagnostic_exit_restores_original_after_partial_or_complete_switch() {
    for phase in 0..5 {
        let (mut s, mut b) = primed();
        if phase > 0 {
            s.submit(&mut b, lease(0, 1, 0), 10).unwrap();
        }
        if phase > 1 {
            idle(&mut s, &mut b, 11);
        }
        if phase > 2 {
            accept(&mut s, &mut b, 13);
        }
        if phase > 3 {
            s.stop(&mut b, 20).unwrap();
            stopped(&mut s, &mut b, 21);
        }
        s.restore_original(&mut b, 30).unwrap();
        assert_eq!(idle(&mut s, &mut b, 31), None);
        assert!(matches!(
            accept(&mut s, &mut b, 33),
            Completion::Restored(_)
        ));
        assert_eq!(b.addresses, ORIGINAL);
        assert_eq!(b.enable, 1);
        assert_eq!(s.writable_mask(), 0);
        assert_eq!(s.submit(&mut b, lease(0, 2, 0), 40), Err(Error::Ownership));
        assert!(b.writes.iter().all(|(r, _)| matches!(
            r,
            Register::DisplayEnable
                | Register::InterruptStatus
                | Register::Layer0
                | Register::Layer3
        )));
    }
}

#[test]
fn reversed_time_fails_closed_before_new_publication() {
    let (mut s, mut b) = primed();
    let writes = b.writes.len();
    assert_eq!(s.submit(&mut b, lease(0, 1, 0), 4), Err(Error::Clock));
    assert_eq!(b.writes.len(), writes);
    assert_eq!(s.writable_mask(), 0);
}
