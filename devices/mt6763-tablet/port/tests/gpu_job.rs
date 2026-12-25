use ogen_t40_port::gpu::{job::Job, job_event::Slot, memory::Error};
#[path = "support/job_bus.rs"]
mod job_bus;
use job_bus::Bus;
fn prepared(slot: Slot) -> (Job, Bus) {
    let mut j = Job::new(slot, 0x100040, 1, true).unwrap();
    let mut b = Bus::default();
    j.prepare(&mut b).unwrap();
    assert!(!b.writes.iter().any(|(r, _)| *r == 0x1860 || *r == 0x18e0));
    (j, b)
}
fn running(slot: Slot) -> (Job, Bus) {
    let (mut j, mut b) = prepared(slot);
    j.commit(&mut b, 10).unwrap();
    (j, b)
}
fn finish(b: &mut Bus, slot: Slot) {
    b.words.insert(0x1000, slot.done());
    b.words.insert(0x1860 + slot.offset(), 0);
}

#[test]
fn bounded_nonblocking_checks_require_fresh_done_idle_and_ack() {
    for slot in [Slot::Fragment, Slot::Vertex] {
        let (mut j, mut b) = running(slot);
        let writes = b.writes.len();
        for t in 11..50 {
            let reads = b.reads;
            assert_eq!(j.poll(&mut b, t), Ok(false));
            assert_eq!(b.reads - reads, 3);
            assert_eq!(b.writes.len(), writes);
            assert!(j.may_be_running());
        }
        assert_eq!(j.acknowledge(&mut b), Err(Error::Precondition));
        finish(&mut b, slot);
        let reads = b.reads;
        assert_eq!(j.poll(&mut b, 50), Ok(true));
        assert_eq!(b.reads - reads, 7);
        assert!(!j.may_be_running());
        assert!(!j.complete());
        j.acknowledge(&mut b).unwrap();
        assert!(j.complete());
        assert_eq!(b.words[&0x1000], 0);
        let writes = b.writes.len();
        assert_eq!(j.commit(&mut b, 60), Err(Error::Precondition));
        assert_eq!(j.acknowledge(&mut b), Err(Error::Precondition));
        assert_eq!(b.writes.len(), writes);
    }
    assert!(core::mem::size_of::<Job>() <= 48);
}

#[test]
fn fresh_gpu_done_cannot_hide_active_next_state_exception_or_foreign_irq() {
    for slot in [Slot::Fragment, Slot::Vertex] {
        for (reg, value) in [
            (0x20, 0x80),
            (0x2000, 1),
            (0x1000, 0x10000),
            (0x1000, 3),
            (0x1008, 1),
            (0x1860 + slot.offset(), 1),
            (0x1010, 1),
            (0x1824 + slot.offset(), 1),
        ] {
            let (mut j, mut b) = running(slot);
            finish(&mut b, slot);
            b.words.insert(reg, value);
            assert!(j.poll(&mut b, 11).is_err());
            assert!(j.may_be_running());
            b.words.insert(reg, 0);
            finish(&mut b, slot);
            assert_eq!(j.poll(&mut b, 12), Err(Error::Precondition));
            assert_eq!(j.acknowledge(&mut b), Err(Error::Precondition));
        }
    }
}

#[test]
fn deadline_also_covers_late_cpu_irq_and_clock_never_wraps_to_success() {
    for done in [false, true] {
        for t in [9, 6_500_010, u64::MAX] {
            let (mut j, mut b) = running(Slot::Fragment);
            if done {
                finish(&mut b, Slot::Fragment);
                assert_eq!(j.poll(&mut b, 11), Ok(true));
            }
            let writes = b.writes.len();
            assert!(j.poll(&mut b, t).is_err());
            assert_eq!(j.acknowledge(&mut b), Err(Error::Precondition));
            assert_eq!(b.writes.len(), writes);
            assert!(!j.complete());
        }
    }
}

#[test]
fn lost_start_and_ack_writes_cannot_report_completion() {
    for before in [false, true] {
        let (mut j, mut b) = prepared(Slot::Fragment);
        b.fail = Some(7);
        b.fail_before = before;
        assert_eq!(j.commit(&mut b, 10), Err(Error::Transport));
        assert!(j.may_be_running());
        finish(&mut b, Slot::Fragment);
        assert_eq!(j.poll(&mut b, 11), Err(Error::Precondition));

        let (mut j, mut b) = running(Slot::Fragment);
        finish(&mut b, Slot::Fragment);
        j.poll(&mut b, 11).unwrap();
        b.fail = Some(8);
        b.fail_before = before;
        assert_eq!(j.acknowledge(&mut b), Err(Error::Transport));
        assert!(!j.complete());
        assert!(!j.may_be_running()); // job is idle, memory still needs cache retirement
    }
}

#[test]
fn rejected_descriptor_or_any_failed_preparation_never_starts_work() {
    for head in [0, 1, 0x100001, 0x100080 + 8, 0x48010000, 1 << 32, u64::MAX] {
        for slot in [Slot::Fragment, Slot::Vertex] {
            assert!(Job::new(slot, head, 0, true).is_err());
        }
    }
    assert!(Job::new(Slot::Fragment, 0x100000, 3, true).is_err());
    for before in [false, true] {
        for failure in 1..=6 {
            let mut b = Bus {
                fail: Some(failure),
                fail_before: before,
                ..Bus::default()
            };
            let mut j = Job::new(Slot::Fragment, 0x100000, 0, true).unwrap();
            assert_eq!(j.prepare(&mut b), Err(Error::Transport));
            let writes = b.writes.len();
            assert_eq!(j.commit(&mut b, 1), Err(Error::Precondition));
            assert_eq!(writes, b.writes.len());
            assert!(!j.may_be_running());
        }
    }
}

#[test]
fn ignored_descriptor_or_ack_and_bus_disappearance_fail_closed() {
    for ignored in [1, 5] {
        let mut b = Bus {
            ignore: Some(ignored),
            ..Bus::default()
        };
        let mut j = Job::new(Slot::Fragment, 0x100000, 0, true).unwrap();
        assert_eq!(j.prepare(&mut b), Err(Error::Readback));
        assert_eq!(j.commit(&mut b, 10), Err(Error::Precondition));
    }
    let (mut j, mut b) = running(Slot::Fragment);
    finish(&mut b, Slot::Fragment);
    j.poll(&mut b, 11).unwrap();
    b.ignore = Some(8);
    assert_eq!(j.acknowledge(&mut b), Err(Error::Readback));
    assert!(!j.complete());
    let (mut j, mut b) = running(Slot::Fragment);
    b.words.insert(0x20, u32::MAX);
    assert_eq!(j.poll(&mut b, 11), Err(Error::Transport));
    assert!(j.may_be_running());
}
