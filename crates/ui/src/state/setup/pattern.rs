//! One contact owns one pattern. A cancelled gesture never submits a prefix.
use super::*;
impl UiState {
    pub(super) fn pattern_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        use crate::layout::setup as g;
        if self.system.method != Method::Pattern
            || !matches!(
                self.system.stage,
                Stage::Authenticate | Stage::Credential | Stage::Confirm
            )
        {
            return None;
        }
        if !(self.system.pattern.active() || phase == Phase::Down && g::PATTERN.contains(x, y)) {
            return None;
        }
        if self.system.purpose == Purpose::Unlock {
            if self.authentication_retry_seconds(now) > 0 || self.pattern_feedback_blocks_input(now)
            {
                return Some(None);
            }
            if phase == Phase::Down {
                self.clear_pattern_feedback();
            }
        }
        let s = &mut self.system;
        if phase == Phase::Cancel {
            s.pattern.clear();
            s.input.clear();
            self.system_changed();
            return Some(None);
        }
        let (px, py) = g::pattern_point(x, y);
        match phase {
            Phase::Down => {
                s.input.clear();
                s.pattern.begin(px, py);
                s.touch = None;
                s.message = Message::None;
            }
            Phase::Move => s.pattern.motion(px, py),
            Phase::Cancel => {
                s.pattern.clear();
                s.input.clear();
            }
            Phase::Up => {
                s.pattern.motion(px, py);
                match s.pattern.finish() {
                    Ok(secret) => s.input = secret,
                    Err(_) => {
                        s.input.clear();
                        s.message = Message::Length;
                        s.message_at = now;
                    }
                }
                if self.system.message == Message::Length {
                    self.reject_short_pattern(now);
                }
                self.system_changed();
                return Some(
                    if self
                        .system
                        .method
                        .validate(self.system.input.as_bytes())
                        .is_ok()
                    {
                        self.setup_next(now)
                    } else {
                        None
                    },
                );
            }
        }
        self.system.feedback.respond(now);
        self.system_changed();
        Some(None)
    }
}
