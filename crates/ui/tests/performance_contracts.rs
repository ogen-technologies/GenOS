//! Deterministic resource gates, independent of machine speed or GPU drivers.
#[path = "support/allocations.rs"]
mod allocations;
#[path = "support/library.rs"]
mod library_support;
use gen_app_contract::{AppError, Resource, scene::AppEvent, tasks::TaskIntent};
use gen_builtin_apps::{Kind, Services, handle};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::display::{ACTIVE, DisplayConfig, Layout};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, Renderer, Screen, UiState};

#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

#[test]
fn custom_glass_and_wallpaper_parallax_reuse_the_field_and_filters_without_allocating() {
    use gen_desktop::{Handedness, appearance::Theme};
    use gen_ui::settings::Slider;
    for mode in Mode::ALL {
        for hand in Handedness::ALL {
            let shell = Shell::new();
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.activate(Action::AppearanceTheme(Theme::Ocean), 0);
            ui.activate(Action::SettingsSlider(Slider::Transparency, 91), 0);
            ui.activate(Action::SettingsSlider(Slider::GlassBorder, 3), 0);
            ui.activate(Action::SettingsSlider(Slider::Concentration, 73), 0);
            let mut memory = vec![0; CACHE_PIXELS];
            let mut pixels = vec![0; PIXELS];
            let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
            let mut cpu = Renderer::new(&mut memory).unwrap();
            let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
            cpu.render(&mut pixels, &mut ui, &shell, 800);
            gpu.prepare(
                &mut SceneFrame::new(&mut arena, 800),
                &mut ui,
                &shell,
                800,
                4,
            )
            .unwrap()
            .commit(&mut gpu, &mut ui);
            let before = (
                cpu.stats().backdrop_blurs,
                cpu.stats().wallpaper_builds,
                gpu.blurs,
            );
            let mut peak = 0;
            let (_, counts) = allocations::measure(|| {
                for pass in 0..4 {
                    let start = 900 + pass * 1000;
                    let (from, to) = if pass % 2 == 0 { (420, 60) } else { (60, 420) };
                    ui.pointer(from, 420, Phase::Down, &shell, start);
                    for frame in 0..=20 {
                        let now = start + 16 + frame * 16;
                        let x = from + (to - from) * frame as i32 / 20;
                        ui.pointer(x, 420, Phase::Move, &shell, now);
                        cpu.render(&mut pixels, &mut ui, &shell, now);
                        let mut f = SceneFrame::new(&mut arena, now);
                        gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                            .unwrap()
                            .commit(&mut gpu, &mut ui);
                        peak = peak.max(f.commands().unwrap().len());
                        let offset = ui.wallpaper_offset(now);
                        for command in f.commands().unwrap() {
                            if let Command::Draw(draw) = command
                                && draw.primitive == gen_graphics::Primitive::Backdrop
                            {
                                assert_eq!((draw.source.x, draw.source.y), (offset.x, offset.y));
                            }
                        }
                    }
                    ui.pointer(to, 420, Phase::Up, &shell, start + 400);
                    cpu.render(&mut pixels, &mut ui, &shell, start + 800);
                    gpu.prepare(
                        &mut SceneFrame::new(&mut arena, start + 800),
                        &mut ui,
                        &shell,
                        start + 800,
                        4,
                    )
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                }
            });
            assert_eq!(counts, allocations::Counts::default());
            assert_eq!(
                (
                    cpu.stats().backdrop_blurs,
                    cpu.stats().wallpaper_builds,
                    gpu.blurs
                ),
                before
            );
            assert!(peak <= MAX_COMMANDS);
            println!(
                "APPEARANCE_PARALLAX mode={mode:?} hand={hand:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_filters=0 extra_wallpapers=0"
            );
        }
    }
}

