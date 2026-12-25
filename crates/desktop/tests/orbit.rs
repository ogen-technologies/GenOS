use gen_desktop::{
    Desktop,
    catalog::AppId,
    orbit::{CATEGORIES, Error, FOLDERS, Item, MAX_DEPTH, MAX_ENTRIES, SLOTS, Tree},
    preferences::MAX_BYTES,
};

#[test]
fn grouping_preserves_the_slot_even_when_the_level_is_full() {
    let mut tree = Tree::new();
    let full = tree.create(None, "Plein").unwrap();
    for id in [
        AppId::Notes,
        AppId::Camera,
        AppId::Settings,
        AppId::Phone,
        AppId::Contacts,
        AppId::Messages,
    ] {
        tree.place(Item::App(id), Some(full)).unwrap();
    }
    for n in 0..6 {
        tree.place(Item::App(AppId([90 + n; 32])), Some(full))
            .unwrap();
    }
    let before = tree.clone();
    assert_eq!(tree.create(Some(full), "Impossible"), Err(Error::Full));
    assert_eq!(tree, before);
    let folder = tree.group(Item::App(AppId::Camera), "Images").unwrap();
    assert_eq!(tree.count(Some(full)), gen_desktop::orbit::FOLDER_APPS);
    assert_eq!(
        tree.children(Some(full)).unwrap()[1],
        Some(Item::Folder(folder))
    );
    assert_eq!(tree.parent(Item::App(AppId::Camera)), Some(Some(folder)));
    assert!(tree.contains(AppId::Camera));
}

#[test]
fn moves_are_unique_atomic_and_cannot_create_cycles_or_orphans() {
    let mut tree = Tree::new();
    let work = tree.create(None, "Travail").unwrap();
    let child = tree.create(Some(work), "Notes").unwrap();
    tree.place(Item::App(AppId::Notes), Some(child)).unwrap();
    assert!(
        !tree
            .children(None)
            .unwrap()
            .contains(&Some(Item::App(AppId::Notes)))
    );
    let before = tree.clone();
    assert!(tree.place(Item::Folder(work), Some(child)).is_err());
    assert_eq!(tree, before);
    assert!(tree.place(Item::Folder(child), Some(child)).is_err());
    assert_eq!(tree, before);
    assert_eq!(tree.remove_folder(child), Err(Error::NotEmpty));
    assert_eq!(tree, before);
    tree.place(Item::App(AppId::Notes), None).unwrap();
    tree.remove_folder(child).unwrap();
    let replacement = tree.create(Some(work), "Autre").unwrap();
    assert_ne!(
        child, replacement,
        "stale identities must not target a replacement"
    );
    assert_eq!(tree.rename(child, "Perdu"), Err(Error::Missing));
    tree.validate().unwrap();
}

#[test]
fn subtree_depth_is_validated_on_creation_and_move() {
    let mut tree = Tree::new();
    let mut parent = None;
    for _ in 0..MAX_DEPTH {
        parent = Some(tree.create(parent, "Niveau").unwrap());
    }
    let before = tree.clone();
    assert_eq!(tree.create(parent, "Trop profond"), Err(Error::TooDeep));
    assert_eq!(tree, before);
    let sibling = tree.create(None, "Autre").unwrap();
    let before = tree.clone();
    assert_eq!(
        tree.place(Item::Folder(sibling), parent),
        Err(Error::TooDeep)
    );
    assert_eq!(tree, before);
}

#[test]
fn names_and_app_identities_are_validated_without_partial_changes() {
    let mut desktop = Desktop::new();
    let rev = desktop.revision();
    for name in [
        "",
        "   ",
        "\u{202e}invisible",
        "retour\nligne",
        "ééééééééééééééééé",
    ] {
        assert_eq!(desktop.create_folder(None, name), Err(Error::InvalidName));
        assert_eq!(desktop.revision(), rev);
    }
    let folder = desktop.create_folder(None, "  Écriture  ").unwrap();
    assert_eq!(
        desktop.orbit().folder(folder).unwrap().name.as_str(),
        "Écriture"
    );
    let rev = desktop.revision();
    assert!(
        desktop
            .place_shortcut(Item::App(AppId([0; 32])), Some(folder))
            .is_err()
    );
    assert_eq!(desktop.revision(), rev);
    desktop.rename_folder(folder, "Écriture").unwrap();
    assert_eq!(
        desktop.revision(),
        rev,
        "unchanged labels do not trigger disk writes"
    );
}

