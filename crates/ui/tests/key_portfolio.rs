#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::key_portfolio as model;
use gen_app_contract::{AppError, Text, key_portfolio::*};
use gen_graphics::{Command as DrawCommand, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{
    Action, Effect, KeyPortfolioControl as Control, Renderer, Screen, UiState,
    gpu_scene::SceneRenderer, layout, settings::SettingsPage as Page,
};
fn projection(revision: u64) -> Projection {
    let mut p = Projection {
        available: true,
        revision,
        audit_head: [7; 32],
        page: gen_app_contract::key_portfolio::Page::Keys(KeyPage {
            next: Some([11; 32]),
            ..KeyPage::default()
        }),
        ..Projection::default()
    };
    keys_mut(&mut p).items[0] = Some(Key {
        id: [11; 32],
        label: Text::literal("Communication privée"),
        fingerprint: [14; 32],
        algorithm: Algorithm::MlKem768,
        state: State::Active,
        version: 1,
        material_version: 1,
        envelope_revision: 1,
        recipients: 1,
        not_before: 0,
        expires_at: 0,
        exportable: false,
        local: LocalKeyState::Available,
        importable: false,
    });
    p
}
fn keys(p: &Projection) -> &KeyPage {
    let gen_app_contract::key_portfolio::Page::Keys(page) = &p.page else {
        panic!("key page")
    };
    page
}
fn keys_mut(p: &mut Projection) -> &mut KeyPage {
    let gen_app_contract::key_portfolio::Page::Keys(page) = &mut p.page else {
        panic!("key page")
    };
    page
}
fn request(ui: &mut UiState) -> Request {
    let Some(Effect::KeyPortfolio(r)) = ui.take_key_portfolio_effect() else {
        panic!("request")
    };
    r
}
fn fixture() -> Box<UiState> {
    let mut ui = Box::new(UiState::new());
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Setting(Page::KeyPortfolio), 10);
    ui
}
fn ready() -> Box<UiState> {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    assert!(ui.apply_key_portfolio(refresh, projection(5)));
    ui
}
fn operation(ui: &mut UiState, control: Control, now: u64) -> Request {
    let Some(Effect::KeyPortfolio(request)) = ui.activate(Action::KeyPortfolio(control), now)
    else {
        panic!("expected a typed portfolio request")
    };
    request
}
fn with_page(page: model::Page) -> Projection {
    Projection {
        available: true,
        revision: 5,
        audit_head: [7; 32],
        page,
        ..Projection::default()
    }
}
fn history() -> model::Page {
    let mut items = [None; PAGE];
    items[0] = Some(AuditEntry {
        sequence: 9,
        revision: 5,
        at: 1_800_000_000,
        event: AuditEvent::Rotated,
        key: Some([11; 32]),
        actor: [12; 32],
        hash: [13; 32],
    });
    model::Page::History(AuditPage {
        items,
        next: Some(9),
        verified_to: AuditPin {
            sequence: 10,
            revision: 5,
            hash: [7; 32],
        },
    })
}
fn versions() -> model::Page {
    let mut items: [Option<Key>; PAGE] = core::array::from_fn(|_| None);
    items[0] = keys_mut(&mut projection(5)).items[0].take();
    items[0].as_mut().unwrap().state = State::Revoked;
    items[1] = keys_mut(&mut projection(5)).items[0].take();
    items[1].as_mut().unwrap().version = 2;
    model::Page::Versions(VersionPage {
        key: [11; 32],
        items,
        next: Some(2),
    })
}
fn devices() -> model::Page {
    let mut page = DevicePage {
        items: core::array::from_fn(|_| None),
        next: Some([20; 32]),
    };
    for (index, current) in [true, false].into_iter().enumerate() {
        page.items[index] = Some(Device {
            id: [index as u8 + 1; 32],
            label: Text::literal("Appareil de confiance"),
            epoch: 12,
            active: true,
            current,
            strength: IdentityStrength::DeviceKey,
            receiving_fingerprint: Some([21; 32]),
        });
    }
    model::Page::Devices(page)
}
fn receivers() -> model::Page {
    let model::Page::Devices(devices) = devices() else {
        unreachable!()
    };
    model::Page::Receivers(ReceiverPage {
        key: [11; 32],
        version: 1,
        devices,
    })
}
fn recovery() -> RecoveryPage {
    RecoveryPage {
        local: Some(RecoveryMetadata {
            epoch: 3,
            kit_digest: [5; 32],
            owner_anchor: [6; 32],
            verified_local: false,
        }),
        server_epoch: 2,
        server_digest: [3; 32],
        server_anchor: [4; 32],
        server_active: true,
        covered_keys: 1,
        active_keys: 3,
        required_keys: 2,
        pending_epoch: 4,
        pending_digest: [9; 32],
        pending_covered_keys: 1,
        media: MediaAvailability::Unavailable,
    }
}
fn enrollment(state: EnrollmentState) -> model::Page {
    model::Page::Enrollment(EnrollmentPage {
        code: Text::literal("abcdef0123456789abcdef0123456789"),
        label: Text::literal("Mon nouvel appareil"),
        address: Text::literal("moncompte@ogen-technologies.com"),
        device: [30; 32],
        receiving_fingerprint: [31; 32],
        expires_at: 1_800_000_000,
        state,
    })
}
fn type_text(ui: &mut UiState, text: &str, now: u64) {
    for (index, character) in text.chars().enumerate() {
        ui.key(gen_hal::KeyCode::Character(character), now + index as u64);
    }
}
#[test]
fn explicit_confirmations_use_current_revision_and_stale_responses_cannot_reopen_or_change_keys() {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    assert_eq!(refresh.command, Command::Refresh);
    assert!(!ui.apply_key_portfolio(
        Request {
            generation: refresh.generation + 1,
            ..refresh
        },
        projection(5)
    ));
    assert!(ui.apply_key_portfolio(refresh, projection(5)));
    let shell = Shell::new();
    for control in [
        Control::Open([11; 32]),
        Control::Refresh,
        Control::Create(Algorithm::MlKem768),
        Control::Create(Algorithm::MlDsa65),
        Control::Create(Algorithm::XgenK512),
        Control::Next,
    ] {
        let target = ui
            .key_portfolio_target(control, 15)
            .expect("every listed operation has a visible row");
        assert_eq!(
            layout::hit_at(
                &ui,
                &shell,
                target.x + target.w / 2,
                target.y + target.h / 2,
                15
            ),
            Some(Action::KeyPortfolio(control))
        );
    }
    assert_eq!(
        ui.activate(
            Action::KeyPortfolio(Control::Create(Algorithm::MlDsa65)),
            20
        ),
        None
    );
    assert!(ui.key_portfolio_pending().is_none());
    ui.activate(Action::KeyPortfolio(Control::Back), 21);
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 30);
    ui.activate(Action::KeyPortfolio(Control::Revoke), 40);
    assert!(ui.key_portfolio_pending().is_none());
    let Some(Effect::KeyPortfolio(revoke)) =
        ui.activate(Action::KeyPortfolio(Control::Confirm), 50)
    else {
        panic!("confirmed revoke")
    };
    assert_eq!(revoke.revision, 5);
    assert_eq!(
        revoke.command,
        Command::Revoke {
            id: [11; 32],
            version: 1
        }
    );
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::Confirm), 51),
        None
    );
    assert!(!ui.apply_key_portfolio(refresh, projection(7)));
    let mut error = Projection {
        available: true,
        revision: 5,
        error: Some(AppError::Busy),
        ..Projection::default()
    };
    keys_mut(&mut error).items[0] = keys_mut(&mut projection(5)).items[0].take();
    assert!(ui.apply_key_portfolio(revoke, error));
    assert_eq!(
        ui.activate(
            Action::KeyPortfolio(Control::Create(Algorithm::XgenK512)),
            60
        ),
        None,
        "ambiguous replies require refresh"
    );
    let Some(Effect::KeyPortfolio(refresh)) =
        ui.activate(Action::KeyPortfolio(Control::Refresh), 70)
    else {
        panic!("refresh")
    };
    let mut state = projection(6);
    keys_mut(&mut state).items[0].as_mut().unwrap().state = State::Revoked;
    assert!(ui.apply_key_portfolio(refresh, state));
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 80);
    assert_eq!(ui.activate(Action::KeyPortfolio(Control::Rotate), 90), None);
    assert!(ui.key_portfolio_pending().is_none());
    assert!(matches!(
        keys(ui.key_portfolio_projection()).items[0]
            .as_ref()
            .unwrap()
            .state,
        State::Revoked
    ));
    ui.close(100);
    assert_eq!(ui.screen(), Screen::Setting(Page::KeyPortfolio));
    ui.close(110);
    assert_eq!(ui.screen(), Screen::Home);
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
}
#[test]
fn lock_cancels_exact_request_and_erases_metadata_before_any_late_service_reply() {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    assert!(ui.apply_key_portfolio(refresh, projection(5)));
    let Some(Effect::KeyPortfolio(next)) = ui.activate(Action::KeyPortfolio(Control::Next), 20)
    else {
        panic!("next page")
    };
    ui.lock_prompt(30);
    assert!(ui.key_portfolio_pending().is_none());
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
    let cancel = request(&mut ui);
    assert_eq!(cancel.generation, next.generation);
    assert_eq!(cancel.epoch, next.epoch);
    assert_eq!(cancel.command, Command::Cancel);
    assert!(!ui.apply_key_portfolio(next, projection(6)));
    assert_eq!(
        ui.activate(
            Action::KeyPortfolio(Control::Create(Algorithm::MlKem768)),
            40
        ),
        None
    );
}
#[test]
fn shared_settings_geometry_and_renderer_cover_every_wallet_route_without_allocations() {
    for hand in gen_desktop::Handedness::ALL {
        let shell = Shell::new();
        let mut ui = fixture();
        ui.activate(Action::Handedness(hand), 1);
        let refresh = request(&mut ui);
        ui.apply_key_portfolio(refresh, projection(5));
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let mut gpu = Box::<SceneRenderer>::default();
        let mut arena = vec![DrawCommand::EMPTY; MAX_COMMANDS];
        for (i, control) in [
            None,
            Some(Control::Open([11; 32])),
            Some(Control::Rotate),
            Some(Control::Back),
        ]
        .into_iter()
        .enumerate()
        {
            let now = 1000 + i as u64 * 1000;
            if let Some(c) = control {
                ui.activate(Action::KeyPortfolio(c), now);
            }
            let back = layout::back(&ui);
            assert_eq!(
                layout::hit_at(
                    &ui,
                    &shell,
                    back.x + back.w / 2,
                    back.y + back.h / 2,
                    now + 300
                ),
                Some(Action::Close)
            );
            let (_, counts) = allocations::measure(|| {
                renderer.render(&mut pixels, &mut ui, &shell, now + 300);
                gpu.render(
                    &mut SceneFrame::new(&mut arena, 1),
                    &mut ui,
                    &shell,
                    now + 300,
                    4,
                );
            });
            assert_eq!(counts, allocations::Counts::default());
        }
    }
}