#[test]
fn combined_home_row_collapse_and_paging_reuse_storage_in_every_profile() {
    for mode in Mode::ALL {
        let (shell, mut ui, _) = library_support::fixture();
        ui.navigate(Screen::Home, 400);
        for (i, id) in (80..87).enumerate() {
            let now = 420 + i as u64 * 10;
            ui.activate(Action::Launch(gen_app_contract::AppId([id; 32])), now);
            ui.activate(Action::Home, now + 1);
        }
        ui.activate(Action::ReducedMotion, 600);
        ui.activate(Action::GraphicsMode(mode), 600);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 800);
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 800),
            &mut ui,
            &shell,
            800,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
        let icon = ui.open_task_placements(900).last().unwrap().icon;
        let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
        let drop = ui.launcher_layout(900).communication;
        let (tx, ty) = (drop.x + drop.w / 2, drop.y + drop.h / 2);
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            for now in (1000..=1640).step_by(8) {
                match now {
                    1000 => {
                        ui.pointer(x, y, Phase::Down, &shell, now);
                    }
                    1032 => {
                        ui.pointer(x, y + 24, Phase::Move, &shell, now);
                    }
                    1064 => {
                        ui.pointer(tx, ty, Phase::Move, &shell, now);
                    }
                    1080 => {
                        ui.pointer(tx, ty, Phase::Up, &shell, now);
                    }
                    1096 => {
                        ui.pointer(400, 500, Phase::Down, &shell, now);
                    }
                    1112..=1280 => {
                        let x = 400 - (now - 1096) as i32 * 320 / 192;
                        ui.pointer(x, 500, Phase::Move, &shell, now);
                    }
                    1288 => {
                        ui.pointer(80, 500, Phase::Up, &shell, now);
                    }
                    _ => {}
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut f = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(f.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "{mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert_eq!(ui.open_task_count(), 6);
        assert_eq!(ui.screen(), Screen::Applications);
        assert!(peak < MAX_COMMANDS);
        println!(
            "COMBINED_HOME_REFLOW mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn covered_tag_search_filters_once_per_source_and_never_allocates_during_the_gesture() {
    for mode in Mode::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.activate(Action::GraphicsMode(mode), 0);
        let mut plan = ui.desktop().widgets().plan();
        plan.items[0].as_mut().unwrap().tags.add("temps").unwrap();
        ui.apply_widget_plan(plan).unwrap();
        ui.navigate(Screen::Widgets, 0);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        ui.open_search(600);
        ui.activate(Action::Character('t'), 700);
        cpu.render(&mut pixels, &mut ui, &shell, 900);
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 900),
            &mut ui,
            &shell,
            900,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
        let before = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            ui.open(Modal::Controls, 1000);
            for now in (1000..=1296).step_by(16) {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut f = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(f.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "{mode:?}");
        assert_eq!(
            cpu.stats().backdrop_blurs - before.0,
            u64::from(mode != Mode::Low)
        );
        assert_eq!(
            gpu.blurs - before.1,
            1,
            "one source filter/copy command, including the flat Low fallback"
        );
        assert!(peak < MAX_COMMANDS);
        println!(
            "COVERED_TAG_SEARCH mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 cpu_filters={} gpu_filter_or_copy=1",
            cpu.stats().backdrop_blurs - before.0
        );
    }
}

#[test]
fn live_widget_resize_push_and_release_keep_allocation_and_glass_budgets() {
    use gen_desktop::{
        data::Field,
        widgets::{CAPACITY, Plan, VERSION, Widget},
    };
    for mode in Mode::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.apply_widget_plan(Plan {
            version: VERSION,
            items: core::array::from_fn(|i| Some(Widget::new(Field::Uptime, i as u8))),
        })
        .unwrap();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Widgets, 0);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        let vp = ui.launcher_layout(600).widgets_viewport();
        ui.pointer(vp.x + vp.w / 2, vp.y + vp.h - 20, Phase::Down, &shell, 600);
        cpu.render(&mut pixels, &mut ui, &shell, 1050);
        ui.pointer(vp.x + vp.w / 2, vp.y + vp.h - 20, Phase::Up, &shell, 1070);
        cpu.render(&mut pixels, &mut ui, &shell, 1500);
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 1500),
            &mut ui,
            &shell,
            1500,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
        let h = ui.widget_resize_handle(0, 1500).unwrap();
        let (x, y) = (h.x + 22, h.y + 22);
        let step = ui.launcher_layout(1500).widget_step();
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            ui.pointer(x, y, Phase::Down, &shell, 1600);
            for at in (1600..=1920).step_by(16) {
                match at {
                    1632 => {
                        ui.pointer(x + step, y + step, Phase::Move, &shell, at);
                    }
                    1680 => {
                        ui.pointer(x + 3 * step, y + step, Phase::Move, &shell, at);
                    }
                    1744 => {
                        ui.pointer(x + step, y + step, Phase::Move, &shell, at);
                    }
                    1808 => {
                        ui.pointer(x + step, y + step, Phase::Up, &shell, at);
                    }
                    _ => {}
                }
                cpu.render(&mut pixels, &mut ui, &shell, at);
                let mut f = SceneFrame::new(&mut arena, at);
                gpu.prepare(&mut f, &mut ui, &shell, at, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(f.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "{mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert_eq!(
            ui.desktop().widgets().items().iter().flatten().count(),
            CAPACITY
        );
        assert!(peak < MAX_COMMANDS);
        println!(
            "WIDGET_RESIZE mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn widget_tag_typing_and_completion_reuse_storage_in_every_graphics_mode() {
    for mode in Mode::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        let mut plan = ui.desktop().widgets().plan();
        for (i, words) in [
            ["système", "temps"],
            ["sécurité", "journal"],
            ["pro", "travail"],
        ]
        .into_iter()
        .enumerate()
        {
            for word in words {
                plan.items[i].as_mut().unwrap().tags.add(word).unwrap();
            }
        }
        ui.apply_widget_plan(plan).unwrap();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Widgets, 1);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        for editor in [true, false] {
            let start = if editor { 1000 } else { 4000 };
            if editor {
                ui.activate(Action::EditWidget(0), 100);
                ui.activate(Action::EditWidgetTags, start);
            } else {
                ui.activate(Action::FinishWidgetTags, 2000);
                cpu.render(&mut pixels, &mut ui, &shell, 2400);
                ui.close(2500);
                cpu.render(&mut pixels, &mut ui, &shell, 2900);
                ui.open_search(start);
            }
            let warm = start + 500;
            cpu.render(&mut pixels, &mut ui, &shell, warm);
            gpu.prepare(
                &mut SceneFrame::new(&mut arena, warm),
                &mut ui,
                &shell,
                warm,
                4,
            )
            .unwrap()
            .commit(&mut gpu, &mut ui);
            let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
            let mut peak = 0;
            let (_, counts) = allocations::measure(|| {
                for (i, now) in (start + 600..=start + 904).step_by(16).enumerate() {
                    if i < 4 {
                        ui.activate(Action::Character(['s', 'e', 'c', 'u'][i]), now);
                    } else if (8..12).contains(&i) {
                        ui.activate(Action::Erase, now);
                    }
                    cpu.render(&mut pixels, &mut ui, &shell, now);
                    let mut f = SceneFrame::new(&mut arena, now);
                    gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                        .unwrap()
                        .commit(&mut gpu, &mut ui);
                    peak = peak.max(f.commands().unwrap().len());
                }
            });
            assert_eq!(
                counts,
                allocations::Counts::default(),
                "{mode:?} editor={editor}"
            );
            assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
            assert!(peak < MAX_COMMANDS);
            println!(
                "TAG_RENDER mode={mode:?} editor={editor} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
            );
        }
    }
}

#[test]
fn home_search_bar_and_drop_morphs_keep_existing_storage_and_filtered_background() {
    for mode in Mode::ALL {
        let (shell, mut ui, _) = library_support::fixture();
        ui.navigate(Screen::Home, 400);
        for (i, id) in [80, 81, 82].into_iter().enumerate() {
            let at = 420 + i as u64 * 20;
            ui.activate(Action::Launch(gen_app_contract::AppId([id; 32])), at);
            ui.activate(Action::Home, at + 1);
        }
        ui.activate(Action::ReducedMotion, 600);
        ui.activate(Action::GraphicsMode(mode), 600);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 800);
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 800),
            &mut ui,
            &shell,
            800,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            for now in (1000..=2008).step_by(16) {
                match now {
                    1000 | 1352 => {
                        ui.activate(Action::Search, now);
                    }
                    1288 | 1608 => {
                        ui.activate(Action::CloseSearch, now);
                    }
                    _ => {}
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut f = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(f.commands().unwrap().len());
            }
            let icon = ui.open_task_placements(2100).next().unwrap().icon;
            let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
            ui.pointer(x, y, Phase::Down, &shell, 2100);
            ui.pointer(x, y + 24, Phase::Move, &shell, 2120);
            for now in (2120..=2600).step_by(16) {
                if now == 2184 {
                    ui.pointer(x, y + 24, Phase::Cancel, &shell, now);
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut f = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut f, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(f.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "{mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert!(peak < MAX_COMMANDS);
        println!(
            "HOME_BAR_MORPH mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn circular_shelf_coasting_neither_allocates_nor_rebuilds_the_retained_glass() {
    for mode in Mode::ALL {
        let (shell, mut ui, cat) = library_support::fixture();
        ui.activate(Action::ReducedMotion, 400);
        ui.activate(Action::GraphicsMode(mode), 400);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 700);
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 700),
            &mut ui,
            &shell,
            700,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
        let y = (0..ui.library_item_count())
            .filter_map(|i| ui.library_placement(i, 700))
            .find(|p| p.category == Some(cat) && p.icon.h != 36)
            .unwrap()
            .icon
            .y
            + 26;
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            ui.pointer(350, y, Phase::Down, &shell, 1000);
            ui.pointer(280, y, Phase::Move, &shell, 1040);
            ui.pointer(250, y, Phase::Up, &shell, 1060);
            for now in (1060..1500).step_by(16) {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(frame.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "{mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert!(peak < MAX_COMMANDS);
        println!(
            "SHELF_COAST mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn window_content_to_icon_handoff_reuses_storage_without_allocating_in_any_profile() {
    let shell = Shell::new();
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.activate(Action::Launch(Kind::Notes.id()), 10);
        ui.show_application(
            Kind::Notes.id(),
            handle(Kind::Notes, AppEvent::Start, &mut Empty),
            10,
        );
        let (mut memory, mut pixels) = (vec![0; CACHE_PIXELS], vec![0; PIXELS]);
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        ui.activate(Action::Home, 600);
        let (_, counts) = allocations::measure(|| {
            for now in (600..1000).step_by(8) {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, 1);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                assert!(frame.commands().unwrap().len() < MAX_COMMANDS);
            }
        });
        assert_eq!(
            counts,
            allocations::Counts::default(),
            "window handoff: {mode:?}"
        );
    }
}

#[test]
fn stacked_mini_widgets_reuse_the_glass_without_allocating_during_swipes() {
    use gen_desktop::{
        data::Field,
        widgets::{CAPACITY, Plan, VERSION, Widget},
    };
    for mode in Mode::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        let mut plan = Plan {
            version: VERSION,
            items: [None; CAPACITY],
        };
        for (i, slot) in plan.items.iter_mut().enumerate() {
            let mut w = Widget::new(Field::Uptime, i.saturating_sub(1) as u8);
            if i < 2 {
                w.stack = 1;
            }
            *slot = Some(w);
        }
        ui.apply_widget_plan(plan).unwrap();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Widgets, 0);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 1),
            &mut ui,
            &shell,
            500,
            4,
        );
        let r = ui.widget_rect(0, 500).unwrap();
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        let (cpu_blurs, gpu_blurs) = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            ui.pointer(x, y, Phase::Down, &shell, 1000);
            for i in 0..24 {
                let now = 1020 + i * 20;
                if i < 6 {
                    ui.pointer(x - (i as i32 + 1) * 8, y, Phase::Move, &shell, now);
                }
                if i == 6 {
                    ui.pointer(x - 48, y, Phase::Up, &shell, now);
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut commands, 1);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(frame.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default());
        assert_eq!(cpu.stats().backdrop_blurs, cpu_blurs);
        assert_eq!(gpu.blurs, gpu_blurs);
        assert!(peak < MAX_COMMANDS);
        println!(
            "SUPERVISION mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn controls_over_native_windows_allocate_nothing_and_reuse_the_source_in_every_profile() {
    for mode in Mode::ALL {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.activate(Action::Launch(Kind::Contacts.id()), 0);
        ui.show_application(
            Kind::Contacts.id(),
            handle(Kind::Contacts, AppEvent::Start, &mut Empty),
            0,
        );
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 1),
            &mut ui,
            &shell,
            500,
            4,
        );
        ui.open(Modal::Controls, 1000);
        let (cpu_blurs, gpu_blurs) = (cpu.stats().backdrop_blurs, gpu.blurs);
        let (_, counts) = allocations::measure(|| {
            for frame in 0..24 {
                let now = 1000 + frame * 16;
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut recording = SceneFrame::new(&mut commands, 1);
                gpu.prepare(&mut recording, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                assert!(recording.commands().unwrap().len() < MAX_COMMANDS);
                assert_eq!(
                    cpu.stats().backdrop_blurs,
                    cpu_blurs + u64::from(mode != Mode::Low)
                );
                assert_eq!(gpu.blurs, gpu_blurs + 1, "only one retained source command");
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "profile={mode:?}");
    }
}

#[test]
fn launcher_morphs_and_private_communication_reuse_storage_and_keep_bounded_commands() {
    use gen_app_contract::communication::{Contact, Projection, Tab};
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        for i in 0..48 {
            let now = 1000 + i * 100;
            match i {
                0 => {
                    ui.pointer(420, 360, Phase::Down, &shell, now);
                }
                1..=6 => {
                    ui.pointer(420 - i as i32 * 35, 360, Phase::Move, &shell, now);
                }
                7 => {
                    ui.pointer(180, 360, Phase::Up, &shell, now);
                }
                12 => {
                    ui.navigate(Screen::Home, now);
                }
                18 => {
                    let l = ui.launcher_layout(now);
                    ui.pointer(
                        l.communication.x + 24,
                        l.communication.y + 24,
                        Phase::Down,
                        &shell,
                        now,
                    );
                }
                19..=24 => {
                    if let Some(Effect::Communication(r)) = ui.pointer(
                        120,
                        gen_ui::HEIGHT as i32 - 64 - (i as i32 - 18) * 70,
                        Phase::Move,
                        &shell,
                        now,
                    ) {
                        let mut projection = Projection::EMPTY;
                        projection.available = true;
                        for (j, slot) in projection.contacts.iter_mut().enumerate() {
                            *slot = Some(Contact {
                                id: j as u64 + 1,
                                name: gen_app_contract::Text::literal("Contact privé"),
                                number: gen_app_contract::Text::literal("+33123456789"),
                                favorite: false,
                            });
                        }
                        assert!(ui.complete_communication(r.generation, projection));
                    }
                }
                25 => {
                    ui.pointer(120, 200, Phase::Up, &shell, now);
                }
                30 => {
                    ui.activate(Action::Communication(Tab::Messages), now);
                }
                34 => {
                    ui.open(Modal::Controls, now);
                }
                38 => {
                    ui.close(now);
                }
                42 => {
                    ui.clear_private_view(now);
                }
                _ => {}
            }
            cpu.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = SceneFrame::new(&mut commands, 1);
            gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                .unwrap()
                .commit(&mut gpu, &mut ui);
            assert!(frame.commands().unwrap().len() < MAX_COMMANDS);
        }
    });
    assert_eq!(counts, allocations::Counts::default());
}

#[test]
fn interrupted_communication_content_reuses_buffers_and_bounds_gpu_commands() {
    use gen_app_contract::communication::{
        CallFilter, CallsPage, Contact, ContactId, Projection, Route,
    };
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut projection = Projection::EMPTY;
    projection.available = true;
    for (i, slot) in projection.contacts.iter_mut().enumerate() {
        *slot = Some(Contact {
            id: i as u64 + 1,
            name: gen_app_contract::Text::literal("Test"),
            number: gen_app_contract::Text::literal("012345"),
            favorite: false,
        });
    }
    if let Some(Effect::Communication(r)) =
        ui.activate(Action::CommunicationRoute(Route::Contacts), 100)
    {
        assert!(ui.complete_communication(r.generation, projection.clone()));
    }
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    cpu.render(&mut pixels, &mut ui, &shell, 600);
    let blurs = cpu.stats().backdrop_blurs;
    let contacts = (1..=8).map(|id| Route::Contact(ContactId::new(id).unwrap()));
    let routes = contacts.chain([
        Route::Contacts,
        Route::Messages,
        Route::ManageContacts,
        Route::ComposeMessage,
        Route::Calls(CallsPage::Dialer),
        Route::Calls(CallsPage::History(CallFilter::All)),
        Route::Calls(CallsPage::History(CallFilter::Missed)),
        Route::Calls(CallsPage::Voicemail),
        Route::Contacts,
    ]);
    let mut peak = 0;
    for (index, route) in routes.enumerate() {
        let now = 700 + index as u64 * 10;
        // Task entry may allocate its owned scene; frames never may.
        if let Some(Effect::Communication(r)) = ui.activate(Action::CommunicationRoute(route), now)
        {
            let mut result = projection.clone();
            if let gen_app_contract::communication::Command::History { filter, .. } = r.command {
                result.history = Some(gen_app_contract::communication::HistoryPage::empty(filter));
            }
            assert!(ui.complete_communication(r.generation, result));
        }
        let (_, counts) = allocations::measure(|| {
            cpu.render(&mut pixels, &mut ui, &shell, now + 1);
            let mut frame = SceneFrame::new(&mut commands, now);
            gpu.prepare(&mut frame, &mut ui, &shell, now + 1, 4)
                .unwrap()
                .commit(&mut gpu, &mut ui);
            peak = peak.max(frame.commands().unwrap().len());
        });
        assert_eq!(counts, allocations::Counts::default());
    }
    assert!(peak < MAX_COMMANDS);
    assert_eq!(cpu.stats().backdrop_blurs, blurs);
    println!(
        "Interrupted communication: peak {peak}/{MAX_COMMANDS} commands, no frame allocation or extra backdrop blur"
    );
}

struct Empty;
impl Services for Empty {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, AppError> {
        Err(AppError::NotFound)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), AppError> {
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}

#[test]
fn native_typing_cursor_and_repeated_scenes_keep_preallocated_rendering() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::Launch(Kind::Notes.id()), 0);
    let scene = handle(Kind::Notes, AppEvent::Resume, &mut Empty);
    ui.show_application(Kind::Notes.id(), scene, 0);
    ui.activate(Action::FocusApplication(1), 1000);
    assert!(
        ui.query_active(),
        "the editable field must actually have focus"
    );
    let text_builds = ui.application_stats().text_builds;
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        for i in 0..12 {
            let now = 2000 + i * 16;
            let Some(Effect::AppEvent(id, AppEvent::TextChanged(node, text))) =
                ui.key(gen_hal::KeyCode::Character('é'), now)
            else {
                panic!("typing must update the native field");
            };
            assert_eq!((id, node), (Kind::Notes.id(), 1));
            assert_eq!(text.as_str().len(), (i as usize + 1) * 2);
            assert!(text.as_str().chars().all(|c| c == 'é'));
            ui.key(gen_hal::KeyCode::Left, now);
            cpu.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = SceneFrame::new(&mut commands, 1);
            gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                .unwrap()
                .commit(&mut gpu, &mut ui);
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(ui.application_stats().text_builds - text_builds, 12);
}

#[test]
fn instrumentation_detects_heap_work_and_resets_after_the_scope() {
    let (bytes, counts) = allocations::measure(|| {
        let mut bytes = vec![0; std::hint::black_box(128)];
        bytes.reserve_exact(std::hint::black_box(1024));
        std::hint::black_box(bytes)
    });
    assert!(counts.allocations > 0 && counts.reallocations > 0);
    drop(bytes);
    assert_eq!(allocations::measure(|| 1).1, allocations::Counts::default());
}

#[test]
fn widget_edit_candidates_reflow_and_autoscroll_allocate_nothing_and_reuse_the_public_filter() {
    use gen_desktop::{
        data::Field,
        widgets::{CAPACITY, Plan, Widget},
    };
    let shell = Shell::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        let mut items = [None; CAPACITY];
        for (slot, item) in items.iter_mut().enumerate() {
            *item = Some(Widget::new(Field::Uptime, slot as u8));
        }
        ui.apply_widget_plan(Plan { version: 1, items }).unwrap();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Widgets, 0);
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 250);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 1),
            &mut ui,
            &shell,
            250,
            4,
        );
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let (_, counts) = allocations::measure(|| {
            ui.pointer(120, 260, Phase::Down, &shell, 300);
            cpu.render(&mut pixels, &mut ui, &shell, 750);
            assert!(ui.editing());
            let viewport = ui.launcher_layout(750).widgets_viewport();
            let edge = viewport.y + viewport.h - 8;
            for step in 0..8 {
                let now = 766 + step * 16;
                ui.pointer(120, edge, Phase::Move, &shell, now);
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut commands, 1);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                assert!(frame.commands().unwrap().len() <= MAX_COMMANDS);
            }
            ui.pointer(120, edge, Phase::Cancel, &shell, 910);
            cpu.render(&mut pixels, &mut ui, &shell, 910);
        });
        assert_eq!(counts, allocations::Counts::default(), "profile={mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert_eq!(ui.widget_scroll_offset(), 0);
    }
}

