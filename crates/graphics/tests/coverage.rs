use gen_graphics::{Command, Draw, ImageId, Painter, Rect, SceneFrame, coverage::SurfaceRecorder};

fn shape(bounds: Rect, clip: Rect, alpha: u8) -> Command {
    Command::Draw(Draw {
        bounds,
        clip,
        alpha,
        ..Draw::default()
    })
}

#[test]
fn coverage_preserves_commands_and_only_tracks_visible_fragments() {
    let viewport = Rect::new(0, 0, 480, 1068);
    let commands = [
        shape(Rect::new(-20, 80, 200, 80), Rect::new(30, 100, 80, 30), 1),
        shape(Rect::new(300, 200, 40, 60), viewport, 255),
        shape(viewport, viewport, 0),
        shape(Rect::new(500, 0, 20, 80), viewport, 255),
    ];
    let mut arena = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    assert_eq!(recorder.bounds(), None);
    for c in commands {
        recorder.push(c);
    }
    assert_eq!(recorder.bounds(), Some(Rect::new(29, 99, 312, 162)));
    assert_eq!(frame.commands().unwrap(), &commands);
}

#[test]
fn filtering_guard_is_clamped_and_extreme_geometry_never_wraps() {
    let viewport = Rect::new(0, 0, 480, 1068);
    let mut arena = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    recorder.push(shape(Rect::new(i32::MIN, 0, i32::MAX, 1068), viewport, 255));
    assert_eq!(recorder.bounds(), None);
    recorder.push(shape(
        Rect::new(450, 1000, i32::MAX, i32::MAX),
        viewport,
        255,
    ));
    assert_eq!(recorder.bounds(), Some(Rect::new(449, 999, 31, 69)));
    recorder.push(shape(Rect::new(0, 0, 1, 1), viewport, 255));
    assert_eq!(recorder.bounds(), Some(viewport));
}

#[test]
fn unknown_pass_operations_conservatively_cover_the_whole_surface() {
    let viewport = Rect::new(0, 0, 480, 1068);
    let mut arena = [Command::EMPTY; 1];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    recorder.push(Command::Begin {
        target: ImageId::SCENE,
        clear: 0,
    });
    assert_eq!(recorder.bounds(), Some(viewport));
}

#[test]
fn recorder_cannot_hide_an_underlying_frame_overflow() {
    let viewport = Rect::new(0, 0, 480, 1068);
    let mut arena = [Command::EMPTY; 1];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    for _ in 0..2 {
        recorder.push(shape(viewport, viewport, 255));
    }
    assert_eq!(frame.commands(), Err(gen_graphics::GraphicsError::Capacity));
}

#[test]
fn sparse_regions_cover_filtering_support_once_and_skip_empty_space() {
    // Non-divisible dimensions exercise the last partial cells in both axes.
    let viewport = Rect::new(0, 0, 83, 167);
    let shapes = [Rect::new(6, 7, 19, 18), Rect::new(48, 108, 31, 51)];
    let mut arena = [Command::EMPTY; 2];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    for rect in shapes {
        recorder.push(shape(rect, viewport, 170));
    }
    let coverage = recorder.coverage();
    let regions: Vec<_> = coverage.regions().collect();
    assert!(regions.len() <= 64);
    let area: i32 = regions.iter().map(|r| r.w * r.h).sum();
    let bounds = coverage.bounds().unwrap();
    assert!(area < bounds.w * bounds.h / 2);
    for y in 0..viewport.h {
        for x in 0..viewport.w {
            let hits = regions.iter().filter(|r| r.contains(x, y)).count();
            assert!(hits <= 1, "double blend at {x},{y}");
            if shapes
                .iter()
                .any(|r| Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2).contains(x, y))
            {
                assert_eq!(hits, 1, "missing filtered content at {x},{y}");
            }
        }
    }
}

#[test]
fn full_and_degenerate_surfaces_have_bounded_region_iteration() {
    for viewport in [
        Rect::new(0, 0, 1, 1),
        Rect::new(-8, -4, 73, 169),
        Rect::new(0, 0, 480, 1068),
    ] {
        let mut arena = [Command::EMPTY; 1];
        let mut frame = SceneFrame::new(&mut arena, 1);
        let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
        assert_eq!(recorder.coverage().regions().count(), 0);
        recorder.push(shape(viewport, viewport, 255));
        assert_eq!(
            recorder.coverage().regions().collect::<Vec<_>>(),
            vec![viewport]
        );
    }
    for viewport in [Rect::new(0, 0, 0, 0), Rect::new(3, 5, -1, 7)] {
        let mut arena = [Command::EMPTY; 1];
        let mut frame = SceneFrame::new(&mut arena, 1);
        let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
        recorder.push(shape(viewport, viewport, 255));
        assert_eq!(recorder.coverage().regions().count(), 0);
    }
}

#[test]
fn checkerboard_and_extreme_viewports_cannot_overflow_region_storage_or_origins() {
    let viewport = Rect::new(0, 0, 80, 160);
    let mut arena = [Command::EMPTY; 64];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    for y in 0..16 {
        for x in 0..8 {
            if (x + y) % 2 == 0 {
                recorder.push(shape(Rect::new(x * 10 + 4, y * 10 + 4, 1, 1), viewport, 1));
            }
        }
    }
    let coverage = recorder.coverage();
    assert_eq!(coverage.regions().count(), 64);
    for y in 0..16 {
        for x in 0..8 {
            let hits = coverage
                .regions()
                .filter(|r| r.contains(x * 10 + 4, y * 10 + 4))
                .count();
            assert_eq!(hits, usize::from((x + y) % 2 == 0));
        }
    }
    let viewport = Rect::new(i32::MAX - 4, i32::MAX - 8, 100, 150);
    let mut arena = [Command::EMPTY; 1];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let mut recorder = SurfaceRecorder::new(&mut frame, viewport);
    recorder.push(shape(viewport, viewport, 255));
    assert_eq!(
        recorder.coverage().regions().collect::<Vec<_>>(),
        vec![viewport]
    );
}
