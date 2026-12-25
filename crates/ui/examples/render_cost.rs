//! Repeatable CPU-only workloads. No I/O inside timing, no tablet FPS claims.
use gen_app_contract::{
    AppError, Resource,
    communication::{Route, Tab},
    scene::AppEvent,
    tasks::TaskIntent,
};
use gen_builtin_apps::{Kind, Services, handle};
use gen_desktop::{Desktop, orbit::Item, preferences::MAX_BYTES};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, FrameDamage, Modal, PIXELS, Phase, Renderer, Screen, UiState,
};
use std::{env, fs, hint::black_box, path::PathBuf, time::Instant};

struct EmptyStore;
impl Services for EmptyStore {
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
fn open(ui: &mut UiState, kind: Kind, now: u64) {
    // The public Contacts/Messages shortcuts open the aggregated hub. The
    // workload seeds six native task instances, through their declared route.
    let action = Tab::ALL
        .into_iter()
        .find(|tab| tab.application() == kind.id())
        .map_or(Action::Launch(kind.id()), |tab| {
            Action::CommunicationRoute(Route::native(tab))
        });
    let effect = ui.activate(action, now);
    let Some(Effect::Task(TaskIntent::Open { request, .. })) = effect else {
        panic!(
            "missing {kind:?} app open at {now}: {effect:?}, screen={:?}, modal={:?}",
            ui.screen(),
            ui.modal()
        )
    };
    assert!(ui.complete_application(
        kind.id(),
        request,
        handle(kind, AppEvent::Resume, &mut EmptyStore),
        now
    ));
}
fn communication(ui: &mut UiState, now: u64) {
    let Some(Effect::Task(TaskIntent::Open { app, request })) =
        ui.activate(Action::Communication(Tab::Calls), now)
    else {
        panic!("Calls must mount the real Phone task")
    };
    assert_eq!(app, Kind::Phone.id());
    assert!(ui.complete_application(
        app,
        request,
        handle(Kind::Phone, AppEvent::Start, &mut EmptyStore),
        now
    ));
}
fn save(path: PathBuf, pixels: &[u32]) {
    let mut ppm = format!("P6\n{} {}\n255\n", gen_ui::WIDTH, gen_ui::HEIGHT).into_bytes();
    for p in pixels {
        ppm.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    fs::write(path, ppm).unwrap();
}
fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let output = PathBuf::from(
        args.first()
            .expect("render_cost OUTPUT.json [CAPTURE_DIR] [--retained]"),
    );
    let retained = args.iter().any(|a| a == "--retained");
    let verify_pixels = args.iter().any(|a| a == "--verify-pixels");
    let captures = args
        .get(1)
        .filter(|s| !s.starts_with("--"))
        .map(PathBuf::from);
    if let Some(dir) = &captures {
        fs::create_dir_all(dir).unwrap();
    }
    let mut report = format!(
        "{{\"schema\":2,\"kind\":\"host-cpu-render-cost\",\"trace_contract\":\"continuity-v1\",\"hardware_measured\":false,\"logical_width\":{},\"logical_height\":{},\"forced_scene_invalidations\":{},\"scene_invalidation_owner\":\"Renderer::invalidate_scene_cache\",\"frames_per_sample\":240,\"repetitions\":5,\"samples\":[",
        gen_ui::WIDTH,
        gen_ui::HEIGHT,
        !retained
    );
    let mut first = true;
    for mode in Mode::ALL {
        for scenario in [
            "controls-morph-v1",
            "launcher-rail-v1",
            "communication-direct-v1",
            "folder-search-v1",
        ] {
            let mut times = Vec::with_capacity(240 * 5);
            let mut checksum = 0u64;
            let mut pixel_checksum = 0xcbf29ce484222325u64;
            let mut regional = 0;
            let mut damage_pixels = 0;
            let mut backdrop_blurs = 0;
            let mut rendered_frames = 0;
            let mut cold_times = Vec::with_capacity(5);
            for repeat in 0..5 {
                let mut shell = Shell::new();
                shell.execute("unlock", 0, &mut String::new()).unwrap();
                let mut ui = UiState::new();
                ui.sync_applications(&shell);
                let mut status = ui.status();
                status.utc_seconds = Some(1_793_700_000);
                status.battery_percent = Some(78);
                ui.set_status(status);
                ui.activate(Action::ReducedMotion, 0);
                for (i, kind) in [
                    Kind::Phone,
                    Kind::Contacts,
                    Kind::Camera,
                    Kind::Messages,
                    Kind::Notes,
                    Kind::Atlas,
                ]
                .into_iter()
                .enumerate()
                {
                    open(&mut ui, kind, 10 + i as u64 * 10);
                    ui.close(11 + i as u64 * 10);
                }
                ui.activate(Action::ReducedMotion, 100);
                ui.activate(Action::GraphicsMode(mode), 100);
                ui.navigate(Screen::Home, 200);
                if scenario == "folder-search-v1" {
                    let mut desktop = Desktop::new();
                    let folder = desktop.group_favorite(Kind::Notes.id(), "Atelier").unwrap();
                    desktop
                        .place_shortcut(Item::App(Kind::Atlas.id()), Some(folder))
                        .unwrap();
                    let mut bytes = [0; MAX_BYTES];
                    let n = desktop.encode_preferences(&mut bytes, false, false);
                    ui.restore_preferences(&bytes[..n]).unwrap();
                    ui.navigate(Screen::Applications, 200);
                    ui.activate(Action::Folder(folder), 300);
                    ui.activate(Action::GraphicsMode(mode), 400);
                }
                let mut memory = vec![0; CACHE_PIXELS];
                let mut pixels = vec![0; PIXELS];
                let mut renderer = Renderer::new(&mut memory).unwrap();
                let cold_start = Instant::now();
                renderer.render(&mut pixels, &mut ui, &shell, 800);
                cold_times.push(cold_start.elapsed().as_nanos() as u64);
                let before = renderer.stats();
                for frame in 0..240 {
                    let now = 1000 + frame * 16;
                    match scenario {
                        "launcher-rail-v1" => {
                            let phase = frame % 80;
                            let forward = frame / 80 % 2 == 0;
                            let (from, to) = if forward { (450, 30) } else { (30, 450) };
                            let event = match phase {
                                0 => Some((from, Phase::Down)),
                                1..=20 => {
                                    Some((from + (to - from) * phase as i32 / 20, Phase::Move))
                                }
                                21 => Some((to, Phase::Up)),
                                _ => None,
                            };
                            if let Some((x, phase)) = event {
                                ui.pointer(x, gen_ui::HEIGHT as i32 / 2 + 48, phase, &shell, now);
                            }
                        }
                        "folder-search-v1" => match frame % 80 {
                            0 => {
                                ui.open_search(now);
                                ui.activate(Action::Character('n'), now);
                            }
                            12 | 36 => {
                                ui.activate(Action::CloseSearch, now);
                            }
                            18 => ui.open_search(now),
                            26 => {
                                ui.activate(Action::Erase, now);
                            }
                            _ => {}
                        },
                        "controls-morph-v1" => match frame % 80 {
                            0 | 18 => ui.open(Modal::Controls, now),
                            12 | 36 => ui.close(now),
                            _ => {}
                        },
                        "communication-direct-v1" => match frame % 80 {
                            0 | 18 => communication(&mut ui, now),
                            12 | 36 => ui.close(now),
                            _ => {}
                        },
                        _ => unreachable!(),
                    }
                    if !retained {
                        // Rebuild only renderer-owned sources. UI invalidation
                        // cancels pointer capture and would change this trace.
                        renderer.invalidate_scene_cache();
                    }
                    let start = Instant::now();
                    let damage = black_box(renderer.render_frame(
                        black_box(&mut pixels),
                        &mut ui,
                        &shell,
                        now,
                    ));
                    times.push(start.elapsed().as_nanos() as u64);
                    // Optional whole-frame comparison, strictly outside timing.
                    if verify_pixels {
                        for &pixel in &pixels {
                            pixel_checksum =
                                (pixel_checksum ^ u64::from(pixel)).wrapping_mul(0x100000001b3);
                        }
                    }
                    match damage {
                        Some(FrameDamage::Full) => damage_pixels += PIXELS,
                        Some(FrameDamage::Regions(r)) => {
                            damage_pixels += r
                                .regions()
                                .iter()
                                .map(|r| (r.w * r.h) as usize)
                                .sum::<usize>()
                        }
                        Some(FrameDamage::Region(r)) => {
                            regional += 1;
                            damage_pixels += (r.w * r.h) as usize;
                        }
                        None => {}
                    }
                    checksum = checksum.wrapping_add(u64::from(black_box(
                        pixels[(frame as usize * 7919) % PIXELS],
                    )));
                    if repeat == 0
                        && mode == Mode::Maximum
                        && [0, 6, 12, 18, 36, 48].contains(&frame)
                        && let Some(dir) = &captures
                    {
                        save(dir.join(format!("ui-{scenario}-{frame:03}.ppm")), &pixels);
                    }
                }
                assert!(!ui.session_covered());
                assert!(ui.open_task_count() >= 6);
                let after = renderer.stats();
                backdrop_blurs += after.backdrop_blurs - before.backdrop_blurs;
                rendered_frames += after.frames - before.frames;
            }
            times.sort_unstable();
            if !first {
                report.push(',');
            }
            first = false;
            report.push_str(&format!("{{\"mode\":\"{mode:?}\",\"scenario\":\"{scenario}\",\"mean_ns\":{},\"p50_ns\":{},\"p95_ns\":{},\"p99_ns\":{},\"max_ns\":{},\"cold_render_ns\":{cold_times:?},\"rendered_frames\":{rendered_frames},\"backdrop_blurs\":{backdrop_blurs},\"regional_frames\":{regional},\"logical_damage_pixels\":{damage_pixels},\"checksum\":{checksum},\"pixel_checksum\":{}}}",times.iter().sum::<u64>()/times.len()as u64,times[times.len()/2],times[times.len()*95/100],times[times.len()*99/100],times[times.len()-1], if verify_pixels {pixel_checksum.to_string()} else {"null".into()}));
        }
    }
    report.push_str("]}\n");
    fs::write(output, report).unwrap();
}