#[test]
fn composition_and_command_budgets_do_not_grow_silently() {
    // Policy ceilings, not duplicate formulas. Raising one requires evidence
    // and a documented tradeoff in docs/performance-contracts.md.
    assert!(std::hint::black_box(gen_ui::OPTICAL_CACHE_WORDS * 4) <= 64 * 1024);
    assert!(std::hint::black_box(MAX_COMMANDS) <= 8192);
    assert_eq!((CACHE_PIXELS + PIXELS) * 4, ACTIVE.compositor_bytes());
    assert!(ACTIVE.compositor_bytes() <= ACTIVE.compositor_budget());
    for height in (DisplayConfig::MIN_HEIGHT..=DisplayConfig::MAX_HEIGHT).step_by(4) {
        let display = DisplayConfig::new(480, height, Layout::Adaptive).unwrap();
        assert!(
            display.compositor_bytes() <= 16 * 1024 * 1024,
            "height={height}"
        );
    }
}

#[test]
fn application_edit_capture_reflow_and_release_reuse_the_existing_render_resources() {
    let shell = Shell::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Applications, 0);
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        let source = ui.library_placement(0, 600).unwrap().icon;
        ui.pointer(source.x + 30, source.y + 30, Phase::Down, &shell, 600);
        cpu.render(&mut pixels, &mut ui, &shell, 1050);
        assert!(ui.editing());
        ui.pointer(source.x + 30, source.y + 30, Phase::Up, &shell, 1070);
        cpu.render(&mut pixels, &mut ui, &shell, 1400);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 1),
            &mut ui,
            &shell,
            1400,
            4,
        );
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            for step in 0..28 {
                let now = 1600 + step * 20;
                if step == 0 || step == 13 {
                    let r = ui.library_placement(0, now).unwrap().icon;
                    ui.pointer(r.x + 30, r.y + 30, Phase::Down, &shell, now);
                } else if (1..=9).contains(&step) || (14..=19).contains(&step) {
                    let r = ui.launcher_layout(now).app(4 + step as usize % 3, 0);
                    let phase = match step {
                        9 => Phase::Up,
                        19 => Phase::Cancel,
                        _ => Phase::Move,
                    };
                    ui.pointer(r.x + 30, r.y + 30, phase, &shell, now);
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut commands, now);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
                peak = peak.max(frame.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default(), "profile={mode:?}");
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert!(peak < MAX_COMMANDS);
        println!(
            "LIBRARY_EDIT mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn cpu_and_gpu_rendering_never_allocate_even_on_cold_caches_and_transitions() {
    let shell = Shell::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let (renderer, counts) = allocations::measure(|| Renderer::new(&mut memory).unwrap());
    assert_eq!(
        counts,
        allocations::Counts::default(),
        "renderer initialization"
    );
    let mut renderer = renderer;
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        // App lifecycle owns these bounded allocations. They are not rendering
        // allocations and must not be hidden by weakening the measured scope.
        for (i, kind) in [Kind::Camera, Kind::Atlas, Kind::Notes]
            .into_iter()
            .enumerate()
        {
            let now = 10 + i as u64 * 10;
            let Some(Effect::Task(TaskIntent::Open { request, .. })) =
                ui.activate(Action::Launch(kind.id()), now)
            else {
                panic!("open");
            };
            assert!(ui.complete_application(
                kind.id(),
                request,
                handle(kind, AppEvent::Resume, &mut Empty),
                now
            ));
        }
        ui.activate(Action::ReducedMotion, 100);
        ui.activate(Action::GraphicsMode(mode), 100);
        for step in 0..10 {
            let at = 1000 + step * 1000;
            match step {
                0 => ui.navigate(Screen::Home, at),
                1 => ui.navigate(Screen::Widgets, at),
                2 => ui.navigate(Screen::Applications, at),
                3 => ui.open_search(at),
                4 => ui.open(Modal::Controls, at),
                5 => ui.navigate(Screen::Home, at),
                6 => ui.open(Modal::Preferences, at),
                7 => ui.navigate(Screen::Settings, at),
                8 => ui.open(Modal::DataSharing, at),
                9 => {
                    ui.system_button(gen_hal::SystemButton::Power, at);
                }
                _ => unreachable!(),
            }
            for delta in [0, 80, 400] {
                let now = at + delta;
                let (_, counts) = allocations::measure(|| {
                    renderer.render_frame(&mut pixels, &mut ui, &shell, now);
                    let mut frame = SceneFrame::new(&mut commands, now);
                    let prepared = gpu.prepare(&mut frame, &mut ui, &shell, now, 4).unwrap();
                    assert!(frame.commands().is_ok(), "GPU command capacity exceeded");
                    prepared.commit(&mut gpu, &mut ui);
                });
                assert_eq!(
                    counts,
                    allocations::Counts::default(),
                    "mode={mode:?} step={step} delta={delta}"
                );
            }
        }
    }
}

