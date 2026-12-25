use gen_desktop::{
    Desktop, Handedness,
    account::Profile,
    catalog::{AppId, Control},
    data::{Field, Kind},
    preferences::MAX_BYTES,
};
#[test]
fn preferences_round_trip_without_authentication_or_consent() {
    let mut desktop = Desktop::new();
    desktop.set_brightness(65);
    desktop.set_glass_refraction(87);
    desktop.set_handedness(Handedness::Left);
    desktop.set_profile(Profile::CloudOptional);
    desktop.unpin(Control::Wifi);
    desktop.pin(Control::Bluetooth, 0);
    desktop.toggle_favorite(AppId([33; 32]));
    desktop
        .add_widget(Field::Application(AppId([33; 32]), 7, Kind::Number))
        .unwrap();
    let mut bytes = [0; MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, true, false);
    let (restored, reduced, contrast) = Desktop::decode_preferences(&bytes[..len]).unwrap();
    assert_eq!(restored.shortcuts(), desktop.shortcuts());
    assert_eq!(restored.favorites(), desktop.favorites());
    assert_eq!(restored.widgets().plan(), desktop.widgets().plan());
    assert_eq!(restored.brightness(), 65);
    assert_eq!(restored.glass_refraction(), 87);
    assert_eq!(restored.handedness(), Handedness::Left);
    assert_eq!(restored.account().profile(), Profile::CloudOptional);
    assert!(!restored.account().connected());
    assert!(reduced);
    assert!(!contrast);
    for n in 0..len {
        assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
    }
    assert!(Desktop::decode_preferences(&bytes[..len + 1]).is_err());
    bytes[9] = bytes[8];
    assert!(Desktop::decode_preferences(&bytes[..len]).is_err());
}

#[test]
fn stacked_mini_widgets_round_trip_and_corrupt_members_are_rejected() {
    let mut desktop = Desktop::new();
    let stacked = desktop.widgets().grouped(0, 1).unwrap();
    desktop.apply_widget_plan(stacked).unwrap();
    let mut w = desktop.widgets().items()[0].unwrap();
    w.span = 1;
    w.height = 1;
    desktop.update_widget(0, Some(w)).unwrap();
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    assert_eq!(&bytes[..5], b"OGDP\x0c");
    let (restored, _, _) = Desktop::decode_preferences(&bytes[..n]).unwrap();
    assert_eq!(restored.widgets().plan(), desktop.widgets().plan());
    assert_eq!(
        restored.widgets().plan().members(1).collect::<Vec<_>>(),
        [0, 1]
    );
    for len in 0..n {
        assert!(Desktop::decode_preferences(&bytes[..len]).is_err());
    }
    let mut corrupt = desktop.widgets().plan();
    corrupt.items[1].as_mut().unwrap().stack = 0;
    let before = desktop.widgets().plan();
    assert!(desktop.apply_widget_plan(corrupt).is_err());
    assert_eq!(desktop.widgets().plan(), before);
}

#[test]
fn navigation_styles_round_trip_and_reject_undeclared_flags() {
    use gen_desktop::appearance::NavigationAnimation;
    let mut desktop = Desktop::new();
    desktop.group_favorite(AppId::Notes, "Travail").unwrap();
    desktop.set_brightness(73);
    let mut bytes = [0; MAX_BYTES];
    for animation in NavigationAnimation::ALL {
        desktop.set_navigation_animation(animation);
        let n = desktop.encode_preferences(&mut bytes, true, true);
        let (restored, reduced, contrast) = Desktop::decode_preferences(&bytes[..n]).unwrap();
        assert_eq!(restored.navigation_animation(), animation);
        assert_eq!(restored.orbit(), desktop.orbit());
        assert_eq!(restored.brightness(), 73);
        assert!(reduced && contrast);
        bytes[5] = 12;
        assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
        bytes[5] = 16;
        assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
    }
}

#[test]
fn optical_preferences_validate_bounds_without_overwriting_saved_values() {
    let mut desktop = Desktop::new();
    assert_eq!(desktop.glass_refraction(), 90);
    let revision = desktop.revision();
    desktop.set_glass_refraction(90);
    assert_eq!(desktop.revision(), revision);
    desktop.set_glass_refraction(255);
    assert_eq!(desktop.glass_refraction(), 100);
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    assert_eq!(
        bytes[n - gen_desktop::appearance::Visual::ENCODED_BYTES - 1],
        100
    );
    bytes[n - gen_desktop::appearance::Visual::ENCODED_BYTES - 1] = 101;
    assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
    for saved in [0, 45, 85, 100] {
        desktop.set_glass_refraction(saved);
        let n = desktop.encode_preferences(&mut bytes, false, false);
        let (restored, _, _) = Desktop::decode_preferences(&bytes[..n]).unwrap();
        assert_eq!(
            restored.glass_refraction(),
            saved,
            "saved preferences are never replaced by the new default"
        );
    }
}

