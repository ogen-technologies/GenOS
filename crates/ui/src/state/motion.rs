//! Fixed, time-spaced gesture evidence. Duplicate timestamps cannot manufacture
//! velocity; long gaps and reversal discard obsolete direction evidence.
#[derive(Clone, Copy)]
struct Sample {
    position: i32,
    at: u64,
}
#[derive(Clone, Copy)]
pub(super) struct History {
    samples: [Sample; 8],
    used: usize,
    latest: Sample,
    direction: i32,
}
impl Default for History {
    fn default() -> Self {
        Self::new(0, 0)
    }
}
impl History {
    pub const fn new(position: i32, at: u64) -> Self {
        let sample = Sample { position, at };
        Self {
            samples: [sample; 8],
            used: 1,
            latest: sample,
            direction: 0,
        }
    }
    pub fn observe(&mut self, position: i32, at: u64) {
        if at < self.latest.at || at.saturating_sub(self.latest.at) > 100 {
            *self = Self::new(position, at);
            return;
        }
        let direction = (i64::from(position) - i64::from(self.latest.position)).signum() as i32;
        if direction != 0 && self.direction != 0 && direction != self.direction {
            self.samples[0] = self.latest;
            self.used = 1;
        }
        if direction != 0 {
            self.direction = direction;
        }
        self.latest = Sample { position, at };
        if at.saturating_sub(self.samples[self.used - 1].at) >= 16 {
            if self.used == self.samples.len() {
                self.samples.rotate_left(1);
                self.used -= 1;
            }
            self.samples[self.used] = self.latest;
            self.used += 1;
        }
    }
    pub fn velocity(&self, now: u64, limit: i32) -> i32 {
        if now < self.latest.at || now - self.latest.at > 100 {
            return 0;
        }
        let Some(first) = self.samples[..self.used]
            .iter()
            .find(|s| self.latest.at.saturating_sub(s.at) <= 100)
        else {
            return 0;
        };
        let elapsed = self.latest.at.saturating_sub(first.at);
        if elapsed == 0 {
            return 0;
        }
        let delta = i64::from(self.latest.position) - i64::from(first.position);
        (delta * 1000 / elapsed as i64).clamp(-i64::from(limit), i64::from(limit)) as i32
    }
}