#[test]
fn repeated_control_panel_gestures_reuse_the_backdrop_in_both_backends() {
    let shell = Shell::new();
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::GraphicsMode(mode), 0);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
        let mut renderer = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        ui.open(Modal::Controls, 0);
        renderer.render(&mut pixels, &mut ui, &shell, 500);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 500),
            &mut ui,
            &shell,
            500,
            4,
        );
        let before = (renderer.stats().backdrop_blurs, gpu.blurs);
        assert_eq!(
            before,
            (1 + u64::from(mode == Mode::Balanced), 1),
            "Controls only prepares the public wallpaper filter: mode={mode:?}"
        );
        for now in (520..800).step_by(40) {
            let (_, counts) = allocations::measure(|| {
                ui.pointer(240, 300, Phase::Down, &shell, now);
                ui.pointer(240, 301, Phase::Move, &shell, now + 2);
                ui.pointer(240, 301, Phase::Cancel, &shell, now + 4);
                renderer.render(&mut pixels, &mut ui, &shell, now + 5);
                gpu.render(
                    &mut SceneFrame::new(&mut commands, now),
                    &mut ui,
                    &shell,
                    now + 5,
                    4,
                );
            });
            assert_eq!(counts, allocations::Counts::default());
        }
        assert_eq!(
            (renderer.stats().backdrop_blurs, gpu.blurs),
            before,
            "mode={mode:?}"
        );
    }
}

