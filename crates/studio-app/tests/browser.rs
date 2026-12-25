use gen_app_contract::{
    Text,
    scene::{AppEvent, AppScene, ViewportMetrics},
};
use gen_studio_app::{
    Hand,
    browser::{Browser, Effect, ProjectItem},
};
fn items() -> Vec<ProjectItem> {
    (1..=32)
        .map(|index| ProjectItem {
            id: [index; 32],
            revision: 1,
            version: 1,
            name: Text::literal("Projet privé"),
        })
        .collect()
}
#[test]
fn creation_is_explicit_and_deletion_rechecks_the_exact_visible_revision() {
    let mut b = Browser::new().unwrap();
    b.update(&items()).unwrap();
    assert!(b.handle(AppEvent::Activate(200)).unwrap().is_empty());
    assert_eq!(
        b.handle(AppEvent::Activate(4)).unwrap(),
        vec![Effect::Delete {
            id: [1; 32],
            revision: 1
        }]
    );
    assert!(b.handle(AppEvent::Activate(4)).unwrap().is_empty());
    b.update(&items()).unwrap();
    b.handle(AppEvent::Back).unwrap();
    b.handle(AppEvent::Activate(1)).unwrap();
    assert!(b.handle(AppEvent::Activate(2)).unwrap().is_empty());
    b.handle(AppEvent::TextChanged(800, Text::literal("Mon projet")))
        .unwrap();
    assert_eq!(
        b.handle(AppEvent::Activate(2)).unwrap(),
        vec![Effect::Create {
            name: Text::literal("Mon projet")
        }]
    );
}
#[test]
fn projects_are_paged_responsively_and_private_labels_disappear_on_suspend() {
    let mut b = Browser::new().unwrap();
    b.update(&items()).unwrap();
    for (width, height) in [(320, 320), (480, 800), (1600, 1000)] {
        b.configure(
            ViewportMetrics {
                width,
                height,
                revision: 1,
                ..ViewportMetrics::legacy()
            },
            Hand::Left,
            true,
        )
        .unwrap();
        let mut s = AppScene::default();
        b.compose(&mut s).unwrap();
        s.validate().unwrap();
        assert!(
            s.nodes
                .iter()
                .flatten()
                .any(|n| n.text.as_str() == "Projet privé")
        );
    }
    b.handle(AppEvent::Suspend).unwrap();
    let mut s = AppScene::default();
    b.compose(&mut s).unwrap();
    assert!(
        s.nodes
            .iter()
            .flatten()
            .all(|n| !n.text.as_str().contains("privé"))
    );
}

#[test]
fn completed_creation_and_editor_return_retire_the_form_and_reopen_the_saved_revision() {
    let mut browser = Browser::new().unwrap();
    browser.update(&[]).unwrap();
    browser.handle(AppEvent::Activate(1)).unwrap();
    browser
        .handle(AppEvent::TextChanged(800, Text::literal("Projet créé")))
        .unwrap();
    assert_eq!(
        browser.handle(AppEvent::Activate(2)).unwrap(),
        vec![Effect::Create {
            name: Text::literal("Projet créé")
        }]
    );
    let mut item = ProjectItem {
        id: [0x71; 32],
        revision: 1,
        version: 1,
        name: Text::literal("Projet créé"),
    };
    browser.update(&[item]).unwrap();
    browser.show_projects().unwrap(); // Successful host open, not a refresh.
    item.revision = 2;
    item.name = Text::literal("Édition sauvegardée");
    browser.update(&[item]).unwrap();
    browser.show_projects().unwrap(); // Root Back from the editor.
    let mut scene = AppScene::default();
    browser.compose(&mut scene).unwrap();
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|n| { n.id == 100 && n.text.as_str() == "Édition sauvegardée" })
    );
    assert!(!scene.nodes.iter().flatten().any(|n| n.id == 800));
    assert_eq!(
        browser.handle(AppEvent::Activate(100)).unwrap(),
        vec![Effect::Open {
            id: item.id,
            revision: 2,
        }]
    );
    browser.handle(AppEvent::Suspend).unwrap();
    assert!(
        browser.show_projects().is_err(),
        "a retired browser cannot be reactivated by a navigation helper"
    );
}
