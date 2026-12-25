//! Retained PC frames must match a cold composition at every animation pose.
extern crate std;
use super::*;
use gen_app_contract::AppId;
use gen_desktop::windows::{Bounds, Mode};
use gen_shell::Shell;

struct Oracle<'a> {
    retained: Renderer<'a>,
    cold: Renderer<'a>,
    pixels: alloc::vec::Vec<u32>,
    reference: alloc::vec::Vec<u32>,
    presented: alloc::vec::Vec<u32>,
    regional_frames: usize,
}
impl<'a> Oracle<'a> {
    fn new(memory: &'a mut [u32], cold_memory: &'a mut [u32]) -> Self {
        Self {
            retained: Renderer::new(memory).unwrap(),
            cold: Renderer::new(cold_memory).unwrap(),
            pixels: vec![0; PIXELS],
            reference: vec![0; PIXELS],
            presented: vec![0; PIXELS],
            regional_frames: 0,
        }
    }
    fn compare(&mut self, ui: &mut UiState, shell: &Shell, now: u64) {
        let damage = self
            .retained
            .render_scanout(
                &mut self.pixels,
                ui,
                shell,
                now,
                &gen_graphics::cpu::Portable,
            )
            .unwrap();
        self.cold.invalidate_scene_cache();
        self.cold.render(&mut self.reference, ui, shell, now);
        let regions = match &damage {
            FrameDamage::Full => core::slice::from_ref(&layout::CANVAS),
            FrameDamage::Region(r) => core::slice::from_ref(r),
            FrameDamage::Regions(set) => set.regions(),
        };
        for r in regions {
            for y in r.y..r.y + r.h {
                let start = y as usize * WIDTH + r.x as usize;
                let end = start + r.w as usize;
                self.presented[start..end].copy_from_slice(&self.pixels[start..end]);
            }
        }
        if let Some(i) = self
            .presented
            .iter()
            .zip(&self.pixels)
            .zip(&self.reference)
            .position(|((presented, rendered), reference)| {
                presented != reference || rendered != reference
            })
        {
            panic!(
                "PC retained/full mismatch at {now}, pixel {},{}; damage={damage:?}",
                i % WIDTH,
                i / WIDTH
            );
        }
        self.regional_frames += usize::from(matches!(damage, FrameDamage::Regions(_)));
    }
    fn sequence(&mut self, ui: &mut UiState, shell: &Shell, times: &[u64]) {
        for &now in times {
            self.compare(ui, shell, now);
        }
    }
}
#[test]
fn pc_window_motion_snap_feedback_and_security_match_full_recomposition() {
    if !layout::desktop::ENABLED {
        return;
    }
    for mode in gen_system::graphics::Mode::ALL {
        let mut shell = Shell::new();
        shell
            .execute("unlock", 0, &mut alloc::string::String::new())
            .unwrap();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.set_window_mode(Mode::Windowed, 0);
        ui.activate(Action::GraphicsMode(mode), 0);
        let (mut memory, mut cold_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
        let mut oracle = Oracle::new(&mut memory, &mut cold_memory);
        oracle.compare(&mut ui, &shell, 800);
        // A bare catalogue changes only its slide (including an interrupted
        // close). Compare both the actual scanout and the retained canvas to
        // full recomposition before activating any window.
        ui.navigate(Screen::Applications, 810);
        oracle.sequence(&mut ui, &shell, &[810, 828, 861, 907]);
        ui.navigate(Screen::Home, 908);
        oracle.sequence(&mut ui, &shell, &[908, 925, 948, 982]);
        let Some(Effect::Task(TaskIntent::Open { request, .. })) =
            ui.activate(Action::Launch(AppId::Notes), 1000)
        else {
            panic!("open")
        };
        assert!(ui.complete_application(
            AppId::Notes,
            request,
            handle(Kind::Notes, AppEvent::Resume, &mut Empty),
            1001
        ));
        oracle.sequence(&mut ui, &shell, &[1001, 1040, 1080, 1140, 1180, 1300]);
        // The preview extends far outside the small floating window. Moving
        // away, then cancelling, must erase it and its shadow completely.
        ui.desktop_windows
            .owner
            .place(AppId::Notes, Bounds::new(180, 140, 400, 300));
        ui.mark_dirty();
        oracle.compare(&mut ui, &shell, 1500);
        let w = ui.desktop_window(AppId::Notes).unwrap();
        let r = ui.desktop_window_title_target(w);
        ui.pointer(r.x + 40, r.y + 16, Phase::Down, &shell, 1600);
        for (now, x, y) in [(1620, 10, 180), (1640, 30, 190), (1660, 120, 200)] {
            ui.pointer(x, y, Phase::Move, &shell, now);
            oracle.compare(&mut ui, &shell, now);
        }
        ui.key(gen_hal::KeyCode::Escape, 1680);
        oracle.compare(&mut ui, &shell, 1680);
        assert_eq!(ui.desktop_window(AppId::Notes).unwrap().bounds, w.bounds);
        let r = ui.desktop_window_controls(ui.desktop_window(AppId::Notes).unwrap())[1];
        ui.pointer(r.x + 12, r.y + 12, Phase::Down, &shell, 1800);
        ui.pointer(r.x + 12, r.y + 12, Phase::Up, &shell, 1820);
        oracle.sequence(&mut ui, &shell, &[1820, 1860, 1920, 2020, 2100]);
        let dock = ui.desktop_dock().last().unwrap().1;
        ui.pointer(dock.x + 16, dock.y + 16, Phase::Move, &shell, 2200);
        oracle.sequence(&mut ui, &shell, &[2200, 2750]);
        ui.pointer(20, 200, Phase::Move, &shell, 2800);
        oracle.compare(&mut ui, &shell, 2800);
        ui.minimize_desktop_window(AppId::Notes, 3000);
        oracle.sequence(&mut ui, &shell, &[3000, 3040, 3080, 3160, 3300]);
        ui.activate(Action::ResumeTask(AppId::Notes), 3500);
        oracle.sequence(&mut ui, &shell, &[3500, 3540, 3600, 3700]);
        let blurs = oracle.retained.stats().backdrop_blurs;
        let close = ui.activate(Action::CloseTask(AppId::Notes), 4000);
        oracle.sequence(&mut ui, &shell, &[4000, 4040, 4080, 4160]);
        assert!(matches!(
            close.or_else(|| ui.take_deferred_effect()),
            Some(Effect::Task(TaskIntent::Close(AppId::Notes)))
        ));
        oracle.compare(&mut ui, &shell, 4400);
        assert_eq!(
            oracle.retained.stats().backdrop_blurs,
            blurs,
            "no blur per window pose"
        );
        ui.navigate(Screen::Applications, 4500);
        oracle.sequence(&mut ui, &shell, &[4500, 4540, 4580]);
        ui.navigate(Screen::Home, 4580);
        oracle.sequence(&mut ui, &shell, &[4580, 4600, 4620]);
        ui.navigate(Screen::Applications, 4620);
        oracle.sequence(&mut ui, &shell, &[4620, 4680, 4900]);
        ui.navigate(Screen::Home, 5000);
        oracle.sequence(&mut ui, &shell, &[5000, 5100, 5220]);
        let blurs = oracle.retained.stats().backdrop_blurs;
        ui.open(Modal::Controls, 5300);
        oracle.sequence(&mut ui, &shell, &[5300, 5340, 5400, 5700]);
        // An exposed background pixel outside every card must use the global
        // filtered field, not just the glass inside the individual panels.
        let at = (HEIGHT - 100) * WIDTH + 8;
        let style = composition::BackdropStyle::default().controls(1024);
        assert_eq!(
            oracle.pixels[at],
            raster::blend(
                raster::blend(
                    oracle.retained.wallpaper[at],
                    oracle.retained.frost[at],
                    255
                ),
                0,
                style.alpha(),
            ),
            "global PC Controls backdrop ({mode:?})"
        );
        let control = ui.control_rect(gen_desktop::catalog::Control::Wifi, 5700);
        ui.pointer(
            control.x + control.w / 2,
            control.y + control.h / 2,
            Phase::Move,
            &shell,
            5720,
        );
        oracle.compare(&mut ui, &shell, 5720);
        ui.pointer(8, HEIGHT as i32 - 100, Phase::Move, &shell, 5760);
        oracle.compare(&mut ui, &shell, 5760);
        ui.close(5800);
        oracle.sequence(&mut ui, &shell, &[5800, 5840]);
        ui.open(Modal::Controls, 5840);
        oracle.sequence(&mut ui, &shell, &[5840, 5900, 6200]);
        assert_eq!(oracle.retained.stats().backdrop_blurs, blurs);
        ui.activate(
            Action::AppearanceTheme(gen_desktop::appearance::Theme::Dawn),
            6300,
        );
        oracle.compare(&mut ui, &shell, 6300);
        ui.activate(Action::Contrast, 6400);
        oracle.compare(&mut ui, &shell, 6400);
        ui.close(6500);
        oracle.sequence(&mut ui, &shell, &[6500, 6540, 6900]);
        ui.activate(Action::Contrast, 7000);
        oracle.compare(&mut ui, &shell, 7000);
        // Search, the header clock and both trailing actions must use this
        // render timestamp, independently of the previous presented frame.
        ui.open_search(7100);
        oracle.sequence(&mut ui, &shell, &[7100, 7116, 7148, 7180, 7420]);
        ui.activate(Action::CloseSearch, 7500);
        oracle.sequence(&mut ui, &shell, &[7500, 7540]);
        ui.open_search(7540);
        oracle.sequence(&mut ui, &shell, &[7540, 7600, 7900]);
        ui.activate(Action::CloseSearch, 8000);
        oracle.sequence(&mut ui, &shell, &[8000, 8040, 8400]);
        ui.open(Modal::Controls, 8500);
        oracle.sequence(&mut ui, &shell, &[8500, 8900]);
        ui.open_search(9000);
        oracle.sequence(&mut ui, &shell, &[9000, 9032, 9096, 9400]);
        ui.activate(Action::ToggleKeyboard, 9500);
        oracle.sequence(&mut ui, &shell, &[9500, 9580, 9900]);
        ui.activate(Action::CloseSearch, 10000);
        oracle.sequence(&mut ui, &shell, &[10000, 10048, 10400]);
        ui.close(10500);
        oracle.sequence(&mut ui, &shell, &[10500, 10900]);
        ui.revoke_private_content(11000);
        ui.lock_prompt(11000);
        oracle.compare(&mut ui, &shell, 11300);
        assert!(oracle.retained.task_pixels.iter().all(|p| *p == 0));
        assert!(oracle.retained.modal.iter().all(|p| *p == 0));
        let regions = oracle.regional_frames;
        assert!(
            regions
                >= if mode == gen_system::graphics::Mode::Low {
                    4
                } else {
                    8
                },
            "PC animations must use regional frames ({mode:?}: {regions})"
        );
        std::println!("PC regional/full oracle {mode:?}: {regions} partial frames");
    }
}