/// A short, velocity-continuous release with constant deceleration. Owners
/// supply their travel budget and project the displacement into their domain
/// (clamped list or circular shelf). No per-frame integration or allocation.
#[derive(Clone, Copy)]
pub(super) struct Coast {
    started: u64,
    distance: i32,
    duration: u16,
}
impl Coast {
    pub fn new(velocity: i32, max_distance: i32, now: u64) -> Option<Self> {
        let velocity = velocity.clamp(-1800, 1800);
        let speed = velocity.unsigned_abs();
        if speed < 80 || max_distance <= 0 {
            return None;
        }
        // 6 000 logical pixels/s², at most 280 ms. Shorten the coast instead
        // of clipping its endpoint: its initial slope still matches velocity.
        let duration = (u64::from(speed) / 6)
            .clamp(80, 280)
            .min(max_distance as u64 * 2000 / u64::from(speed));
        let distance = (i64::from(velocity) * duration as i64 / 2000) as i32;
        (distance != 0).then_some(Self {
            started: now,
            distance,
            duration: duration as u16,
        })
    }
    fn until(self) -> u64 {
        self.started.saturating_add(u64::from(self.duration))
    }
    pub fn displacement(self, now: u64) -> i32 {
        if !self.active(now) && now >= self.started {
            return self.distance;
        }
        let duration = i64::from(self.duration);
        let t = now.saturating_sub(self.started).min(duration as u64) as i64;
        (i64::from(self.distance) * t * (2 * duration - t) / (duration * duration)) as i32
    }
    pub fn active(self, now: u64) -> bool {
        now < self.until()
    }
}
/// Bounded inertia followed by a short grid settle. Both phases are projected
/// from release time, so skipped frames never restart or prolong settling.
#[derive(Clone, Copy)]
pub(super) struct AlignedCoast {
    coast: Option<Coast>,
    from: i32,
    target: i32,
    snap_start: u64,
    until: u64,
}
impl AlignedCoast {
    pub fn aligned(position: i32, step: i32) -> i32 {
        let step = i64::from(step.max(1));
        ((i64::from(position) + step / 2).div_euclid(step) * step)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
    pub fn new(from: i32, velocity: i32, step: i32, now: u64, reduced: bool) -> Self {
        let step = step.clamp(1, i32::MAX / 4);
        // Reserve half a column for alignment, retaining the existing bound
        // of two columns in total. Drift <= 200 ms plus settle <= 80 ms.
        let coast = (!reduced)
            .then(|| Coast::new(velocity, step * 2 - step / 2, now))
            .flatten()
            .map(|mut c| {
                c.duration = c.duration.min(200);
                c.distance =
                    (i64::from(velocity.clamp(-1800, 1800)) * i64::from(c.duration) / 2000) as i32;
                c
            });
        let end = from.saturating_add(coast.map_or(0, |c| c.distance));
        let target = Self::aligned(end, step);
        let snap_start = coast.map_or(now, |c| c.until());
        Self {
            coast,
            from: if reduced { target } else { from },
            target,
            snap_start,
            until: if reduced || end == target {
                snap_start
            } else {
                snap_start.saturating_add(80)
            },
        }
    }
    pub fn position(self, now: u64) -> i32 {
        if now < self.snap_start {
            return self
                .from
                .saturating_add(self.coast.map_or(0, |c| c.displacement(now)));
        }
        if now >= self.until {
            return self.target;
        }
        let from = self
            .from
            .saturating_add(self.coast.map_or(0, |c| c.distance));
        crate::launcher_space::mix(
            from,
            self.target,
            crate::navigation::reveal(now.saturating_sub(self.snap_start).min(80) as i32, 0, 80),
        )
    }
    pub fn destination(self) -> i32 {
        self.target
    }
    pub fn active(self, now: u64) -> bool {
        now < self.until
    }
    pub fn final_frame(self, now: u64, last: u64) -> bool {
        last < self.until && now >= self.until
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_settling_preserves_the_release_bounds_and_finishes_once() {
        for step in [52, 78, 96] {
            for from in -2 * step..=2 * step {
                for velocity in [-1800, -720, -80, 0, 80, 720, 1800] {
                    let c = AlignedCoast::new(from, velocity, step, 1000, false);
                    assert_eq!(c.position(1000), from);
                    assert_eq!(c.destination().rem_euclid(step), 0);
                    assert!(c.until <= 1280);
                    let mut previous = c.position(1000);
                    for now in 1001..=1280 {
                        let value = c.position(now);
                        assert!((value - from).abs() <= 2 * step);
                        assert!((value - previous).abs() <= 3, "no jump at phase boundaries");
                        previous = value;
                    }
                    assert_eq!(c.position(1280), c.destination());
                    assert_eq!(c.position(9000), c.destination(), "skipped final frame");
                    assert!(!c.active(c.until));
                    if c.until > 1000 {
                        assert!(c.active(c.until - 1));
                        assert!(c.final_frame(c.until, c.until - 1));
                        assert!(!c.final_frame(c.until + 1, c.until));
                    }
                    let low = AlignedCoast::new(from, velocity, step, 1000, true);
                    assert_eq!(low.position(1000), AlignedCoast::aligned(from, step));
                    assert!(!low.active(1000));
                }
            }
        }
        assert!(core::mem::size_of::<AlignedCoast>() <= 48);
    }
    #[test]
    fn coast_is_signed_decelerating_bounded_and_finishes_once() {
        for velocity in [80, 240, 720, 1800, i32::MAX] {
            let c = Coast::new(velocity, 178, 1000).unwrap();
            let reverse = Coast::new(-velocity, 178, 1000).unwrap();
            assert!(c.duration <= 280);
            assert!(c.distance > 0 && c.distance <= 178);
            assert_eq!(c.displacement(999), 0);
            assert_eq!(c.displacement(1000), 0);
            let mut previous = 0;
            for now in 1001..=1400 {
                let value = c.displacement(now);
                assert!(value >= previous && value <= c.distance);
                assert_eq!(reverse.displacement(now), -value);
                previous = value;
            }
            let half = c.displacement(1000 + u64::from(c.duration) / 2);
            assert!(half >= c.distance * 3 / 4 - 1, "slower second half");
            let until = c.until();
            assert!(c.active(until - 1));
            assert!(!c.active(until));
            assert_eq!(c.displacement(until), c.distance);
        }
        for velocity in [-79, 0, 79] {
            assert!(Coast::new(velocity, 178, 0).is_none());
        }
        assert!(Coast::new(1800, 0, 0).is_none());
        assert!(Coast::new(1800, -1, 0).is_none());
        assert_eq!(Coast::new(1800, 8, 0).unwrap().distance, 7);
        assert!(core::mem::size_of::<Coast>() <= 16);
    }
    #[test]
    fn cadence_duplicates_pause_and_reversal() {
        for interval in [4, 8, 16, 20, 40, 80] {
            let mut h = History::new(0, 0);
            for at in (interval..=80).step_by(interval as usize) {
                h.observe(at as i32, at);
            }
            assert_eq!(h.velocity(80, 3000), 1000);
            assert_eq!(h.velocity(181, 3000), 0);
            h.observe(64, 96);
            assert_eq!(h.velocity(96, 3000), -1000);
        }
        let mut h = History::new(0, 10);
        h.observe(40, 10);
        assert_eq!(h.velocity(10, 3000), 0);
        h.observe(80, 200);
        assert_eq!(h.velocity(200, 3000), 0);
    }
}