#[test]
fn signed_vector_preparation_and_cpu_gpu_frames_allocate_nothing_after_admission() {
    use gen_app_contract::{
        AppId,
        scene::AppScene,
        vector::{Asset, AssetId},
    };
    use std::sync::Arc;
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let Some(Effect::Task(TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Camera), 0)
    else {
        panic!("open");
    };
    let d=gen_vector::compiler::compile(r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="red"><animate attributeName="opacity" values=".25;1;.25" dur="2s" repeatCount="indefinite"/></circle></svg>"#).unwrap();
    let r = gen_vector::resource::Resource::load(&gen_vector::encode(&d).unwrap()).unwrap();
    let asset = AssetId::new(1).unwrap();
    let assets = Arc::from([Asset {
        id: asset,
        resource: r,
    }]);
    let mut scene = AppScene::default();
    {
        let mut v = gen_uix::View::new(&mut scene, "Vectors");
        v.vector(1, asset, gen_uix::Bounds::new(16, 16, 32, 32), "Activity");
        v.finish().unwrap();
    }
    assert!(ui.complete_application_vectors(AppId::Camera, request, scene, Some(assets), 0));
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        for time in 1000..1040 {
            ui.prepare_vectors(time);
            ui.publish_vectors(time);
        }
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1040);
        let mut frame = SceneFrame::new(&mut commands, 1);
        gpu.render(&mut frame, &mut ui, &shell, 1040, 4);
        assert!(frame.commands().unwrap().iter().any(|c| matches!(c,
            Command::Draw(d) if d.image == gen_graphics::ImageId::VECTOR)));
    });
    assert_eq!(counts, allocations::Counts::default());
    assert!(
        ui.vector_pixels()
            .is_some_and(|p| p.iter().any(|v| *v != 0))
    );
    for time in 1041..1080 {
        ui.prepare_vectors(time);
        ui.publish_vectors(time);
    }
    assert!(matches!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1080),
        Some(gen_ui::FrameDamage::Region(_))
    ));
    let mut reference = vec![0; PIXELS];
    let mut reference_memory = vec![0; CACHE_PIXELS];
    let mut reference_renderer = Renderer::new(&mut reference_memory).unwrap();
    ui.invalidate();
    reference_renderer.render_frame(&mut reference, &mut ui, &shell, 1080);
    assert_eq!(
        pixels, reference,
        "local SVG damage must equal full composition"
    );
    ui.revoke_private_content(1090);
    assert!(ui.vector_pixels().is_none());
    assert!(ui.vector_staging().is_none());
}