#[test]
fn uncertain_writes_require_explicit_exact_retry_and_never_reenable_key_creation() {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    let mut p = projection(5);
    p.pending_mutation = true;
    p.error = Some(AppError::Busy);
    ui.apply_key_portfolio(refresh, p);
    assert_eq!(
        ui.activate(
            Action::KeyPortfolio(Control::Create(Algorithm::XgenK512)),
            20
        ),
        None
    );
    assert_eq!(ui.activate(Action::KeyPortfolio(Control::Retry), 21), None);
    assert!(ui.key_portfolio_pending().is_none());
    let Some(Effect::KeyPortfolio(retry)) = ui.activate(Action::KeyPortfolio(Control::Confirm), 22)
    else {
        panic!("exact retry needs confirmation");
    };
    assert_eq!(retry.command, Command::RetryPending);
    assert_eq!(retry.revision, 5);
    ui.lock_prompt(23);
    assert!(!ui.apply_key_portfolio(retry, projection(6)));
}

#[test]
fn device_revocation_uses_observed_epoch_and_cannot_target_current_device() {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    ui.apply_key_portfolio(refresh, projection(5));
    let Some(Effect::KeyPortfolio(query)) = ui.activate(Action::KeyPortfolio(Control::Devices), 20)
    else {
        panic!("devices query");
    };
    assert_eq!(query.command, Command::Devices { after: None });
    let mut devices = DevicePage {
        items: core::array::from_fn(|_| None),
        next: None,
    };
    for (index, current) in [true, false].into_iter().enumerate() {
        devices.items[index] = Some(Device {
            id: [index as u8 + 1; 32],
            label: Text::literal("Appareil"),
            epoch: 12,
            active: true,
            current,
            strength: IdentityStrength::DeviceKey,
            receiving_fingerprint: Some([21; 32]),
        });
    }
    let p = Projection {
        available: true,
        revision: 5,
        page: gen_app_contract::key_portfolio::Page::Devices(devices),
        ..Projection::default()
    };
    assert!(ui.apply_key_portfolio(query, p));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::RevokeDevice([1; 32])), 30),
        None
    );
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::Confirm), 31),
        None
    );
    ui.activate(Action::KeyPortfolio(Control::RevokeDevice([2; 32])), 32);
    assert!(ui.key_portfolio_pending().is_none());
    let Some(Effect::KeyPortfolio(revoke)) =
        ui.activate(Action::KeyPortfolio(Control::Confirm), 33)
    else {
        panic!("confirmed device revoke");
    };
    assert_eq!(
        revoke.command,
        Command::RevokeDevice {
            id: [2; 32],
            epoch: 12
        }
    );
    ui.lock_prompt(34);
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
    assert!(!ui.apply_key_portfolio(revoke, projection(6)));
}