// These fixtures encode the historical wire layouts independently of the v5
// encoder: full 32-byte identities and six tagged slots per legacy tree level.
fn legacy_item(out: &mut Vec<u8>, item: Option<gen_desktop::orbit::Item>) {
    use gen_desktop::orbit::Item;
    match item {
        None => out.push(0),
        Some(Item::App(id)) => {
            out.push(1);
            out.extend_from_slice(&id.0);
        }
        Some(Item::Folder(id)) => {
            out.push(2);
            out.extend_from_slice(&id.0.to_le_bytes());
        }
        Some(Item::Category(_)) => panic!("categories did not exist before OGDP5"),
    }
}
fn legacy_preferences(version: u8) -> Vec<u8> {
    use gen_desktop::orbit::{FolderId, Item};
    assert!((1..=4).contains(&version));
    let mut out = b"OGDP".to_vec();
    out.extend_from_slice(&[version, if version >= 3 { 6 } else { 2 }, 73, 1]);
    out.extend_from_slice(&[0, 1, 255, 255, 255]);
    if version == 1 {
        for item in [
            None,
            Some(Item::App(AppId::Notes)),
            Some(Item::App(AppId::Camera)),
            Some(Item::App(AppId::Messages)),
            None,
            None,
        ] {
            legacy_item(&mut out, item);
        }
    } else {
        let mut tree = 12u32.to_le_bytes().to_vec();
        for item in [
            Some(Item::Folder(FolderId(7))),
            Some(Item::App(AppId::Camera)),
            None,
            None,
            None,
            None,
        ] {
            legacy_item(&mut tree, item);
        }
        for (id, name, children) in [
            (
                7u32,
                "Écriture",
                [
                    Some(Item::App(AppId::Notes)),
                    Some(Item::Folder(FolderId(11))),
                    None,
                    None,
                    None,
                    None,
                ],
            ),
            (
                11,
                "Carnets",
                [
                    Some(Item::App(AppId::Messages)),
                    None,
                    None,
                    None,
                    None,
                    None,
                ],
            ),
        ] {
            tree.push(1);
            tree.extend_from_slice(&id.to_le_bytes());
            tree.push(name.len() as u8);
            tree.extend_from_slice(name.as_bytes());
            for item in children {
                legacy_item(&mut tree, item);
            }
        }
        tree.extend_from_slice(&[0; 10]);
        out.extend_from_slice(&(tree.len() as u16).to_le_bytes());
        out.extend_from_slice(&tree);
    }
    // One application-bound numeric widget plus one built-in metric.
    out.extend_from_slice(&[1, 255]);
    out.extend_from_slice(&[42; 32]);
    out.extend_from_slice(&[7, 1, 0, 1, 6, 2]);
    out.extend_from_slice(&[1, 0, 0, 0, 0, 1]);
    out.extend_from_slice(&[0; 10]);
    if version == 4 {
        out.push(87);
    }
    out
}

