//! Public feedback only: no selected nodes, pointer position or credential copy.
use crate::navigation::{Animation, Direction, Motion, Spec};

pub const COLLECT_MS: u16 = 260;
pub const ACCEPT_MS: u16 = 160;
pub const RETURN_MS: u16 = 320;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticationStatus {
    Checking,
    Accepted,
    Rejected,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticationFeedback {
    pub status: AuthenticationStatus,
    pub collapse: i32,
    pub result: i32,
    pub orbit: i32,
}

#[derive(Clone, Copy)]
pub(super) struct Authentication {
    status: AuthenticationStatus,
    motion: Motion<i32>,
    submitted_at: u64,
}
impl Authentication {
    pub fn begin(now: u64) -> Self {
        Self {
            status: AuthenticationStatus::Checking,
            motion: Self::motion(0, 1024, COLLECT_MS, now),
            submitted_at: now,
        }
    }
    fn motion(from: i32, to: i32, duration: u16, now: u64) -> Motion<i32> {
        Motion::new(
            from,
            to,
            Direction::Forward,
            Spec::new(Animation::Fade, duration),
            now,
        )
    }
    pub fn status(self) -> AuthenticationStatus {
        self.status
    }
    pub fn feedback(self, now: u64, reduced: bool) -> AuthenticationFeedback {
        let p = if reduced {
            1024
        } else {
            self.motion.progress(now)
        };
        AuthenticationFeedback {
            status: self.status,
            collapse: crate::launcher_space::mix(self.motion.from, self.motion.to, p),
            result: p,
            orbit: if reduced {
                0
            } else {
                (now.saturating_sub(self.submitted_at) / 12 % 100) as i32
            },
        }
    }
    pub fn resolve(&mut self, accepted: bool, now: u64, reduced: bool) {
        let status = if accepted {
            AuthenticationStatus::Accepted
        } else {
            AuthenticationStatus::Rejected
        };
        if self.status == status {
            return;
        }
        let from = self.feedback(now, reduced).collapse;
        self.status = status;
        self.motion = Self::motion(
            from,
            if accepted { 1024 } else { 0 },
            if accepted { ACCEPT_MS } else { RETURN_MS },
            now,
        );
    }
    pub fn active(self, now: u64, reduced: bool) -> bool {
        !reduced && (self.status == AuthenticationStatus::Checking || self.motion.active(now))
    }
    pub fn final_frame(self, last: u64, now: u64) -> bool {
        self.status != AuthenticationStatus::Checking
            && self.motion.active(last)
            && !self.motion.active(now)
    }
    pub fn returned(self, now: u64, reduced: bool) -> bool {
        self.status == AuthenticationStatus::Rejected && (reduced || !self.motion.active(now))
    }
}