#[test]
fn audit_and_version_pages_keep_exact_cursors_and_historical_versions_read_only() {
    let mut ui = ready();
    let query = operation(&mut ui, Control::History, 20);
    assert_eq!(query.command, Command::History { after: 0 });
    assert!(ui.apply_key_portfolio(query, with_page(history())));
    assert!(matches!(
        ui.key_portfolio_projection().page,
        model::Page::History(_)
    ));
    ui.activate(Action::KeyPortfolio(Control::OpenAudit(9)), 21);
    ui.close(22);
    let next = operation(&mut ui, Control::NextHistory, 23);
    assert_eq!(next.command, Command::History { after: 9 });
    let mut failure = with_page(model::Page::Keys(KeyPage::default()));
    failure.error = Some(AppError::Storage);
    assert!(ui.apply_key_portfolio(next, failure));
    let model::Page::History(page) = &ui.key_portfolio_projection().page else {
        panic!("retain reviewed history on failure")
    };
    assert_eq!(page.items[0].unwrap().sequence, 9);
    let reload = operation(&mut ui, Control::Reload, 24);
    assert_eq!(reload.command, Command::History { after: 0 });
    assert!(ui.apply_key_portfolio(reload, with_page(history())));
    ui.close(25);
    let back = request(&mut ui);
    assert_eq!(back.command, Command::Refresh);
    assert!(ui.apply_key_portfolio(back, projection(5)));
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 26);
    let query = operation(&mut ui, Control::Versions([11; 32]), 27);
    assert_eq!(
        query.command,
        Command::Versions {
            id: [11; 32],
            after: 0
        }
    );
    assert!(ui.apply_key_portfolio(query, with_page(versions())));
    ui.activate(
        Action::KeyPortfolio(Control::OpenVersion {
            id: [11; 32],
            version: 2,
        }),
        28,
    );
    assert_eq!(ui.activate(Action::KeyPortfolio(Control::Rotate), 29), None);
    assert_eq!(ui.activate(Action::KeyPortfolio(Control::Revoke), 30), None);
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::Confirm), 31),
        None
    );
    assert!(
        ui.key_portfolio_pending().is_none(),
        "even active historical metadata is not a mutation head"
    );
    ui.close(32);
    let next = operation(&mut ui, Control::NextVersions, 33);
    assert_eq!(
        next.command,
        Command::Versions {
            id: [11; 32],
            after: 2
        }
    );
    ui.lock_prompt(34);
    assert!(!ui.apply_key_portfolio(next, with_page(versions())));
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn enrollment_uses_native_fields_target_account_and_explicit_identity_bound_approval() {
    let mut ui = ready();
    let query = operation(&mut ui, Control::Devices, 20);
    assert!(ui.apply_key_portfolio(query, with_page(devices())));
    ui.activate(Action::KeyPortfolio(Control::AddDevice), 30);
    assert!(
        ui.key_portfolio_target(Control::SubmitEnrollment, 31)
            .is_none()
    );
    ui.activate(Action::KeyPortfolio(Control::Focus(0)), 40);
    type_text(&mut ui, "Mon PC", 1000);
    assert_eq!(
        ui.key(gen_hal::KeyCode::Enter, 1200),
        None,
        "an account alias is required"
    );
    ui.activate(Action::KeyPortfolio(Control::Focus(1)), 1300);
    type_text(&mut ui, "MonCompte@OGEN-TECHNOLOGIES.COM", 1400);
    let Some(Effect::KeyPortfolio(begin)) = ui.key(gen_hal::KeyCode::Enter, 1800) else {
        panic!("native keyboard submission")
    };
    assert_eq!(
        begin.command,
        Command::BeginEnrollment {
            label: Text::literal("Mon PC"),
            address: Text::literal("moncompte@ogen-technologies.com")
        }
    );
    assert!(!ui.query_active());
    assert!(ui.apply_key_portfolio(
        begin,
        with_page(enrollment(EnrollmentState::AwaitingApproval))
    ));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ApproveEnrollment), 1900),
        None,
        "a requesting device cannot approve itself"
    );
    let poll = operation(&mut ui, Control::PollEnrollment, 2000);
    assert_eq!(poll.command, Command::PollEnrollment);
    assert!(ui.apply_key_portfolio(poll, with_page(enrollment(EnrollmentState::Approved))));
    ui.close(2100);
    let back = request(&mut ui);
    assert_eq!(back.command, Command::Devices { after: None });
    assert!(ui.apply_key_portfolio(back, with_page(devices())));
    ui.activate(Action::KeyPortfolio(Control::ReviewDevice), 2200);
    ui.activate(Action::KeyPortfolio(Control::Focus(0)), 2300);
    type_text(&mut ui, "gABC", 2400);
    assert_eq!(ui.key(gen_hal::KeyCode::Enter, 2500), None);
    type_text(&mut ui, "abcdef0123456789abcdef0123456789", 2600);
    let Some(Effect::KeyPortfolio(review)) = ui.key(gen_hal::KeyCode::Enter, 2800) else {
        panic!("review submission")
    };
    assert_eq!(
        review.command,
        Command::ReviewEnrollment {
            code: Text::literal("abcdef0123456789abcdef0123456789")
        }
    );
    assert!(ui.apply_key_portfolio(review, with_page(enrollment(EnrollmentState::Review))));
    ui.activate(Action::KeyPortfolio(Control::ApproveEnrollment), 2900);
    assert!(
        ui.key_portfolio_pending().is_none(),
        "comparison must be explicitly confirmed"
    );
    let approve = operation(&mut ui, Control::Confirm, 3000);
    assert_eq!(
        approve.command,
        Command::ApproveEnrollment {
            code: Text::literal("abcdef0123456789abcdef0123456789"),
            device: [30; 32]
        }
    );
    ui.lock_prompt(3100);
    assert_eq!(request(&mut ui).command, Command::Cancel);
    assert!(!ui.apply_key_portfolio(approve, with_page(enrollment(EnrollmentState::Complete))));
    assert!(!ui.query_active());
}