#[test]
fn real_v1_through_v4_layouts_migrate_to_v6_with_right_handed_defaults() {
    use gen_desktop::{
        appearance::NavigationAnimation,
        orbit::{FolderId, Item},
    };
    for version in 1..=4 {
        let bytes = legacy_preferences(version);
        let (mut desktop, reduced, contrast) = Desktop::decode_preferences(&bytes).unwrap();
        assert!(!reduced && contrast);
        assert_eq!(desktop.handedness(), Handedness::Right);
        assert_eq!(desktop.brightness(), 73);
        assert_eq!(
            desktop.glass_refraction(),
            if version == 4 { 87 } else { 45 }
        );
        assert_eq!(
            desktop.navigation_animation(),
            if version >= 3 {
                NavigationAnimation::Fade
            } else {
                NavigationAnimation::Slide
            }
        );
        assert_eq!(
            desktop.shortcuts(),
            &[
                Some(Control::Wifi),
                Some(Control::Bluetooth),
                None,
                None,
                None
            ]
        );
        assert_eq!(desktop.account().profile(), Profile::CloudOptional);
        assert!(!desktop.account().connected());
        let widget = desktop.widgets().items()[0].unwrap();
        assert_eq!(
            widget.field,
            Field::Application(AppId([42; 32]), 7, Kind::Number)
        );
        assert_eq!((widget.cell, widget.span, widget.height), (24, 4, 2));
        if version == 1 {
            assert_eq!(
                desktop.favorites()[..3],
                [
                    Some(AppId::Notes),
                    Some(AppId::Camera),
                    Some(AppId::Messages)
                ]
            );
        } else {
            assert_eq!(
                desktop.orbit().folder(FolderId(7)).unwrap().name.as_str(),
                "Écriture"
            );
            assert_eq!(
                desktop.orbit().parent(Item::App(AppId::Notes)),
                Some(Some(FolderId(7)))
            );
            assert_eq!(
                desktop.orbit().parent(Item::App(AppId::Messages)),
                Some(Some(FolderId(11)))
            );
            assert_eq!(
                desktop.orbit().favorites()[..2],
                [
                    Some(Item::Folder(FolderId(7))),
                    Some(Item::App(AppId::Camera))
                ]
            );
        }
        let mut output = [0; MAX_BYTES];
        let n = desktop.encode_preferences(&mut output, reduced, contrast);
        assert_eq!(&output[..5], b"OGDP\x0c");
        let (restored, _, _) = Desktop::decode_preferences(&output[..n]).unwrap();
        assert_eq!(restored.orbit(), desktop.orbit());
        assert_eq!(restored.widgets().plan(), desktop.widgets().plan());
        assert_eq!(restored.handedness(), Handedness::Right);
        // The first authoritative catalog keeps nested outer folders and aliases.
        let aliases = *desktop.orbit().favorites();
        desktop.reconcile_library(&[AppId::Messages, AppId::Camera, AppId::Notes, AppId::Phone]);
        assert_eq!(desktop.orbit().favorites(), &aliases);
        if version > 1 {
            assert_eq!(
                desktop.orbit().children(None).unwrap()[0],
                Some(Item::Folder(FolderId(7)))
            );
        }
        for n in 0..bytes.len() {
            assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(Desktop::decode_preferences(&trailing).is_err());
        if version <= 2 {
            let mut invalid = bytes;
            invalid[5] |= 4;
            assert!(Desktop::decode_preferences(&invalid).is_err());
        }
    }
}

#[test]
fn handedness_is_persisted_as_metadata_and_rejects_unknown_values() {
    let mut desktop = Desktop::new();
    let initial = desktop.revision();
    desktop.set_handedness(Handedness::Right);
    assert_eq!(desktop.revision(), initial);
    desktop.set_handedness(Handedness::Left);
    assert!(desktop.revision() > initial);
    let revision = desktop.revision();
    desktop.set_handedness(Handedness::Left);
    assert_eq!(desktop.revision(), revision);
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    assert_eq!(
        bytes[n - gen_desktop::appearance::Visual::ENCODED_BYTES - 2],
        1
    );
    assert_eq!(
        Desktop::decode_preferences(&bytes[..n])
            .unwrap()
            .0
            .handedness(),
        Handedness::Left
    );
    bytes[n - gen_desktop::appearance::Visual::ENCODED_BYTES - 2] = 2;
    assert!(Desktop::decode_preferences(&bytes[..n]).is_err());
    assert_eq!(Handedness::Left.x(24, 48, 480), 408);
    assert_eq!(Handedness::Left.x(408, 48, 480), 24);
    assert_eq!(Handedness::Left.direction(120), -120);
    assert_eq!(Handedness::Right.direction(120), 120);
}
#[test]
fn terminal_startup_preference_preserves_legacy_desktop_default() {
    let mut system = gen_desktop::Desktop::new();
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = system.encode_preferences(&mut bytes, false, false);
    assert!(
        !gen_desktop::Desktop::decode_preferences(&bytes[..n])
            .unwrap()
            .0
            .terminal_startup()
    );
    system.set_terminal_startup(true);
    let len = system.encode_preferences(&mut bytes, true, false);
    assert_eq!(n, len);
    let (restored, reduced, contrast) =
        gen_desktop::Desktop::decode_preferences(&bytes[..len]).unwrap();
    assert!(restored.terminal_startup() && reduced && !contrast);
    bytes[4] = 12;
    assert!(gen_desktop::Desktop::decode_preferences(&bytes[..len]).is_err());
}
