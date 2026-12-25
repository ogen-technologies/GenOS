use super::*;
use gen_hal::KeyCode;
fn key(code: u16, modifiers: u8) -> KeyCode {
    KeyCode::Physical { code, modifiers }
}
fn fixture() -> Box<UiState> {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.terminal_poll(1, false, |_, _| panic!(), 0);
    assert!(ui.desktop.orbit().apps().any(|id| id == AppId::Terminal));
    assert!(ui.activate(Action::Launch(AppId::Terminal), 100).is_none());
    ui.advance(700);
    assert!(ui.terminal_focused());
    assert!(
        !ui.application_visible(),
        "a hosted terminal never keeps an EL0 app in the foreground"
    );
    ui
}
fn send(ui: &mut UiState, line: &str) -> Ticket {
    for c in line.chars() {
        ui.key(KeyCode::Character(c), 710);
    }
    ui.key(KeyCode::Enter, 720);
    let mut ticket = None;
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            let Input::Execute(s) = r.input else { panic!() };
            assert_eq!(s.as_bytes(), line.as_bytes());
            ticket = Some(r.ticket);
            true
        },
        731,
    );
    ticket.unwrap()
}
#[test]
fn application_is_hosted_replies_private_and_late_results_dropped() {
    let mut ui = fixture();
    let t = send(&mut ui, "echo salut");
    ui.terminal_reply(t, Response::Output, "bonjour", 800);
    ui.terminal_reply(t, Response::Done(0), "/home", 810);
    assert!(ui.terminal.tab().unwrap().transcript.contains("bonjour"));
    ui.key(KeyCode::Up, 820);
    assert_eq!(ui.terminal.tab().unwrap().line.as_str(), "echo salut");
    ui.key(key(20, 17), 830);
    assert_eq!(ui.terminal.active, 1);
    assert!(ui.terminal.tab().unwrap().history.is_empty());
    ui.key(key(60, 80), 840);
    assert!(ui.terminal_fullscreen());
    let current = send(&mut ui, "cat Documents/x");
    ui.revoke_private_content(950);
    ui.terminal_reply(current, Response::Output, "secret", 1000);
    assert!(!ui.terminal_private());
    assert!(!ui.terminal_fullscreen());
    assert!(ui.terminal.clipboard.is_none());
}
#[test]
fn authentication_uses_system_view_and_never_enters_history() {
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 780);
    assert_eq!(
        ui.setup_stage(),
        Some(gen_system::setup::Stage::Authenticate)
    );
    assert!(ui.terminal.tab().unwrap().history.is_empty());
    assert!(!ui.terminal_focused());
    assert!(!ui.application_visible());
    let mut secret = Secret::new();
    secret.push_char('9').unwrap();
    ui.terminal_auth(Some(secret), 1200);
    let mut sent = false;
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            let Input::Authorize(secret) = r.input else {
                panic!()
            };
            assert_eq!(secret.as_bytes(), b"9");
            assert_eq!(t, r.ticket);
            sent = true;
            true
        },
        1200,
    );
    assert!(sent);
    assert!(!ui.terminal.tab().unwrap().transcript.contains('9'));
    ui.terminal_reply(t, Response::Done(126), "/home", 1250);
    assert!(ui.terminal_focused());
}
#[test]
fn bounded_tabs_unicode_and_paste_never_auto_execute() {
    let mut ui = fixture();
    let t = ui.terminal.tab_mut().unwrap();
    t.append(&"é".repeat(tty::SCROLLBACK));
    t.append("↵");
    assert!(t.transcript.len() <= tty::SCROLLBACK);
    let grid = Grid::new(&ui, 700);
    assert!(grid.rows > 0 && grid.cols > 0);
    assert!(
        grid.lines(ui.terminal.tab().unwrap())
            .all(|(_, v)| v.chars().count() <= grid.cols)
    );
    ui.terminal.clipboard = Some(private("echo x\nsudo shutdown"));
    ui.key(key(47, 17), 800);
    assert_eq!(
        ui.terminal.tab().unwrap().line.as_str(),
        "echo x sudo shutdown"
    );
    assert!(ui.terminal.out.is_none());
    for _ in 0..8 {
        ui.key(key(20, 17), 900);
    }
    assert_eq!(ui.terminal.tabs.iter().flatten().count(), tty::TABS);
    ui.close_task_now(AppId::Terminal, 1000);
    assert!(!ui.terminal_private());
    ui.key(key(20, 80), 1400);
    assert!(ui.terminal_focused());
    ui.terminal_poll(2, false, |_, _| true, 1600);
    assert!(ui.terminal.tab().unwrap().line.as_str().is_empty())
}