#[test]
fn recovery_activation_and_revocation_bind_coverage_epoch_and_digest_without_simulated_exports() {
    let mut ui = ready();
    let query = operation(&mut ui, Control::Recovery, 20);
    assert_eq!(query.command, Command::RecoveryStatus);
    assert!(ui.apply_key_portfolio(query, with_page(model::Page::Recovery(recovery()))));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ActivateRecovery), 30),
        None,
        "partially covered pending kit cannot be activated"
    );
    assert!(ui.key_portfolio_pending().is_none());
    ui.activate(Action::KeyPortfolio(Control::RecoveryHelp), 31);
    assert!(
        ui.key_portfolio_pending().is_none(),
        "help performs no filesystem or service operation"
    );
    ui.close(32);
    let refresh = operation(&mut ui, Control::Reload, 33);
    assert_eq!(refresh.command, Command::RecoveryStatus);
    let mut page = recovery();
    page.pending_covered_keys = page.required_keys;
    assert!(ui.apply_key_portfolio(refresh, with_page(model::Page::Recovery(page))));
    ui.activate(Action::KeyPortfolio(Control::ActivateRecovery), 34);
    let activate = operation(&mut ui, Control::Confirm, 35);
    assert_eq!(
        activate.command,
        Command::ActivateRecovery {
            epoch: 4,
            digest: [9; 32]
        }
    );
    let mut page = recovery();
    page.server_epoch = 4;
    page.server_digest = [9; 32];
    page.pending_epoch = 0;
    page.local.as_mut().unwrap().verified_local = true;
    assert!(ui.apply_key_portfolio(activate, with_page(model::Page::Recovery(page))));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::AbandonRecovery), 36),
        None,
        "verified recovery material cannot be discarded as a prepared draft"
    );
    ui.activate(Action::KeyPortfolio(Control::RevokeRecovery), 37);
    let revoke = operation(&mut ui, Control::Confirm, 38);
    assert_eq!(
        revoke.command,
        Command::RevokeRecovery {
            epoch: 4,
            digest: [9; 32]
        }
    );
    ui.lock_prompt(39);
    assert!(!ui.apply_key_portfolio(revoke, projection(6)));
    assert!(ui.key_portfolio_projection().recovery.is_none());
}

