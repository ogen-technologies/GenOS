//! Fixed public fixtures for PC layout review and mobile pixel preservation.
//! Host CPU timings are not presented FPS and never access a real vault.
use gen_shell::Shell;
use gen_system::{
    account::Session,
    credential::Method,
    setup::{BootPhase, Projection, Settings},
};
use gen_ui::{Action, CACHE_PIXELS, Modal, PIXELS, Renderer, Screen, UiState};
use std::{fs, hint::black_box, path::PathBuf, time::Instant};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let output = PathBuf::from(
        args.next()
            .expect("desktop_review REPORT.json [CAPTURE_DIR [--controls-motion]]"),
    );
    let captures = args.next().map(PathBuf::from);
    let motion = args
        .next()
        .is_some_and(|arg| arg == "--controls-motion" || arg == "--shell-motion");
    if let Some(path) = &captures {
        fs::create_dir_all(path).unwrap();
    }
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut samples = Vec::new();
    for name in [
        "home",
        "applications",
        "supervision",
        "controls",
        "settings",
        "lock",
        "unlock",
        "power",
        "communication",
        "first-run",
    ]
    .into_iter()
    .chain(
        if motion {
            [
                "controls-start",
                "controls-moving",
                "controls-return",
                "search-start",
                "search-moving",
                "search-open",
                "search-return",
                "overview-search",
                "overview-search-moving",
            ]
            .as_slice()
        } else {
            [].as_slice()
        }
        .iter()
        .copied(),
    ) {
        let mut ui = UiState::new();
        if gen_ui::layout::desktop::ENABLED {
            ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
        }
        ui.sync_applications(&shell);
        let mut status = ui.status();
        status.utc_seconds = Some(1_794_800_400);
        status.battery_percent = Some(78);
        ui.set_status(status);
        match name {
            "applications" => ui.navigate(Screen::Applications, 0),
            "supervision" => ui.navigate(Screen::Widgets, 0),
            "settings" => ui.navigate(Screen::Settings, 0),
            "controls" => ui.open(Modal::Controls, 0),
            "search-start"
            | "search-moving"
            | "search-open"
            | "search-return"
            | "overview-search"
            | "overview-search-moving" => {
                if name.starts_with("overview-") {
                    ui.open(Modal::Controls, 0);
                }
                ui.open_search(
                    if name.ends_with("open")
                        || name == "overview-search"
                        || name == "search-return"
                    {
                        1500
                    } else {
                        1800
                    },
                );
                if name == "search-return" {
                    ui.activate(Action::CloseSearch, 1800);
                }
            }
            "controls-start" | "controls-moving" | "controls-return" => {
                ui.open(Modal::Controls, 1800);
                if name == "controls-return" {
                    ui.close(1880);
                }
            }
            "communication" => {
                ui.activate(
                    Action::Communication(gen_app_contract::communication::Tab::Contacts),
                    0,
                );
            }
            "first-run" => {
                ui.system_projection(
                    Projection {
                        phase: BootPhase::FirstRun,
                        ..Projection::LOADING
                    },
                    0,
                );
            }
            "power" => {
                ui.activate(Action::PowerMenu, 0);
            }
            "lock" | "unlock" => {
                ui.system_projection(
                    Projection {
                        phase: BootPhase::Locked,
                        settings: Settings::DEFAULT,
                        method: Method::Pattern,
                        session: Session::Guest,
                        cloud_available: false,
                        retry_after_seconds: 0,
                    },
                    0,
                );
                if name == "unlock" {
                    ui.key(gen_hal::KeyCode::Enter, 50);
                }
            }
            _ => {}
        }
        let now = match name {
            "controls-start" => 1816,
            "controls-moving" => 1848,
            "controls-return" => 1912,
            "search-start" => 1800,
            "search-moving" | "overview-search-moving" | "search-return" => 1848,
            _ => 2000,
        };
        let mut pixels = vec![0; PIXELS];
        let mut memory = vec![0; CACHE_PIXELS];
        let mut renderer = Renderer::new(&mut memory).unwrap();
        let cold = Instant::now();
        renderer.render(&mut pixels, &mut ui, &shell, now);
        let cold_us = cold.elapsed().as_micros();
        let mut times = Vec::new();
        for _ in 0..12 {
            let start = Instant::now();
            renderer.render(black_box(&mut pixels), &mut ui, &shell, now);
            times.push(start.elapsed().as_micros());
        }
        times.sort_unstable();
        let hash = pixels.iter().fold(0xcbf29ce484222325u64, |hash, pixel| {
            (hash ^ u64::from(*pixel)).wrapping_mul(0x100000001b3)
        });
        if let Some(folder) = &captures {
            let mut bytes = format!("P6\n{} {}\n255\n", gen_ui::WIDTH, gen_ui::HEIGHT).into_bytes();
            for pixel in &pixels {
                bytes.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
            }
            fs::write(folder.join(format!("{name}.ppm")), bytes).unwrap();
        }
        samples.push(format!("{{\"scene\":\"{name}\",\"hash\":\"{hash:016x}\",\"cold_us\":{cold_us},\"warm_median_us\":{},\"warm_max_us\":{}}}",times[6],times[11]));
    }
    fs::write(output,format!("{{\"logical\":[{},{}],\"hardware_measured\":false,\"profile\":\"Maximum\",\"samples\":[{}]}}\n",gen_ui::WIDTH,gen_ui::HEIGHT,samples.join(","))).unwrap();
}
