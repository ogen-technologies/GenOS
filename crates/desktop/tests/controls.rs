use gen_desktop::{
    Desktop,
    catalog::Control,
    controls::{Arrangement, Destination, GRID_CAPACITY},
    preferences::MAX_BYTES,
};

#[test]
fn every_free_drop_preserves_holes_and_unique_identities() {
    for mask in 0..32 {
        let favorites = core::array::from_fn(|i| (mask & (1 << i) != 0).then_some(Control::ALL[i]));
        let base = Arrangement::restore(favorites, Control::ALL).unwrap();
        for control in Control::ALL {
            for target in 0..GRID_CAPACITY {
                let mut next = base;
                let occupant = base.grid()[target];
                assert!(next.place(control, Destination::Grid(target)));
                assert_eq!(next.pool_index(control), Some(target));
                if let Some(source) = base.pool_index(control) {
                    assert_eq!(next.grid()[source], occupant);
                    assert_eq!(next.favorites(), base.favorites());
                } else {
                    let source = base
                        .favorites()
                        .iter()
                        .position(|c| *c == Some(control))
                        .unwrap();
                    assert_eq!(next.favorites()[source], occupant);
                }
                assert_eq!(
                    Arrangement::restore_grid(*next.favorites(), *next.grid()),
                    Some(next)
                );
                let before = next;
                assert!(!next.place(control, Destination::Grid(GRID_CAPACITY)));
                assert!(!next.place(control, Destination::Grid(usize::MAX)));
                assert!(!next.place(control, Destination::Favorite(5)));
                assert_eq!(next, before);
            }
        }
    }
}

#[test]
fn empty_positions_and_exchanges_survive_preferences_and_reject_corruption() {
    let mut desktop = Desktop::new();
    let revision = desktop.revision();
    assert!(desktop.move_control(Control::Bluetooth, Destination::Grid(0)));
    assert_eq!(
        desktop.revision(),
        revision,
        "same-cell drops do not write preferences"
    );
    assert!(desktop.move_control(Control::Bluetooth, Destination::Grid(40)));
    assert_eq!(desktop.controls().grid()[0], None);
    assert_eq!(desktop.controls().pool_index(Control::Bluetooth), Some(40));
    desktop.pin(Control::Bluetooth, 4);
    assert_eq!(desktop.shortcuts()[4], Some(Control::Bluetooth));
    assert_eq!(desktop.controls().pool_index(Control::Settings), Some(40));
    desktop.unpin(Control::Bluetooth);
    assert_eq!(desktop.controls().pool_index(Control::Bluetooth), Some(0));
    assert_eq!(desktop.controls().pool_span(), 41);
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    assert_eq!(&bytes[..5], b"OGDP\x0c");
    let (restored, _, _) = Desktop::decode_preferences(&bytes[..n]).unwrap();
    assert_eq!(restored.controls(), desktop.controls());
    let tail = n - gen_desktop::appearance::Visual::ENCODED_BYTES;
    let grid_start = tail - 2 - GRID_CAPACITY / 2;
    for (index, value) in [(1, bytes[grid_start] & 15), (0, 14), (0, 15)] {
        let mut bad = bytes;
        let shift = (index % 2) * 4;
        bad[grid_start + index / 2] =
            (bad[grid_start + index / 2] & !(15 << shift)) | (value << shift);
        assert!(
            Desktop::decode_preferences(&bad[..n]).is_err(),
            "duplicate, unknown or missing identity"
        );
    }
    for end in grid_start..n {
        assert!(Desktop::decode_preferences(&bytes[..end]).is_err());
    }
    // Independently rebuild the v6 tail; migration keeps the previous visible order.
    let order = [
        Control::Activity,
        Control::Wifi,
        Control::Camera,
        Control::Microphone,
        Control::Location,
        Control::Settings,
        Control::Usb,
        Control::Lock,
        Control::Motion,
        Control::Contrast,
        Control::Bluetooth,
        Control::Privacy,
    ];
    let tree_end = 15 + u16::from_le_bytes([bytes[13], bytes[14]]) as usize;
    let mut v6 = bytes[..tree_end].to_vec();
    let mut at = tree_end;
    for _ in 0..gen_desktop::widgets::CAPACITY {
        let present = bytes[at];
        at += 1;
        v6.push(present);
        if present != 0 {
            assert_ne!(bytes[at], 255, "fixture uses built-in bindings");
            v6.extend_from_slice(&bytes[at..at + 3]);
            let cell = bytes[at + 3];
            let span = bytes[at + 4];
            v6.extend_from_slice(&[(cell / 8) * 2 + (cell % 4) / 2, span / 2]);
            at += 7;
            assert_eq!(bytes[at], 0, "legacy fixture has no tags");
            at += 1;
        }
    }
    assert_eq!(at, grid_start);
    v6[4] = 6;
    for control in order {
        v6.push(Control::ALL.iter().position(|c| *c == control).unwrap() as u8);
    }
    v6.extend_from_slice(&bytes[tail - 2..tail]);
    let migrated = Desktop::decode_preferences(&v6).unwrap().0;
    assert_eq!(migrated.shortcuts(), desktop.shortcuts());
    assert_eq!(
        migrated.controls().pool().collect::<Vec<_>>(),
        order
            .into_iter()
            .chain(core::iter::once(Control::EnergySaver))
            .filter(|c| !desktop.controls().is_pinned(*c))
            .collect::<Vec<_>>()
    );
}