#[test]
fn an_authoritative_account_denial_erases_the_retained_page_even_without_a_revision() {
    let mut ui = ready();
    let query = operation(&mut ui, Control::History, 20);
    assert!(ui.apply_key_portfolio(query, with_page(history())));
    let query = operation(&mut ui, Control::Reload, 30);
    let denied = Projection {
        available: true,
        error: Some(AppError::AccountRequired),
        ..Projection::default()
    };
    assert!(ui.apply_key_portfolio(query, denied));
    assert!(!ui.key_portfolio_projection().available);
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
    assert!(ui.key_portfolio_target(Control::Connect, 31).is_some());
}

#[test]
fn sharing_is_per_key_and_per_device_and_import_requires_a_verified_service_result() {
    let mut ui = fixture();
    let initial = request(&mut ui);
    let mut absent = projection(5);
    keys_mut(&mut absent).items[0].as_mut().unwrap().local = LocalKeyState::Absent;
    keys_mut(&mut absent).items[0].as_mut().unwrap().importable = true;
    assert!(ui.apply_key_portfolio(initial, absent));
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 20);
    assert!(ui.key_portfolio_target(Control::ImportKey, 21).is_some());
    ui.activate(Action::KeyPortfolio(Control::ImportKey), 22);
    assert!(ui.key_portfolio_pending().is_none());
    let import = operation(&mut ui, Control::Confirm, 23);
    assert_eq!(
        import.command,
        Command::ImportKey {
            id: [11; 32],
            version: 1
        }
    );
    assert_eq!(
        keys(ui.key_portfolio_projection()).items[0]
            .as_ref()
            .unwrap()
            .local,
        LocalKeyState::Absent,
        "request submission does not make a key usable"
    );
    assert!(ui.apply_key_portfolio(import, projection(5)));
    assert_eq!(
        keys(ui.key_portfolio_projection()).items[0]
            .as_ref()
            .unwrap()
            .local,
        LocalKeyState::Available
    );
    assert!(
        ui.key_portfolio_target(Control::Receivers, 24).is_some(),
        "import ACK keeps the key detail open"
    );
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ImportKey), 25),
        None,
        "an available local key is not imported again"
    );
    let query = operation(&mut ui, Control::Receivers, 26);
    assert_eq!(
        query.command,
        Command::Receivers {
            id: [11; 32],
            version: 1,
            after: None
        }
    );
    assert!(ui.apply_key_portfolio(query, with_page(receivers())));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ShareKey), 27),
        None,
        "no recipient is selected implicitly"
    );
    let next = operation(&mut ui, Control::NextReceivers, 28);
    assert_eq!(
        next.command,
        Command::Receivers {
            id: [11; 32],
            version: 1,
            after: Some([20; 32])
        }
    );
    assert!(ui.apply_key_portfolio(next, with_page(receivers())));
    ui.activate(Action::KeyPortfolio(Control::OpenReceiver([1; 32])), 29);
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ShareKey), 30),
        None,
        "the local profile uses explicit import"
    );
    ui.close(31);
    ui.activate(Action::KeyPortfolio(Control::OpenReceiver([2; 32])), 32);
    ui.activate(Action::KeyPortfolio(Control::ShareKey), 33);
    assert!(ui.key_portfolio_pending().is_none());
    let share = operation(&mut ui, Control::Confirm, 34);
    assert_eq!(
        share.command,
        Command::ShareKey {
            id: [11; 32],
            version: 1,
            device: [2; 32],
            device_epoch: 12,
            receiving_fingerprint: [21; 32]
        }
    );
    assert!(
        matches!(
            ui.key_portfolio_projection().page,
            model::Page::Receivers(_)
        ),
        "a submitted share does not fabricate updated key metadata"
    );
    let mut shared = projection(6);
    let key = keys_mut(&mut shared).items[0].as_mut().unwrap();
    key.version = 2;
    key.envelope_revision = 2;
    key.recipients = 2;
    assert!(ui.apply_key_portfolio(share, shared));
    let key = keys(ui.key_portfolio_projection()).items[0]
        .as_ref()
        .unwrap();
    assert_eq!(key.fingerprint, [14; 32]);
    assert_eq!(key.material_version, 1);
    assert_eq!(key.local, LocalKeyState::Available);
    assert_eq!(key.version, 2);
    assert!(
        ui.key_portfolio_target(Control::Receivers, 35).is_some(),
        "share ACK keeps the exact key in focus"
    );
}

