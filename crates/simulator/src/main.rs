#![forbid(unsafe_code)]
mod app_icon_preview;
mod builtin_preview;
mod control_preview;
mod experience_preview;
mod folder_preview;
mod glass_preview;
mod graphics_preview;
mod keyboard_preview;
mod launcher_preview;
mod lock_preview;
mod materials_preview;
mod navigation_preview;
mod settings_preview;
mod setup_preview;
mod widget_preview;
use gen_shell::{LineBuffer, LineEvent, Shell};
use gen_ui::{Modal, Renderer, Screen, UiState};
use std::{
    env,
    fs::{self, File},
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

fn save_frame(path: &Path, pixels: &[u32]) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut writer = BufWriter::new(File::create(path)?);
    writeln!(writer, "P6\n{} {}\n255", gen_ui::WIDTH, gen_ui::HEIGHT)?;
    for p in pixels {
        writer.write_all(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8])?;
    }
    writer.flush()
}
/// A complete tap ending at `now`, using the public geometry of the live UI.
fn tap(ui: &mut UiState, shell: &Shell, rect: gen_ui::Rect, now: u64) {
    assert!(rect.w > 0 && rect.h > 0, "preview target must be visible");
    let (x, y) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
    assert_eq!(
        ui.pointer(x, y, gen_ui::Phase::Down, shell, now.saturating_sub(1)),
        None
    );
    assert_eq!(ui.pointer(x, y, gen_ui::Phase::Up, shell, now), None);
}

