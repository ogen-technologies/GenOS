use ogen_t40_port::gpu::{
    job_event::{MAX_EVENTS, Mailbox, Slot},
    memory::Error,
};

#[test]
fn six_distinct_events_cannot_be_reused_or_extended() {
    let mailbox = Mailbox::new();
    for ticket in 1..=MAX_EVENTS {
        assert_eq!(mailbox.arm(), Ok(ticket));
        assert_eq!(mailbox.ready(ticket), Ok(false));
        assert_eq!(mailbox.retire(ticket), Err(Error::Precondition));
        mailbox.interrupt(1);
        assert_eq!(mailbox.ready(ticket), Ok(true));
        mailbox.retire(ticket).unwrap();
        assert_eq!(mailbox.ready(ticket), Err(Error::Precondition));
        assert_eq!(mailbox.received(), ticket);
        assert_eq!(mailbox.raw(), 1);
    }
    assert_eq!(mailbox.arm(), Err(Error::Precondition));
    assert!(!mailbox.failed());
}

#[test]
fn mixed_slots_require_the_exact_armed_source_without_extending_the_budget() {
    let mailbox = Mailbox::new();
    for slot in [
        Slot::Fragment,
        Slot::Fragment,
        Slot::Fragment,
        Slot::Fragment,
        Slot::Vertex,
        Slot::Vertex,
    ] {
        let ticket = mailbox.arm_slot(slot).unwrap();
        mailbox.interrupt(slot.done());
        assert_eq!(mailbox.ready(ticket), Ok(true));
        mailbox.retire(ticket).unwrap();
    }
    assert_eq!(mailbox.received(), 6);
    assert!(mailbox.arm_slot(Slot::Vertex).is_err());
    for raw in [0, 1, 3, 0x20000, 0x20002, u32::MAX] {
        let mailbox = Mailbox::new();
        let ticket = mailbox.arm_slot(Slot::Vertex).unwrap();
        mailbox.interrupt(raw);
        assert_eq!(mailbox.ready(ticket), Err(Error::Fault));
    }
}

#[test]
fn duplicate_unsolicited_and_error_interrupts_poison_the_observation() {
    for raw in [0, 2, 0x10000, 0x10001, u32::MAX] {
        let mailbox = Mailbox::new();
        let ticket = mailbox.arm().unwrap();
        mailbox.interrupt(raw);
        assert_eq!(mailbox.ready(ticket), Err(Error::Fault));
        mailbox.cancel();
        assert_eq!(mailbox.arm(), Err(Error::Precondition));
    }
    for armed in [false, true] {
        let mailbox = Mailbox::new();
        if armed {
            mailbox.arm().unwrap();
        }
        mailbox.interrupt(1);
        if armed {
            mailbox.interrupt(1);
        }
        assert!(mailbox.failed());
        mailbox.cancel();
        assert_eq!(mailbox.arm(), Err(Error::Precondition));
    }
}

#[test]
fn armed_ticket_cannot_be_replaced_and_a_cancelled_late_event_is_rejected() {
    let mailbox = Mailbox::new();
    let ticket = mailbox.arm().unwrap();
    assert_eq!(mailbox.arm(), Err(Error::Precondition));
    assert_eq!(mailbox.ready(0), Err(Error::Precondition));
    assert_eq!(mailbox.ready(ticket + 1), Err(Error::Precondition));
    mailbox.cancel();
    assert_eq!(mailbox.arm(), Err(Error::Precondition));
    mailbox.interrupt(1);
    assert!(mailbox.failed());
    assert_eq!(mailbox.ready(ticket), Err(Error::Fault));
    assert_eq!(mailbox.arm(), Err(Error::Precondition));
}
