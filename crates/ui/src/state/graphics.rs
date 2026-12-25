//! A single effective motion policy; accessibility remains an independent
//! preference and is never overwritten by choosing a faster graphics mode.
use super::*;
use gen_system::graphics::Mode;
impl UiState {
    pub fn graphics_mode(&self) -> Mode {
        gen_system::energy::graphics(self.energy_saver(), self.system.settings.graphics)
    }
    pub fn preferred_graphics_mode(&self) -> Mode {
        self.system.settings.graphics
    }
    pub fn energy_saver(&self) -> bool {
        self.system.settings.energy_saver
    }
    pub fn presentation_hz(&self) -> u32 {
        if self.energy_saver() {
            gen_system::energy::PRESENTATION_HZ
        } else {
            self.graphics_mode().gpu_hz()
        }
    }
    pub(super) fn toggle_energy_saver(&mut self, now: u64) -> Option<Effect> {
        if self.settings_ui.pending.is_some() {
            return None;
        }
        let mut settings = self.system.settings;
        settings.energy_saver = !settings.energy_saver;
        if self.secure_storage {
            if self.system.phase != gen_system::setup::BootPhase::Ready {
                return None;
            }
            self.settings_ui.pending = Some(settings);
            self.mark_dirty();
            Some(Effect::System(gen_system::setup::Command::Save(settings)))
        } else {
            self.system.settings = settings;
            self.apply_motion_policy(now);
            self.system_changed();
            None
        }
    }
    pub fn prefers_reduced_motion(&self) -> bool {
        self.motion_preference
    }
    pub(crate) fn apply_motion_policy(&mut self, now: u64) {
        self.reduced_motion =
            self.motion_preference || self.graphics_mode().minimal_motion() || self.energy_saver();
        self.route_motion = None;
        self.motion_until = now;
        if self.modal == Some(Modal::Controls) {
            self.shade.settle(!self.closing, now, self.reduced_motion);
        }
        if self.keyboard.visible() {
            self.keyboard.show(now, self.reduced_motion);
        }
    }
}