#[test]
fn cancel_survives_backpressure_and_invalidates_review_and_navigation() {
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.key(key(46, 16), 741);
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            assert!(matches!(r.input, Input::Cancel));
            false
        },
        742,
    );
    ui.terminal_reply(t, Response::Review, "", 743);
    assert!(ui.terminal.auth.is_none());
    let mut retried = false;
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            retried = r.ticket == t && matches!(r.input, Input::Cancel);
            true
        },
        744,
    );
    assert!(retried);
    ui.terminal_reply(t, Response::Navigate(Nav::Lock), "", 745);
    assert!(ui.terminal.effect.is_none());
    assert_eq!(ui.terminal.tab().unwrap().code, 130);
    ui.terminal_reply(t, Response::Navigate(Nav::Lock), "", 746);
    assert!(ui.terminal.effect.is_none());
}
#[test]
fn wraps_from_left_and_reuses_the_reserved_text_storage() {
    let mut ui = fixture();
    let mut g = Grid::new(&ui, 750);
    g.cols = 3;
    let t = ui.terminal.tab_mut().unwrap();
    t.clear_display();
    assert!(t.transcript.capacity() >= tty::SCROLLBACK);
    t.append("éabc\n123456\n");
    assert_eq!(
        g.lines(t).collect::<alloc::vec::Vec<_>>(),
        [(9, "456"), (6, "123"), (4, "c"), (0, "éab")]
    );
}

#[test]
fn startup_preference_waits_for_unlock_and_does_not_reopen_after_desktop() {
    let mut origin = fixture();
    origin.desktop.set_terminal_startup(true);
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let len = origin.encode_preferences(&mut bytes);
    drop(origin);

    let mut ui = Box::new(UiState::new());
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    ui.lock_prompt(10);
    ui.restore_preferences(&bytes[..len]).unwrap();
    ui.sync_applications(&shell);
    ui.terminal_poll(1, false, |_, _| panic!(), 90);
    assert!(!ui.terminal_private());
    assert!(ui.terminal.startup);
    ui.session_opened(100);
    ui.advance(1100);
    ui.terminal_poll(2, false, |_, _| panic!(), 1100);
    assert!(ui.terminal_fullscreen());
    ui.advance(1800);
    ui.key(key(59, 80), 1810);
    ui.advance(2600);
    ui.terminal_poll(2, false, |_, _| true, 2600);
    assert!(!ui.terminal_focused());
    assert!(!ui.terminal.startup);
}

#[test]
fn immersive_terminal_owns_every_pixel_even_under_the_header_and_keyboard() {
    use crate::{Backdrop, Canvas, HEIGHT, PIXELS, WIDTH};
    let mut ui = fixture();
    let shell = Shell::new();
    let backdrop = alloc::vec![0; PIXELS];
    let render = |ui: &UiState, seed| {
        let mut pixels = alloc::vec![seed; PIXELS];
        let mut canvas = Canvas::new(&mut pixels, WIDTH, HEIGHT).unwrap();
        crate::views::window(&mut canvas, ui, &shell, 1500, Backdrop::Pixels(&backdrop));
        pixels
    };
    for full in [false, true] {
        ui.terminal.full = full;
        let a = render(&ui, 0x00ff00);
        let b = render(&ui, 0xff00ff);
        assert_eq!(
            a.iter().zip(&b).position(|(a, b)| a != b),
            None,
            "full={full}"
        );
    }
}

