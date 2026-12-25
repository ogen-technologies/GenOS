use gen_desktop::catalog::AppId;
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, Renderer, Screen, UiState,
    keyboard::{Key, Layer, LetterCase, PREVIEW_FADE_MS, layout as keys},
    layout,
};

#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

fn point(ui: &UiState, key: Key) -> (i32, i32) {
    let (_, r) = (0..keys::KEY_COUNT)
        .filter_map(|i| keys::key(i, ui.keyboard().layer()))
        .find(|(k, _)| *k == key)
        .unwrap();
    (r.x + r.w / 2, r.y + r.h / 2)
}
fn tap(ui: &mut UiState, shell: &Shell, key: Key, now: u64) -> Option<Effect> {
    let (x, y) = point(ui, key);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20)
}
// Multi-scenario tests keep their large fixtures out of the test thread stack;
// production input and rendering continue to borrow a single retained state.
#[inline(never)]
fn search() -> (Box<UiState>, Box<Shell>) {
    let mut ui = Box::new(UiState::new());
    ui.open_search(0);
    (ui, Box::new(Shell::new()))
}

#[test]
fn square_caps_and_their_full_touch_cells_agree_in_every_layout() {
    use gen_system::locale::KeyboardLayout;
    use gen_ui::keyboard::{Context, InputKind, Keyboard};
    for language in [KeyboardLayout::Azerty, KeyboardLayout::Qwerty] {
        for kind in [InputKind::Text, InputKind::Digits, InputKind::Hex] {
            for layer in [Layer::Letters, Layer::Numbers, Layer::Symbols] {
                let mut keyboard = Keyboard::new();
                keyboard.set_layout(language);
                keyboard.set_layer(layer);
                keyboard.focus_context(
                    Context {
                        kind,
                        sensitive: false,
                    },
                    0,
                    0,
                    true,
                );
                for index in 0..keys::KEY_COUNT {
                    let Some((key, cell)) = keyboard.key_at(index) else {
                        continue;
                    };
                    let cap = keys::keycap(key, cell);
                    assert!(cell.w >= 44 && cell.h >= 44, "minimum touch target");
                    assert_eq!(cell.intersection(cap.bounds), cap.bounds);
                    assert_eq!(keys::PANEL.intersection(cell), cell);
                    assert!(cap.radius * 2 < cap.bounds.w.min(cap.bounds.h));
                    if matches!(key, Key::Character(_)) {
                        assert_eq!(cap.bounds.w, cap.bounds.h);
                        assert!(cap.bounds.w >= 44);
                    }
                    // Includes the square cap's corners and the surrounding
                    // touch tolerance, not only the old circular center.
                    for r in [cap.bounds, cell] {
                        for x in [r.x, r.x + r.w / 2, r.x + r.w - 1] {
                            for y in [r.y, r.y + r.h / 2, r.y + r.h - 1] {
                                assert_eq!(keys::hit(&keyboard, x, y), Some((key, cell)));
                            }
                        }
                    }
                    for other in index + 1..keys::KEY_COUNT {
                        if let Some((_, rect)) = keyboard.key_at(other) {
                            let overlap = cell.intersection(rect);
                            assert!(overlap.w == 0 || overlap.h == 0, "ambiguous touch cells");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn holding_an_edge_key_never_selects_an_accent_without_a_slide() {
    for ch in ['a', 'o', 'u'] {
        let (mut ui, shell) = search();
        let (x, y) = point(&ui, Key::Character(ch));
        ui.pointer(x, y, Phase::Down, &shell, 300);
        ui.pointer(x, y, Phase::Move, &shell, 700);
        assert_eq!(ui.keyboard().accents().unwrap().selected, Some(0));
        ui.pointer(x, y, Phase::Up, &shell, 710);
        assert_eq!(ui.query().as_str(), ch.to_string());
        ui.pointer(x, y, Phase::Down, &shell, 800);
        ui.pointer(x, y, Phase::Move, &shell, 1200);
        let menu = ui.keyboard().accents().unwrap();
        let accent = keys::accent_cell(menu.rect, 1);
        // Even with no last Move report, the release selects the visible cell.
        ui.pointer(accent.x + 22, accent.y + 22, Phase::Up, &shell, 1210);
        assert_eq!(
            ui.query().as_str().chars().last(),
            keys::accents(ch).chars().nth(1)
        );
    }
}

#[test]
fn numeric_zero_is_centered_and_sensitive_keys_never_show_a_preview() {
    use gen_ui::keyboard::{Context, Edit, InputKind, Keyboard};
    for kind in [InputKind::Digits, InputKind::Hex] {
        let mut keyboard = Keyboard::new();
        keyboard.focus_context(
            Context {
                kind,
                sensitive: true,
            },
            0,
            0,
            true,
        );
        let (_, cell) = (0..keys::KEY_COUNT)
            .filter_map(|i| keyboard.key_at(i))
            .find(|(key, _)| *key == Key::Character('0'))
            .unwrap();
        let (x, y) = (cell.x + cell.w / 2, cell.y + cell.h / 2);
        if kind == InputKind::Digits {
            assert_eq!(x, 240);
            assert_eq!(cell.y, keys::ROW_Y + 3 * keys::ROW_HEIGHT);
        }
        keyboard.pointer(x, y, Phase::Down, 300, false);
        assert!(keyboard.preview(300).is_none());
        assert_eq!(
            keyboard.pointer(x, y, Phase::Up, 320, false),
            Some(Some(Edit::Insert('0')))
        );
        assert!(keyboard.preview(320).is_none());
        keyboard.cancel();
        assert!(!keyboard.interacting());
    }
}

#[test]
fn release_highlight_has_no_initial_jump_and_does_not_hold_input_capture() {
    let (mut ui, shell) = search();
    let (x, y) = point(&ui, Key::Character('n'));
    let (_, cell) = keys::hit(ui.keyboard(), x, y).unwrap();
    ui.pointer(x, y, Phase::Down, &shell, 300);
    let held = ui.keyboard().highlight(cell, 320);
    ui.pointer(x, y, Phase::Up, &shell, 320);
    assert_eq!(ui.keyboard().highlight(cell, 320), held);
    assert_eq!(ui.query().as_str(), "n");
    assert!(!ui.keyboard().interacting());
    let mut previous = held;
    for now in 321..=420 {
        let lit = ui.keyboard().highlight(cell, now);
        assert!(lit <= previous);
        previous = lit;
    }
    assert_eq!(previous, 0);
}

#[test]
fn keyboard_feedback_reuses_render_storage_and_square_geometry_in_every_profile() {
    use gen_graphics::{Command, MAX_COMMANDS, Primitive, SceneFrame};
    use gen_system::graphics::Mode;
    let shell = Box::new(Shell::new());
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        for contrast in [false, true] {
            let mut ui = Box::new(UiState::new());
            ui.activate(Action::GraphicsMode(mode), 0);
            if contrast {
                ui.activate(Action::Contrast, 0);
            }
            let mut cpu = Renderer::new(&mut cache).unwrap();
            let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
            let mut blurs = 0;
            let (_, counts) =
                allocations::measure(|| {
                    ui.open_search(0);
                    let e = point(&ui, Key::Character('e'));
                    let r = point(&ui, Key::Character('r'));
                    for now in [0, 100, 240, 300, 320, 700, 720, 750, 760, 970, 1210] {
                        match now {
                            300 => {
                                ui.pointer(e.0, e.1, Phase::Down, &shell, now);
                            }
                            720 => {
                                ui.pointer(e.0, e.1, Phase::Up, &shell, now);
                            }
                            750 => {
                                ui.pointer(r.0, r.1, Phase::Down, &shell, now);
                            }
                            760 => {
                                ui.pointer(r.0, r.1, Phase::Up, &shell, now);
                            }
                            _ => {}
                        }
                        cpu.render(&mut pixels, &mut ui, &shell, now);
                        if now == 240 {
                            blurs = cpu.stats().backdrop_blurs;
                        } else if now > 240 {
                            assert_eq!(cpu.stats().backdrop_blurs, blurs);
                        }
                        let mut frame = SceneFrame::new(&mut commands, now);
                        gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                            .unwrap()
                            .commit(&mut gpu, &mut ui);
                        let draws = frame.commands().expect("existing scene budget");
                        if now == 240 {
                            for index in 0..keys::KEY_COUNT - keys::TOOL_COUNT {
                                let (key, cell) = ui.keyboard().key_at(index).unwrap();
                                let cap = keys::keycap(key, cell);
                                assert!(draws.iter().any(|command| matches!(command,
                                Command::Draw(d) if d.primitive == Primitive::Rounded
                                    && d.bounds == cap.bounds && d.parameters[0] == cap.radius
                            )), "the visible cap must use the shared non-circular geometry");
                            }
                        }
                    }
                    assert_eq!(ui.query().as_str(), "er");
                    assert!(ui.keyboard().preview(1210).is_none());
                });
            assert_eq!(
                counts,
                allocations::Counts::default(),
                "{mode:?}, contrast={contrast}"
            );
        }
    }
}

#[test]
fn typing_shift_caps_numbers_symbols_and_return_to_letters() {
    let (mut ui, shell) = search();
    let audit = shell.policy().audit().len();
    tap(&mut ui, &shell, Key::Shift, 300);
    assert_eq!(ui.keyboard().letter_case(), LetterCase::Shift);
    tap(&mut ui, &shell, Key::Character('a'), 350);
    assert_eq!(ui.query().as_str(), "A");
    assert_eq!(ui.keyboard().letter_case(), LetterCase::Lower);
    tap(&mut ui, &shell, Key::Shift, 400);
    tap(&mut ui, &shell, Key::Shift, 460);
    assert_eq!(ui.keyboard().letter_case(), LetterCase::Caps);
    tap(&mut ui, &shell, Key::Character('z'), 520);
    tap(&mut ui, &shell, Key::Character('e'), 580);
    assert_eq!(ui.query().as_str(), "AZE");
    tap(&mut ui, &shell, Key::Shift, 640);
    tap(&mut ui, &shell, Key::Layer, 700);
    assert_eq!(ui.keyboard().layer(), Layer::Numbers);
    tap(&mut ui, &shell, Key::Character('2'), 760);
    tap(&mut ui, &shell, Key::Character('€'), 820);
    tap(&mut ui, &shell, Key::Shift, 880);
    assert_eq!(ui.keyboard().layer(), Layer::Symbols);
    tap(&mut ui, &shell, Key::Character('['), 940);
    tap(&mut ui, &shell, Key::Layer, 1000);
    assert_eq!(ui.keyboard().layer(), Layer::Letters);
    tap(&mut ui, &shell, Key::Character('a'), 1060);
    assert_eq!(ui.query().as_str(), "AZE2€[a");
    assert_eq!(shell.policy().audit().len(), audit);
}
#[test]
fn long_press_accent_is_selected_by_drag_and_never_duplicates_the_base_letter() {
    let (mut ui, shell) = search();
    let (x, y) = point(&ui, Key::Character('e'));
    ui.pointer(x, y, Phase::Down, &shell, 300);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 700);
    let popup = ui.keyboard().accents().unwrap();
    assert_eq!(ui.query().as_str(), "");
    let accent_x = popup.rect.x + 6 + 46 + 22;
    let accent_y = popup.rect.y + 29;
    ui.pointer(accent_x, accent_y, Phase::Move, &shell, 720);
    assert_eq!(ui.pointer(accent_x, accent_y, Phase::Up, &shell, 730), None);
    assert_eq!(ui.query().as_str(), "é");
    assert!(ui.keyboard().accents().is_none());
    assert_eq!(ui.query().cursor(), 2);
}
#[test]
fn accent_highlight_matches_release_even_when_the_menu_is_clamped_at_the_edge() {
    let (mut ui, shell) = search();
    let (x, y) = point(&ui, Key::Character('o'));
    ui.pointer(x, y, Phase::Down, &shell, 300);
    ui.pointer(x, y, Phase::Move, &shell, 700);
    let menu = ui.keyboard().accents().unwrap();
    let selected = keys::accents(menu.base)
        .chars()
        .nth(menu.selected.unwrap())
        .unwrap();
    ui.pointer(x, y, Phase::Up, &shell, 710);
    assert_eq!(ui.query().as_str(), selected.to_string());
}
#[test]
fn repeat_is_bounded_stops_on_release_and_cannot_continue_into_another_field() {
    let (mut ui, shell) = search();
    for c in "abcdé".chars() {
        ui.activate(Action::Character(c), 250);
    }
    let (x, y) = point(&ui, Key::Backspace);
    ui.pointer(x, y, Phase::Down, &shell, 300);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 680);
    assert_eq!(ui.query().as_str(), "abcd");
    renderer.render(&mut pixels, &mut ui, &shell, 740);
    assert_eq!(ui.query().as_str(), "abcd");
    renderer.render(&mut pixels, &mut ui, &shell, 10000);
    assert_eq!(
        ui.query().as_str(),
        "abc",
        "no catch-up burst after a stalled frame"
    );
    ui.pointer(x, y, Phase::Up, &shell, 10001);
    assert_eq!(
        ui.query().as_str(),
        "abc",
        "release must not delete an extra character"
    );
    ui.pointer(x, y, Phase::Down, &shell, 11000);
    ui.open(Modal::Account, 11100);
    renderer.render(&mut pixels, &mut ui, &shell, 12000);
    ui.activate(Action::Erase, 12001);
    assert_eq!(ui.query().as_str(), "abc");
    assert!(!ui.keyboard().focused());
}
#[test]
fn sliding_the_spacebar_moves_a_utf8_caret_without_inserting_spaces() {
    let (mut ui, shell) = search();
    for ch in "café".chars() {
        ui.activate(Action::Character(ch), 250);
    }
    let (x, y) = point(&ui, Key::Space);
    ui.pointer(x, y, Phase::Down, &shell, 300);
    ui.pointer(x - 24, y, Phase::Move, &shell, 340);
    assert_eq!(ui.query().cursor(), 2);
    assert!(ui.keyboard().scrubbing());
    ui.pointer(x - 24, y, Phase::Up, &shell, 350);
    tap(&mut ui, &shell, Key::Character('r'), 400);
    assert_eq!(ui.query().as_str(), "carfé");
    ui.key(KeyCode::Right, 450);
    ui.key(KeyCode::Backspace, 460);
    assert_eq!(ui.query().as_str(), "caré");
}
#[test]
fn keyboard_can_be_hidden_and_reopened_by_tapping_the_field() {
    let (mut ui, shell) = search();
    tap(&mut ui, &shell, Key::Hide, 300);
    assert_eq!(ui.keyboard().progress(540), 0);
    assert!(ui.search_active());
    assert_eq!(ui.modal(), None);
    assert!(!ui.keyboard().visible());
    let key = point(&ui, Key::Character('a'));
    ui.pointer(key.0, key.1, Phase::Down, &shell, 600);
    ui.pointer(key.0, key.1, Phase::Up, &shell, 610);
    assert_eq!(ui.query().as_str(), "");
    ui.pointer(
        170,
        ui.search_layout(650).field.y + 30,
        Phase::Down,
        &shell,
        650,
    );
    ui.pointer(
        173,
        ui.search_layout(660).field.y + 32,
        Phase::Up,
        &shell,
        660,
    );
    assert!(ui.keyboard().visible());
    tap(&mut ui, &shell, Key::Character('a'), 900);
    assert_eq!(ui.query().as_str(), "a");
}
#[test]
fn repositioning_the_caret_does_not_delay_the_next_keystroke() {
    let (mut ui, shell) = search();
    ui.activate(Action::Character('b'), 250);
    ui.pointer(
        ui.search_layout(300).text.x,
        ui.search_layout(300).field.y + 30,
        Phase::Down,
        &shell,
        300,
    );
    ui.pointer(
        ui.search_layout(310).text.x,
        ui.search_layout(310).field.y + 30,
        Phase::Up,
        &shell,
        310,
    );
    assert!(!ui.keyboard().moving(310));
    assert_eq!(ui.query().cursor(), 0);
    tap(&mut ui, &shell, Key::Character('a'), 320);
    assert_eq!(ui.query().as_str(), "ab");
}
#[test]
fn cancellation_or_leaving_backspace_at_its_deadline_never_deletes_text() {
    for phase in [Phase::Cancel, Phase::Move] {
        let (mut ui, shell) = search();
        ui.activate(Action::Character('é'), 250);
        let (x, y) = point(&ui, Key::Backspace);
        ui.pointer(x, y, Phase::Down, &shell, 300);
        ui.pointer(240, 400, phase, &shell, 680);
        assert_eq!(ui.query().as_str(), "é");
        ui.pointer(240, 400, Phase::Up, &shell, 690);
        assert_eq!(ui.query().as_str(), "é");
    }
}
#[test]
fn coalesced_release_preserves_space_scrubbing_and_character_correction() {
    let (mut ui, shell) = search();
    for c in "café".chars() {
        ui.activate(Action::Character(c), 250);
    }
    let (x, y) = point(&ui, Key::Space);
    ui.pointer(x, y, Phase::Down, &shell, 300);
    ui.pointer(x - 24, y, Phase::Up, &shell, 340);
    assert_eq!(ui.query().cursor(), 2);
    assert_eq!(ui.query().as_str(), "café");
    let (a_x, a_y) = point(&ui, Key::Character('a'));
    let (r_x, r_y) = point(&ui, Key::Character('r'));
    ui.pointer(a_x, a_y, Phase::Down, &shell, 400);
    ui.pointer(r_x, r_y, Phase::Up, &shell, 440);
    assert_eq!(ui.query().as_str(), "carfé");
}
#[test]
fn submit_opens_only_a_matching_local_application_and_cancellation_does_not_type() {
    let (mut ui, shell) = search();
    assert_eq!(tap(&mut ui, &shell, Key::Submit, 300), None);
    for (i, c) in "notes".chars().enumerate() {
        tap(&mut ui, &shell, Key::Character(c), 350 + i as u64 * 50);
    }
    assert!(matches!(
        tap(&mut ui, &shell, Key::Submit, 650),
        Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open {
            app: AppId::Notes,
            ..
        }))
    ));
    let (x, y) = point(&ui, Key::Character('a'));
    ui.pointer(x, y, Phase::Down, &shell, 800);
    ui.pointer(-1, y, Phase::Move, &shell, 820);
    ui.pointer(x, y, Phase::Up, &shell, 840);
    assert_eq!(ui.query().as_str(), "notes");
    ui.navigate(Screen::Home, 900);
    ui.pointer(x, y, Phase::Up, &shell, 1000);
    assert!(!ui.keyboard().focused());
    assert_eq!(ui.query().as_str(), "notes");
}
#[test]
fn keyboard_motion_reuses_blur_and_does_not_move_the_search_field_or_header() {
    let (mut ui, shell) = search();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    let header = pixels[..64 * 480].to_vec();
    let blurs = renderer.stats().backdrop_blurs;
    let mut progress = 0;
    for now in (0..=240).step_by(16) {
        renderer.render(&mut pixels, &mut ui, &shell, now);
        assert!(ui.keyboard().progress(now) >= progress);
        progress = ui.keyboard().progress(now);
        assert!(header == pixels[..64 * 480]);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
    }
    for (i, ch) in "notes".chars().enumerate() {
        ui.activate(Action::Character(ch), 300 + i as u64 * 20);
        renderer.render(&mut pixels, &mut ui, &shell, 310 + i as u64 * 20);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
    }
    let result = ui.search_layout(500).result(0, ui.local_search_count());
    assert!(matches!(
        layout::hit_at(&ui, &shell, result.x + result.w / 2, result.y + 28, 500),
        Some(Action::SearchSelection(gen_ui::search_layout::Selection {
            target: gen_ui::search_layout::LocalTarget::Application(AppId::Notes),
            ..
        }))
    ));
}
#[test]
fn reduced_motion_shows_keyboard_immediately_and_accent_popover_is_cancelled_on_blur() {
    let (mut ui, shell) = search();
    ui.activate(Action::ReducedMotion, 0);
    ui.open_search(0);
    assert_eq!(ui.keyboard().progress(0), 1024);
    let (x, y) = point(&ui, Key::Character('e'));
    ui.pointer(x, y, Phase::Down, &shell, 300);
    ui.pointer(x, y, Phase::Move, &shell, 700);
    assert!(ui.keyboard().accents().is_some());
    ui.navigate(Screen::Settings, 710);
    assert!(ui.keyboard().accents().is_none());
    assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 720), None);
    assert_eq!(ui.query().as_str(), "");
}

