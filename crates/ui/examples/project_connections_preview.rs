//! Synthetic signed-package metadata preview. No device or private vault I/O.
use gen_app_contract::{
    AppError, AppId, AppManifest, ExecutableTarget, PROJECT_ABI_VERSION, Permissions, Text,
    project_connections as model, project_credentials::Kind, project_review::Transport,
};
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, Modal, PIXELS, ProjectConnectionControl as Control, Renderer,
    UiState,
};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
const APP: AppId = AppId([0x73; 32]);
fn save(path: &Path, shell: &Shell, ui: &mut UiState, now: u64) {
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    Renderer::new(&mut cache)
        .unwrap()
        .render(&mut pixels, ui, shell, now);
    let mut bytes = Vec::with_capacity(PIXELS * 3);
    for p in pixels {
        bytes.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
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
fn fixture(hand: gen_desktop::Handedness) -> (Shell, Box<UiState>, model::Request) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    shell
        .trusted_applications_mut()
        .activate_verified(
            APP,
            [7; 32],
            AppManifest {
                target: Some(ExecutableTarget::LEGACY),
                bundle: Text::literal("org.ogen.maison"),
                name: Text::literal("Maison connectée"),
                description: Text::literal("Synthetic UI fixture"),
                version: 1,
                abi: PROJECT_ABI_VERSION,
                data_schema: 1,
                icon_color: 0x82c8af,
                permissions: Permissions::NONE,
                fields: [None; gen_app_contract::FIELD_CAPACITY],
                integration: None,
            },
            [0x42; 32],
            1,
        )
        .unwrap();
    let mut ui = Box::new(UiState::new());
    ui.set_secure_storage(true);
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::Handedness(hand), 0);
    let Some(Effect::ProjectConnections(request)) =
        ui.activate(Action::ProjectConnections(Control::Open(APP)), 1000)
    else {
        panic!("connection list")
    };
    (shell, ui, request)
}
fn main() {
    let output = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "artifacts/studio-connectors/installed-ui".into());
    let output = Path::new(&output);
    std::fs::create_dir_all(output).unwrap();
    for (hand, label) in [
        (gen_desktop::Handedness::Right, "right"),
        (gen_desktop::Handedness::Left, "left"),
    ] {
        let (shell, mut ui, request) = fixture(hand);
        save(
            &output.join(format!("loading-{label}.png")),
            &shell,
            &mut ui,
            1400,
        );
        let mut page = model::Projection {
            request,
            service_epoch: 71,
            version: 1,
            page_count: 1,
            items: [None; model::PAGE],
            error: None,
        };
        for (i, (name, host, requires_credential, tls, credential)) in [
            (
                "Automatisation",
                "api.maison.example",
                true,
                true,
                Some(Kind::Bearer),
            ),
            ("Station météo", "weather.maison.example", false, true, None),
            ("Compteur local", "10.0.2.2", true, false, None),
        ]
        .into_iter()
        .enumerate()
        {
            page.items[i] = Some(model::Entry {
                connection: i as u32 + 1,
                name: Text::new(name).unwrap(),
                host: Text::new(host).unwrap(),
                port: 443,
                transport: Transport::Http,
                tls,
                requires_credential,
                credential,
            });
        }
        assert!(ui.apply_project_connections(page));
        save(
            &output.join(format!("connections-{label}.png")),
            &shell,
            &mut ui,
            1500,
        );
        ui.close(1800);
        save(
            &output.join(format!("application-{label}.png")),
            &shell,
            &mut ui,
            2000,
        );
        ui.activate(Action::Open(Modal::ConfirmUninstall(APP)), 2100);
        save(
            &output.join(format!("remove-{label}.png")),
            &shell,
            &mut ui,
            2400,
        );
        let (shell, mut ui, request) = fixture(hand);
        assert!(ui.apply_project_connections(model::Projection::failure(request, AppError::Busy)));
        save(
            &output.join(format!("unavailable-{label}.png")),
            &shell,
            &mut ui,
            1400,
        );
        let (shell, mut ui, request) = fixture(hand);
        assert!(ui.apply_project_connections(model::Projection {
            request,
            service_epoch: 71,
            version: 1,
            page_count: 1,
            items: [None; model::PAGE],
            error: None
        }));
        save(
            &output.join(format!("empty-{label}.png")),
            &shell,
            &mut ui,
            1400,
        );
    }
}