#[test]
fn uninstall_prunes_nested_shortcuts_without_removing_their_folder() {
    let mut desktop = Desktop::new();
    let folder = desktop.group_favorite(AppId::Notes, "Travail").unwrap();
    desktop
        .place_shortcut(Item::App(AppId::Camera), Some(folder))
        .unwrap();
    let rev = desktop.revision();
    desktop.retain_favorites(|id| id != AppId::Notes);
    assert!(!desktop.favorite(AppId::Notes));
    assert!(desktop.favorite(AppId::Camera));
    assert_eq!(
        desktop.orbit().children(Some(folder)).unwrap()[0],
        Some(Item::App(AppId::Camera))
    );
    assert!(desktop.revision() > rev);
    desktop.orbit().validate().unwrap();
}

#[test]
fn v1_preferences_migrate_and_v5_preserves_the_entire_hierarchy() {
    let mut v1 = b"OGDP\x01\x00\x64\x00".to_vec();
    v1.extend_from_slice(&[255; 5]);
    // Legacy gaps are compacted without losing apps or changing their order.
    v1.push(0);
    for id in [AppId::Notes, AppId::Camera] {
        v1.push(1);
        v1.extend_from_slice(&id.0);
    }
    v1.extend_from_slice(&[0; 3]);
    v1.extend_from_slice(&[0; gen_desktop::widgets::CAPACITY]);
    let (mut desktop, _, _) = Desktop::decode_preferences(&v1).unwrap();
    assert_eq!(
        desktop.favorites()[..2],
        [Some(AppId::Notes), Some(AppId::Camera)]
    );
    let folder = desktop.group_favorite(AppId::Notes, "Écriture").unwrap();
    let child = desktop.create_folder(Some(folder), "Carnets").unwrap();
    desktop
        .place_shortcut(Item::App(AppId::Notes), Some(child))
        .unwrap();
    let mut output = [0; MAX_BYTES];
    let len = desktop.encode_preferences(&mut output, true, true);
    assert_eq!(&output[..5], b"OGDP\x0c");
    let (restored, motion, contrast) = Desktop::decode_preferences(&output[..len]).unwrap();
    assert_eq!(restored.orbit(), desktop.orbit());
    assert!(motion && contrast);
    for end in 0..len {
        assert!(Desktop::decode_preferences(&output[..end]).is_err());
    }
    assert!(Desktop::decode_preferences(&output[..len + 1]).is_err());
}

#[test]
fn maximum_hierarchy_fits_the_shared_persistence_limit() {
    let mut desktop = Desktop::new();
    let mut levels = vec![None];
    for _ in 0..FOLDERS {
        let parent = levels
            .iter()
            .copied()
            .find(|level| desktop.orbit().count(*level) < SLOTS)
            .unwrap();
        levels.push(Some(
            desktop
                .create_folder(parent, "12345678901234567890123456789012")
                .unwrap(),
        ));
    }
    for i in 0..gen_app_contract::APP_CAPACITY - 3 {
        let parent = levels
            .iter()
            .copied()
            .find(|level| desktop.orbit().count(*level) < SLOTS)
            .unwrap();
        desktop
            .place_shortcut(Item::App(AppId([40 + i as u8; 32])), parent)
            .unwrap();
    }
    assert_eq!(desktop.create_folder(None, "Plus"), Err(Error::Full));
    let mut bytes = [0; MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, false, false);
    assert!(len > 2048 && len <= MAX_BYTES);
    let (restored, _, _) = Desktop::decode_preferences(&bytes[..len]).unwrap();
    assert_eq!(restored.orbit(), desktop.orbit());
    // References are one-byte dictionary codes in v5, after the variable tables.
    let root = wire_positions(&bytes[..len]).root;
    bytes[root] = 255;
    assert!(Desktop::decode_preferences(&bytes[..len]).is_err());
}