#[test]
fn repeated_app_scenes_keep_vector_progress_and_reduced_motion_idle() {
    use gen_app_contract::{
        AppId,
        scene::AppScene,
        vector::{Asset, AssetId},
    };
    use std::sync::Arc;
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    let Some(Effect::Task(TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Phone), 0)
    else {
        panic!("open");
    };
    let document = gen_vector::compiler::compile(r#"<svg viewBox="0 0 24 24"><rect width="24" height="24" fill="red"><animate attributeName="opacity" from=".5" to="1" dur="1s" repeatCount="indefinite"/></rect></svg>"#).unwrap();
    let resource =
        gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap()).unwrap();
    let asset = AssetId::new(1).unwrap();
    let mut scene = AppScene::default();
    {
        let mut view = gen_uix::View::new(&mut scene, "Vectors");
        view.vector(1, asset, gen_uix::Bounds::new(16, 16, 32, 32), "Activity");
        view.finish().unwrap();
    }
    assert!(ui.complete_application_vectors(
        AppId::Phone,
        request,
        scene,
        Some(Arc::from([Asset {
            id: asset,
            resource
        }])),
        0
    ));
    for now in 0..8 {
        // Scene acceptance may allocate; preparation and publication may not.
        ui.show_application(AppId::Phone, scene, now);
        let (_, counts) = allocations::measure(|| {
            ui.prepare_vectors(now);
        });
        assert_eq!(counts, allocations::Counts::default());
    }
    assert!(ui.vector_staging().is_some());
    assert!(ui.vector_deadline().is_some());
    assert!(ui.publish_vectors(8));
    assert_eq!(
        ui.vector_deadline(),
        None,
        "query the deadline after publication"
    );
    ui.show_application(AppId::Phone, scene, 9);
    assert_eq!(
        ui.prepare_vectors(9),
        None,
        "unchanged reduced-motion vectors stay asleep"
    );
    assert!(!ui.publish_vectors(9));
    assert!(ui.vector_pixels().is_some());
    let revision = ui.composition_revision();
    let replacement =
        gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap()).unwrap();
    assert!(ui.complete_application_vectors(
        AppId::Phone,
        request,
        scene,
        Some(Arc::from([Asset {
            id: asset,
            resource: replacement
        }])),
        9
    ));
    assert_ne!(
        ui.composition_revision(),
        revision,
        "new resource identity invalidates equal scene bytes before upload"
    );
    assert!(
        ui.vector_pixels().is_none(),
        "old resource pixels cannot survive replacement"
    );
    ui.revoke_private_content(10);
    assert_eq!(ui.vector_deadline(), None);
    assert!(ui.vector_pixels().is_none());
}