#[test]
fn cancel_before_dispatch_finishes_locally_and_releases_the_tab() {
    let mut ui = fixture();
    let t = send(&mut ui, "pwd");
    ui.terminal_reply(t, Response::Done(0), "/home", 735);
    for keycode in [KeyCode::Enter, KeyCode::Tab] {
        ui.key(KeyCode::Character('a'), 740);
        ui.key(keycode, 741);
        assert!(ui.terminal.tab().unwrap().busy());
        ui.key(key(46, 16), 742);
        ui.terminal_poll(1, false, |_, _| panic!("unsubmitted ticket"), 743);
        let tab = ui.terminal.tab().unwrap();
        assert!(!tab.busy());
        assert_eq!(tab.code, 130);
        assert!(tab.line.as_str().is_empty());
    }
    send(&mut ui, "ls");
}

#[test]
fn expired_review_keeps_keyboard_out_of_the_prompt_until_explicit_back() {
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 780);
    ui.system.input.push_char('1').unwrap();
    ui.terminal_reply(t, Response::Error, "Annulée", 61_000);
    ui.terminal_reply(t, Response::Done(1), "/home", 61_001);
    for c in "12345678".chars() {
        ui.key(KeyCode::Character(c), 61_002);
    }
    ui.key(KeyCode::Enter, 61_003);
    assert!(!ui.terminal_focused());
    assert!(ui.system.input.as_bytes().is_empty());
    assert!(ui.terminal.tab().unwrap().history.is_empty());
    assert!(ui.terminal.tab().unwrap().line.as_str().is_empty());
    ui.terminal_poll(1, false, |_, _| panic!("unexpected command"), 61_004);
    ui.key(KeyCode::Escape, 61_005);
    assert!(ui.terminal_focused());
    assert!(ui.terminal.auth.is_none());
}

#[test]
fn saturated_queue_discards_the_credential_and_retires_its_challenge() {
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 780);
    ui.terminal_auth(Some(Secret::new()), 790);
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            assert!(matches!(r.input, Input::Authorize(_)));
            false
        },
        800,
    );
    let mut cancelled = false;
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            cancelled = matches!(r.input, Input::Cancel) && r.ticket == t;
            true
        },
        810,
    );
    assert!(cancelled);
    ui.terminal_reply(t, Response::Done(130), "/home", 820);
    assert!(!ui.terminal.tab().unwrap().busy());
}

#[test]
fn clipboard_never_truncates_a_command_or_reuses_a_failed_selection() {
    let mut ui = fixture();
    let line = "x".repeat(tty::LINE - 2);
    ui.terminal.tab_mut().unwrap().set_line(&line);
    ui.terminal.clipboard = Some(private("éx"));
    ui.key(key(47, 17), 850);
    assert_eq!(ui.terminal.tab().unwrap().line.as_str(), line);
    let tab = ui.terminal.tab_mut().unwrap();
    tab.append(&"a".repeat(tty::LINE + 1));
    tab.selection = Some((0, tab.transcript.len()));
    ui.key(key(46, 17), 840);
    assert!(ui.terminal.clipboard.is_none());
    ui.terminal.clipboard = Some(private("a\u{202e}"));
    ui.key(key(47, 17), 850);
    assert_eq!(ui.terminal.tab().unwrap().line.as_str(), line);
    assert!(ui.terminal.out.is_none());
}

#[test]
fn administrative_navigation_requires_a_dispatched_review_for_this_ticket() {
    let mut ui = fixture();
    let t = send(&mut ui, "pwd");
    let previous = ui.energy_saver();
    let nav = Response::Navigate(Nav::Energy(!previous));
    ui.terminal_reply(t, nav, "", 800);
    assert_eq!(ui.terminal.tab().unwrap().code, 126);
    assert_eq!(ui.energy_saver(), previous);
    assert!(ui.terminal.effect.is_none());

    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 820);
    ui.terminal_auth(Some(Secret::new()), 830);
    assert!(ui.terminal.out.is_some());
    ui.terminal_reply(t, nav, "", 831);
    assert!(ui.terminal.out.is_none());
    assert!(ui.terminal.effect.is_none());
    assert_eq!(ui.energy_saver(), previous);
}

