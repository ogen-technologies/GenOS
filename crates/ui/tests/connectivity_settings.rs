//! Transport state is authoritative; forms dispatch bounded identity-based intents.
#[path = "support/allocations.rs"]
mod allocations;
use gen_hal::{KeyCode, connectivity::*};
use gen_shell::Shell;
use gen_ui::{
    Action, Effect, Renderer, UiState,
    connectivity::{Command, Control, Radio},
    settings::SettingsPage as Page,
};
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
fn local(page: Page) -> (Shell, UiState) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(page.screen(), 1);
    (shell, ui)
}
fn status() -> Status {
    Status {
        revision: 1,
        generation: 1,
        authorized: true,
        enabled: true,
        phase: Phase::Idle,
        pending: None,
        last_error: None,
    }
}
fn wifi() -> WifiSnapshot {
    WifiSnapshot {
        status: status(),
        capabilities: WifiCapabilities {
            present: true,
            wpa2_personal: true,
            wpa3_personal: true,
            ..WifiCapabilities::NONE
        },
        networks: [None; wifi::MAX_NETWORKS],
        profiles: [None; wifi::MAX_PROFILES],
        connected: None,
        truncated: false,
    }
}
fn dispatch(ui: &mut UiState, command: Command) -> Option<Effect> {
    ui.activate(Action::Connectivity(Control::Request(command)), 20)
}
fn type_text(ui: &mut UiState, text: &str) {
    for (i, c) in text.chars().enumerate() {
        ui.key(KeyCode::Character(c), 100 + i as u64);
    }
}
#[test]
fn unavailable_never_becomes_connected_and_state_requires_authoritative_revision() {
    let (_, mut ui) = local(Page::Wifi);
    assert_eq!(
        dispatch(&mut ui, Command::SetEnabled(Radio::Wifi, true)),
        None
    );
    let epoch = ui.connectivity_epoch();
    let mut state = wifi();
    assert!(ui.apply_wifi(&state, epoch));
    assert!(!ui.apply_wifi(&state, epoch));
    let Some(Effect::Connectivity(request)) = dispatch(&mut ui, Command::Scan(Radio::Wifi)) else {
        panic!("scan intent")
    };
    assert_eq!(dispatch(&mut ui, Command::Scan(Radio::Wifi)), None);
    assert!(ui.connectivity_completed(request, Err(Failure::Timeout)));
    assert_eq!(ui.connectivity_failure(), Some(Failure::Timeout));
    state.status.revision += 1;
    ui.revoke_private_content(200);
    assert!(!ui.apply_wifi(&state, epoch));
    assert!(!ui.connectivity_completed(request, Ok(())));
    assert!(ui.take_connectivity_input(request).is_none());
}
#[test]
fn scan_reorder_does_not_change_selected_network_and_secret_is_extracted_once() {
    let (_, mut ui) = local(Page::Wifi);
    let mut state = wifi();
    let a = WifiNetwork {
        bssid: [2, 1, 2, 3, 4, 5],
        ssid: Some(Ssid::new(b"Home").unwrap()),
        security: WifiSecurity::Wpa2Personal,
        signal_dbm: -50,
        frequency_mhz: 2412,
    };
    let b = WifiNetwork {
        bssid: [2, 1, 2, 3, 4, 6],
        ssid: Some(Ssid::new(b"Other").unwrap()),
        ..a
    };
    state.networks[0] = Some(a);
    state.networks[1] = Some(b);
    assert!(ui.apply_wifi(&state, ui.connectivity_epoch()));
    ui.activate(Action::Connectivity(Control::Wifi(a.bssid)), 2);
    state.networks.swap(0, 1);
    state.status.revision += 1;
    assert!(ui.apply_wifi(&state, ui.connectivity_epoch()));
    ui.activate(Action::Connectivity(Control::JoinNetwork), 4);
    ui.activate(Action::Connectivity(Control::Focus(1)), 5);
    type_text(&mut ui, "password123");
    let Some(Effect::Connectivity(request)) =
        ui.activate(Action::Connectivity(Control::Submit), 300)
    else {
        panic!("join intent")
    };
    assert_eq!(
        request.command,
        Command::JoinWifi {
            bssid: Some(a.bssid),
            security: a.security
        }
    );
    let input = ui.take_connectivity_input(request).unwrap();
    assert_eq!(input.name(), "Home");
    assert_eq!(input.secret(), "password123");
    assert!(ui.take_connectivity_input(request).is_none());
    assert!(ui.connectivity_completed(request, Err(Failure::Authentication)));
    assert_eq!(
        ui.activate(Action::Connectivity(Control::Submit), 301),
        None,
        "failed credential cannot be resubmitted implicitly"
    );
}
#[test]
fn usb_requires_confirmation_and_attachment_identity_survives_only_current_connection() {
    let (_, mut ui) = local(Page::Usb);
    let mut usb = UsbSnapshot {
        status: status(),
        capabilities: UsbCapabilities {
            present: true,
            selected_files: true,
            ..UsbCapabilities::NONE
        },
        connection: Some(UsbConnection {
            attachment: 7,
            data_role: UsbDataRole::Device,
            power_role: UsbPowerRole::Sink,
        }),
        mode: UsbMode::ChargeOnly,
        unlocked: true,
    };
    assert!(ui.apply_usb(&usb, ui.connectivity_epoch()));
    let command = Command::SetUsbMode {
        attachment: 7,
        mode: UsbMode::SelectedFiles,
    };
    assert_eq!(dispatch(&mut ui, command), None);
    ui.activate(Action::Connectivity(Control::Confirm(command)), 3);
    usb.connection.as_mut().unwrap().attachment = 8;
    usb.status.revision += 1;
    assert!(ui.apply_usb(&usb, ui.connectivity_epoch()));
    assert_eq!(
        dispatch(&mut ui, command),
        None,
        "old consent must not authorize new cable"
    );
    let command = Command::SetUsbMode {
        attachment: 8,
        mode: UsbMode::SelectedFiles,
    };
    ui.activate(Action::Connectivity(Control::Confirm(command)), 5);
    assert!(matches!(
        dispatch(&mut ui, command),
        Some(Effect::Connectivity(_))
    ));
}
#[test]
fn sim_pin_is_sensitive_bounded_and_retry_count_is_not_optimistically_changed() {
    use gen_app_contract::telephony as t;
    let (_, mut ui) = local(Page::Cellular);
    let id = t::SubscriptionId::from_raw(1).unwrap();
    let mut state = t::Snapshot {
        locked: false,
        allowed: true,
        first_unlock_done: true,
        ..t::Snapshot::EMPTY
    };
    state.subscriptions[0] = Some(t::Subscription {
        id,
        kind: t::SimKind::Physical { slot: 0 },
        sim: t::SimState::PinRequired,
        pin_remaining: Some(2),
        puk_remaining: None,
        registration: t::Registration::Offline,
        radio_enabled: true,
        capabilities: t::Capabilities::default(),
    });
    assert!(ui.apply_telephony(&state, ui.connectivity_epoch()));
    ui.activate(Action::Connectivity(Control::Subscription(id)), 2);
    ui.activate(Action::Connectivity(Control::UnlockSim(id)), 3);
    ui.activate(Action::Connectivity(Control::Focus(1)), 4);
    type_text(&mut ui, "1234");
    let Some(Effect::Connectivity(request)) =
        ui.activate(Action::Connectivity(Control::Submit), 300)
    else {
        panic!("unlock intent")
    };
    assert_eq!(request.command, Command::UnlockSim { id, puk: false });
    let input = ui.take_connectivity_input(request).unwrap();
    assert_eq!(input.secret(), "1234");
    assert!(input.name().is_empty());
    ui.connectivity_completed(request, Err(Failure::Authentication));
    assert!(
        !ui.apply_telephony(&state, ui.connectivity_epoch()),
        "UI did not invent a revision or a retry"
    );
    assert_eq!(
        ui.activate(Action::Connectivity(Control::Submit), 301),
        None
    );
}
#[test]
fn populated_connection_pages_and_forms_allocate_nothing_during_render_or_dispatch() {
    let (shell, mut ui) = local(Page::Wifi);
    assert!(ui.apply_wifi(&wifi(), ui.connectivity_epoch()));
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        ui.activate(Action::Connectivity(Control::AddNetwork), 1001);
        ui.activate(Action::Connectivity(Control::Focus(0)), 1002);
        type_text(&mut ui, "Hidden");
        renderer.render(&mut pixels, &mut ui, &shell, 1300);
        ui.close(1400);
        renderer.render(&mut pixels, &mut ui, &shell, 1600);
        ui.revoke_private_content(1700);
        renderer.render(&mut pixels, &mut ui, &shell, 1800);
    });
    assert_eq!(counts, allocations::Counts::default());
}
#[test]
fn bluetooth_passkey_and_confirmation_are_bound_to_current_challenge() {
    let (_, mut ui) = local(Page::Bluetooth);
    let peer = PeerId(17);
    let mut bt = BluetoothSnapshot {
        status: Status {
            phase: Phase::AwaitingConfirmation,
            ..status()
        },
        capabilities: BluetoothCapabilities {
            present: true,
            low_energy: true,
            ..BluetoothCapabilities::NONE
        },
        peers: [None; bluetooth::MAX_PEERS],
        connected: [None; bluetooth::MAX_LINKS],
        pairing: Some(bluetooth::PairingChallenge {
            operation: Operation {
                id: 9,
                generation: 1,
            },
            peer,
            challenge: 22,
            method: PairingMethod::PasskeyEntry,
            expires_at_us: 20000,
            answered: false,
        }),
        truncated: false,
    };
    let mut name = [0; 64];
    name[..8].copy_from_slice(b"Keyboard");
    bt.peers[0] = Some(BluetoothPeer {
        id: peer,
        name,
        name_len: 8,
        signal_dbm: -45,
        bonded: false,
    });
    assert!(ui.apply_bluetooth(&bt, ui.connectivity_epoch()));
    ui.activate(Action::Connectivity(Control::Bluetooth(peer)), 1);
    ui.activate(Action::Connectivity(Control::EnterPasskey(peer)), 2);
    ui.activate(Action::Connectivity(Control::Focus(1)), 3);
    type_text(&mut ui, "001234");
    let Some(Effect::Connectivity(request)) =
        ui.activate(Action::Connectivity(Control::Submit), 300)
    else {
        panic!("passkey intent")
    };
    assert_eq!(
        request.command,
        Command::BluetoothPasskey {
            peer,
            challenge: 22
        }
    );
    assert_eq!(
        ui.take_connectivity_input(request).unwrap().secret(),
        "001234"
    );
    ui.connectivity_completed(request, Ok(()));
    bt.pairing.as_mut().unwrap().challenge = 23;
    bt.status.revision += 1;
    assert!(ui.apply_bluetooth(&bt, ui.connectivity_epoch()));
    assert_eq!(
        dispatch(
            &mut ui,
            Command::ConfirmBluetooth {
                peer,
                challenge: 22,
                response: PairingResponse::Reject
            }
        ),
        None
    );
}
#[test]
fn notifications_grouped_projection_has_stable_tokens_and_is_erased_on_revocation() {
    use gen_app_contract::{
        AppId, Text,
        notifications::{Entry, Projection, Target, Token},
    };
    let (shell, mut ui) = local(Page::Wifi);
    let epoch = ui.connectivity_epoch();
    let mut projection = Projection {
        revision: 1,
        ..Projection::default()
    };
    let token = Token {
        id: 10,
        revision: 1,
        security_epoch: 7,
    };
    projection.entries[4] = Some(Entry {
        token,
        source: AppId::Messages,
        target: Target::Conversation {
            subscription: 1,
            conversation: 2,
        },
        count: 3,
        at: 50,
        pinned: false,
        private: true,
        title: Text::literal("Alice"),
        body: Text::literal("Message privé"),
    });
    assert!(ui.apply_notifications(projection, epoch));
    assert_eq!(ui.notification_count(), 1);
    ui.open(gen_ui::Modal::Notifications, 10);
    assert_eq!(
        ui.activate(Action::Notification(token), 11),
        Some(Effect::Notification(token))
    );
    assert_eq!(
        ui.activate(
            Action::Notification(Token {
                revision: 0,
                ..token
            }),
            12
        ),
        None
    );
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 400);
        ui.revoke_private_content(500);
        renderer.render(&mut pixels, &mut ui, &shell, 600);
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(ui.notification_count(), 0);
    assert!(!ui.apply_notifications(
        Projection {
            revision: 2,
            ..Projection::default()
        },
        epoch
    ));
    assert_eq!(ui.activate(Action::Notification(token), 700), None);
}