#[test]
fn historical_v11_layout_appends_energy_without_moving_saved_controls() {
    let mut desktop = Desktop::new();
    desktop.move_control(Control::Bluetooth, Destination::Grid(40));
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    let grid_start = n - gen_desktop::appearance::Visual::ENCODED_BYTES - 2 - GRID_CAPACITY / 2;
    let index = desktop.controls().pool_index(Control::EnergySaver).unwrap();
    let shift = index % 2 * 4;
    bytes[grid_start + index / 2] |= 15 << shift;
    bytes[4] = 11;
    let restored = Desktop::decode_preferences(&bytes[..n]).unwrap().0;
    assert_eq!(restored.controls().pool_index(Control::Bluetooth), Some(40));
    assert_eq!(
        restored.controls().pool_index(Control::EnergySaver),
        Some(7)
    );
    for control in Control::ALL
        .into_iter()
        .filter(|c| *c != Control::EnergySaver)
    {
        assert_eq!(
            restored.controls().pool_index(control),
            desktop.controls().pool_index(control)
        );
    }
}

#[test]
fn historical_v5_preferences_gain_the_canonical_grid_without_losing_other_choices() {
    // Independently encode the old v5 envelope; the tree wire format is unchanged.
    let desktop = Desktop::new();
    let mut tree = vec![0]; // No catalog yet.
    tree.extend_from_slice(&1u32.to_le_bytes());
    tree.extend_from_slice(&1u32.to_le_bytes());
    tree.push(0); // Empty application dictionary.
    tree.extend_from_slice(&[0; gen_desktop::orbit::FOLDERS]);
    tree.extend_from_slice(&[0; gen_desktop::orbit::CATEGORIES]);
    tree.push(0); // Empty root.
    tree.extend_from_slice(&[0; gen_desktop::orbit::SLOTS]);
    let mut bytes = b"OGDP\x05\x02\x49\x00".to_vec();
    bytes.extend_from_slice(&[0, 3, 4, 2, 10]);
    bytes.extend_from_slice(&(tree.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&tree);
    bytes.extend_from_slice(&[0; gen_desktop::widgets::CAPACITY]);
    bytes.extend_from_slice(&[1, 87]);
    let (restored, reduced, contrast) = Desktop::decode_preferences(&bytes).unwrap();
    assert_eq!(restored.controls(), desktop.controls());
    assert_eq!(restored.shortcuts(), desktop.shortcuts());
    assert_eq!(restored.orbit().count(None), 0);
    assert_eq!(restored.brightness(), 73);
    assert_eq!(restored.glass_refraction(), 87);
    assert_eq!(restored.handedness(), gen_desktop::Handedness::Left);
    assert!(!reduced && contrast);
}