#[test]
fn retiring_a_review_drops_queued_credentials_and_ignores_late_replies() {
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 740);
    ui.terminal_auth(Some(Secret::new()), 760);
    assert!(ui.terminal.out.is_some());
    ui.terminal_poll(
        2,
        false,
        |r, _| {
            assert!(matches!(r.input, Input::Close));
            true
        },
        780,
    );
    assert!(ui.terminal.out.is_none());
    assert!(ui.terminal.auth.is_none());
    assert_ne!(ui.terminal.tab().unwrap().ticket.session, t.session);
    ui.terminal_reply(t, Response::Navigate(Nav::Energy(true)), "", 800);
    assert!(ui.terminal.effect.is_none());
    assert!(ui.terminal.tab().unwrap().history.is_empty());
}

#[test]
fn touch_back_after_expiry_keeps_its_handed_anchor_and_discards_the_pattern() {
    let shell = Shell::new();
    for hand in gen_desktop::Handedness::ALL {
        let mut ui = fixture();
        ui.set_handedness(hand, 705);
        let t = send(&mut ui, "sudo energy on");
        ui.terminal_reply(t, Response::Review, "", 750);
        ui.system.method = gen_system::credential::Method::Pattern;
        let (x, y) = layout::setup::pattern_node(0);
        ui.pointer(x, y, Phase::Down, &shell, 1100);
        assert!(ui.system.pattern.active());
        ui.terminal_reply(t, Response::Done(1), "/home", 61_000);
        ui.pointer(x, y, Phase::Up, &shell, 61_001);
        assert!(ui.terminal_review_expired());
        assert!(!ui.system.pattern.active());
        let r = layout::setup::back(hand);
        for phase in [Phase::Down, Phase::Up] {
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, phase, &shell, 61_010);
        }
        assert!(ui.terminal_focused());
        assert!(ui.terminal.auth.is_none());
        assert!(ui.terminal.out.is_none());
    }
}

#[test]
fn ready_updates_cannot_route_credential_keystrokes_to_the_shell() {
    use gen_system::{
        account::Session,
        credential::Method,
        setup::{BootPhase, Projection, Settings},
    };
    let mut ui = fixture();
    let t = send(&mut ui, "sudo energy on");
    ui.terminal_reply(t, Response::Review, "", 750);
    ui.key(KeyCode::Character('a'), 801);
    let mut projection = Projection {
        phase: BootPhase::Ready,
        method: Method::Passphrase,
        settings: Settings::DEFAULT,
        session: Session::Guest,
        cloud_available: true,
        retry_after_seconds: 0,
    };
    ui.system_projection(projection, 820);
    assert!(!ui.terminal_focused());
    ui.key(KeyCode::Character('b'), 830);
    assert_eq!(ui.system.input.as_bytes(), b"ab");
    assert!(ui.terminal.tab().unwrap().line.as_str().is_empty());
    projection.method = Method::Pin;
    ui.system_projection(projection, 840);
    assert!(ui.terminal_review_expired());
    assert!(ui.system.input.as_bytes().is_empty());
    ui.key(KeyCode::Character('9'), 850);
    ui.key(KeyCode::Enter, 860);
    let mut sent = false;
    ui.terminal_poll(
        1,
        false,
        |r, _| {
            assert!(matches!(r.input, Input::Cancel));
            sent = r.ticket == t;
            true
        },
        870,
    );
    assert!(sent);
    ui.terminal_reply(t, Response::Done(130), "", 880);
    assert!(!ui.terminal_focused());
    ui.key(KeyCode::Escape, 890);
    assert!(ui.terminal_focused());
    assert!(ui.terminal.tab().unwrap().line.as_str().is_empty());
}