#[test]
fn edit_float_and_task_drop_use_existing_buffers_without_per_frame_blur_or_allocation() {
    let shell = Shell::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        for editing in [false, true] {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            if editing {
                ui.navigate(Screen::Widgets, 1);
            } else {
                for app in [
                    gen_desktop::catalog::AppId::Notes,
                    gen_desktop::catalog::AppId::Atlas,
                    gen_desktop::catalog::AppId::Camera,
                ] {
                    ui.activate(Action::Launch(app), 10);
                    ui.close(11);
                }
                ui.navigate(Screen::Home, 20);
            }
            let mut cpu = Renderer::new(&mut memory).unwrap();
            let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
            cpu.render(&mut pixels, &mut ui, &shell, 800);
            gpu.render(
                &mut SceneFrame::new(&mut commands, 1),
                &mut ui,
                &shell,
                800,
                4,
            );
            if editing {
                let l = ui.launcher_layout(800);
                let y = l.widgets_viewport().y + l.widgets_viewport().h - 12;
                ui.pointer(l.content.x + 5, y, Phase::Down, &shell, 900);
                cpu.render(&mut pixels, &mut ui, &shell, 1350);
                ui.pointer(l.content.x + 5, y, Phase::Up, &shell, 1360);
                assert!(ui.editing());
            } else {
                let p = ui.open_task_placements(900).next().unwrap();
                let target = ui.launcher_layout(900).communication;
                let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
                let (_, counts) = allocations::measure(|| {
                    ui.pointer(x, y, Phase::Down, &shell, 900);
                    ui.pointer(x, y + 24, Phase::Move, &shell, 960);
                    ui.pointer(
                        target.x + target.w / 2,
                        target.y + target.h / 2,
                        Phase::Move,
                        &shell,
                        1000,
                    );
                    cpu.render(&mut pixels, &mut ui, &shell, 1100);
                    gpu.render(
                        &mut SceneFrame::new(&mut commands, 1100),
                        &mut ui,
                        &shell,
                        1100,
                        4,
                    );
                    assert_eq!(
                        ui.pointer(
                            target.x + target.w / 2,
                            target.y + target.h / 2,
                            Phase::Up,
                            &shell,
                            1360
                        ),
                        Some(Effect::Task(TaskIntent::Close(p.app)))
                    );
                });
                assert_eq!(counts, allocations::Counts::default());
                assert_eq!(ui.open_task_count(), 2);
            }
            let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
            let mut peak = 0;
            let (_, counts) = allocations::measure(|| {
                for now in (1360..=2340).step_by(20) {
                    cpu.render(&mut pixels, &mut ui, &shell, now);
                    let mut frame = SceneFrame::new(&mut commands, now);
                    gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                        .unwrap()
                        .commit(&mut gpu, &mut ui);
                    peak = peak.max(frame.commands().unwrap().len());
                }
            });
            assert_eq!(counts, allocations::Counts::default());
            assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
            assert!(peak < MAX_COMMANDS);
            println!(
                "POLISH mode={mode:?} editing={editing} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
            );
        }
    }
}