#[test]
fn preview_fades_after_release_without_delaying_the_edit_or_losing_one_shot_case() {
    let (mut ui, shell) = search();
    tap(&mut ui, &shell, Key::Shift, 300);
    let (x, y) = point(&ui, Key::Character('a'));
    ui.pointer(x, y, Phase::Down, &shell, 350);
    let held = ui.keyboard().preview(550).unwrap();
    assert_eq!(held.character, 'A');
    assert_eq!(held.opacity, 255);
    assert_eq!(ui.query().as_str(), "");
    ui.pointer(x, y, Phase::Up, &shell, 570);
    assert_eq!(ui.query().as_str(), "A");
    assert_eq!(ui.keyboard().letter_case(), LetterCase::Lower);
    assert!(
        !ui.keyboard().interacting(),
        "visual feedback must release input capture"
    );
    let mut previous = 255;
    for elapsed in [0, 75, 150, 225, 300, 375, PREVIEW_FADE_MS - 1] {
        let preview = ui.keyboard().preview(570 + elapsed).unwrap();
        assert_eq!(preview.character, 'A');
        assert_eq!(preview.rect, held.rect);
        assert!((1..=previous).contains(&preview.opacity));
        previous = preview.opacity;
    }
    assert!((127..=128).contains(&ui.keyboard().preview(795).unwrap().opacity));
    assert!(ui.keyboard().preview(570 + PREVIEW_FADE_MS).is_none());
    assert!(!ui.keyboard().animating(570 + PREVIEW_FADE_MS));
    assert!(ui.keyboard().preview(u64::MAX).is_none());
    assert_eq!(ui.query().as_str(), "A");
}

