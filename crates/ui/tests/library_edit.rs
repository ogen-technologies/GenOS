#[path = "support/library.rs"]
mod support;
use gen_app_contract::AppId;
use gen_desktop::{Handedness, orbit::Item};
use gen_ui::{Action, Modal, OrbitAction, Phase, Screen, library_layout};
use support::*;
#[test]
fn short_catalogue_has_no_inert_toggle_and_one_trailing_edit_confirmation() {
    for hand in Handedness::ALL {
        let mut shell = gen_shell::Shell::new();
        shell.execute("unlock", 0, &mut String::new()).unwrap();
        let mut ui = Box::new(gen_ui::UiState::new());
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.navigate(Screen::Applications, 100);
        frame(&mut ui, &shell, 400);
        assert!(!ui.library_expandable());
        let toggle = library_layout::expand(ui.launcher_layout(400), false);
        let (x, y) = center(toggle);
        assert_eq!(gen_ui::layout::hit_at(&ui, &shell, x, y, 400), None);
        ui.activate(Action::ToggleLibraryExpanded, 410);
        assert!(!ui.library_expanded());
        let first = ui.library_placement(0, 420).unwrap().icon;
        hold(&mut ui, &shell, first, 500);
        let l = ui.launcher_layout(1100);
        assert_eq!(ui.library_add(1100), Some(l.library_add()));
        assert_eq!(l.library_add().y, l.library_back().y);
        assert_eq!(l.library_add().y + 22, l.content.y + 44);
        assert_eq!(l.library_add().intersection(l.library_back()).w, 0);
        assert_eq!(l.library_add().x < l.library_back().x, !hand.mirrored());
        let (x, y) = center(l.library_back());
        assert_eq!(
            gen_ui::layout::hit_at(&ui, &shell, x, y, 1100),
            Some(Action::Orbit(OrbitAction::Done))
        );
        let (x, y) = center(l.library_add());
        assert_ne!(
            gen_ui::layout::hit_at(&ui, &shell, x, y, 1100),
            Some(Action::Orbit(OrbitAction::Done))
        );
        tap(&mut ui, &shell, l.library_back(), 1200);
        assert!(!ui.editing());
    }
}

#[test]
fn edit_actions_form_one_centered_row_and_leave_both_titles_readable() {
    for hand in Handedness::ALL {
        for expanded in [false, true] {
            let (shell, mut ui, _) = fixture();
            ui.activate(Action::Handedness(hand), 0);
            ui.navigate(Screen::Applications, 100);
            if expanded {
                ui.activate(Action::ToggleLibraryExpanded, 200);
            }
            frame(&mut ui, &shell, 400);
            let first = ui.library_placement(0, 400).unwrap().icon;
            hold(&mut ui, &shell, first, 500);
            let l = ui.launcher_layout(1100);
            let add = ui.library_add(1100).unwrap();
            let done = l.library_back();
            let toggle = library_layout::expand(l, true);
            assert_eq!(add.y, done.y);
            assert_eq!(toggle.y, done.y);
            assert_eq!(done.y + done.h / 2, l.content.y + 44);
            assert_eq!((add.w, done.w, toggle.w), (44, 44, 44));
            let controls = [add, done, toggle];
            for (index, a) in controls.iter().enumerate() {
                for b in &controls[index + 1..] {
                    assert_eq!(a.intersection(*b).w, 0);
                }
                for title in [
                    library_layout::heading(l, true, true),
                    library_layout::section_title(l, true, true),
                ] {
                    assert_eq!(a.intersection(title).w, 0);
                }
            }
            for (r, action) in [
                (add, Action::Orbit(OrbitAction::Add)),
                (done, Action::Orbit(OrbitAction::Done)),
                (toggle, Action::ToggleLibraryExpanded),
            ] {
                let (x, y) = center(r);
                assert_eq!(
                    gen_ui::layout::hit_at(&ui, &shell, x, y, 1100),
                    Some(action)
                );
            }
        }
    }
}

