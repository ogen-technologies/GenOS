use super::*;
use alloc::vec;

#[test]
fn forced_retirement_erases_cpu_private_caches_without_a_shell_or_redraw() {
    let mut memory = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let public_wallpaper = renderer.wallpaper.to_vec();
    let public_frost = renderer.frost.to_vec();
    for buffer in [
        &mut *renderer.modal,
        &mut *renderer.small,
        &mut *renderer.scratch,
        &mut *renderer.task_pixels,
    ] {
        buffer.fill(0x005acafe);
    }
    renderer.menu_source = true;
    renderer.lock_surface = false;
    renderer.retire_private_pixels();
    for buffer in [
        &*renderer.modal,
        &*renderer.small,
        &*renderer.scratch,
        &*renderer.task_pixels,
    ] {
        assert!(buffer.iter().all(|pixel| *pixel == 0));
    }
    assert_eq!(renderer.wallpaper, public_wallpaper);
    assert_eq!(renderer.frost, public_frost);
    assert!(renderer.last_frame.is_none());
    assert!(matches!(renderer.source, CachedSource::Empty));
    assert!(renderer.lock_surface);
    assert!(!renderer.menu_source);
    renderer.retire_private_pixels();
    assert!(renderer.modal.iter().all(|pixel| *pixel == 0));
}

#[test]
fn emergency_gpu_cover_retires_private_layers_before_output_without_sampling() {
    use gen_graphics::{Command, GraphicsError, ImageId, SceneFrame};
    let mut commands = [Command::EMPTY; 32];
    let mut frame = SceneFrame::new(&mut commands, 42);
    gpu_scene::record_security_cover(&mut frame);
    let recorded = frame.commands().unwrap();
    let output = recorded.len() - 1;
    assert_eq!(
        recorded[output],
        Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0
        }
    );
    let mut required = vec![ImageId::SCENE, ImageId::MODAL, ImageId::BLUR_SCRATCH];
    required.extend((0..task_surfaces::SLOTS).map(task_surfaces::image));
    assert_eq!(output, required.len());
    for (command, target) in recorded[..output].iter().zip(required) {
        assert_eq!(*command, Command::Begin { target, clear: 0 });
    }
    // Exhaustion cannot yield a valid partial cover omitting an erasure.
    let mut short = [Command::EMPTY; 3];
    let mut incomplete = SceneFrame::new(&mut short, 42);
    gpu_scene::record_security_cover(&mut incomplete);
    assert_eq!(incomplete.commands(), Err(GraphicsError::Capacity));
}