struct WirePositions {
    apps: usize,
    root_count: usize,
    root: usize,
    favorites: usize,
}
fn wire_positions(bytes: &[u8]) -> WirePositions {
    assert_eq!(&bytes[..5], b"OGDP\x0c");
    let mut at = 15;
    let count = bytes[at + 9] as usize;
    let apps = at + 10;
    at = apps + count * 32;
    for _ in 0..FOLDERS {
        let present = bytes[at];
        at += 1;
        if present != 0 {
            at += 4;
            let name = bytes[at] as usize;
            at += 1 + name;
            let children = bytes[at] as usize;
            at += 1 + children;
        }
    }
    for _ in 0..CATEGORIES {
        let present = bytes[at];
        at += 1;
        if present != 0 {
            at += 4;
            let name = bytes[at] as usize;
            at += 1 + name;
        }
    }
    let root_count = at;
    let root = at + 1;
    let favorites = root + bytes[at] as usize;
    WirePositions {
        apps,
        root_count,
        root,
        favorites,
    }
}

#[test]
fn favorites_are_six_aliases_and_moves_or_unpinning_do_not_remove_library_entries() {
    let mut desktop = Desktop::new();
    for app in [AppId::Phone, AppId::Contacts, AppId::Messages] {
        assert!(desktop.toggle_favorite(app));
    }
    let before = desktop.orbit().clone();
    let revision = desktop.revision();
    assert!(!desktop.toggle_favorite(AppId::Atlas));
    assert_eq!(desktop.orbit(), &before);
    assert_eq!(desktop.revision(), revision);
    let folder = desktop.group_favorite(AppId::Notes, "Écriture").unwrap();
    assert_eq!(desktop.orbit().favorites()[0], Some(Item::Folder(folder)));
    desktop
        .place_shortcut(Item::App(AppId::Camera), Some(folder))
        .unwrap();
    assert!(desktop.favorite(AppId::Camera));
    assert!(desktop.toggle_favorite(AppId::Camera));
    assert!(!desktop.favorite(AppId::Camera));
    assert_eq!(
        desktop.orbit().parent(Item::App(AppId::Camera)),
        Some(Some(folder))
    );
    assert!(desktop.toggle_favorite(AppId::Atlas));
    assert_eq!(desktop.orbit().favorites().iter().flatten().count(), SLOTS);
    let category = desktop.create_category(None, "Autres").unwrap();
    let mut tree = desktop.orbit().clone();
    let before = tree.clone();
    assert_eq!(tree.pin(Item::Category(category)), Err(Error::Missing));
    assert_eq!(tree, before);
    tree.remove_app(AppId::Camera);
    assert!(tree.folder(folder).is_some());
    assert!(tree.favorites().contains(&Some(Item::Folder(folder))));
    tree.validate().unwrap();
}

#[test]
fn category_budget_is_global_and_does_not_consume_six_folder_entries() {
    let mut tree = Tree::new();
    let folder = tree.create(None, "Six applications").unwrap();
    for app in [
        AppId::Notes,
        AppId::Camera,
        AppId::Settings,
        AppId::Phone,
        AppId::Contacts,
        AppId::Messages,
    ] {
        tree.place(Item::App(app), Some(folder)).unwrap();
    }
    let mut categories = Vec::new();
    for _ in 0..CATEGORIES {
        categories.push(tree.create_category(Some(folder), "Section").unwrap());
    }
    assert_eq!(tree.count(Some(folder)), SLOTS + CATEGORIES);
    let before = tree.clone();
    assert_eq!(tree.create_category(None, "Neuvième"), Err(Error::Full));
    assert_eq!(tree, before);
    assert_eq!(
        tree.place(Item::App(AppId::Atlas), Some(folder)),
        Err(Error::Full)
    );
    assert_eq!(tree, before);
    assert_eq!(
        tree.create(Some(folder), "Septième entrée"),
        Err(Error::Full)
    );
    assert_eq!(tree, before);
    tree.remove_category(categories[0]).unwrap();
    let next = tree.create_category(None, "À la racine").unwrap();
    assert_ne!(next, categories[0]);
    assert_eq!(tree.count(Some(folder)), SLOTS + CATEGORIES - 1);
    assert_eq!(
        tree.rename_category(categories[0], "Périmée"),
        Err(Error::Missing)
    );
    tree.validate().unwrap();
}

