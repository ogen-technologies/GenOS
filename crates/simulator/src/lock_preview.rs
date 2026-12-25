//! Synthetic trusted results after a real pattern submission and secret take.
//! Captures start after submission; no credential trace enters an artifact.
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::{
    credential::Method,
    setup::{BootPhase, Projection},
};
use gen_ui::{Effect, Phase, Renderer, UiState, layout::setup as g};
use std::{fs, io, path::Path};

enum Frame {
    Motion(&'static str, usize),
    Still(&'static str),
}
fn play(
    mut frame: impl FnMut(&mut UiState, &Shell, u64, Frame) -> io::Result<()>,
) -> io::Result<()> {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut status = ui.status();
    status.utc_seconds = Some(super::launcher_preview::CLOCK);
    status.battery_percent = Some(super::launcher_preview::BATTERY);
    ui.set_status(status);
    let locked = Projection {
        phase: BootPhase::Locked,
        method: Method::Pattern,
        ..Projection::LOADING
    };
    ui.system_projection(locked, 0);
    ui.key(KeyCode::Enter, 100);
    frame(&mut ui, &shell, 400, Frame::Still("lock-pattern-ready"))?;
    let submit = |ui: &mut UiState, at| {
        let offset = ui.lock_layout(at).tool_offset_y;
        let (x, y) = g::pattern_node(0);
        ui.pointer(x, y + offset, Phase::Down, &shell, at - 100);
        for (node, elapsed) in [(2, 70), (5, 50), (3, 30)] {
            let (x, y) = g::pattern_node(node);
            ui.pointer(x, y + offset, Phase::Move, &shell, at - elapsed);
        }
        let (x, y) = g::pattern_node(3);
        assert_eq!(
            ui.pointer(x, y + offset, Phase::Up, &shell, at),
            Some(Effect::Unlock)
        );
        assert_eq!(ui.take_system_secrets().0.as_bytes().len(), 6);
    };
    submit(&mut ui, 1000);
    for i in 0..=25 {
        let now = 1000 + i * 20;
        frame(
            &mut ui,
            &shell,
            now,
            Frame::Motion("lock-checking", i as usize),
        )?;
        if i == 6 {
            frame(
                &mut ui,
                &shell,
                now,
                Frame::Still("lock-pattern-collecting"),
            )?;
        }
        if i == 16 {
            frame(&mut ui, &shell, now, Frame::Still("lock-pattern-checking"))?;
        }
    }
    ui.system_projection(locked, 1500);
    for i in 0..=16 {
        let now = 1500 + i * 20;
        frame(
            &mut ui,
            &shell,
            now,
            Frame::Motion("lock-rejected", i as usize),
        )?;
        if i == 5 {
            frame(&mut ui, &shell, now, Frame::Still("lock-pattern-rejected"))?;
        }
    }
    frame(&mut ui, &shell, 1850, Frame::Still("lock-pattern-retry"))?;
    submit(&mut ui, 2100);
    for i in 0..=16 {
        frame(
            &mut ui,
            &shell,
            2100 + i * 20,
            Frame::Motion("lock-accepted", i as usize),
        )?;
    }
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            ..locked
        },
        2440,
    );
    for i in 0..=20 {
        let now = 2440 + i * 20;
        frame(
            &mut ui,
            &shell,
            now,
            Frame::Motion("lock-accepted", 17 + i as usize),
        )?;
        if i == 8 {
            frame(&mut ui, &shell, now, Frame::Still("lock-pattern-accepted"))?;
        }
    }
    frame(&mut ui, &shell, 2850, Frame::Still("lock-pattern-home"))?;
    assert!(!ui.lock_handoff_active(2850));
    assert!(!ui.animating(2850));
    Ok(())
}

pub fn export(dir: &Path, renderer: &mut Renderer<'_>, pixels: &mut [u32]) -> io::Result<()> {
    play(|ui, shell, now, frame| {
        renderer.render(pixels, ui, shell, now);
        let path = match frame {
            Frame::Motion(name, index) => dir.join(format!("{name}/{index:03}.ppm")),
            Frame::Still(name) => dir.join(format!("{name}.ppm")),
        };
        super::save_frame(&path, pixels)
    })?;
    fs::write(
        dir.join("lock-fixtures.json"),
        format!(
            "{{\"schema\":1,\"synthetic_results\":true,\"credential_traces_captured\":false,\"utc_seconds\":{},\"battery_percent\":{},\"collect_ms\":260,\"confirmation_ms\":160,\"arrival_ms\":240,\"error_return_ms\":320,\"physical_hardware_measured\":false}}\n",
            super::launcher_preview::CLOCK,
            super::launcher_preview::BATTERY
        ),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn real_submission_precedes_every_synthetic_result_and_all_frames_fit_the_gpu_budget() {
        let mut render = crate::test_frames();
        super::play(|ui, shell, now, _| {
            render(ui, shell, now);
            Ok(())
        })
        .unwrap();
    }
}