#[test]
fn empty_category_body_accepts_drop_from_the_catalogue_in_both_hands() {
    for hand in Handedness::ALL {
        let mut shell = gen_shell::Shell::new();
        shell.execute("unlock", 0, &mut String::new()).unwrap();
        let mut desktop = gen_desktop::Desktop::new();
        let category = desktop.create_category(None, "À classer").unwrap();
        desktop.set_handedness(hand);
        let mut ui = Box::new(gen_ui::UiState::new());
        ui.sync_applications(&shell);
        restore(&mut ui, &desktop);
        ui.activate(Action::ReducedMotion, 0);
        ui.navigate(Screen::Applications, 100);
        frame(&mut ui, &shell, 400);
        let category_row = (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, 400))
            .find(|p| p.item == Item::Category(category))
            .unwrap();
        assert_eq!(category_row.target.h, library_layout::SHELF_HEIGHT);
        let source = item(&ui, Item::App(AppId::Notes), None, 400);
        let (x, y) = center(source);
        ui.pointer(x, y, Phase::Down, &shell, 500);
        frame(&mut ui, &shell, 950);
        let (tx, ty) = (
            category_row.target.x + category_row.target.w / 2,
            category_row.target.y + 85,
        );
        ui.pointer(tx, ty, Phase::Move, &shell, 980);
        assert_eq!(ui.desktop().orbit().section(Item::App(AppId::Notes)), None);
        ui.pointer(tx, ty, Phase::Up, &shell, 1000);
        assert_eq!(
            ui.desktop().orbit().section(Item::App(AppId::Notes)),
            Some(category)
        );
        let row = (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, 1300))
            .find(|p| p.item == Item::Category(category))
            .unwrap();
        assert_eq!(
            row.target.h, row.icon.h,
            "the placeholder disappears after the first drop"
        );
    }
}
#[test]
fn catalogue_is_three_by_four_expands_without_categories_and_keeps_all_apps() {
    let (shell, mut ui, cat) = fixture();
    let all: Vec<_> = (0..ui.library_item_count())
        .filter_map(|i| ui.library_placement(i, 400))
        .filter(|p| p.catalogue)
        .collect();
    assert_eq!(all.len(), 12);
    for row in all.chunks(4) {
        assert!(row.iter().all(|p| p.icon.y == row[0].icon.y));
    }
    assert!(ui.library_item_count() > 12);
    assert!(ui.favorite_placement(0, 400).is_none());
    let expand = library_layout::expand(ui.launcher_layout(400), false);
    tap(&mut ui, &shell, expand, 400);
    frame(&mut ui, &shell, 700);
    assert!(ui.library_expanded());
    assert_eq!(shell.applications().len(), 21);
    assert_eq!(ui.library_item_count(), shell.applications().len() + 1);
    assert!(ui.desktop().orbit().apps().any(|id| id == AppId::Terminal));
    assert!(
        (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, 700))
            .all(|p| p.catalogue && p.category.is_none())
    );
    ui.activate(Action::ToggleLibraryExpanded, 800);
    assert!(!ui.library_expanded());
    assert!((0..ui.library_item_count()).any(|i| ui.library_item(i) == Some(Item::Category(cat))));
}
#[test]
fn add_is_beside_title_and_creates_only_categories_without_a_grid_cell() {
    let (shell, mut ui, _) = fixture();
    let first = ui.library_placement(0, 400).unwrap().icon;
    hold(&mut ui, &shell, first, 400);
    let add = ui.library_add(900).unwrap();
    assert_eq!(add, library_layout::add(ui.launcher_layout(900)));
    assert!(add.y + add.h <= ui.launcher_layout(900).apps_viewport().y);
    assert_eq!(ui.library_placement(0, 900).unwrap().icon, first);
    tap(&mut ui, &shell, add, 900);
    assert_eq!(ui.modal(), Some(Modal::OrbitEditor));
    assert!(ui.keyboard().visible());
    for c in "Musique".chars() {
        ui.activate(Action::Character(c), 1000);
    }
    ui.activate(Action::Orbit(OrbitAction::SaveName), 1100);
    frame(&mut ui, &shell, 1400);
    assert_eq!(ui.radial_level(), None);
    assert!(ui.desktop().orbit().children(None).unwrap().iter().flatten().any(|i|matches!(i,Item::Category(id) if ui.desktop().orbit().category(*id).unwrap().name.as_str()=="Musique")));
}
#[test]
fn centered_same_category_drop_groups_transactionally_cancel_and_lock_do_not_commit() {
    for cancel in [false, true] {
        let (shell, mut ui, cat) = fixture();
        let src = item(&ui, Item::App(AppId::Notes), Some(cat), 400);
        let dst = item(&ui, Item::App(AppId::Camera), Some(cat), 400);
        let before = ui.desktop().orbit().clone();
        let (x, y) = center(src);
        ui.pointer(x, y, Phase::Down, &shell, 400);
        frame(&mut ui, &shell, 850);
        let (tx, ty) = center(dst);
        ui.pointer(tx, ty, Phase::Move, &shell, 880);
        assert_eq!(*ui.desktop().orbit(), before);
        ui.pointer(
            tx,
            ty,
            if cancel { Phase::Cancel } else { Phase::Up },
            &shell,
            900,
        );
        if cancel {
            assert_eq!(*ui.desktop().orbit(), before);
        } else {
            let folder = ui
                .desktop()
                .orbit()
                .parent(Item::App(AppId::Notes))
                .flatten()
                .unwrap();
            assert_eq!(
                ui.desktop().orbit().parent(Item::App(AppId::Camera)),
                Some(Some(folder))
            );
            assert_eq!(ui.desktop().orbit().count(Some(folder)), 2);
            assert_eq!(
                ui.desktop().orbit().apps().count(),
                shell.applications().len() + 1
            );
            assert!(ui.desktop().orbit().apps().any(|id| id == AppId::Terminal));
        }
    }
    let (shell, mut ui, cat) = fixture();
    let r = item(&ui, Item::App(AppId::Notes), Some(cat), 400);
    hold(&mut ui, &shell, r, 400);
    let before = ui.desktop().orbit().clone();
    let (x, y) = center(r);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    ui.clear_private_view(1050);
    ui.pointer(x + 90, y, Phase::Up, &shell, 1070);
    assert_eq!(*ui.desktop().orbit(), before);
    assert_eq!(ui.screen(), Screen::Home);
}
#[test]
fn shelves_have_five_columns_loop_without_leaving_apps_and_mirror() {
    for hand in Handedness::ALL {
        let (shell, mut ui, cat) = fixture();
        ui.activate(Action::Handedness(hand), 400);
        frame(&mut ui, &shell, 700);
        let first = item(&ui, Item::App(AppId::Notes), Some(cat), 700);
        let (_, y) = center(first);
        let l = ui.launcher_layout(700);
        let from = l.content.x + l.content.w * 3 / 4;
        let to = l.content.x + l.content.w / 4;
        let before = ui.desktop().orbit().clone();
        for n in 0..15 {
            let t = 800 + n * 100;
            ui.pointer(from, y, Phase::Down, &shell, t);
            ui.pointer(to, y, Phase::Move, &shell, t + 40);
            ui.pointer(to, y, Phase::Up, &shell, t + 60);
            frame(&mut ui, &shell, t + 90);
            assert_eq!(ui.screen(), Screen::Applications);
            assert_eq!(ui.page_offset(t + 90), 0);
        }
        assert_eq!(*ui.desktop().orbit(), before);
        assert!(!ui.editing());
        let row: Vec<_> = (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, 2500))
            .filter(|p| p.category == Some(cat) && p.icon.h != 36)
            .collect();
        assert_eq!(row.len(), 7);
        assert!(row.iter().all(|p| p.icon.y == row[0].icon.y));
        assert_eq!((row[1].icon.x - row[0].icon.x).abs(), l.content.w / 5);
    }
}
