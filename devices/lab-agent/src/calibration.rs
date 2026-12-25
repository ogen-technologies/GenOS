//! Five explicit targets, stable samples, release gates and independent checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: u16,
    pub y: u16,
}
impl Point {
    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }
}

pub struct Affine {
    x: [i64; 3],
    y: [i64; 3],
    denominator: i64,
}
impl Affine {
    pub fn fit(raw: [Point; 3], targets: [Point; 3]) -> Option<Self> {
        if raw.iter().any(|p| p.x > 4095 || p.y > 4095)
            || targets.iter().any(|p| p.x > 8191 || p.y > 8191)
        {
            return None;
        }
        let [a, b, c] = raw.map(|p| (i64::from(p.x), i64::from(p.y)));
        let mut d = a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1);
        if d.abs() < 1024 {
            return None;
        }
        let coefficients = |values: [u16; 3]| {
            let [u, v, w] = values.map(i64::from);
            [
                u * (b.1 - c.1) + v * (c.1 - a.1) + w * (a.1 - b.1),
                u * (c.0 - b.0) + v * (a.0 - c.0) + w * (b.0 - a.0),
                u * (b.0 * c.1 - c.0 * b.1)
                    + v * (c.0 * a.1 - a.0 * c.1)
                    + w * (a.0 * b.1 - b.0 * a.1),
            ]
        };
        let mut x = coefficients(targets.map(|p| p.x));
        let mut y = coefficients(targets.map(|p| p.y));
        if d < 0 {
            d = -d;
            x = x.map(|v| -v);
            y = y.map(|v| -v);
        }
        Some(Self {
            x,
            y,
            denominator: d,
        })
    }
    pub fn project(&self, p: Point) -> Option<(i32, i32)> {
        if p.x > 4095 || p.y > 4095 {
            return None;
        }
        let eval = |a: [i64; 3]| {
            ((a[0] * i64::from(p.x) + a[1] * i64::from(p.y) + a[2] + self.denominator / 2)
                .div_euclid(self.denominator)) as i32
        };
        Some((eval(self.x), eval(self.y)))
    }
    pub fn map(&self, p: Point, width: u16, height: u16) -> Option<Point> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return None;
        }
        let (x, y) = self.project(p)?;
        if x < -16 || y < -16 || x >= i32::from(width) + 16 || y >= i32::from(height) + 16 {
            return None;
        }
        Some(Point::new(
            x.clamp(0, i32::from(width) - 1) as u16,
            y.clamp(0, i32::from(height) - 1) as u16,
        ))
    }
    pub fn residual_sq(&self, raw: Point, target: Point) -> Option<u32> {
        let (x, y) = self.project(raw)?;
        let dx = i64::from(x) - i64::from(target.x);
        let dy = i64::from(y) - i64::from(target.y);
        u32::try_from(dx * dx + dy * dy).ok()
    }
    pub fn coefficients(&self) -> ([i64; 3], [i64; 3], i64) {
        (self.x, self.y, self.denominator)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub index: usize,
    pub progress: u8,
    pub ready: bool,
    pub retries: u32,
}
struct Candidate {
    first: Point,
    sum_x: u32,
    sum_y: u32,
    count: u32,
    began: u64,
}
pub struct Guide {
    targets: [Point; 5],
    anchors: [Point; 5],
    index: usize,
    candidate: Option<Candidate>,
    release_required: bool,
    mapping: Option<Affine>,
    retries: u32,
    residual_sq: u32,
    now: u64,
}
impl Guide {
    /// Immutable build-time profile. Recheck geometry and all five anchors;
    /// the board falls back to a fresh guide when a profile is invalid.
    pub fn from_profile(bytes: &[u8], width: u16, height: u16) -> Option<Self> {
        if bytes.len() != 32
            || &bytes[..8] != b"OGCAL01\0"
            || u16::from_le_bytes(bytes[8..10].try_into().ok()?) != width
            || u16::from_le_bytes(bytes[10..12].try_into().ok()?) != height
        {
            return None;
        }
        let mut guide = Self::new(width, height)?;
        for (target, raw) in guide.anchors.iter_mut().zip(bytes[12..].chunks_exact(4)) {
            *target = Point::new(
                u16::from_le_bytes(raw[..2].try_into().ok()?),
                u16::from_le_bytes(raw[2..].try_into().ok()?),
            );
        }
        guide.index = 5;
        guide.finish();
        guide.mapping.is_some().then_some(guide)
    }
    pub fn new(width: u16, height: u16) -> Option<Self> {
        if !(160..=8192).contains(&width) || !(160..=8192).contains(&height) {
            return None;
        }
        let x = width / 8;
        let y = height / 8;
        Some(Self {
            targets: [
                Point::new(x, y),
                Point::new(width - 1 - x, y),
                Point::new(x, height - 1 - y),
                Point::new(width - 1 - x, height - 1 - y),
                Point::new(width / 2, height / 2),
            ],
            anchors: [Point::new(0, 0); 5],
            index: 0,
            candidate: None,
            release_required: true,
            mapping: None,
            retries: 0,
            residual_sq: 0,
            now: 0,
        })
    }
    pub fn view(&self) -> View {
        let progress = self.candidate.as_ref().map_or(0, |c| {
            (self.now.saturating_sub(c.began).min(80) * 255 / 80)
                .min(u64::from(c.count.min(3)) * 85) as u8
        });
        View {
            index: self.index,
            progress,
            ready: self.mapping.is_some(),
            retries: self.retries,
        }
    }
    pub fn target(&self) -> Option<Point> {
        self.targets.get(self.index).copied()
    }
    pub fn anchor(&self, index: usize) -> Option<(Point, Point)> {
        (index < self.index).then(|| (self.anchors[index], self.targets[index]))
    }
    pub fn mapping(&self) -> Option<&Affine> {
        self.mapping.as_ref()
    }
    pub fn residual_sq(&self) -> u32 {
        self.residual_sq
    }
    pub fn invalidate(&mut self) {
        self.candidate = None;
        self.release_required = true;
    }
    pub fn feed(&mut self, samples: &[Point], now: u64) {
        self.now = now;
        if self.mapping.is_some() {
            return;
        }
        if samples.is_empty() {
            self.release_required = false;
            if let Some(c) = self.candidate.take()
                && c.count >= 3
                && now.saturating_sub(c.began) >= 60
            {
                self.anchors[self.index] =
                    Point::new((c.sum_x / c.count) as u16, (c.sum_y / c.count) as u16);
                self.index += 1;
                if self.index == 5 {
                    self.finish();
                }
            }
            return;
        }
        if samples.len() != 1 || samples[0].x > 4095 || samples[0].y > 4095 {
            self.invalidate();
            return;
        }
        if self.release_required {
            return;
        }
        let p = samples[0];
        let stable = self.candidate.as_ref().is_some_and(|c| {
            c.first.x.abs_diff(p.x) <= 20 && c.first.y.abs_diff(p.y) <= 20 && now >= c.began
        });
        if !stable {
            self.candidate = Some(Candidate {
                first: p,
                sum_x: 0,
                sum_y: 0,
                count: 0,
                began: now,
            });
        }
        let c = self.candidate.as_mut().unwrap();
        if c.count < 32 {
            c.sum_x += u32::from(p.x);
            c.sum_y += u32::from(p.y);
            c.count += 1;
        }
    }
    fn finish(&mut self) {
        let raw = [self.anchors[0], self.anchors[1], self.anchors[2]];
        let targets = [self.targets[0], self.targets[1], self.targets[2]];
        let Some(mapping) = Affine::fit(raw, targets) else {
            self.restart();
            return;
        };
        let mut residual = 0;
        for index in 3..5 {
            let Some(error) = mapping.residual_sq(self.anchors[index], self.targets[index]) else {
                self.restart();
                return;
            };
            if error > 32 * 32 {
                self.restart();
                return;
            }
            residual = residual.max(error);
        }
        self.residual_sq = residual;
        self.mapping = Some(mapping);
    }
    fn restart(&mut self) {
        self.index = 0;
        self.anchors.fill(Point::new(0, 0));
        self.retries = self.retries.saturating_add(1);
        self.invalidate();
    }
}
