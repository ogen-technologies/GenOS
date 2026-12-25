use gen_shell::Shell;
use gen_system::assistant::{Availability, Command, Phase, Projection};
use gen_ui::{Action, Effect, Screen, UiState};
#[test]
fn an_admitted_assistant_replaces_only_the_home_affordance_and_lock_retires_it() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    assert!(!ui.assistant_on_home());
    let projection = Projection {
        availability: Availability::Ready,
        phase: Phase::Idle,
        voice: true,
    };
    assert!(ui.apply_assistant(projection, ui.connectivity_epoch()));
    assert!(ui.assistant_on_home());
    assert!(matches!(
        ui.activate(Action::Search, 10),
        Some(Effect::Assistant(gen_system::assistant::Request {
            command: Command::Begin,
            ..
        }))
    ));
    ui.navigate(Screen::Applications, 20);
    assert!(!ui.assistant_on_home());
    assert_eq!(ui.activate(Action::Search, 30), None);
    assert!(ui.search_active());
    ui.revoke_private_content(40);
    ui.navigate(Screen::Home, 50);
    assert!(!ui.assistant_on_home());
    assert!(!ui.apply_assistant(projection, ui.connectivity_epoch() + 1));
}

#[test]
fn unavailable_provider_keeps_search_and_preferences_wait_for_the_exact_durable_ack() {
    use gen_system::{
        Error,
        assistant::{Preferences, Snapshot},
    };
    let mut ui = UiState::new();
    let Some(Effect::Assistant(refresh)) = ui.take_assistant_request() else {
        panic!("refresh");
    };
    assert!(ui.take_assistant_request().is_none());
    assert!(ui.apply_assistant_response(refresh, Snapshot::UNAVAILABLE));
    let preferences = Preferences {
        enabled: true,
        voice: true,
    };
    let Some(Effect::Assistant(first)) = ui.configure_assistant(preferences) else {
        panic!("configure");
    };
    assert!(ui.assistant_pending());
    assert!(!ui.assistant_snapshot().preferences.enabled);
    assert!(ui.configure_assistant(preferences).is_none());
    assert!(!ui.apply_assistant_response(refresh, Snapshot::UNAVAILABLE));
    assert!(ui.apply_assistant_response(
        first,
        Snapshot {
            error: Some(Error::Busy),
            ..Snapshot::UNAVAILABLE
        }
    ));
    assert!(!ui.assistant_pending());
    assert!(!ui.assistant_snapshot().preferences.enabled);
    let Some(Effect::Assistant(retry)) = ui.configure_assistant(preferences) else {
        panic!("retry");
    };
    let saved = Snapshot {
        preferences,
        persisted: true,
        ..Snapshot::UNAVAILABLE
    };
    assert!(!ui.apply_assistant_response(first, saved));
    assert!(ui.apply_assistant_response(retry, saved));
    assert!(ui.assistant_snapshot().preferences.enabled);
    assert!(
        !ui.assistant_on_home(),
        "saved consent never fabricates an admitted engine"
    );
    assert_eq!(ui.activate(Action::Search, 10), None);
    assert!(ui.search_active());
    ui.revoke_private_content(20);
    assert!(!ui.apply_assistant_response(retry, saved));
    assert_eq!(ui.assistant_snapshot(), Snapshot::UNAVAILABLE);
    assert!(core::mem::size_of::<Snapshot>() <= 32);
}

#[test]
fn leaving_home_cancels_a_live_request_but_never_cancels_its_already_stopped_review() {
    let mut ui = UiState::new();
    ui.apply_assistant(
        Projection {
            availability: Availability::Busy,
            phase: Phase::Listening,
            voice: true,
        },
        ui.connectivity_epoch(),
    );
    ui.navigate(Screen::Applications, 10);
    assert!(
        matches!(ui.take_assistant_request(), Some(Effect::Assistant(request))
        if request.command == Command::Cancel)
    );
    assert!(
        ui.take_assistant_request().is_none(),
        "one cancellation, no repeated polling effect"
    );
    // A distinct stopped review has no live inference to cancel.
    let mut ui = UiState::new();
    ui.apply_assistant(
        Projection {
            availability: Availability::Busy,
            phase: Phase::Review,
            voice: true,
        },
        ui.connectivity_epoch(),
    );
    ui.navigate(Screen::Applications, 40);
    assert!(
        !matches!(ui.take_assistant_request(), Some(Effect::Assistant(request))
        if request.command == Command::Cancel)
    );
}

#[test]
fn a_public_power_cover_preserves_cancel_without_importing_its_private_ack() {
    use gen_system::assistant::{Preferences, Snapshot};
    let mut ui = UiState::new();
    assert!(ui.apply_assistant(
        Projection {
            availability: Availability::Busy,
            phase: Phase::Listening,
            voice: true,
        },
        ui.connectivity_epoch(),
    ));
    assert!(ui.open_power_menu(10).is_none());
    assert!(ui.session_covered());
    let Some(Effect::Assistant(cancel)) = ui.take_assistant_request() else {
        panic!("the public power menu must stop inference before losing its UI owner");
    };
    assert_eq!(cancel.command, Command::Cancel);
    assert!(ui.take_assistant_request().is_none());
    assert!(ui.apply_assistant_response(
        cancel,
        Snapshot {
            preferences: Preferences {
                enabled: true,
                voice: true,
            },
            persisted: true,
            ..Snapshot::UNAVAILABLE
        },
    ));
    assert!(!ui.assistant_pending());
    assert_eq!(ui.assistant_snapshot(), Snapshot::UNAVAILABLE);
    assert!(ui.activate(Action::PowerCancel, 20).is_none());
    assert!(!ui.session_covered());
    assert!(
        matches!(ui.take_assistant_request(), Some(Effect::Assistant(refresh))
        if refresh.command == Command::Refresh)
    );
}

#[test]
fn retiring_a_begin_still_in_the_queue_supersedes_it_with_a_new_cancel() {
    use gen_system::assistant::Snapshot;
    let mut ui = UiState::new();
    let ready = Projection {
        availability: Availability::Ready,
        phase: Phase::Idle,
        voice: false,
    };
    ui.apply_assistant(ready, ui.connectivity_epoch());
    let Some(Effect::Assistant(begin)) = ui.activate(Action::Search, 10) else {
        panic!("begin");
    };
    ui.revoke_private_content(20);
    let Some(Effect::Assistant(cancel)) = ui.take_assistant_request() else {
        panic!("cancel");
    };
    assert_eq!(cancel.command, Command::Cancel);
    assert!(cancel.generation > begin.generation);
    assert_ne!(cancel.epoch, begin.epoch);
    assert!(!ui.apply_assistant_response(
        begin,
        Snapshot {
            projection: ready,
            ..Snapshot::UNAVAILABLE
        },
    ));
    assert!(ui.apply_assistant_response(cancel, Snapshot::UNAVAILABLE));
    assert!(!ui.assistant_pending());
    assert!(!ui.assistant_on_home());
}