#[test]
fn category_moves_its_block_atomically_and_deletion_preserves_the_contents() {
    let mut tree = Tree::new();
    let target = tree.create(None, "Cible").unwrap();
    let a = tree.create_category(None, "A").unwrap();
    for app in [AppId::Phone, AppId::Contacts] {
        tree.place(Item::App(app), None).unwrap();
    }
    let b = tree.create_category(None, "B").unwrap();
    tree.place(Item::App(AppId::Messages), None).unwrap();
    tree.pin(Item::App(AppId::Phone)).unwrap();
    let before = tree.clone();
    let projected = tree.placement(Item::Category(a), Some(target), 0).unwrap();
    assert_eq!(
        tree, before,
        "previewing a placement never mutates persisted order"
    );
    assert_eq!(
        &projected.children(Some(target)).unwrap()[..3],
        &[
            Some(Item::Category(a)),
            Some(Item::App(AppId::Phone)),
            Some(Item::App(AppId::Contacts))
        ]
    );
    tree.reorder(Item::Category(a), Some(target), 0).unwrap();
    assert_eq!(tree, projected);
    assert_eq!(tree.parent(Item::Category(b)), Some(None));
    assert_eq!(tree.parent(Item::App(AppId::Messages)), Some(None));
    assert!(tree.favorites().contains(&Some(Item::App(AppId::Phone))));
    tree.reorder(Item::Category(a), None, 1).unwrap();
    assert_eq!(
        &tree.children(None).unwrap()[1..4],
        &[
            Some(Item::Category(a)),
            Some(Item::App(AppId::Phone)),
            Some(Item::App(AppId::Contacts))
        ]
    );
    tree.remove_category(a).unwrap();
    assert_eq!(
        &tree.children(None).unwrap()[1..3],
        &[
            Some(Item::App(AppId::Phone)),
            Some(Item::App(AppId::Contacts))
        ]
    );
    assert!(tree.favorites().contains(&Some(Item::App(AppId::Phone))));
    let cycle = tree.create_category(None, "Cycle").unwrap();
    let child = tree.create(None, "Enfant du bloc").unwrap();
    let before = tree.clone();
    assert!(tree.reorder(Item::Category(cycle), Some(child), 0).is_err());
    assert_eq!(tree, before);
}