#[test]
fn opening_keyboard_reveals_the_wifi_field_and_submit_with_current_viewport() {
    for reduced in [false, true] {
        let (shell, mut ui) = local(Page::Wifi);
        if !reduced {
            ui.activate(Action::ReducedMotion, 0);
        }
        let mut snapshot = wifi();
        snapshot.networks[0] = Some(WifiNetwork {
            bssid: [2, 1, 2, 3, 4, 5],
            ssid: Some(Ssid::new(b"Synthetic").unwrap()),
            security: WifiSecurity::Wpa2Personal,
            signal_dbm: -40,
            frequency_mhz: 2412,
        });
        ui.apply_wifi(&snapshot, ui.connectivity_epoch());
        ui.activate(Action::Connectivity(Control::Wifi([2, 1, 2, 3, 4, 5])), 1);
        ui.activate(Action::Connectivity(Control::JoinNetwork), 2);
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        ui.activate(Action::Connectivity(Control::Focus(1)), 1010);
        type_text(&mut ui, "password");
        for now in [1010, 1060, 1120, 1300, 1500] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
        }
        let area = ui.settings_viewport(1500);
        let field = ui.connectivity_target(Control::Focus(1), 1500).unwrap();
        let submit = ui.connectivity_target(Control::Submit, 1500).unwrap();
        assert!(
            field.y >= area.y && field.y + field.h <= area.y + area.h,
            "field under keyboard: {field:?}, {area:?}"
        );
        assert!(
            submit.y >= area.y && submit.y + submit.h <= area.y + area.h,
            "submit under keyboard: {submit:?}, {area:?}"
        );
    }
}