#[test]
fn inline_folder_reversal_reuses_backdrop_and_bounded_public_poses() {
    use gen_desktop::{Desktop, catalog::AppId, orbit::Item, preferences::MAX_BYTES};
    let shell = Shell::new();
    let mut desktop = Desktop::new();
    let folder = desktop.group_favorite(AppId::Notes, "Work").unwrap();
    let child = desktop.create_folder(Some(folder), "Nested").unwrap();
    desktop
        .place_shortcut(Item::App(AppId::Notes), Some(child))
        .unwrap();
    let mut bytes = [0; MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.restore_preferences(&bytes[..n]).unwrap();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(Screen::Applications, 1);
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 600);
        gpu.render(
            &mut SceneFrame::new(&mut commands, 600),
            &mut ui,
            &shell,
            600,
            4,
        );
        let blurs = (cpu.stats().backdrop_blurs, gpu.blurs);
        let mut peak = 0;
        let (_, counts) = allocations::measure(|| {
            for now in (700..=1600).step_by(20) {
                match now {
                    700 | 800 => {
                        ui.activate(Action::Folder(folder), now);
                    }
                    760 | 1140 => {
                        ui.close(now);
                    }
                    1040 => {
                        ui.activate(Action::Folder(child), now);
                    }
                    _ => {}
                }
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut commands, now);
                gpu.render(&mut frame, &mut ui, &shell, now, 4);
                peak = peak.max(frame.commands().unwrap().len());
            }
        });
        assert_eq!(counts, allocations::Counts::default());
        assert_eq!((cpu.stats().backdrop_blurs, gpu.blurs), blurs);
        assert!(peak < MAX_COMMANDS);
        assert!(!ui.animating(1601));
        println!(
            "INLINE_FOLDERS mode={mode:?} peak={peak}/{MAX_COMMANDS} allocations=0 extra_blurs=0"
        );
    }
}

#[test]
fn dense_terminal_scrollback_and_cursor_keep_cpu_and_gpu_allocation_free() {
    use gen_app_contract::AppId;
    use gen_hal::KeyCode;
    use gen_system::terminal::{CHUNK, Response};
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.terminal_poll(1, false, |_, _| panic!(), 0);
    ui.activate(Action::Launch(AppId::Terminal), 100);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    cpu.render(&mut pixels, &mut ui, &shell, 1000);
    ui.key(KeyCode::Character('x'), 1010);
    ui.key(KeyCode::Enter, 1020);
    let mut request = None;
    ui.terminal_poll(
        1,
        false,
        |req, _| {
            request = Some(req.ticket);
            true
        },
        1030,
    );
    let ticket = request.unwrap();
    let fragment = "W".repeat(CHUNK);
    for _ in 0..64 {
        ui.terminal_reply(ticket, Response::Output, &fragment, 1040);
    }
    ui.terminal_reply(ticket, Response::Done(0), "/home", 1050);
    ui.key(
        KeyCode::Physical {
            code: 60,
            modifiers: 80,
        },
        1060,
    );
    assert!(ui.terminal_fullscreen());
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        for (i, key) in [
            KeyCode::Character('é'),
            KeyCode::Left,
            KeyCode::Physical {
                code: 104,
                modifiers: 0,
            },
            KeyCode::Physical {
                code: 109,
                modifiers: 0,
            },
        ]
        .into_iter()
        .enumerate()
        {
            let now = 2000 + i as u64 * 25;
            ui.key(key, now);
            cpu.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = SceneFrame::new(&mut commands, 1);
            gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                .unwrap()
                .commit(&mut gpu, &mut ui);
        }
    });
    assert_eq!(counts, allocations::Counts::default());
}