#[test]
fn failed_async_back_keeps_a_readable_page_and_a_second_back_can_leave_without_a_service_call() {
    let mut ui = ready();
    let query = operation(&mut ui, Control::History, 20);
    assert!(ui.apply_key_portfolio(query, with_page(history())));
    ui.close(30);
    let back = request(&mut ui);
    let mut failed = projection(5);
    failed.error = Some(AppError::Storage);
    assert!(ui.apply_key_portfolio(back, failed));
    assert!(matches!(
        ui.key_portfolio_projection().page,
        model::Page::History(_)
    ));
    let retry = operation(&mut ui, Control::Reload, 40);
    assert_eq!(retry.command, Command::History { after: 0 });
    assert!(ui.apply_key_portfolio(retry, with_page(history())));
    ui.close(50);
    ui.close(51);
    assert_eq!(ui.screen(), Screen::Home);
    assert!(ui.take_key_portfolio_effect().is_none());
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn an_open_local_vault_can_begin_enrollment_without_unlocking_other_cloud_actions() {
    use gen_system::{
        account::Session,
        credential::Method,
        setup::{BootPhase, Projection as SystemProjection, Settings},
    };
    let shell = Shell::new();
    let mut ui = Box::new(UiState::new());
    ui.system_projection(
        SystemProjection {
            phase: BootPhase::Ready,
            settings: Settings {
                reduced_motion: true,
                ..Settings::DEFAULT
            },
            method: Method::Pin,
            session: Session::Guest,
            retry_after_seconds: 0,
            cloud_available: true,
        },
        0,
    );
    ui.navigate(Screen::Setting(Page::KeyPortfolio), 10);
    let refresh = request(&mut ui);
    assert!(ui.apply_key_portfolio(
        refresh,
        Projection {
            error: Some(AppError::AccountRequired),
            ..Projection::default()
        }
    ));
    let add = ui
        .key_portfolio_target(Control::AddDevice, 20)
        .expect("local enrollment entry is visible");
    assert_eq!(
        layout::hit_at(&ui, &shell, add.x + add.w / 2, add.y + add.h / 2, 20),
        Some(Action::KeyPortfolio(Control::AddDevice))
    );
    for control in [
        Control::Devices,
        Control::History,
        Control::Recovery,
        Control::Create(Algorithm::MlKem768),
        Control::ReviewDevice,
        Control::ApproveEnrollment,
    ] {
        assert_eq!(ui.activate(Action::KeyPortfolio(control), 21), None);
        assert!(ui.key_portfolio_pending().is_none());
    }
    ui.activate(Action::KeyPortfolio(Control::AddDevice), 30);
    ui.activate(Action::KeyPortfolio(Control::Focus(0)), 40);
    type_text(&mut ui, "Nouveau PC", 100);
    ui.activate(Action::KeyPortfolio(Control::Focus(1)), 200);
    type_text(&mut ui, "moncompte@ogen-technologies.com", 300);
    assert!(
        ui.key_portfolio_target(Control::SubmitEnrollment, 400)
            .is_some(),
        "the native submit target stays accessible with the keyboard"
    );
    let Some(Effect::KeyPortfolio(begin)) = ui.key(gen_hal::KeyCode::Enter, 500) else {
        panic!("local begin request")
    };
    assert_eq!(
        begin.command,
        Command::BeginEnrollment {
            label: Text::literal("Nouveau PC"),
            address: Text::literal("moncompte@ogen-technologies.com")
        }
    );
    let mut pending = with_page(enrollment(EnrollmentState::AwaitingApproval));
    pending.available = false;
    assert!(ui.apply_key_portfolio(begin, pending));
    assert!(
        !ui.key_portfolio_projection().available,
        "a public enrollment page is not a Cloud session"
    );
    assert!(matches!(
        ui.key_portfolio_projection().page,
        model::Page::Enrollment(_)
    ));
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ApproveEnrollment), 600),
        None
    );
    let poll = operation(&mut ui, Control::PollEnrollment, 700);
    assert_eq!(poll.command, Command::PollEnrollment);
    ui.lock_prompt(800);
    assert!(!ui.apply_key_portfolio(poll, with_page(enrollment(EnrollmentState::Complete))));
    assert!(ui.key_portfolio_target(Control::AddDevice, 900).is_none());
}

