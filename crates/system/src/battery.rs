//! Bounded voltage-only state-of-charge estimation. A board supplies its cell
//! reference curve. Load, temperature and aging still require a real fuel gauge.
#[derive(Clone, Copy)]
pub struct Point {
    pub millivolts: u16,
    pub percent: u8,
}
pub struct Curve<'a>(&'a [Point]);
impl<'a> Curve<'a> {
    pub fn new(points: &'a [Point]) -> Option<Self> {
        if points.len() < 2
            || points.len() > 128
            || points
                .iter()
                .any(|p| !(2500..=4600).contains(&p.millivolts) || p.percent > 100)
            || points
                .windows(2)
                .any(|p| p[0].millivolts <= p[1].millivolts || p[0].percent < p[1].percent)
        {
            return None;
        }
        Some(Self(points))
    }
    pub fn percent(&self, millivolts: u16) -> u8 {
        for pair in self.0.windows(2) {
            let (high, low) = (pair[0], pair[1]);
            if millivolts >= high.millivolts {
                return high.percent;
            }
            if millivolts >= low.millivolts {
                let span = u32::from(high.millivolts - low.millivolts);
                let delta =
                    u32::from(millivolts - low.millivolts) * u32::from(high.percent - low.percent);
                return low.percent + ((delta + span / 2) / span) as u8;
            }
        }
        self.0[self.0.len() - 1].percent
    }
}
pub struct Estimator {
    filtered: Option<u32>,
    level: Option<u8>,
    external: Option<bool>,
}
impl Default for Estimator {
    fn default() -> Self {
        Self::new()
    }
}
impl Estimator {
    pub const fn new() -> Self {
        Self {
            filtered: None,
            level: None,
            external: None,
        }
    }
    pub fn observe(&mut self, curve: &Curve<'_>, mv: u16, external: Option<bool>) -> Option<u8> {
        if !(2500..=4600).contains(&mv) {
            return None;
        }
        // Q8 exponential smoothing, reset on cable changes. Two percentage
        // points of hysteresis prevent a noisy conversion animating the header.
        let v = u32::from(mv) * 256;
        let filtered = match self.filtered.filter(|_| self.external == external) {
            Some(old) => (old * 3 + v + 2) / 4,
            None => v,
        };
        self.filtered = Some(filtered);
        self.external = external;
        let next = curve.percent(((filtered + 128) / 256) as u16);
        if self
            .level
            .is_none_or(|old| old.abs_diff(next) >= 2 || next == 0 || next == 100)
        {
            self.level = Some(next);
        }
        self.level
    }
}
