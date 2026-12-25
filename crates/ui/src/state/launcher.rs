//! Local presentation only: unfolding favorites never launches an application.
use crate::theme::TRANSITION_MS;
use gen_desktop::orbit::Level;
pub(crate) struct Launcher {
    stage: Stage,
    started: u64,
    pub level: Level,
    search_origin: Option<crate::Rect>,
}
#[derive(Clone, Copy)]
enum Stage {
    Idle,
    Favorites,
    Search { from: i32 },
    Closing { from: i32 },
}
pub const SEARCH_MS: u64 = TRANSITION_MS;
impl Launcher {
    pub const fn new() -> Self {
        Self {
            stage: Stage::Idle,
            started: 0,
            level: None,
            search_origin: None,
        }
    }
    pub fn restore(&mut self, level: Level, now: u64) {
        self.expand(now.saturating_sub(500));
        self.level = level;
    }
    pub fn searching(&self) -> bool {
        matches!(self.stage, Stage::Search { .. } | Stage::Closing { .. })
    }
    pub fn closing(&self) -> bool {
        matches!(self.stage, Stage::Closing { .. })
    }
    pub fn close(&mut self, now: u64, reduced: bool) {
        let from = self.morph(now, reduced);
        if reduced || from == 0 {
            self.finish_search();
        } else {
            self.stage = Stage::Closing { from };
            self.started = now;
        }
    }
    pub fn advance(&mut self, now: u64, reduced: bool) {
        if self.closing() && (reduced || now >= self.end()) {
            self.finish_search();
        }
    }
    fn finish_search(&mut self) {
        let level = self.level;
        self.reset();
        self.level = level;
    }
    pub fn expand(&mut self, now: u64) {
        self.stage = Stage::Favorites;
        self.level = None;
        self.started = now;
    }
    pub fn begin_search(&mut self, now: u64, origin: crate::Rect, reduced: bool) {
        let from = self.morph(now, reduced);
        if !self.searching() {
            self.search_origin = Some(origin);
        }
        self.stage = Stage::Search { from };
        self.started = now;
    }
    pub fn restore_search(&mut self, now: u64) {
        self.stage = Stage::Search { from: 1024 };
        self.started = now;
    }
    pub fn restore_search_from(&mut self, progress: i32, origin: crate::Rect, now: u64) {
        self.stage = Stage::Search {
            from: progress.clamp(0, 1024),
        };
        self.search_origin = Some(origin);
        self.started = now;
    }
    pub fn search_origin(&self) -> Option<crate::Rect> {
        self.search_origin
    }
    pub fn mirror_search_origin(&mut self) {
        if let Some(origin) = self.search_origin.as_mut() {
            *origin = crate::launcher_space::physical_rect(*origin, gen_desktop::Handedness::Left);
        }
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    pub fn radial(&self, now: u64, reduced: bool) -> i32 {
        match self.stage {
            Stage::Favorites if reduced => 1024,
            Stage::Favorites => super::pager::ease(now.saturating_sub(self.started), TRANSITION_MS),
            _ => 0,
        }
    }
    pub fn morph(&self, now: u64, reduced: bool) -> i32 {
        match self.stage {
            Stage::Closing { from } => {
                if reduced {
                    0
                } else {
                    from * (1024
                        - super::pager::ease(now.saturating_sub(self.started), TRANSITION_MS))
                        / 1024
                }
            }
            Stage::Search { .. } if reduced => 1024,
            Stage::Search { from } => {
                from + (1024 - from)
                    * super::pager::ease(now.saturating_sub(self.started), SEARCH_MS)
                    / 1024
            }
            _ => 0,
        }
    }
    pub fn animating(&self, now: u64, reduced: bool) -> bool {
        !reduced && self.has_motion() && now < self.end()
    }
    fn has_motion(&self) -> bool {
        matches!(
            self.stage,
            Stage::Favorites | Stage::Closing { .. } | Stage::Search { from: 0..=1023 }
        )
    }
    fn end(&self) -> u64 {
        self.started
            .saturating_add(if matches!(self.stage, Stage::Search { .. }) {
                SEARCH_MS
            } else {
                TRANSITION_MS
            })
    }
    pub fn final_frame(&self, now: u64, last: u64) -> bool {
        self.has_motion() && last < self.end() && now >= self.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_expands_directly_and_reverses_from_its_exact_current_pose() {
        let mut launcher = Launcher::new();
        launcher.expand(1000);
        let origin = crate::Rect::new(128, 368, 224, 64);
        launcher.begin_search(1400, origin, false);
        assert_eq!(launcher.morph(1400, false), 0);
        assert_eq!(launcher.radial(1480, false), 0);
        let before = launcher.morph(1520, false);
        assert!((1..1024).contains(&before));
        launcher.close(1520, false);
        assert_eq!(launcher.morph(1520, false), before);
        let closing = launcher.morph(1580, false);
        assert!((1..before).contains(&closing));
        launcher.begin_search(1580, crate::Rect::new(0, 0, 1, 1), false);
        assert_eq!(launcher.morph(1580, false), closing);
        assert_eq!(launcher.search_origin(), Some(origin));
        assert_eq!(launcher.morph(1820, false), 1024);
        assert!(!launcher.animating(1820, false));
        launcher.close(1900, true);
        assert!(!launcher.searching());
        launcher.restore_search(2000);
        assert_eq!(launcher.morph(2000, false), 1024);
        assert!(!launcher.animating(2000, false));
    }
}
