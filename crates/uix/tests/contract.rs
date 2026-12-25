use gen_app_contract::{
    AppError,
    scene::{AppScene, NODE_CAPACITY, SCENE_BYTES},
};
use gen_uix::{Bounds as B, PhoneStyle, Surface, Symbol, TextStyle, Tone, View};

#[test]
fn chrome_is_view_local_versioned_and_its_insets_are_applied_by_the_host() {
    use gen_uix::{ViewChrome, Visibility};
    for header in [Visibility::Visible, Visibility::Hidden] {
        for titlebar in [Visibility::Visible, Visibility::Hidden] {
            let mut scene = AppScene::default();
            let mut view = View::new(&mut scene, "Vue native");
            view.system_header(header).titlebar(titlebar);
            assert_eq!(
                view.safe_insets().top,
                if header == Visibility::Visible { 64 } else { 0 }
            );
            assert_eq!(view.safe_insets().bottom, 32);
            view.text(B::new(24, 0, 432, 40), "Origine locale", TextStyle::Title);
            view.finish().unwrap();
            assert_eq!(
                scene.chrome,
                ViewChrome {
                    can_go_back: false,
                    system_header: header,
                    titlebar
                }
            );
            assert_eq!(
                scene.nodes[0].unwrap().y,
                0,
                "the SDK must not double-apply safe insets"
            );
            let mut wire = [0; SCENE_BYTES];
            let n = scene.encode(&mut wire).unwrap();
            assert_eq!(AppScene::decode(&wire[..n]), Ok(scene));
            if scene.chrome != ViewChrome::default() {
                assert_eq!(wire[4], 3);
                for end in 0..n {
                    assert!(AppScene::decode(&wire[..end]).is_err());
                }
                for flags in [4, 8, 127, 255] {
                    wire[5] = flags;
                    assert_eq!(AppScene::decode(&wire[..n]), Err(AppError::Invalid));
                }
            } else {
                assert_eq!(wire[4], 2, "existing wire stays compatible");
            }
            let next = View::new(&mut scene, "Vue suivante");
            next.finish().unwrap();
            assert_eq!(
                scene.chrome,
                ViewChrome::default(),
                "an immersive view must not hide the header of the next view"
            );
        }
    }
}

#[test]
fn semantic_view_roundtrips_and_cannot_be_downgraded_to_legacy_wire() {
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Application");
    view.surface(B::new(24, 100, 432, 400).stretch(), Surface::Glass);
    view.text(B::new(24, 20, 432, 40), "Titre", TextStyle::Title);
    view.symbol(B::new(32, 70, 24, 24), Symbol::Lock, Tone::Quiet);
    view.action(
        1,
        B::new(204, 540, 72, 72).bottom(),
        Symbol::Send,
        Tone::Accent,
        "Envoyer",
    );
    view.row(2, B::new(40, 120, 400, 56), Symbol::Person, "Alice");
    view.key(3, B::new(40, 180, 72, 72), "2");
    view.input(4, B::new(40, 260, 400, 50), "Texte");
    view.phone_styled(5, B::new(40, 320, 400, 64), "+33 123", PhoneStyle::Display);
    view.editor(6, B::new(40, 400, 400, 80).stretch(), "Une idée");
    view.finish().unwrap();
    let mut wire = [0; SCENE_BYTES];
    let len = scene.encode(&mut wire).unwrap();
    assert_eq!(wire[4], 2);
    assert_eq!(AppScene::decode(&wire[..len]), Ok(scene));
    for end in 0..len {
        assert!(AppScene::decode(&wire[..end]).is_err());
    }
    wire[4] = 1;
    assert!(AppScene::decode(&wire[..len]).is_err());
}

#[test]
fn invalid_bounds_styles_identifiers_and_small_targets_fail_closed() {
    for bounds in [
        B::new(20, 630, 56, 56),
        B::new(20, 20, 40, 40),
        B::new(20, 20, 56, 72),
        B::new(20, 20, 56, 56).stretch(),
    ] {
        let mut scene = AppScene::default();
        let mut view = View::new(&mut scene, "Test");
        view.action(1, bounds, Symbol::Plus, Tone::Accent, "Ajouter");
        assert_eq!(view.finish(), Err(AppError::Invalid));
    }
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.editor(1, B::new(0, 0, 400, 400).stretch().bottom(), "Texte");
    assert_eq!(view.finish(), Err(AppError::Invalid));
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.phone(1, B::new(0, 0, 400, 56), "Numéro non numérique");
    assert_eq!(view.finish(), Err(AppError::Invalid));
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.row(1, B::new(0, 0, 400, 56), Symbol::Person, "Alice");
    view.row(1, B::new(0, 60, 400, 56), Symbol::Person, "Bob");
    assert_eq!(view.finish(), Err(AppError::Invalid));
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.symbol(B::new(0, 0, 24, 24), Symbol::Plus, Tone::Quiet);
    view.finish().unwrap();
    for value in [0, 18, 0x301, 0x3fff] {
        let mut invalid = scene;
        invalid.nodes[0].as_mut().unwrap().value = value;
        assert_eq!(invalid.validate(), Err(AppError::Invalid));
    }
}

#[test]
fn exceeding_node_or_text_capacity_never_returns_a_partial_view() {
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    for _ in 0..=NODE_CAPACITY {
        view.text(B::new(0, 0, 400, 24), "Texte", TextStyle::Body);
    }
    assert_eq!(view.finish(), Err(AppError::Capacity));
    let mut scene = AppScene::default();
    let mut view = View::new(&mut scene, "Test");
    view.text(B::new(0, 0, 400, 24), &"a".repeat(97), TextStyle::Body);
    view.action(
        1,
        B::new(0, 100, 56, 56),
        Symbol::Check,
        Tone::Accent,
        "Valider",
    );
    assert!(view.finish().is_err());
}
