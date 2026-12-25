//! Synthetic presentation only: no request, credential, approval or network I/O.
use gen_app_contract::{
    AppId, Text,
    project_review::{Review, Transport},
};
use gen_desktop::Handedness;
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, PIXELS, Renderer, UiState};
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
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "artifacts/project-review-ui".into());
    let path = Path::new(&path);
    std::fs::create_dir_all(path).unwrap();
    for (hand, tls, long, name) in [
        (Handedness::Right, true, false, "review-http-right"),
        (Handedness::Left, false, false, "review-modbus-left"),
        (Handedness::Right, true, true, "review-long-host"),
    ] {
        let mut shell = Shell::new();
        shell.execute("unlock", 0, &mut String::new()).unwrap();
        let mut ui = Box::new(UiState::new());
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        ui.activate(Action::Handedness(hand), 0);
        ui.activate(Action::Launch(AppId::Notes), 0);
        let host = if long {
            format!(
                "{}.{}.{}.{}",
                "a".repeat(63),
                "b".repeat(63),
                "c".repeat(63),
                "d".repeat(61)
            )
        } else {
            "api.example.invalid".into()
        };
        assert!(ui.show_project_review(
            Review {
                token: 1,
                epoch: 1,
                app: AppId::Notes,
                project_revision: 7,
                request_id: 12,
                host: Text::new(&host).unwrap(),
                port: if tls { 443 } else { 502 },
                transport: if tls {
                    Transport::Http
                } else {
                    Transport::ModbusTcp
                },
                tls,
                operation: Text::literal("Publier la mesure de ce projet"),
                input_summary: Text::literal("Une valeur numérique · 8 octets")
            },
            1000
        ));
        save(&path.join(format!("{name}.png")), &shell, &mut ui, 1200);
    }
    for (phase, name) in [
        (
            gen_system::assistant::intent::Phase::Input,
            "assistant-input",
        ),
        (
            gen_system::assistant::intent::Phase::Working,
            "assistant-progress",
        ),
        (
            gen_system::assistant::intent::Phase::Review,
            "assistant-review",
        ),
    ] {
        use gen_system::assistant::intent as m;
        let mut shell = Shell::new();
        shell.execute("unlock", 0, &mut String::new()).unwrap();
        let mut ui = Box::new(UiState::new());
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        let Some(gen_ui::Effect::AssistantIntent(request)) = ui.activate(
            Action::AssistantIntent(gen_ui::AssistantIntentControl::Open(m::Source::Home)),
            1,
        ) else {
            panic!("intent")
        };
        let mut p = m::Projection::unavailable(request);
        p.available = true;
        p.phase = phase;
        if phase != m::Phase::Input {
            p.run = 7;
            p.task_count = 3;
            p.completed = 2;
            for (i, label) in [
                "Vérifier le contexte courant",
                "Lire la structure du projet",
                "Appliquer la modification",
            ]
            .into_iter()
            .enumerate()
            {
                p.rows[i] = Some(m::Row {
                    step: i as u64 + 1,
                    tool: m::Tool::StudioInspect,
                    label: m::Text::new(label).unwrap(),
                    receipt: (i < 2).then_some(m::Receipt::Read),
                });
            }
        }
        if phase == m::Phase::Review {
            p.answer=m::Text::new("studio.patch · projet courant · révision 12\nComposant : bouton de validation\nPosition : x 24, y 160\nDimensions : 240 × 48\nAucune donnée externe ne sera transmise.").unwrap();
            p.review = Some(m::Review {
                run: 7,
                step: 3,
                tool: m::Tool::StudioPatch,
                label: m::Text::new("Modifier la position du bouton").unwrap(),
                complete: true,
            });
        }
        assert!(ui.apply_assistant_intent(p));
        save(&path.join(format!("{name}.png")), &shell, &mut ui, 1200);
    }
}