#[test]
fn rapid_typing_replaces_the_preview_and_uses_the_corrected_release_target() {
    let (mut ui, shell) = search();
    tap(&mut ui, &shell, Key::Character('a'), 300);
    assert_eq!(ui.keyboard().preview(330).unwrap().character, 'a');
    let (x, y) = point(&ui, Key::Character('z'));
    ui.pointer(x, y, Phase::Down, &shell, 340);
    assert_eq!(ui.keyboard().preview(340).unwrap().character, 'z');
    assert_eq!(ui.keyboard().preview(340).unwrap().opacity, 255);
    ui.pointer(x, y, Phase::Up, &shell, 360);
    assert_eq!(ui.query().as_str(), "az");
    let (a_x, a_y) = point(&ui, Key::Character('a'));
    let (r_x, r_y) = point(&ui, Key::Character('r'));
    ui.pointer(a_x, a_y, Phase::Down, &shell, 380);
    ui.pointer(r_x, r_y, Phase::Up, &shell, 390);
    assert_eq!(ui.keyboard().preview(400).unwrap().character, 'r');
    assert_eq!(ui.query().as_str(), "azr");
    tap(&mut ui, &shell, Key::Character('r'), 420);
    assert_eq!(ui.keyboard().preview(440).unwrap().opacity, 255);
    assert!(ui.keyboard().preview(440 + PREVIEW_FADE_MS - 1).is_some());
    tap(&mut ui, &shell, Key::Layer, 900);
    assert!(ui.keyboard().preview(920).is_none());
    assert_eq!(ui.query().as_str(), "azrr");
}

