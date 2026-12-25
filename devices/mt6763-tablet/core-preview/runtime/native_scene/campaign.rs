//! One bounded laboratory boot using the real UI recorder and compositor.
//! No user volume, identity, input transport or private data is opened here.
use super::Compositor;
use alloc::vec;
use gen_graphics::{
    Command, FrameToken, GraphicsBackend, GraphicsError as Error, ImageId, ImagePixels,
    ImageUpload, MAX_COMMANDS, SceneFrame, supervisor::Recovery,
};
use gen_ui::{Action, Modal, Screen, UiState, gpu_scene::SceneRenderer};
use ogen_device_lab_agent::scene::{Case, FRAMES};
#[cfg(feature = "lab-pixel-readback")]
mod pixels;

fn now() -> u64 {
    super::super::super::ticks()
}
fn pause(deadline: u64) -> Result<(), Error> {
    super::super::feed();
    let at = now();
    if at >= deadline {
        return Err(Error::Timeout);
    }
    // Cold diagnostic only. The OS renderer, IRQ and input paths never wait.
    while now().saturating_sub(at) < 650 {
        core::hint::spin_loop();
    }
    Ok(())
}
fn ready(gpu: &mut Compositor, deadline: u64) -> Result<(), Error> {
    loop {
        gpu.completed()?;
        if gpu.available()? {
            return Ok(());
        }
        pause(deadline)?;
    }
}
fn presented(gpu: &mut Compositor, token: FrameToken, deadline: u64) -> Result<(), Error> {
    loop {
        if let Some(done) = gpu.completed()? {
            return if done == token {
                Ok(())
            } else {
                Err(Error::Invalid)
            };
        }
        pause(deadline)?;
    }
}

struct Totals {
    frames: u64,
    revoked: u64,
    profile_mask: u64,
    maximum_us: u64,
    total_us: u64,
    encode_us: u64,
    index: u64,
}
fn scenes(
    gpu: &mut Compositor,
    light: &mut impl FnMut(bool) -> Result<(), Error>,
    totals: &mut Totals,
) -> Result<(), Error> {
    let start = super::super::super::START.load(core::sync::atomic::Ordering::Relaxed);
    let budget = if super::super::usb_diag::SHORT {
        12
    } else {
        32
    };
    let deadline = start + super::super::super::HZ * budget;
    super::super::trace::record(0x388, 1, now().saturating_sub(start) / 13);
    // Generation identifies the device; the queue's initial security epoch
    // is zero. Establish this campaign epoch through the shared owner first.
    gpu.invalidate(1)?;
    let font = const { gen_ui::gpu_assets::for_extent(super::super::display::EXTENT).0 };
    let (size, logo) = const { gen_ui::gpu_assets::for_extent(super::super::display::EXTENT).1 };
    let mut wallpaper = vec![0; gen_ui::PIXELS];
    gen_ui::gpu_assets::wallpaper(&mut wallpaper)?;
    for image in [
        ImageUpload {
            id: ImageId::WALLPAPER,
            width: gen_ui::WIDTH as u32,
            height: gen_ui::HEIGHT as u32,
            logical_width: gen_ui::WIDTH as u32,
            logical_height: gen_ui::HEIGHT as u32,
            pixels: ImagePixels::Xrgb(&wallpaper),
            glyphs: None,
        },
        ImageUpload {
            id: ImageId::FONT,
            width: font.width,
            height: font.height,
            logical_width: font.width,
            logical_height: font.height,
            pixels: ImagePixels::AlphaRuns(font.pixels),
            glyphs: Some(font.mapping()),
        },
        ImageUpload {
            id: ImageId::LOGO,
            width: size,
            height: size,
            logical_width: 28,
            logical_height: 28,
            pixels: ImagePixels::Rgba(logo),
            glyphs: None,
        },
    ] {
        gpu.upload(image)?;
    }
    drop(wallpaper);
    super::super::trace::record(0x388, 2, now().saturating_sub(start) / 13);
    ready(gpu, deadline)?;
    super::super::trace::record(0x388, 3, now().saturating_sub(start) / 13);
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    #[cfg(feature = "lab-pixel-readback")]
    pixels::run(
        gpu,
        &mut commands,
        deadline,
        &mut pixels::PublicUi {
            shell: &shell,
            ui: &mut ui,
            renderer: &mut renderer,
        },
    )?;
    let mut epoch = 1;
    for index in 0..FRAMES {
        totals.index = u64::from(index);
        let case = Case::new(index).ok_or(Error::Invalid)?;
        let mode = gen_system::graphics::Mode::decode(case.profile).ok_or(Error::Invalid)?;
        if case.new_profile() {
            ui = UiState::new();
            ui.session_opened(0);
            ui.activate(Action::GraphicsMode(mode), 0);
            renderer.invalidate();
            if index != 0 {
                light(false)?;
                epoch += 1;
                gpu.invalidate(epoch)?;
                ready(gpu, deadline)?;
            }
        }
        let began = now();
        if case.revoke() {
            // Submit real current content, begin its first pass, then revoke
            // while it is pending. It must never become a new-epoch frame.
            let mut frame = SceneFrame::new(&mut commands, epoch);
            renderer.render(&mut frame, &mut ui, &shell, case.at_ms, 4);
            let old = gpu.submit(&frame)?;
            for _ in 0..8 {
                if gpu.completed()?.is_some() {
                    return Err(Error::Invalid);
                }
            }
            light(false)?;
            epoch += 1;
            gpu.invalidate(epoch)?;
            renderer.invalidate();
            loop {
                if gpu.completed()? == Some(old) {
                    return Err(Error::Invalid);
                }
                if gpu.available()? {
                    break;
                }
                pause(deadline)?;
            }
            totals.revoked += 1;
        }
        if case.new_view() {
            match case.view {
                0 => ui.navigate(Screen::Home, case.at_ms),
                1 => ui.navigate(Screen::Widgets, case.at_ms),
                2 => ui.navigate(Screen::Applications, case.at_ms),
                3 => ui.open_search(case.at_ms),
                4 => ui.open(Modal::Controls, case.at_ms),
                5 => ui.open_overview(case.at_ms),
                6 => ui.open(Modal::Preferences, case.at_ms),
                7 => {
                    ui.system_button(gen_hal::SystemButton::Power, case.at_ms);
                }
                _ => return Err(Error::Invalid),
            }
        }
        ready(gpu, deadline)?;
        let mut frame = SceneFrame::new(&mut commands, epoch);
        renderer.render(&mut frame, &mut ui, &shell, case.at_ms, 4);
        frame.commands()?;
        let token = gpu.submit(&frame)?;
        totals.encode_us += gpu.submission_cost().encode_us;
        presented(gpu, token, deadline)?;
        SceneRenderer::submitted(&mut ui, case.at_ms);
        light(!ui.screen_off())?;
        let elapsed = now().saturating_sub(began) / 13;
        totals.maximum_us = totals.maximum_us.max(elapsed);
        totals.total_us += elapsed;
        totals.frames += 1;
        if case.view == 7 && case.sample == 2 {
            totals.profile_mask |= 1 << case.profile;
            super::super::trace::record(0x381, u64::from(case.profile), totals.frames);
        }
    }
    commands.fill(Command::EMPTY);
    Ok(())
}