#[test]
fn absent_key_without_importable_metadata_never_offers_or_submits_an_import() {
    let mut ui = fixture();
    let refresh = request(&mut ui);
    let mut p = projection(5);
    keys_mut(&mut p).items[0].as_mut().unwrap().local = LocalKeyState::Absent;
    assert!(!keys(&p).items[0].as_ref().unwrap().importable);
    assert!(ui.apply_key_portfolio(refresh, p));
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 20);
    assert!(ui.key_portfolio_target(Control::ImportKey, 21).is_none());
    assert_eq!(
        ui.activate(Action::KeyPortfolio(Control::ImportKey), 22),
        None
    );
    assert!(ui.key_portfolio_pending().is_none());
}

#[test]
fn interrupted_wallet_animations_render_without_allocating_and_back_hit_targets_keep_preferred_hand()
 {
    for hand in gen_desktop::Handedness::ALL {
        let shell = Shell::new();
        let mut ui = ready();
        ui.activate(Action::Handedness(hand), 100);
        ui.activate(Action::ReducedMotion, 101);
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let mut gpu = Box::<SceneRenderer>::default();
        let mut arena = vec![DrawCommand::EMPTY; MAX_COMMANDS];
        for (index, control) in [
            Control::Open([11; 32]),
            Control::Rotate,
            Control::Back,
            Control::Back,
        ]
        .into_iter()
        .enumerate()
        {
            let now = 1000 + index as u64 * 50;
            let (_, counts) = allocations::measure(|| {
                ui.activate(Action::KeyPortfolio(control), now);
                renderer.render(&mut pixels, &mut ui, &shell, now + 1);
                let mut frame = SceneFrame::new(&mut arena, 1);
                gpu.render(&mut frame, &mut ui, &shell, now + 1, 4);
                frame.commands().unwrap();
            });
            assert_eq!(counts, allocations::Counts::default());
            let back = layout::back(&ui);
            assert_eq!(
                layout::hit_at(
                    &ui,
                    &shell,
                    back.x + back.w / 2,
                    back.y + back.h / 2,
                    now + 1
                ),
                Some(Action::Close)
            );
        }
        renderer.render(&mut pixels, &mut ui, &shell, 2000);
        assert!(
            !ui.animating(2000),
            "completed wallet transitions have no repeating animation deadline"
        );
    }
}

