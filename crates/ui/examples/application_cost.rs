//! Interactive host workload; identical executable inputs for before/after runs.
use gen_app_contract::{
    AppId, Text,
    scene::{AppScene, Node, NodeKind},
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{
    Action, CACHE_PIXELS, FrameDamage, PIXELS, Renderer, UiState, gpu_scene::SceneRenderer,
};
use std::{fs, time::Instant};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("application_cost OUTPUT.json");
    let mut report = String::from("{\"hardware_measured\":false,\"samples\":[");
    let mut first = true;
    for mode in Mode::ALL {
        for workload in ["identical", "typing", "progress"] {
            let shell = Shell::new();
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.activate(Action::Launch(AppId::Notes), 1);
            let mut scene = AppScene::default();
            for i in 0..12 {
                scene.nodes[i] = Some(Node {
                    id: i as u16 + 1,
                    kind: NodeKind::Text,
                    x: 24,
                    y: i as u16 * 44,
                    width: 432,
                    height: 40,
                    text: Text::new("Texte UTF-8 : été, façade, 東京 et symboles").unwrap(),
                    value: 2,
                });
            }
            if workload == "progress" {
                let n = scene.nodes[5].as_mut().unwrap();
                n.kind = NodeKind::Progress;
                n.value = 500;
            }
            ui.show_application(AppId::Notes, scene, 1);
            let mut memory = vec![0; CACHE_PIXELS];
            let mut pixels = vec![0; PIXELS];
            let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
            let mut cpu = Renderer::new(&mut memory).unwrap();
            let mut gpu = SceneRenderer::default();
            cpu.render(&mut pixels, &mut ui, &shell, 2000);
            gpu.render(
                &mut SceneFrame::new(&mut commands, 1),
                &mut ui,
                &shell,
                2000,
                4,
            );
            SceneRenderer::submitted(&mut ui, 2000);
            let mut times = Vec::new();
            let mut gpu_times = Vec::new();
            let mut counts = 0usize;
            let mut damage = 0usize;
            let mut hashes = Vec::new();
            for i in 0..96 {
                let now = 2000 + i * 16;
                match workload {
                    "typing" => {
                        scene.nodes[5].as_mut().unwrap().text = Text::new(
                            &"Saisie rapide — texte mis à jour"
                                [..[0, 1, 3, 6, 14, 18, 24, 33][i as usize % 8]],
                        )
                        .unwrap()
                    }
                    "progress" => scene.nodes[5].as_mut().unwrap().value = (i * 9 % 1000) as u16,
                    _ => {}
                }
                let start = Instant::now();
                ui.show_application(AppId::Notes, scene, now);
                let rendered = cpu.render_frame(&mut pixels, &mut ui, &shell, now);
                times.push(start.elapsed().as_nanos());
                damage += match rendered {
                    Some(FrameDamage::Full) => PIXELS,
                    Some(FrameDamage::Region(r)) => (r.w * r.h) as usize,
                    Some(FrameDamage::Regions(r)) => {
                        r.regions().iter().map(|r| (r.w * r.h) as usize).sum()
                    }
                    None => 0,
                };
                let start = Instant::now();
                let mut frame = SceneFrame::new(&mut commands, 1);
                gpu.render(&mut frame, &mut ui, &shell, now, 4);
                gpu_times.push(start.elapsed().as_nanos());
                counts += frame.commands().unwrap().len();
                SceneRenderer::submitted(&mut ui, now);
                hashes.push(pixels.iter().fold(0xcbf29ce484222325u64, |h, p| {
                    (h ^ u64::from(*p)).wrapping_mul(0x100000001b3)
                }));
            }
            times.sort_unstable();
            gpu_times.sort_unstable();
            if !first {
                report.push(',');
            }
            first = false;
            report.push_str(&format!("{{\"mode\":\"{mode:?}\",\"workload\":\"{workload}\",\"cpu_mean_ns\":{},\"cpu_p95_ns\":{},\"cpu_p99_ns\":{},\"gpu_mean_ns\":{},\"gpu_p95_ns\":{},\"commands\":{counts},\"damage_pixels\":{damage},\"hashes\":{hashes:?}}}", times.iter().sum::<u128>() / 96, times[91], times[95], gpu_times.iter().sum::<u128>() / 96, gpu_times[91]));
        }
    }
    report.push_str("]}");
    fs::write(path, report).unwrap();
}