/// Called once at cold qualification boot with timers/IRQs ready. Returns
/// true only after GPU, pixels, inherited scanout, IRQ and power are retired.
pub(crate) fn run(gpu: &mut Compositor, mut light: impl FnMut(bool) -> Result<(), Error>) -> bool {
    super::super::trace::record(0x380, 1, u64::from(FRAMES));
    let mut totals = Totals {
        frames: 0,
        revoked: 0,
        profile_mask: 0,
        maximum_us: 0,
        total_us: 0,
        encode_us: 0,
        index: 0,
    };
    let result = scenes(gpu, &mut light, &mut totals);
    let (phase, pass, register, value) = gpu.device_mut().diagnostic();
    super::super::trace::record(0x389, phase, pass);
    super::super::trace::record(0x38a, u64::from(register), u64::from(value));
    let _ = light(false);
    super::super::trace::record(0x382, totals.frames, totals.profile_mask);
    super::super::trace::record(0x383, totals.revoked, gpu.device_mut().accepted());
    super::super::trace::record(0x386, totals.maximum_us, totals.total_us);
    super::super::trace::record(0x387, totals.encode_us, 0);
    super::super::trace::record(
        0x385,
        totals.index,
        result.err().map_or(0, |e| e as u64 + 1),
    );
    let deadline = now() + super::super::super::HZ * 3;
    let mut recovery = gpu.begin_recovery();
    while recovery == Recovery::Pending {
        recovery = gpu.device_mut().recover();
        if pause(deadline).is_err() {
            break;
        }
    }
    let recovered = recovery == Recovery::Ready;
    let closed = recovered && gpu.device_mut().finish_service().is_ok();
    super::super::trace::record(0x384, u64::from(recovered), u64::from(closed));
    closed
}