#[test]
fn acknowledgement_keeps_form_and_only_correlated_terminal_operation_can_close_it() {
    use gen_ui::connectivity::{OperationEvent, Progress, Stage};
    let (_, mut ui) = local(Page::Wifi);
    assert!(ui.apply_wifi(&wifi(), ui.connectivity_epoch()));
    ui.activate(Action::Connectivity(Control::AddNetwork), 2);
    ui.activate(Action::Connectivity(Control::Focus(0)), 3);
    type_text(&mut ui, "Retained network");
    ui.activate(Action::Connectivity(Control::Focus(1)), 200);
    type_text(&mut ui, "password123");
    let Some(Effect::Connectivity(request)) =
        ui.activate(Action::Connectivity(Control::Submit), 400)
    else {
        panic!("submit")
    };
    let input = ui.take_connectivity_input(request).unwrap();
    assert_eq!(input.name(), "Retained network");
    let operation = Operation {
        id: 41,
        generation: 1,
    };
    assert!(!ui.connectivity_operation(OperationEvent {
        request,
        operation,
        stage: Stage::Completed(Ok(()))
    }));
    assert!(ui.connectivity_operation(OperationEvent {
        request,
        operation,
        stage: Stage::Accepted
    }));
    assert!(
        ui.connectivity_target(Control::Focus(0), 400).is_some(),
        "accepted request retains its form"
    );
    assert_eq!(ui.connectivity_pending(), Some(request));
    assert!(!ui.connectivity_operation(OperationEvent {
        request,
        operation: Operation {
            id: 42,
            ..operation
        },
        stage: Stage::Completed(Ok(()))
    }));
    assert!(ui.connectivity_operation(OperationEvent {
        request,
        operation,
        stage: Stage::Progress(Progress::WaitingForAddress)
    }));
    assert_eq!(
        ui.connectivity_progress(),
        Some(Progress::WaitingForAddress)
    );
    assert!(ui.connectivity_operation(OperationEvent {
        request,
        operation,
        stage: Stage::Completed(Err(Failure::Timeout))
    }));
    assert!(ui.connectivity_target(Control::Focus(0), 401).is_some());
    assert_eq!(
        ui.activate(Action::Connectivity(Control::Submit), 402),
        None,
        "secrets were erased at handoff"
    );
    ui.revoke_private_content(410);
    assert!(!ui.connectivity_operation(OperationEvent {
        request,
        operation,
        stage: Stage::Completed(Ok(()))
    }));
}

#[test]
fn reversible_form_motion_and_lock_remain_allocation_free() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = local(Page::Wifi);
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.apply_wifi(&wifi(), ui.connectivity_epoch());
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let (_, counts) = allocations::measure(|| {
            renderer.render(&mut pixels, &mut ui, &shell, 1000);
            ui.activate(Action::Connectivity(Control::AddNetwork), 1001);
            for now in [1001, 1040, 1090] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
            }
            ui.activate(Action::Connectivity(Control::Cancel), 1091);
            renderer.render(&mut pixels, &mut ui, &shell, 1120);
            ui.activate(Action::Connectivity(Control::AddNetwork), 1121);
            for now in [1121, 1170, 1300, 1500] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
            }
            let rect = ui.connectivity_target(Control::Focus(0), 1500).unwrap();
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, rect.x + rect.w / 2, rect.y + rect.h / 2, 1500),
                Some(Action::Connectivity(Control::Focus(0)))
            );
            ui.lock_prompt(1600);
            renderer.render(&mut pixels, &mut ui, &shell, 1800);
        });
        assert_eq!(counts, allocations::Counts::default());
    }
}
