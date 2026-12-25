//! eUICC authority is independent of active subscriptions and never inferred by UI.
#[path = "support/allocations.rs"]
mod allocations;
use gen_app_contract::{
    Text,
    connectivity::{self as contract, Failure, Operation, OperationEvent, Stage, esim as e},
};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{
    Action, Effect, Renderer, UiState,
    connectivity::{Command, Control, EsimControl},
    settings::SettingsPage,
};
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
fn local() -> (Shell, UiState) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(SettingsPage::Cellular.screen(), 1);
    (shell, ui)
}
fn route() -> e::NetworkRoute {
    e::NetworkRoute {
        id: 14,
        generation: 4,
        revision: 7,
    }
}
fn card() -> e::Snapshot {
    let mut s = e::Snapshot {
        generation: 3,
        revision: 1,
        allowed: true,
        ..Default::default()
    };
    s.cards[0] = Some(e::Card {
        id: 6,
        slot: 0,
        port: 0,
        can_install: true,
        can_manage: true,
    });
    s.routes[0] = Some(e::Route {
        identity: route(),
        label: Text::literal("Wi-Fi de démonstration"),
    });
    s
}
fn tap(ui: &mut UiState, control: Control) -> Option<Effect> {
    ui.activate(Action::Connectivity(control), 500)
}
fn type_text(ui: &mut UiState, text: &str) {
    for (i, c) in text.chars().enumerate() {
        ui.key(KeyCode::Character(c), 100 + i as u64);
    }
}
fn install(ui: &mut UiState) {
    tap(ui, Control::Esim(EsimControl::Card(6)));
    tap(ui, Control::Esim(EsimControl::Install(6)));
    tap(ui, Control::Focus(1));
    type_text(ui, "LPA:1$carrier.example$matching-code");
}
fn start(ui: &mut UiState) -> contract::Request {
    tap(ui, Control::Esim(EsimControl::Route(route())));
    let Some(Effect::Connectivity(request)) = tap(ui, Control::Submit) else {
        panic!("start")
    };
    request
}
fn pending(phase: e::Phase) -> e::Pending {
    e::Pending {
        operation: 35,
        revision: 1,
        euicc: 6,
        phase,
        can_cancel: true,
        can_recover: false,
    }
}
fn accepted(ui: &mut UiState, request: contract::Request) {
    assert!(ui.connectivity_operation(OperationEvent {
        request,
        operation: Operation {
            id: 35,
            generation: 3
        },
        stage: Stage::Accepted
    }));
}
#[test]
fn empty_euicc_requires_explicit_current_network_and_transfers_secret_once() {
    let (_, mut ui) = local();
    assert!(ui.apply_esim(card(), ui.connectivity_epoch()));
    install(&mut ui);
    assert!(
        tap(&mut ui, Control::Submit).is_none(),
        "must not select the only route silently"
    );
    tap(
        &mut ui,
        Control::Esim(EsimControl::Route(e::NetworkRoute {
            revision: 6,
            ..route()
        })),
    );
    assert!(tap(&mut ui, Control::Submit).is_none());
    let request = start(&mut ui);
    assert_eq!(
        request.generation, 3,
        "uses eUICC generation even without a ready SIM"
    );
    assert_eq!(
        request.command,
        Command::Esim(e::Command::Start {
            euicc: 6,
            route: route()
        })
    );
    let secret = ui.take_connectivity_input(request).unwrap();
    assert_eq!(secret.secret(), "LPA:1$carrier.example$matching-code");
    assert!(ui.take_connectivity_input(request).is_none());
    assert!(ui.connectivity_completed(request, Err(Failure::Transport)));
    assert!(
        tap(&mut ui, Control::Submit).is_none(),
        "failed transfer must not replay a retained activation code"
    );
}
#[test]
fn only_accepted_operation_can_advance_to_offer_and_confirmation_is_revision_bound() {
    let (_, mut ui) = local();
    let mut s = card();
    assert!(ui.apply_esim(s.clone(), ui.connectivity_epoch()));
    install(&mut ui);
    let request = start(&mut ui);
    ui.take_connectivity_input(request).unwrap();
    accepted(&mut ui, request);
    s.revision = 2;
    s.pending = Some(e::Pending {
        operation: 34,
        ..pending(e::Phase::AwaitConsent)
    });
    s.offer = Some(e::Offer {
        operator: Text::literal("Opérateur exemple"),
        profile: Text::literal("Profil test"),
        confirmation_required: true,
    });
    assert!(ui.apply_esim(s.clone(), ui.connectivity_epoch()));
    assert_eq!(
        ui.connectivity_pending(),
        Some(request),
        "old operation must not complete a new request"
    );
    s.revision = 3;
    s.pending.as_mut().unwrap().operation = 35;
    assert!(ui.apply_esim(s.clone(), ui.connectivity_epoch()));
    assert!(ui.connectivity_pending().is_none());
    assert!(
        tap(&mut ui, Control::Submit).is_none(),
        "required confirmation is empty"
    );
    tap(&mut ui, Control::Focus(2));
    type_text(&mut ui, "492801");
    let stale = e::Command::Consent {
        operation: 35,
        revision: 0,
        accepted: true,
    };
    assert!(tap(&mut ui, Control::Request(Command::Esim(stale))).is_none());
    let Some(Effect::Connectivity(consent)) = tap(&mut ui, Control::Submit) else {
        panic!("consent")
    };
    assert_eq!(
        consent.command,
        Command::Esim(e::Command::Consent {
            operation: 35,
            revision: 1,
            accepted: true
        })
    );
    let input = ui.take_connectivity_input(consent).unwrap();
    assert!(input.secret().is_empty());
    assert_eq!(input.confirmation(), "492801");
    accepted(&mut ui, consent);
    s.revision += 1;
    assert!(ui.apply_esim(s.clone(), ui.connectivity_epoch()));
    assert_eq!(
        ui.connectivity_pending(),
        Some(consent),
        "unchanged consent phase is not a completed install"
    );
    assert!(
        tap(&mut ui, Control::Submit).is_none(),
        "double consent is not queued"
    );
    assert!(
        !ui.connectivity_completed(request, Ok(())),
        "late Start success cannot close confirmation"
    );
    ui.revoke_private_content(700);
    assert!(!ui.apply_esim(s, request.epoch));
    assert!(!ui.connectivity_completed(consent, Ok(())));
}
#[test]
fn cancellation_can_replace_only_same_admitted_workflow() {
    let (_, mut ui) = local();
    let mut s = card();
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    install(&mut ui);
    let request = start(&mut ui);
    ui.take_connectivity_input(request).unwrap();
    accepted(&mut ui, request);
    s.revision = 2;
    s.pending = Some(pending(e::Phase::Authenticating));
    ui.apply_esim(s, ui.connectivity_epoch());
    let command = e::Command::Cancel {
        operation: 35,
        revision: 1,
    };
    assert!(
        tap(
            &mut ui,
            Control::Request(Command::Esim(e::Command::Cancel {
                operation: 36,
                revision: 1
            }))
        )
        .is_none()
    );
    let Some(Effect::Connectivity(cancel)) = tap(&mut ui, Control::Request(Command::Esim(command)))
    else {
        panic!("cancel")
    };
    assert_ne!(cancel.id, request.id);
    assert!(!ui.connectivity_completed(request, Ok(())));
    assert_eq!(ui.connectivity_pending(), Some(cancel));
}
#[test]
fn unknown_requires_reconciliation_capability_and_selected_route() {
    let (_, mut ui) = local();
    let mut s = card();
    s.pending = Some(pending(e::Phase::Unknown));
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    tap(&mut ui, Control::Esim(EsimControl::Operation(35)));
    let command = Command::Esim(e::Command::Recover {
        operation: 35,
        revision: 1,
        route: route(),
    });
    tap(&mut ui, Control::Esim(EsimControl::Route(route())));
    assert!(tap(&mut ui, Control::Request(command)).is_none());
    s.revision += 1;
    s.pending.as_mut().unwrap().can_recover = true;
    ui.apply_esim(s, ui.connectivity_epoch());
    assert!(matches!(
        tap(&mut ui, Control::Request(command)),
        Some(Effect::Connectivity(_))
    ));
}
#[test]
fn profile_management_requires_current_route_and_confirmation_without_ready_sim() {
    let (_, mut ui) = local();
    let mut s = card();
    s.profiles[0] = Some(e::Profile {
        id: 9,
        euicc: 6,
        name: Text::literal("Profil exemple"),
        state: e::ProfileState::Disabled,
    });
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    tap(
        &mut ui,
        Control::Esim(EsimControl::Profile {
            euicc: 6,
            profile: 9,
        }),
    );
    let command = Command::Esim(e::Command::Manage {
        euicc: 6,
        profile: 9,
        action: e::Management::Enable,
        route: route(),
    });
    assert!(tap(&mut ui, Control::Request(command)).is_none());
    tap(&mut ui, Control::Esim(EsimControl::Route(route())));
    assert!(tap(&mut ui, Control::Request(command)).is_none());
    tap(&mut ui, Control::Confirm(command));
    s.revision += 1;
    s.routes[0].as_mut().unwrap().identity.revision += 1;
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    assert!(
        tap(&mut ui, Control::Request(command)).is_none(),
        "confirmation cannot revive a stale route"
    );
    tap(
        &mut ui,
        Control::Esim(EsimControl::Profile {
            euicc: 6,
            profile: 9,
        }),
    );
    let current = s.routes[0].as_ref().unwrap().identity;
    tap(&mut ui, Control::Esim(EsimControl::Route(current)));
    let command = Command::Esim(e::Command::Manage {
        euicc: 6,
        profile: 9,
        action: e::Management::Enable,
        route: current,
    });
    tap(&mut ui, Control::Confirm(command));
    assert!(matches!(
        tap(&mut ui, Control::Request(command)),
        Some(Effect::Connectivity(_))
    ));
}
#[test]
fn denied_and_generation_change_erase_input_and_do_not_reuse_permission() {
    let (_, mut ui) = local();
    let mut s = card();
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    install(&mut ui);
    s.revision += 1;
    s.allowed = false;
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    assert!(tap(&mut ui, Control::Submit).is_none());
    s.revision += 1;
    s.allowed = true;
    ui.apply_esim(s.clone(), ui.connectivity_epoch());
    tap(&mut ui, Control::Esim(EsimControl::Route(route())));
    assert!(
        tap(&mut ui, Control::Submit).is_none(),
        "revocation erased activation"
    );
    install(&mut ui);
    let request = start(&mut ui);
    s.generation += 1;
    s.revision = 1;
    ui.apply_esim(s, ui.connectivity_epoch());
    assert!(ui.connectivity_pending().is_none());
    assert_eq!(ui.connectivity_failure(), Some(Failure::Stale));
    assert!(ui.take_connectivity_input(request).is_none());
}
#[test]
fn cold_warm_transition_focus_and_lock_use_shared_geometry_without_allocations() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = local();
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.apply_esim(card(), ui.connectivity_epoch());
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let (_, counts) = allocations::measure(|| {
            renderer.render(&mut pixels, &mut ui, &shell, 1000);
            ui.activate(
                Action::Connectivity(Control::Esim(EsimControl::Install(6))),
                1001,
            );
            for now in [1001, 1040, 1090, 1300] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
            }
            ui.activate(Action::Connectivity(Control::Focus(1)), 1301);
            for now in [1301, 1380, 1500, 1700] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
            }
            let field = ui.connectivity_target(Control::Focus(1), 1700).unwrap();
            let area = ui.settings_viewport(1700);
            assert!(
                field.y >= area.y && field.y + field.h <= area.y + area.h,
                "field under keyboard: {field:?} in {area:?}"
            );
            assert_eq!(
                gen_ui::layout::hit_at(
                    &ui,
                    &shell,
                    field.x + field.w / 2,
                    field.y + field.h / 2,
                    1700
                ),
                Some(Action::Connectivity(Control::Focus(1)))
            );
            ui.revoke_private_content(1800);
            renderer.render(&mut pixels, &mut ui, &shell, 2000);
        });
        assert_eq!(counts, allocations::Counts::default());
    }
}