#[test]
fn cancellation_dismissal_and_reduced_motion_clear_visual_feedback() {
    for action in [
        Action::Close,
        Action::Navigate(Screen::Home),
        Action::Open(Modal::Controls),
    ] {
        let (mut ui, shell) = search();
        tap(&mut ui, &shell, Key::Character('a'), 300);
        assert!(ui.keyboard().preview(330).is_some());
        ui.activate(action, 340);
        assert!(ui.keyboard().preview(340).is_none());
    }
    let (mut ui, shell) = search();
    tap(&mut ui, &shell, Key::Character('a'), 300);
    ui.pointer(-1, -1, Phase::Cancel, &shell, 340);
    assert!(ui.keyboard().preview(340).is_none());
    tap(&mut ui, &shell, Key::Character('b'), 400);
    tap(&mut ui, &shell, Key::Hide, 440);
    assert!(ui.keyboard().preview(460).is_none());
    ui.activate(Action::ReducedMotion, 700);
    ui.open_search(710);
    let (x, y) = point(&ui, Key::Character('c'));
    ui.pointer(x, y, Phase::Down, &shell, 720);
    assert_eq!(ui.keyboard().preview(720).unwrap().opacity, 255);
    ui.pointer(x, y, Phase::Up, &shell, 730);
    assert!(ui.keyboard().preview(730).is_none());
    assert!(!ui.keyboard().animating(730));
    assert_eq!(ui.query().as_str(), "abc");
}

