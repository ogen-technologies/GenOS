//! Contextual header projection. Navigation owns every transition clock.
use super::*;

impl UiState {
    /// Q10 date visibility: the side launcher supplies the date, while app
    /// coverage progressively restores the time. No label text/state is cached.
    pub fn header_date_progress(&self, now: u64) -> i32 {
        if layout::desktop::ENABLED || self.session_covered() {
            return 0;
        }
        if self.window_compositing() {
            let side = matches!(
                self.window_background(),
                Screen::Applications | Screen::Widgets
            );
            if !side {
                return 0;
            }
            let (bounds, _) = self.window_rect(now);
            let origin = self
                .foreground_window()
                .and_then(|id| self.workspace.task(id))
                .map_or(48, |t| t.origin.w);
            let full = layout::tasks::WINDOW.w;
            let origin = origin.clamp(1, full - 1);
            let coverage = ((bounds.w - origin).clamp(0, full - origin) * 1024 / (full - origin))
                .clamp(0, 1024);
            return 1024 - coverage;
        }
        if self.foreground_window().is_some() {
            return 0;
        }
        let l = if self.modal == Some(Modal::Controls) {
            self.controls_source_layout()
        } else {
            self.launcher_layout(now)
        };
        crate::navigation::reveal(l.progress, 128, 512) * (1024 - l.communication_progress) / 1024
    }
}