#[test]
fn root_holds_84_legacy_entries_plus_host_terminal_without_growing_dictionary() {
    use gen_desktop::{
        Handedness,
        data::{Field, Kind},
        widgets::{CAPACITY, Plan, Widget},
    };
    let mut desktop = Desktop::new();
    for i in 0..gen_app_contract::APP_CAPACITY - 3 {
        desktop
            .place_shortcut(Item::App(AppId([40 + i as u8; 32])), None)
            .unwrap();
    }
    for _ in 0..FOLDERS {
        desktop
            .create_folder(None, "12345678901234567890123456789012")
            .unwrap();
    }
    for _ in 0..CATEGORIES {
        desktop
            .create_category(None, "12345678901234567890123456789012")
            .unwrap();
    }
    assert_eq!(desktop.orbit().count(None), 84);
    assert_eq!(MAX_ENTRIES, 85);
    assert_eq!(
        desktop.place_shortcut(Item::App(AppId([220; 32])), None),
        Err(Error::Full)
    );
    desktop
        .place_shortcut(Item::App(AppId::Terminal), None)
        .unwrap();
    assert_eq!(desktop.orbit().count(None), MAX_ENTRIES);
    let before = desktop.orbit().clone();
    let revision = desktop.revision();
    assert_eq!(
        desktop.place_shortcut(Item::App(AppId([220; 32])), None),
        Err(Error::Full)
    );
    assert_eq!(desktop.orbit(), &before);
    assert_eq!(desktop.revision(), revision);
    desktop
        .apply_widget_plan(Plan {
            version: 1,
            items: core::array::from_fn(|i| {
                Some(Widget::new(
                    Field::Application(AppId([200 + i as u8; 32]), 7, Kind::Number),
                    i as u8,
                ))
            }),
        })
        .unwrap();
    desktop.set_handedness(Handedness::Left);
    let mut bytes = [0; MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, true, true);
    let tree_len = u16::from_le_bytes(bytes[13..15].try_into().unwrap()) as usize;
    assert!(tree_len <= gen_desktop::orbit::MAX_BYTES);
    assert!(
        len <= 17
            + gen_desktop::controls::GRID_CAPACITY
            + gen_desktop::orbit::MAX_BYTES
            + CAPACITY * 40
    );
    assert!(len <= MAX_BYTES);
    let (restored, reduced, contrast) = Desktop::decode_preferences(&bytes[..len]).unwrap();
    assert_eq!(restored.orbit(), desktop.orbit());
    assert_eq!(restored.widgets().plan(), desktop.widgets().plan());
    assert_eq!(restored.handedness(), Handedness::Left);
    assert!(reduced && contrast);
    eprintln!(
        "maximum OGDP7 fixture: {len}/{MAX_BYTES} bytes, tree {tree_len}/{}",
        gen_desktop::orbit::MAX_BYTES
    );
}

#[test]
fn malformed_v5_dictionary_aliases_lengths_and_tags_are_rejected() {
    let mut desktop = Desktop::new();
    desktop.create_category(None, "Section").unwrap();
    let mut output = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut output, false, false);
    let p = wire_positions(&output[..n]);
    for (offset, value) in [
        (15, 2),                                                     // unknown catalogued flag
        (24, 65),                               // more than 64 dictionary entries
        (p.root_count, 85),                     // root capacity
        (p.root, 0),                            // gaps cannot be smuggled into an occupied root
        (p.root, 255),                          // unknown reference tag
        (p.favorites, 77),                      // category cannot be a favorite
        (p.favorites, 0),                       // favorite gap before remaining aliases
        (p.favorites + 1, output[p.favorites]), // duplicate favorite
        (n - gen_desktop::appearance::Visual::ENCODED_BYTES - 2, 2), // unknown handedness
    ] {
        let mut bad = output;
        bad[offset] = value;
        assert!(
            Desktop::decode_preferences(&bad[..n]).is_err(),
            "offset {offset}, value {value}"
        );
    }
    let mut zero = output;
    zero[p.apps..p.apps + 32].fill(0);
    assert!(Desktop::decode_preferences(&zero[..n]).is_err());
    let mut duplicate = output;
    let first: [u8; 32] = duplicate[p.apps..p.apps + 32].try_into().unwrap();
    duplicate[p.apps + 32..p.apps + 64].copy_from_slice(&first);
    assert!(Desktop::decode_preferences(&duplicate[..n]).is_err());
    let mut oversized = vec![0; MAX_BYTES + 1];
    oversized[..n].copy_from_slice(&output[..n]);
    assert!(matches!(
        Desktop::decode_preferences(&oversized),
        Err(gen_app_contract::AppError::Capacity)
    ));
    for end in 0..n {
        assert!(Desktop::decode_preferences(&output[..end]).is_err());
    }
    assert!(Desktop::decode_preferences(&output[..n + 1]).is_err());
}