#[test]
fn the_final_fade_frame_is_scheduled_and_reuses_the_backdrop_without_residue() {
    let (mut ui, shell) = search();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS + 1];
    pixels[PIXELS] = 0xdeadbeef;
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 240);
    let blurs = renderer.stats().backdrop_blurs;
    let header = pixels[..64 * 480].to_vec();
    tap(&mut ui, &shell, Key::Character('n'), 300);
    let r = ui.keyboard().preview(320).unwrap().rect;
    let mut captures = Vec::new();
    for now in [320, 545, 769, 770] {
        assert!(ui.needs_frame(now), "missing preview update at {now}");
        renderer.render(&mut pixels, &mut ui, &shell, now);
        let mut tile = Vec::new();
        for y in r.y..r.y + r.h {
            let start = y as usize * 480 + r.x as usize;
            tile.extend_from_slice(&pixels[start..start + r.w as usize]);
        }
        captures.push(tile);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
        assert_eq!(pixels[PIXELS], 0xdeadbeef);
        assert_eq!(header, pixels[..64 * 480]);
    }
    assert_ne!(captures[0], captures[1]);
    assert_ne!(captures[1], captures[3]);
    assert!(ui.keyboard().preview(770).is_none());
    assert!(!ui.needs_frame(771));
    assert!(!ui.animating(771));
    let cleared = pixels.clone();
    ui.pointer(-1, -1, Phase::Cancel, &shell, 780);
    renderer.render(&mut pixels, &mut ui, &shell, 780);
    assert_eq!(pixels, cleared, "the last frame left popup residue");
}

#[test]
fn desktop_focus_policy_keeps_sensitive_entry_accessible_without_physical_keys() {
    use gen_ui::keyboard::{Context, Keyboard};
    let mut k = Keyboard::new().with_auto_show(false);
    k.focus(0, 0, true);
    assert!(k.focused() && !k.visible());
    k.focus_context(
        Context {
            sensitive: true,
            ..Context::default()
        },
        10,
        0,
        true,
    );
    assert!(k.focused() && k.visible());
    k.blur();
    k.focus(20, 0, true);
    assert!(
        k.focused() && !k.visible(),
        "blurring preserves the PC policy"
    );
}
