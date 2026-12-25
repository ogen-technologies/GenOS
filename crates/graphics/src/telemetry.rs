//! Fixed-size histograms. Percentiles are bucket upper bounds, not exact samples.
const LIMITS: [u64; 16] = [
    125,
    250,
    500,
    1000,
    2000,
    3000,
    4000,
    6000,
    8333,
    12000,
    16667,
    25000,
    33334,
    66667,
    125000,
    u64::MAX,
];
#[derive(Clone, Copy, Default)]
pub struct Distribution {
    buckets: [u64; 16],
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
}
impl Distribution {
    pub fn record(&mut self, us: u64) {
        let i = LIMITS.iter().position(|limit| us <= *limit).unwrap_or(15);
        self.buckets[i] = self.buckets[i].saturating_add(1);
        self.count = self.count.saturating_add(1);
        self.total_us = self.total_us.saturating_add(us);
        self.max_us = self.max_us.max(us);
    }
    pub fn mean(&self) -> u64 {
        self.total_us / self.count.max(1)
    }
    pub fn percentile_upper(&self, percent: u64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let wanted = self
            .count
            .saturating_mul(percent.clamp(1, 100))
            .div_ceil(100);
        let mut n = 0u64;
        for (i, count) in self.buckets.iter().enumerate() {
            n = n.saturating_add(*count);
            if n >= wanted {
                return LIMITS[i].min(self.max_us);
            }
        }
        self.max_us
    }
}
#[derive(Default)]
pub struct FrameStats {
    pub prepare: Distribution,
    pub encode: Distribution,
    pub lateness: Distribution,
    pub transfer: Distribution,
    pub submit: Distribution,
    pub completion: Distribution,
    pub input_to_submit: Distribution,
    pub prepared_age: Distribution,
    pub accounting: Distribution,
    pub overlapped_preparations: u64,
    pub discarded_preparations: u64,
    pub commands: u64,
    pub max_commands: usize,
    pub layer_clears: u64,
    pub blurs: u64,
    /// Sum of clipped logical draw rectangles, including overdraw. This is
    /// work geometry, not measured shaded fragments or presented pixels.
    pub clipped_area: u64,
    pub backpressure: u64,
    pub rejected: u64,
    pub transport_requests: u64,
    pub transport_notifications: u64,
}
/// Fixed summary computed once while preparing commands, before GPU publication.
/// Committing it cannot walk command memory or delay an already running GPU.
#[derive(Clone, Copy, Default)]
pub struct CommandWork {
    pub commands: usize,
    pub layer_clears: u64,
    pub blurs: u64,
    pub clipped_area: u64,
}
impl CommandWork {
    pub fn measure(commands: &[crate::Command]) -> Self {
        let mut work = Self {
            commands: commands.len(),
            ..Self::default()
        };
        for command in commands {
            match command {
                crate::Command::Begin { .. } => work.layer_clears += 1,
                crate::Command::Blur { .. } => work.blurs += 1,
                crate::Command::Draw(draw) => {
                    let clip = draw.bounds.intersection(draw.clip);
                    work.clipped_area = work
                        .clipped_area
                        .saturating_add(clip.w.max(0) as u64 * clip.h.max(0) as u64);
                }
            }
        }
        work
    }
}
impl FrameStats {
    pub fn record_work(&mut self, work: CommandWork) {
        self.commands = self.commands.saturating_add(work.commands as u64);
        self.max_commands = self.max_commands.max(work.commands);
        self.layer_clears = self.layer_clears.saturating_add(work.layer_clears);
        self.blurs = self.blurs.saturating_add(work.blurs);
        self.clipped_area = self.clipped_area.saturating_add(work.clipped_area);
    }
}
