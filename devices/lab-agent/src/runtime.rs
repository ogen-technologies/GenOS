//! A bounded full-runtime episode. The kernel translates these intents through
//! its normal UI/service power handshake; the board supplies numeric evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Sleep,
    Wake,
    Restart,
    Shutdown,
}
/// Stable public diagnostic codes. No input content or application state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Failure {
    ReversedTime = 1,
    Deadline = 2,
    MissedPhase = 3,
    PendingRequest = 4,
    ExpectedAwake = 5,
    ExpectedAsleep = 6,
    PowerRequest = 7,
    HeadlessMaintenance = 8,
    DeviceRetirement = 9,
}
pub struct Episode {
    cursor: u8,
    last: u64,
    extended: bool,
}
impl Default for Episode {
    fn default() -> Self {
        Self {
            cursor: 0,
            last: 0,
            extended: false,
        }
    }
}
impl Episode {
    pub fn extended() -> Self {
        Self {
            extended: true,
            ..Self::default()
        }
    }
    pub fn poll(&mut self, elapsed_us: u64) -> Result<Option<Step>, Failure> {
        if elapsed_us < self.last {
            return Err(Failure::ReversedTime);
        }
        if elapsed_us
            >= if self.extended {
                545_000_000
            } else {
                32_000_000
            }
        {
            return Err(Failure::Deadline);
        }
        self.last = elapsed_us;
        let schedule = if self.extended {
            [
                (180_000_000, Step::Sleep),
                (360_000_000, Step::Wake),
                (540_000_000, Step::Restart),
            ]
        } else {
            [
                (8_000_000, Step::Sleep),
                (18_000_000, Step::Wake),
                (26_000_000, Step::Restart),
            ]
        };
        let Some((at, step)) = schedule.get(usize::from(self.cursor)).copied() else {
            return Ok(None);
        };
        if elapsed_us < at {
            return Ok(None);
        }
        // Missing a phase is a failed measurement, never replay several
        // physical actions in one overdue tick to fabricate coverage.
        if elapsed_us - at > 1_000_000 {
            return Err(Failure::MissedPhase);
        }
        self.cursor += 1;
        Ok(Some(step))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phases_are_once_only_and_independent_of_frames() {
        let mut e = Episode::default();
        for (at, step) in [
            (8_000_000, Step::Sleep),
            (18_000_000, Step::Wake),
            (26_000_000, Step::Restart),
        ] {
            assert_eq!(e.poll(at - 1), Ok(None));
            assert_eq!(e.poll(at), Ok(Some(step)));
            assert_eq!(e.poll(at), Ok(None));
        }
        assert_eq!(e.poll(31_999_999), Ok(None));
        assert_eq!(e.poll(32_000_000), Err(Failure::Deadline));
    }
    #[test]
    fn late_or_reversed_time_never_skips_into_success() {
        let mut e = Episode::default();
        assert_eq!(e.poll(10_000_000), Err(Failure::MissedPhase));
        let mut e = Episode::default();
        e.poll(5).unwrap();
        assert_eq!(e.poll(4), Err(Failure::ReversedTime));
    }
    #[test]
    fn extended_run_keeps_phase_deadlines_and_refuses_a_missed_phase() {
        let mut e = Episode::extended();
        for (at, step) in [
            (180_000_000, Step::Sleep),
            (360_000_000, Step::Wake),
            (540_000_000, Step::Restart),
        ] {
            assert_eq!(e.poll(at - 1), Ok(None));
            assert_eq!(e.poll(at), Ok(Some(step)));
            assert_eq!(e.poll(at), Ok(None));
        }
        assert_eq!(e.poll(545_000_000), Err(Failure::Deadline));
        assert_eq!(
            Episode::extended().poll(181_000_001),
            Err(Failure::MissedPhase)
        );
    }
}
