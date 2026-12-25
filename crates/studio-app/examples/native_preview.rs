//! Renders through the actual OGEN CPU compositor, using a disposable Shell.
//! Only this host diagnostic writes an image; Studio itself has no filesystem.
use gen_app_contract::{
    AppId, Text,
    scene::{AppScene, segmented::SceneSet},
    tasks::TaskIntent,
};
use gen_studio::*;
use gen_studio_app::{Editor, Hand, Intent, Panel, radial::Level};
use gen_ui::{Action, CACHE_PIXELS, Effect, HEIGHT, PIXELS, Renderer, UiState, WIDTH};
use std::{
    fs::File,
    io::{BufWriter, Write},
};
fn main() {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().expect("output.ppm");
    let mode = arguments.next().unwrap_or_else(|| "canvas".into());
    let mut shell = gen_shell::Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    shell.trusted_applications_mut().admit_studio(0).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    if WIDTH > HEIGHT {
        ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    }
    let Some(Effect::Task(TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Studio), 0)
    else {
        panic!("Studio task")
    };
    let mut pixels = vec![0; PIXELS];
    let mut memory = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    // The real host first admits a payload-free loading scene, then delivers
    // exact client metrics. Canvas is never admitted with an invented size.
    let loading = AppScene {
        title: Text::literal("Studio"),
        chrome: gen_app_contract::scene::ViewChrome {
            can_go_back: true,
            ..Default::default()
        },
        ..AppScene::default()
    };
    assert!(ui.complete_application(AppId::Studio, request, loading, 1));
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    if mode == "wide" && WIDTH > HEIGHT {
        let window = ui.desktop_window(AppId::Studio).unwrap();
        let maximize = ui.desktop_window_controls(window)[1];
        let (x, y) = (maximize.x + maximize.w / 2, maximize.y + maximize.h / 2);
        ui.pointer(x, y, gen_ui::Phase::Down, &shell, 1100);
        ui.pointer(x, y, gen_ui::Phase::Up, &shell, 1120);
        renderer.render(&mut pixels, &mut ui, &shell, 1700);
    }
    let mut editor = Editor::new(
        Workspace::new(Project::new([15; 32], "org.preview.studio", "Station météo").unwrap())
            .unwrap(),
    )
    .unwrap();
    editor.set_segmented(true).unwrap();
    editor.intent(Intent::ToggleEdit).unwrap();
    editor.intent(Intent::Add(Component::Text)).unwrap();
    editor.intent(Intent::Add(Component::Button)).unwrap();
    // A window receives the exact host geometry, never physical screen pixels.
    if let Some(request) = ui.take_viewport_request() {
        editor
            .configure(request.viewport, Hand::Right, true, 1)
            .unwrap();
    } else if WIDTH > HEIGHT {
        panic!("exact desktop viewport after loading");
    }
    match mode.as_str() {
        "tree" => {
            editor.intent(Intent::Panel(Panel::Tree)).unwrap();
        }
        "data" => {
            editor.intent(Intent::Panel(Panel::Data)).unwrap();
            editor
                .intent(Intent::Data(gen_studio_app::data::Intent::Section(
                    gen_studio_app::data::Section::Connections,
                )))
                .unwrap();
            editor
                .intent(Intent::Data(gen_studio_app::data::Intent::New))
                .unwrap();
            editor
                .intent(Intent::Data(gen_studio_app::data::Intent::Set(
                    gen_studio_app::data::Field::Host,
                    Text::literal("api.example.test"),
                )))
                .unwrap();
        }
        "radial" => {
            editor.intent(Intent::Menu(Level::Root)).unwrap();
        }
        _ => {}
    }
    let mut first = AppScene::default();
    let begin = editor.publication(&mut first).unwrap();
    let set = SceneSet::from_segments(
        begin.generation,
        (0..begin.segments).map(|index| {
            let mut scene = AppScene::default();
            editor.compose_segment(index, &mut scene).unwrap();
            scene
        }),
    )
    .unwrap();
    assert!(ui.complete_application_set(AppId::Studio, request, set, None, 1));
    renderer.render(&mut pixels, &mut ui, &shell, 2000);
    let mut output = BufWriter::new(File::create(path).unwrap());
    write!(output, "P6\n{WIDTH} {HEIGHT}\n255\n").unwrap();
    for pixel in pixels {
        output
            .write_all(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8])
            .unwrap();
    }
    output.flush().unwrap();
}