#[cfg(test)]
fn test_frames() -> impl FnMut(&mut UiState, &Shell, u64) {
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    move |ui, shell, now| {
        let mut scene = gen_graphics::SceneFrame::new(&mut commands, now);
        renderer.render(&mut scene, ui, shell, now, 4);
        assert!(scene.commands().is_ok(), "preview exceeds scene capacity");
    }
}
fn execute(shell: &mut Shell, ui: &mut UiState, command: &str, now: u64) {
    if ui.command(command, now) {
        return;
    }
    let mut response = String::new();
    shell.execute(command, now / 1000, &mut response).unwrap();
    print!("{response}");
    ui.invalidate();
    ui.notify(gen_ui::feedback(shell.last()), now);
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = PathBuf::from("artifacts/frame.ppm");
    let mut script = None;
    let mut demo = false;
    let mut launcher_demo = false;
    let mut launcher_polish = false;
    let mut flow_demo = false;
    let mut supervision_demo = false;
    let mut setup_demo = false;
    let mut keyboard_demo = false;
    let mut controls_demo = false;
    let mut lock_demo = false;
    let mut settings_demo = false;
    let mut widgets_demo = false;
    let mut icons_demo = false;
    let mut navigation_demo = false;
    let mut apps_demo = false;
    let mut folders_demo = false;
    let mut glass_demo = false;
    let mut materials_demo = false;
    let mut graphics_demo = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--output" => output = args.next().ok_or("--output requires a path")?.into(),
            "--script" => {
                script = Some(PathBuf::from(
                    args.next().ok_or("--script requires a path")?,
                ))
            }
            "--demo" => demo = true,
            "--launcher-demo" => launcher_demo = true,
            "--launcher-polish-demo" => launcher_polish = true,
            "--flow-demo" => flow_demo = true,
            "--supervision-demo" => supervision_demo = true,
            "--setup-demo" => setup_demo = true,
            "--keyboard-demo" => keyboard_demo = true,
            "--controls-demo" => controls_demo = true,
            "--lock-demo" => lock_demo = true,
            "--settings-demo" => settings_demo = true,
            "--widgets-demo" => widgets_demo = true,
            "--icons-demo" => icons_demo = true,
            "--navigation-demo" => navigation_demo = true,
            "--apps-demo" => apps_demo = true,
            "--folders-demo" => folders_demo = true,
            "--iris-demo" => {
                eprintln!(
                    "--iris-demo is a deprecated alias for --folders-demo; exports use folder-* names."
                );
                folders_demo = true;
            }
            "--glass-demo" => glass_demo = true,
            "--materials-demo" => materials_demo = true,
            "--graphics-demo" => graphics_demo = true,
            "--help" => {
                println!(
                    "gen-simulator [--launcher-demo | --launcher-polish-demo | --flow-demo | --supervision-demo | --setup-demo | --settings-demo | --demo | --keyboard-demo | --widgets-demo | --icons-demo | --navigation-demo | --apps-demo | --folders-demo | --glass-demo | --materials-demo | --graphics-demo | --script PATH] [--output frame.ppm]\nCompatibility: --iris-demo is a deprecated alias for --folders-demo.\nPresentation: ui home|privacy|activity|details|settings|close|motion|contrast"
                );
                return Ok(());
            }
            _ => return Err(format!("unknown argument: {arg}").into()),
        }
    }
    if [
        demo,
        setup_demo,
        launcher_demo,
        launcher_polish,
        flow_demo,
        supervision_demo,
        keyboard_demo,
        controls_demo,
        lock_demo,
        settings_demo,
        widgets_demo,
        icons_demo,
        navigation_demo,
        apps_demo,
        folders_demo,
        glass_demo,
        materials_demo,
        graphics_demo,
        script.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count()
        > 1
    {
        return Err(
            "choose one of --launcher-demo, --launcher-polish-demo, --flow-demo, --supervision-demo, --setup-demo, --settings-demo, --demo, --keyboard-demo, --controls-demo, --lock-demo, --widgets-demo, --icons-demo, --navigation-demo, --apps-demo, --folders-demo, --glass-demo, --materials-demo, --graphics-demo or --script"
                .into(),
        );
    }
    let mut shell = Shell::new();
    let mut ui = UiState::new();
    let mut status = ui.status();
    status.utc_seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|time| time.as_secs());
    if launcher_demo {
        status.utc_seconds = Some(launcher_preview::CLOCK);
        status.battery_percent = Some(launcher_preview::BATTERY);
    }
    ui.set_status(status);
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).ok_or("invalid render cache")?;
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    save_frame(&output, &pixels)?;
    if supervision_demo {
        launcher_preview::export_supervision(
            output.parent().unwrap_or(Path::new(".")),
            &mut renderer,
            &mut pixels,
        )?;
        return Ok(());
    }
    if flow_demo {
        launcher_preview::export_flow(
            output.parent().unwrap_or(Path::new(".")),
            &mut renderer,
            &mut pixels,
        )?;
        return Ok(());
    }
    if launcher_polish {
        launcher_preview::export_polish(
            output.parent().unwrap_or(Path::new(".")),
            &mut renderer,
            &mut pixels,
        )?;
        return Ok(());
    }
    if launcher_demo {
        launcher_preview::export(
            output.parent().unwrap_or(Path::new(".")),
            &mut renderer,
            &mut pixels,
        )?;
        return Ok(());
    }
    if setup_demo {
        let dir = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        setup_preview::export(dir, &mut renderer, &mut pixels)?;
        return Ok(());
    }
    if keyboard_demo
        || settings_demo
        || controls_demo
        || lock_demo
        || widgets_demo
        || icons_demo
        || navigation_demo
        || apps_demo
        || folders_demo
        || glass_demo
        || materials_demo
        || graphics_demo
    {
        let dir = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if settings_demo {
            settings_preview::export(dir, &mut renderer, &mut pixels)?;
        } else if lock_demo {
            lock_preview::export(dir, &mut renderer, &mut pixels)?;
        } else if controls_demo {
            control_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if graphics_demo {
            graphics_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if materials_demo {
            materials_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if glass_demo {
            glass_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if folders_demo {
            folder_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if apps_demo {
            builtin_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if navigation_demo {
            navigation_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if icons_demo {
            app_icon_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else if keyboard_demo {
            keyboard_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        } else {
            widget_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        }
        return Ok(());
    }
    if demo {
        let dir = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        save_frame(&dir.join("ui-01-home.ppm"), &pixels)?;
        for command in ["unlock", "select gps", "allow foreground 120"] {
            execute(&mut shell, &mut ui, command, 1000);
        }
        ui.navigate(Screen::Privacy, 1000);
        renderer.render(&mut pixels, &mut ui, &shell, 4000);
        save_frame(&dir.join("ui-02-privacy.ppm"), &pixels)?;
        ui.activate(
            gen_ui::Action::InspectPermission(gen_desktop::catalog::AppId::Atlas, shell.selected()),
            4000,
        );
        fs::create_dir_all(dir.join("ui-motion"))?;
        for frame in 0..=16 {
            renderer.render(&mut pixels, &mut ui, &shell, 4000 + frame * 16);
            save_frame(&dir.join(format!("ui-motion/{frame:03}.ppm")), &pixels)?;
        }
        save_frame(&dir.join("ui-03-permission.ppm"), &pixels)?;
        ui.navigate(Screen::Activity, 5000);
        for command in [
            "try",
            "select camera",
            "try",
            "select micro",
            "allow once 60",
            "try",
        ] {
            execute(&mut shell, &mut ui, command, 5000);
        }
        renderer.render(&mut pixels, &mut ui, &shell, 8000);
        save_frame(&dir.join("ui-04-activity.ppm"), &pixels)?;
        ui.open(Modal::Preferences, 8000);
        renderer.render(&mut pixels, &mut ui, &shell, 8300);
        save_frame(&dir.join("ui-05-preferences.ppm"), &pixels)?;
        let started = Instant::now();
        for _ in 0..60 {
            renderer.render(&mut pixels, &mut ui, &shell, 8300);
        }
        println!(
            "Host render: {:.2} ms/frame; {:?}; cache: {} bytes",
            started.elapsed().as_secs_f64() * 1000.0 / 60.0,
            renderer.stats(),
            gen_ui::CACHE_PIXELS * 4
        );
        ui.navigate(Screen::Home, 9000);
        let search = ui.launcher_layout(9300).search;
        tap(&mut ui, &shell, search, 9300);
        assert!(ui.search_active());
        renderer.render(&mut pixels, &mut ui, &shell, 9600);
        save_frame(&dir.join("ui-06-search-empty.ppm"), &pixels)?;
        for command in [
            "app notes",
            "select files-write",
            "allow always 600",
            "note Vos donnees restent sur votre appareil.",
        ] {
            execute(&mut shell, &mut ui, command, 11000);
        }
        shell
            .widget_share(gen_desktop::data::Field::NotePreview, true, 11)
            .unwrap();
        ui.activate(
            gen_ui::Action::AddWidget(gen_desktop::data::Field::NotePreview),
            11000,
        );
        for (screen, name) in [
            (Screen::Widgets, "07-widgets"),
            (Screen::Applications, "08-apps"),
            (Screen::Settings, "10-settings"),
        ] {
            ui.navigate(screen, 12000);
            renderer.render(&mut pixels, &mut ui, &shell, 15000);
            save_frame(&dir.join(format!("ui-{name}.ppm")), &pixels)?;
        }
        for (modal, name) in [
            (Some(Modal::Controls), "09-controls"),
            (None, "11-search"),
            (Some(Modal::Account), "12-account"),
            (Some(Modal::DataSharing), "13-data"),
            (Some(Modal::WidgetEditor(Some(3))), "14-widget-editor"),
        ] {
            if let Some(modal) = modal {
                ui.open(modal, 16000);
            } else {
                ui.open_search(16000);
                for c in "notes".chars() {
                    ui.activate(gen_ui::Action::Character(c), 16000);
                }
            }
            renderer.render(&mut pixels, &mut ui, &shell, 16300);
            save_frame(&dir.join(format!("ui-{name}.ppm")), &pixels)?;
        }
        control_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        experience_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        keyboard_preview::export(dir, &mut renderer, &mut pixels, ui.status())?;
        return Ok(());
    }
    println!(
        "GEN OS host preview / {} / type help or ui privacy",
        output.display()
    );
    let started = Instant::now();
    let mut input: Box<dyn Read> = if let Some(path) = script {
        Box::new(File::open(path)?)
    } else {
        Box::new(io::stdin())
    };
    let mut line = LineBuffer::new();
    let mut buffer = [0; 256];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        for byte in &buffer[..count] {
            match line.feed(*byte) {
                LineEvent::Ready(command) => {
                    let now = started.elapsed().as_millis() as u64;
                    execute(&mut shell, &mut ui, command, now);
                    renderer.render(&mut pixels, &mut ui, &shell, now + 250);
                    save_frame(&output, &pixels)?;
                }
                LineEvent::Rejected => eprintln!("ERROR: entire input line rejected"),
                LineEvent::Pending => {}
            }
        }
    }
    if let LineEvent::Ready(command) = line.feed(b'\n') {
        let now = started.elapsed().as_millis() as u64;
        execute(&mut shell, &mut ui, command, now);
        renderer.render(&mut pixels, &mut ui, &shell, now + 250);
        save_frame(&output, &pixels)?;
    }
    Ok(())
}
