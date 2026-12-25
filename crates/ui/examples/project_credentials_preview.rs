//! Synthetic protected-prompt preview. Only public metadata and dummy input.
use gen_app_contract::{
    AppId, AppInstanceId, Subject, Text,
    project_credentials::{Kind, Request, Scope},
    project_review::Transport,
};
use gen_desktop::Handedness;
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, PIXELS, ProjectCredentialControl as Control, Renderer, UiState,
};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn save(path: &Path, shell: &Shell, ui: &mut UiState, now: u64) {
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    Renderer::new(&mut cache)
        .unwrap()
        .render(&mut pixels, ui, shell, now);
    let mut bytes = Vec::with_capacity(PIXELS * 3);
    for pixel in pixels {
        bytes.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
    }
    let mut child = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
        ])
        .arg(format!("{}x{}", gen_ui::WIDTH, gen_ui::HEIGHT))
        .args(["-i", "pipe:0", "-frames:v", "1", "-update", "1"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    assert!(child.wait().unwrap().success());
}
fn main() {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "artifacts/studio-connectors/credentials-ui".into());
    let output = Path::new(&output);
    std::fs::create_dir_all(output).unwrap();
    for (hand, kind, existing, name) in [
        (Handedness::Right, Kind::Basic, 0, "basic-right"),
        (Handedness::Left, Kind::Bearer, 0, "bearer-left"),
        (Handedness::Right, Kind::Bearer, 18, "replace-review"),
        (Handedness::Right, Kind::Basic, 0, "long-host"),
    ] {
        let mut shell = Shell::new();
        shell.execute("unlock", 0, &mut String::new()).unwrap();
        let mut ui = Box::new(UiState::new());
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.activate(Action::Launch(AppId::Notes), 0);
        ui.show_project_credentials(
            Request {
                token: 1,
                scope: Scope {
                    application: AppId::Notes,
                    instance: AppInstanceId {
                        subject: Subject::Notes,
                        generation: 1,
                    },
                    epoch: 2,
                    project: [0x34; 32],
                    revision: 4,
                    connection: 9,
                    slot: 7,
                },
                kind,
                host: if name == "long-host" {
                    Text::new(&format!(
                        "{}.{}.{}.{}",
                        "a".repeat(63),
                        "b".repeat(63),
                        "c".repeat(63),
                        "d".repeat(61)
                    ))
                    .unwrap()
                } else {
                    Text::literal("api.example.invalid")
                },
                port: 443,
                transport: Transport::Http,
                stored_revision: existing,
            },
            1000,
        );
        save(&output.join(format!("{name}.png")), &shell, &mut ui, 1200);
        if existing != 0 {
            for c in "dummy-fixture-token".chars() {
                ui.key(gen_hal::KeyCode::Character(c), 1201);
            }
            ui.activate(Action::ProjectCredential(Control::Submit), 1202);
            save(&output.join("replace-confirm.png"), &shell, &mut ui, 1400);
        }
    }
}
