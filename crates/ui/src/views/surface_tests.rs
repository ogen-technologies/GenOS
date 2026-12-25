//! Opaque page canvases must not leak the launcher through cards or transitions.
use super::*;
use alloc::vec;
use gen_system::graphics::Mode;

#[test]
fn system_pages_are_independent_of_wallpaper_in_every_profile() {
    let shell = Shell::new();
    let sources = [vec![MINT; crate::PIXELS], vec![LAVENDER; crate::PIXELS]];
    let mut first = vec![0; crate::PIXELS];
    let mut second = vec![0; crate::PIXELS];
    for mode in Mode::ALL {
        for contrast in [false, true] {
            let mut ui = UiState::new();
            ui.high_contrast = contrast;
            ui.sync_applications(&shell);
            for screen in [
                Screen::Settings,
                Screen::DeviceSettings,
                Screen::DeviceInfo,
                Screen::Privacy,
                Screen::Activity,
            ] {
                first.fill(MINT);
                second.fill(LAVENDER);
                for (pixels, source) in [(&mut first, &sources[0]), (&mut second, &sources[1])] {
                    let mut c = Canvas::new(pixels, crate::WIDTH, crate::HEIGHT)
                        .unwrap()
                        .with_graphics_mode(mode);
                    page(
                        &mut c,
                        screen,
                        &ui,
                        &shell,
                        1000,
                        crate::Backdrop::Pixels(source),
                    );
                }
                assert_eq!(
                    first, second,
                    "{screen:?}/{mode:?}, contrast={contrast}: inherited wallpaper or previous pixels"
                );
                assert_ne!(first[0], 0, "the header shares the page canvas");
            }
        }
    }
}