#[test]
fn every_exclusive_page_draws_on_cpu_and_gpu_without_allocations_and_private_pixels_retire_on_lock()
{
    let shell = Shell::new();
    let mut ui = ready();
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = Box::<SceneRenderer>::default();
    let mut arena = vec![DrawCommand::EMPTY; MAX_COMMANDS];
    ui.activate(Action::KeyPortfolio(Control::Open([11; 32])), 30);
    for (index, (control, page, detail)) in [
        (
            Control::Receivers,
            receivers(),
            Some(Control::OpenReceiver([2; 32])),
        ),
        (Control::Refresh, projection(5).page, None),
        (
            Control::Versions([11; 32]),
            versions(),
            Some(Control::OpenVersion {
                id: [11; 32],
                version: 2,
            }),
        ),
        (Control::History, history(), Some(Control::OpenAudit(9))),
        (
            Control::Devices,
            devices(),
            Some(Control::OpenDevice([2; 32])),
        ),
        (
            Control::Recovery,
            model::Page::Recovery(recovery()),
            Some(Control::RecoveryHelp),
        ),
        (Control::Devices, devices(), Some(Control::ReviewDevice)),
        (
            Control::PollEnrollment,
            enrollment(EnrollmentState::Review),
            Some(Control::ApproveEnrollment),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let now = 1000 + index as u64 * 1000;
        let request = if control == Control::PollEnrollment {
            // Set up a real native review request through the form on this
            // device; no injected notification or optimistic enrollment state.
            ui.activate(Action::KeyPortfolio(Control::Focus(0)), now);
            type_text(&mut ui, "abcdef0123456789abcdef0123456789", now + 1);
            operation(&mut ui, Control::SubmitEnrollment, now + 50)
        } else {
            operation(&mut ui, control, now)
        };
        assert!(ui.apply_key_portfolio(request, with_page(page)));
        for (phase, selected) in [None, detail].into_iter().enumerate() {
            if let Some(control) = selected {
                ui.activate(Action::KeyPortfolio(control), now + 60);
            }
            let stamp = now + 300 + phase as u64;
            let (_, counts) = allocations::measure(|| {
                renderer.render(&mut pixels, &mut ui, &shell, stamp);
                let mut frame = SceneFrame::new(&mut arena, 1);
                gpu.render(&mut frame, &mut ui, &shell, stamp, 4);
                frame.commands().unwrap();
            });
            assert_eq!(counts, allocations::Counts::default());
            let cold = pixels.clone();
            renderer.render(&mut pixels, &mut ui, &shell, stamp);
            assert_eq!(
                pixels, cold,
                "cache state must not change the rendered metadata"
            );
        }
    }
    ui.lock_prompt(10_000);
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 10_300);
        let mut frame = SceneFrame::new(&mut arena, 2);
        gpu.render(&mut frame, &mut ui, &shell, 10_300, 4);
        frame.commands().unwrap();
    });
    assert_eq!(counts, allocations::Counts::default());
    let mut clean = ready();
    clean.lock_prompt(10_000);
    let mut clean_pixels = vec![0; gen_ui::PIXELS];
    let mut clean_cache = vec![0; gen_ui::CACHE_PIXELS];
    Renderer::new(&mut clean_cache)
        .unwrap()
        .render(&mut clean_pixels, &mut clean, &shell, 10_300);
    assert_eq!(
        pixels, clean_pixels,
        "locked pixels cannot depend on reviewed identities or codes"
    );
    assert!(ui.key_portfolio_pending().is_none());
    assert!(
        keys(ui.key_portfolio_projection())
            .items
            .iter()
            .all(Option::is_none)
    );
}
