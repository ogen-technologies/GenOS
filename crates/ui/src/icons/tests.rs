//! The edited SVG, compiled resource and shipped CPU/GPU pixels must agree.
//! Host-only compilation never adds an importer or scratch space to the UI.
extern crate std;
use super::*;
use alloc::{format, vec};
use gen_vector::{
    compiler, encode,
    raster::{self, Options, Scratch},
};
use std::{fs, path::PathBuf};

const APPS: [(Icon, &str); 7] = [
    (Icon::Settings, "settings"),
    (Icon::Compass, "compass"),
    (Icon::Camera, "camera"),
    (Icon::Note, "note"),
    (Icon::Call, "call"),
    (Icon::People, "people"),
    (Icon::Message, "message"),
];

#[test]
fn pc_search_keeps_one_loupe_at_the_same_pose_during_opening_and_closing() {
    if !crate::layout::desktop::ENABLED {
        return;
    }
    let mut shell = gen_shell::Shell::new();
    shell
        .execute("unlock", 0, &mut alloc::string::String::new())
        .unwrap();
    let mut ui = crate::UiState::new();
    ui.sync_applications(&shell);
    ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut renderer = crate::gpu_scene::SceneRenderer::default();
    for controls in [false, true] {
        if controls {
            ui = crate::UiState::new();
            ui.sync_applications(&shell);
            ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
            renderer = crate::gpu_scene::SceneRenderer::default();
            ui.open(crate::Modal::Controls, 0);
        }
        ui.open_search(1000);
        for now in [1000, 1016, 1048, 1080, 1300, 1400, 1448, 1800] {
            if now == 1400 {
                ui.activate(crate::Action::CloseSearch, now);
            }
            let expected = ui.desktop_header_search(now).icon;
            let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
            renderer.render(&mut frame, &mut ui, &shell, now, 1);
            let mut icons = frame
                .commands()
                .unwrap()
                .iter()
                .filter_map(|command| match command {
                    gen_graphics::Command::Draw(draw)
                        if draw.primitive == gen_graphics::Primitive::Glyph
                            && draw.parameters[0]
                                == (masks::GLYPH_BASE + Icon::Search as usize) as i32 =>
                    {
                        Some(draw)
                    }
                    _ => None,
                });
            assert_eq!(
                icons
                    .next()
                    .expect("the search identity stays visible")
                    .bounds,
                expected
            );
            assert!(icons.next().is_none(), "no overlapping old loupe at {now}");
        }
    }
}

#[test]
fn pc_controls_paints_each_migrating_header_icon_once_at_its_shared_position() {
    if !crate::layout::desktop::ENABLED {
        return;
    }
    let mut shell = gen_shell::Shell::new();
    shell
        .execute("unlock", 0, &mut alloc::string::String::new())
        .unwrap();
    let mut ui = crate::UiState::new();
    ui.sync_applications(&shell);
    ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    ui.open(crate::Modal::Controls, 1000);
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut renderer = crate::gpu_scene::SceneRenderer::default();
    for now in [1000, 1016, 1048, 1080, 1300] {
        let l = ui.controls_layout(now);
        let r = ui.control_rect(gen_desktop::catalog::Control::Wifi, now);
        let size = crate::launcher_space::mix(20, 28, l.progress);
        let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 1);
        let mut wifi = frame
            .commands()
            .unwrap()
            .iter()
            .filter_map(|command| match command {
                gen_graphics::Command::Draw(draw)
                    if draw.primitive == gen_graphics::Primitive::Glyph
                        && draw.parameters[0]
                            == (masks::GLYPH_BASE + Icon::Wifi as usize) as i32 =>
                {
                    Some(draw)
                }
                _ => None,
            });
        let icon = wifi.next().expect("one retained Wi-Fi identity");
        assert_eq!(
            icon.bounds,
            crate::Rect::new(r.x + (r.w - size) / 2, r.y + (r.h - size) / 2, size, size)
        );
        assert!(
            wifi.next().is_none(),
            "the former header slot must be empty at {now}"
        );
    }
}

#[test]
fn application_svgs_match_the_shipped_resources_and_cpu_masks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icons/system");
    let order = fs::read_to_string(root.join("order.txt")).unwrap();
    let mut scratch = Scratch::default();
    let mut pixels = vec![0; 56 * 56];
    for (icon, name) in APPS {
        assert_eq!(order.lines().nth(icon as usize), Some(name));
        let document =
            compiler::compile(&fs::read_to_string(root.join(format!("{name}.svg"))).unwrap())
                .unwrap();
        assert_eq!(
            encode(&document).unwrap(),
            fs::read(root.join(format!("{name}.ogv"))).unwrap(),
            "stale compiled {name}"
        );
        for (index, &size) in masks::SIZES.iter().enumerate() {
            let output = &mut pixels[..size * size];
            raster::render(
                &document,
                size,
                size,
                output,
                &mut scratch,
                Options::default(),
            )
            .unwrap();
            let start = masks::OFFSETS[icon as usize][index];
            assert!(
                output
                    .iter()
                    .map(|pixel| *pixel as u8)
                    .eq(ALPHA[start..start + size * size].iter().copied()),
                "stale CPU mask {name}/{size}"
            );
            assert!(
                output.iter().any(|pixel| *pixel as u8 > 128),
                "illegible {name}/{size}"
            );
        }
    }
}

#[test]
fn application_svgs_match_every_gpu_atlas_density_without_new_texture_capacity() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icons/system");
    let mut scratch = Scratch::default();
    let mut pixels = vec![0; 280 * 280];
    for (density, expected_extent) in [(1, (2048, 388)), (3, (2048, 2344)), (5, (2048, 5952))] {
        let atlas = crate::gpu_assets::FontAtlas::for_width(480 * density, 480);
        assert_eq!((atlas.width, atlas.height), expected_extent);
        let mut decoded = vec![0; atlas.width as usize * atlas.height as usize];
        gen_graphics::alpha::Runs::new(atlas.pixels, decoded.len())
            .unwrap()
            .fill(&mut decoded)
            .unwrap();
        let size = 56 * density;
        for (icon, name) in APPS {
            let document =
                compiler::compile(&fs::read_to_string(root.join(format!("{name}.svg"))).unwrap())
                    .unwrap();
            let output = &mut pixels[..size * size];
            raster::render(
                &document,
                size,
                size,
                output,
                &mut scratch,
                Options::default(),
            )
            .unwrap();
            let r = atlas.glyph(masks::GLYPH_BASE + icon as usize).unwrap();
            assert_eq!((r.w as usize, r.h as usize), (size, size));
            for (y, row) in output.chunks_exact(size).enumerate() {
                let at = (r.y as usize + y) * atlas.width as usize + r.x as usize;
                assert!(
                    row.iter()
                        .map(|pixel| *pixel as u8)
                        .eq(decoded[at..at + size].iter().copied()),
                    "stale GPU mask {name}/{density}x row {y}"
                );
            }
        }
    }
}
