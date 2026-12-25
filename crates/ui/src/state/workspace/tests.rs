use super::*;
use alloc::boxed::Box;
use gen_app_contract::communication::Tab;

fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell
        .execute("unlock", 0, &mut alloc::string::String::new())
        .unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    (shell, ui)
}

fn open(ui: &mut UiState, embedded: bool, now: u64) -> u64 {
    let action = if embedded {
        Action::Communication(Tab::Calls)
    } else {
        Action::Launch(AppId::Phone)
    };
    let Some(Effect::Task(TaskIntent::Open { app, request })) = ui.activate(action, now) else {
        panic!("expected an ordinary task opening");
    };
    assert_eq!(app, AppId::Phone);
    ui.advance(now + 500);
    request
}

#[test]
fn covered_phone_failure_clears_its_scene_and_leaves_a_retryable_error() {
    for embedded in [false, true] {
        let (_, mut ui) = fixture();
        let old = open(&mut ui, embedded, 1000);
        assert!(ui.complete_application(AppId::Phone, old, AppScene::default(), 1600));
        let current = open(&mut ui, embedded, 2000);
        ui.open(Modal::Controls, 2600);
        ui.advance(3100);
        assert!(ui.application_visible());
        ui.fail_application(AppId::Phone, old, 3200);
        assert_eq!(
            ui.open_task_count(),
            1,
            "an old failure cannot remove a reopened task"
        );
        assert!(ui.app_scene.is_some());
        // A scene completing under Controls still belongs to the covered task.
        assert!(ui.complete_application(AppId::Phone, current, AppScene::default(), 3300));
        ui.fail_application(AppId::Phone, current, 3400);
        assert_eq!(ui.modal, Some(Modal::Controls));
        assert_eq!(ui.open_task_count(), 0);
        assert!(
            ui.app_scene.is_none(),
            "a failed covered task must retire its private scene"
        );
        assert!(!ui.complete_application(AppId::Phone, current, AppScene::default(), 3450));
        ui.close(3500);
        ui.advance(4000);
        assert_eq!(ui.modal, Some(Modal::Communication));
        assert!(
            ui.communication.app_failed,
            "both catalogue and tab entry keep a retryable Calls owner"
        );
        let retry = open(&mut ui, embedded, 4100);
        assert_ne!(retry, current);
        assert!(!ui.communication.app_failed);
    }
}

#[test]
fn observed_phone_stop_retires_direct_and_covered_scene_owners() {
    for embedded in [false, true] {
        for covered in [false, true] {
            let (mut shell, mut ui) = fixture();
            let request = open(&mut ui, embedded, 1000);
            shell
                .trusted_applications_mut()
                .launch(AppId::Phone, 1)
                .unwrap();
            assert!(ui.complete_application(AppId::Phone, request, AppScene::default(), 1600));
            ui.sync_applications(&shell);
            if covered {
                ui.open(Modal::Controls, 1700);
                ui.advance(2200);
            }
            shell
                .trusted_applications_mut()
                .close(AppId::Phone, 3)
                .unwrap();
            ui.sync_applications(&shell);
            assert_eq!(ui.open_task_count(), 0);
            assert!(
                ui.app_scene.is_none(),
                "an observed stop retires its owned scene through Controls too"
            );
            assert!(!ui.complete_application(AppId::Phone, request, AppScene::default(), 3300));
            if covered {
                ui.close(3400);
                ui.advance(3900);
            }
            assert_eq!(ui.modal, Some(Modal::Communication));
            assert!(ui.communication.app_failed);
        }
    }
}
