use gen_shell::{Command, LINE_CAPACITY, LineBuffer, LineEvent, Shell, parse};

fn run(shell: &mut Shell, line: &str) -> String {
    let mut out = String::new();
    shell.execute(line, 1, &mut out).unwrap();
    out
}

#[test]
fn parsing_rejects_ambiguous_or_unbounded_commands() {
    for command in [
        "unlock ignored",
        "allow always",
        "allow always 0",
        "allow once -1",
        "allow always +1",
        "allow once 86401",
        "allow always 99999999999999999999999",
        "allow once 5 extra",
        "app unknown",
        "kill maybe",
        "note \u{1b}[31m",
        "note é",
    ] {
        assert!(parse(command).is_err(), "accepted {command:?}");
    }
    assert_eq!(parse("unlock"), Ok(Command::Lock(false)));
}

#[test]
fn overflow_drops_whole_line_instead_of_executing_a_suffix() {
    let mut input = LineBuffer::new();
    for _ in 0..LINE_CAPACITY + 1 {
        assert!(matches!(input.feed(b' '), LineEvent::Pending));
    }
    for byte in b"unlock" {
        input.feed(*byte);
    }
    assert!(matches!(input.feed(b'\n'), LineEvent::Rejected));
    for byte in b"status" {
        input.feed(*byte);
    }
    assert!(matches!(input.feed(b'\n'), LineEvent::Ready("status")));
}

#[test]
fn control_bytes_invalidate_whole_line_and_crlf_is_not_double_executed() {
    let mut input = LineBuffer::new();
    for byte in b"un\x1block" {
        input.feed(*byte);
    }
    assert!(matches!(input.feed(b'\r'), LineEvent::Rejected));
    assert!(matches!(input.feed(b'\n'), LineEvent::Pending));
    for byte in b"status" {
        input.feed(*byte);
    }
    assert!(matches!(input.feed(b'\r'), LineEvent::Ready("status")));
    assert!(matches!(input.feed(b'\n'), LineEvent::Pending));
}

#[test]
fn notes_and_inboxes_enforce_permission_at_copy_boundary() {
    let mut shell = Shell::new();
    assert!(run(&mut shell, "note secret").contains("DENIED: Locked"));
    run(&mut shell, "unlock");
    assert!(run(&mut shell, "note secret").contains("DENIED: NoGrant"));
    for command in [
        "select files-write",
        "allow always 60",
        "note secret",
        "select files-read",
        "allow always 60",
        "select share",
        "allow once 60",
    ] {
        run(&mut shell, command);
    }
    assert!(run(&mut shell, "share-send notes").contains("DENIED: ShareNotGranted"));
    run(&mut shell, "share-grant notes text 60");
    assert!(run(&mut shell, "share-send capture").contains("DENIED: ShareNotGranted"));
    assert!(run(&mut shell, "share-send notes").contains("DELIVERED: TEXT to NOTES"));
    run(&mut shell, "app notes");
    assert!(run(&mut shell, "inbox").contains("DENIED: NoGrant"));
    run(&mut shell, "select files-read");
    run(&mut shell, "allow always 60");
    assert!(run(&mut shell, "inbox").contains("INBOX from ATLAS: secret"));
    assert!(run(&mut shell, "inbox").contains("INBOX EMPTY"));
    run(&mut shell, "app atlas");
    assert!(run(&mut shell, "share-send notes").contains("DENIED: Exhausted"));
}

#[test]
fn unavailable_hardware_never_returns_fake_data() {
    let mut shell = Shell::new();
    run(&mut shell, "unlock");
    run(&mut shell, "select gps");
    run(&mut shell, "allow once 60");
    assert!(run(&mut shell, "try").contains("UNAVAILABLE"));
    assert!(run(&mut shell, "try").contains("DENIED: Exhausted"));
}

#[test]
fn emergency_stop_prevents_delivery_and_discards_notes() {
    let mut shell = Shell::new();
    for command in [
        "unlock",
        "select files-write",
        "allow always 60",
        "note secret",
        "panic",
        "unlock",
    ] {
        run(&mut shell, command);
    }
    assert!(run(&mut shell, "note another").contains("DENIED: KillSwitch"));
    assert!(run(&mut shell, "share-send notes").contains("DENIED: KillSwitch"));
    for command in ["select files-read", "kill off", "allow always 60"] {
        run(&mut shell, command);
    }
    assert_eq!(run(&mut shell, "read"), "NOTE: \n");
}

#[test]
fn unauthorized_metadata_is_hidden_and_short_reads_preserve_the_grant() {
    use gen_policy::{App, Reason};
    use gen_shell::ServiceError;
    let mut shell = Shell::new();
    for command in [
        "unlock",
        "select files-write",
        "allow always 60",
        "note private",
        "select files-read",
        "allow always 60",
        "select share",
        "allow always 60",
        "share-grant notes text 60",
        "share-send notes",
    ] {
        run(&mut shell, command);
    }
    let mut short = [0; 1];
    assert_eq!(
        shell.read_inbox(App::Notes, &mut short, 1),
        Err(ServiceError::Denied(Reason::NoGrant))
    );
    run(&mut shell, "share-revoke notes text");
    assert_eq!(
        shell.send_note(App::Atlas, App::Notes, 1),
        Err(ServiceError::Denied(Reason::ShareNotGranted))
    );
    for command in ["app notes", "select files-read", "allow once 60"] {
        run(&mut shell, command);
    }
    assert_eq!(
        shell.read_inbox(App::Notes, &mut short, 1),
        Err(ServiceError::BufferSmall)
    );
    let mut out = [0; 128];
    assert_eq!(
        shell.read_inbox(App::Notes, &mut out, 1),
        Ok(Some((App::Atlas, 7)))
    );
    assert_eq!(&out[..7], b"private");
    assert_eq!(
        shell.read_inbox(App::Notes, &mut out, 1),
        Err(ServiceError::Denied(Reason::Exhausted))
    );
}

#[test]
fn duration_overflow_is_rejected_without_authorization() {
    let mut shell = Shell::new();
    let mut out = String::new();
    shell
        .execute("allow always 5", u64::MAX - 1, &mut out)
        .unwrap();
    assert!(out.contains("DENIED: InvalidExpiry"));
}
