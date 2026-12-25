//! First-run scenes use synthetic credentials only; never mount a real volume.
use super::*;
use gen_hal::KeyCode;
use gen_system::{
    account::Session,
    credential::Method,
    setup::{BootPhase, Projection, Settings},
};

pub fn export(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut status = ui.status();
    status.utc_seconds = Some(1_794_000_000); // Reproducible public clock fixture.
    ui.set_status(status);
    let projection = |phase| Projection {
        phase,
        settings: Settings::DEFAULT,
        method: Method::Pattern,
        session: Session::Guest,
        retry_after_seconds: 0,
        cloud_available: false,
    };
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    let mut now = 400;
    capture(
        dir,
        "ui-setup-01-welcome",
        renderer,
        pixels,
        &mut ui,
        &shell,
        now,
    )?;
    for name in [
        "02-language",
        "03-keyboard",
        "04-timezone",
        "05-lock",
        "06-pin",
    ] {
        now += 600;
        ui.key(KeyCode::Enter, now);
        if name == "02-language" {
            for i in 0..=7 {
                capture(
                    dir,
                    &format!("setup-forward/{i:03}"),
                    renderer,
                    pixels,
                    &mut ui,
                    &shell,
                    now + i * 40,
                )?;
            }
        }
        capture(
            dir,
            &format!("ui-setup-{name}"),
            renderer,
            pixels,
            &mut ui,
            &shell,
            now + 320,
        )?;
    }
    now += 600;
    ui.system_projection(projection(BootPhase::Resume), now);
    let code: [u8; 72] = core::array::from_fn(|i| b"0123456789abcdef"[i % 16]);
    ui.setup_recovery(&code);
    capture(
        dir,
        "ui-setup-07-recovery-synthetic",
        renderer,
        pixels,
        &mut ui,
        &shell,
        now + 320,
    )?;
    now += 600;
    ui.key(KeyCode::Enter, now);
    capture(
        dir,
        "ui-setup-08-confirm",
        renderer,
        pixels,
        &mut ui,
        &shell,
        now + 320,
    )?;
    for c in code[66..].iter().map(|b| *b as char) {
        ui.key(KeyCode::Character(c), now + 340);
    }
    now += 600;
    ui.key(KeyCode::Enter, now);
    for i in 0..=7 {
        capture(
            dir,
            &format!("setup-keyboard/{i:03}"),
            renderer,
            pixels,
            &mut ui,
            &shell,
            now + i * 40,
        )?;
    }
    capture(
        dir,
        "ui-setup-09-account",
        renderer,
        pixels,
        &mut ui,
        &shell,
        now + 320,
    )?;
    now += 600;
    ui.key(KeyCode::Enter, now);
    capture(
        dir,
        "ui-setup-10-finishing",
        renderer,
        pixels,
        &mut ui,
        &shell,
        now + 320,
    )?;
    now += 600;
    ui.system_projection(projection(BootPhase::Ready), now);
    for i in 0..=7 {
        capture(
            dir,
            &format!("setup-complete/{i:03}"),
            renderer,
            pixels,
            &mut ui,
            &shell,
            now + i * 40,
        )?;
    }
    // Focused public fields exercise caret, horizontal text scrolling and the
    // moving footer at both compact and tall logical display sizes.
    let mut fields = UiState::new();
    fields.system_projection(projection(BootPhase::FirstRun), 0);
    fields.key(KeyCode::Enter, 1000);
    fields.key(KeyCode::Enter, 1400);
    let field = gen_ui::layout::setup::KEYBOARD_SAMPLE;
    let y = field.y + 25 + gen_ui::layout::setup::body_offset(0);
    fields.pointer(80, y, gen_ui::Phase::Down, &shell, 1800);
    fields.pointer(80, y, gen_ui::Phase::Up, &shell, 1820);
    for ch in "Bonjour OGEN".chars() {
        fields.key(KeyCode::Character(ch), 2200);
    }
    capture(
        dir,
        "ui-setup-11-keyboard-trial",
        renderer,
        pixels,
        &mut fields,
        &shell,
        2400,
    )?;
    fields.key(KeyCode::Enter, 3000);
    let field = gen_ui::layout::setup::INPUT;
    let y = field.y + 25 + gen_ui::layout::setup::body_offset(0);
    fields.pointer(80, y, gen_ui::Phase::Down, &shell, 3400);
    fields.pointer(80, y, gen_ui::Phase::Up, &shell, 3420);
    for ch in "New York".chars() {
        fields.key(KeyCode::Character(ch), 3800);
    }
    capture(
        dir,
        "ui-setup-12-city-search",
        renderer,
        pixels,
        &mut fields,
        &shell,
        4000,
    )?;
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn capture(
    dir: &Path,
    name: &str,
    renderer: &mut Renderer<'_>,
    pixels: &mut [u32],
    ui: &mut UiState,
    shell: &Shell,
    now: u64,
) -> io::Result<()> {
    renderer.render(pixels, ui, shell, now);
    save_frame(&dir.join(format!("{name}.ppm")), pixels)
}
