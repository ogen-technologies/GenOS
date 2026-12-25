//! Declarative animation. No wall clock, allocation, or timer ownership here.
use crate::*;

pub const INSTANCE_LIMIT: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Property {
    Transform,
    Opacity,
    Fill,
    Path,
    Rotation,
}
impl Property {
    pub(crate) fn conflicts(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::Transform, Self::Rotation) | (Self::Rotation, Self::Transform)
            )
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalcMode {
    Linear,
    Discrete,
    Spline,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Transform(Transform),
    Scalar(i32),
    Color(u32),
    Path(Vec<Edge>),
    Rotation([i32; 3]),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    pub time: u16,
    pub value: Value,
    pub spline: [u16; 4],
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    pub target: u16,
    pub property: Property,
    pub begin_ms: u32,
    pub duration_ms: u32,
    /// Zero denotes an indefinite decorative loop.
    pub repeat: u16,
    pub freeze: bool,
    pub mode: CalcMode,
    pub keys: Vec<Key>,
}
impl Track {
    pub(crate) fn validate(&self, d: &Document) -> Result<(), Error> {
        let command = d
            .commands
            .get(usize::from(self.target))
            .ok_or(Error::Reference)?;
        if self.duration_ms == 0
            || self.duration_ms > 86_400_000
            || self.begin_ms > 86_400_000
            || self.keys.is_empty()
            || self.keys.len() > KEY_LIMIT
        {
            return Err(Error::Capacity);
        }
        if self.keys[0].time != 0
            || (self.keys.len() > 1 && self.keys.last().map(|k| k.time) != Some(u16::MAX))
            || self.keys.windows(2).any(|p| p[0].time >= p[1].time)
        {
            return Err(Error::Invalid);
        }
        for k in &self.keys {
            match (&k.value, self.property, command) {
                (Value::Rotation(v), Property::Rotation, Command::Push { .. })
                    if v[0].unsigned_abs() <= 8192 * 65536
                        && v[1..]
                            .iter()
                            .all(|v| v.unsigned_abs() <= COORD_LIMIT as u32) => {}
                (Value::Transform(t), Property::Transform, Command::Push { .. }) => {
                    validate_transform(*t)?
                }
                (
                    Value::Scalar(n),
                    Property::Opacity,
                    Command::Push { .. } | Command::Fill { .. },
                ) if (0..=255).contains(n) => {}
                (
                    Value::Color(_),
                    Property::Fill,
                    Command::Fill {
                        paint: Paint::Solid(_),
                        ..
                    },
                ) => {}
                (Value::Path(edges), Property::Path, Command::Fill { path, .. }) => {
                    if edges.len() != d.paths[usize::from(*path)].edges.len() {
                        return Err(Error::Topology);
                    }
                    for edge in edges {
                        for p in [edge.from, edge.to] {
                            if p.x.unsigned_abs() > COORD_LIMIT as u32
                                || p.y.unsigned_abs() > COORD_LIMIT as u32
                            {
                                return Err(Error::Invalid);
                            }
                        }
                    }
                }
                _ => return Err(Error::Invalid),
            }
        }
        Ok(())
    }
    pub fn interval(&self, time_ms: u64, reduced_motion: bool) -> Option<(&Value, &Value, u16)> {
        if reduced_motion {
            if self.repeat != 0 && !self.freeze {
                return None;
            }
            let k = if self.repeat == 0 {
                &self.keys[0]
            } else {
                self.keys.last()?
            };
            return Some((&k.value, &k.value, 0));
        }
        if time_ms < u64::from(self.begin_ms) {
            return None;
        }
        let elapsed = time_ms - u64::from(self.begin_ms);
        let duration = u64::from(self.duration_ms);
        let end = self.repeat != 0 && elapsed >= duration * u64::from(self.repeat);
        if end && !self.freeze {
            return None;
        }
        let phase = if reduced_motion {
            if self.repeat == 0 { 0 } else { u16::MAX }
        } else if end {
            u16::MAX
        } else {
            ((elapsed % duration) * 65535 / duration) as u16
        };
        let i = self
            .keys
            .partition_point(|k| k.time <= phase)
            .saturating_sub(1);
        let a = &self.keys[i];
        let b = &self.keys[(i + 1).min(self.keys.len() - 1)];
        let ratio = if self.mode == CalcMode::Discrete || a.time == b.time {
            0
        } else {
            ((u32::from(phase - a.time) * 65535) / u32::from(b.time - a.time)) as u16
        };
        let ratio = if self.mode == CalcMode::Spline {
            spline(ratio, a.spline)
        } else {
            ratio
        };
        Some((&a.value, &b.value, ratio))
    }
    pub fn next_deadline(&self, time_ms: u64, reduced_motion: bool, frame_ms: u64) -> Option<u64> {
        if reduced_motion {
            return None;
        }
        let start = u64::from(self.begin_ms);
        if time_ms < start {
            return Some(start);
        }
        let end = start + u64::from(self.duration_ms) * u64::from(self.repeat);
        if self.repeat != 0 && time_ms >= end {
            return None;
        }
        if self.keys.windows(2).all(|p| p[0].value == p[1].value) {
            return (self.repeat != 0 && !self.freeze).then_some(end);
        }
        let next = time_ms.saturating_add(frame_ms.max(1));
        Some(if self.repeat == 0 {
            next
        } else {
            next.min(end)
        })
    }
}
pub(crate) fn lerp(a: i32, b: i32, t: u16) -> i32 {
    (i64::from(a) + (i64::from(b) - i64::from(a)) * i64::from(t) / 65535) as i32
}
pub(crate) fn color(a: u32, b: u32, t: u16) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16, 24] {
        out |= (lerp(((a >> shift) & 255) as i32, ((b >> shift) & 255) as i32, t) as u32) << shift;
    }
    out
}
fn bezier(t: u16, a: u16, b: u16) -> u16 {
    let t = i128::from(t);
    let r = 65535 - t;
    ((3 * r * r * t * i128::from(a) + 3 * r * t * t * i128::from(b) + t * t * t * 65535)
        / (65535i128.pow(3))) as u16
}
fn spline(x: u16, p: [u16; 4]) -> u16 {
    let mut low = 0u16;
    let mut high = u16::MAX;
    for _ in 0..16 {
        let mid = low + ((u32::from(high) - u32::from(low)) / 2) as u16;
        if bezier(mid, p[0], p[2]) < x {
            low = mid.saturating_add(1);
        } else {
            high = mid;
        }
    }
    bezier(high, p[1], p[3])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Play,
    Pause,
    Resume,
    Seek(u32),
    Stop,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Clock {
    elapsed: u64,
    anchor: u64,
    running: bool,
    visible: bool,
}
impl Clock {
    pub fn control(&mut self, control: Control, now: u64) {
        self.elapsed = self.time(now);
        self.anchor = now;
        match control {
            Control::Play => {
                self.elapsed = 0;
                self.running = true;
            }
            Control::Pause => self.running = false,
            Control::Resume => self.running = true,
            Control::Seek(t) => self.elapsed = u64::from(t),
            Control::Stop => {
                self.elapsed = 0;
                self.running = false;
            }
        }
    }
    pub fn set_visible(&mut self, visible: bool, now: u64) {
        if self.visible == visible {
            return;
        }
        self.elapsed = self.time(now);
        self.anchor = now;
        self.visible = visible;
    }
    pub fn time(&self, now: u64) -> u64 {
        if self.running && self.visible {
            self.elapsed.saturating_add(now.saturating_sub(self.anchor))
        } else {
            self.elapsed
        }
    }
    pub fn next_deadline(
        &self,
        d: &Document,
        now: u64,
        reduced: bool,
        frame_ms: u64,
    ) -> Option<u64> {
        if !self.running || !self.visible {
            return None;
        }
        let time = self.time(now);
        d.tracks
            .iter()
            .filter_map(|t| t.next_deadline(time, reduced, frame_ms))
            .min()
            .map(|n| now.saturating_add(n.saturating_sub(time)))
    }
}

// Quarter-wave Q16 table; interpolate angle, never matrix coefficients.
const SIN: [i32; 91] = [
    0, 1144, 2287, 3430, 4572, 5712, 6850, 7987, 9121, 10252, 11380, 12505, 13626, 14742, 15855,
    16962, 18064, 19161, 20252, 21336, 22415, 23486, 24550, 25607, 26656, 27697, 28729, 29753,
    30767, 31772, 32768, 33754, 34729, 35693, 36647, 37590, 38521, 39441, 40348, 41243, 42126,
    42995, 43852, 44695, 45525, 46341, 47143, 47930, 48703, 49461, 50203, 50931, 51643, 52339,
    53020, 53684, 54332, 54963, 55578, 56175, 56756, 57319, 57865, 58393, 58903, 59396, 59870,
    60326, 60764, 61183, 61584, 61966, 62328, 62672, 62997, 63303, 63589, 63856, 64104, 64332,
    64540, 64729, 64898, 65048, 65177, 65287, 65376, 65446, 65496, 65526, 65536,
];
fn sine(angle: i32) -> i32 {
    let a = i64::from(angle).rem_euclid(360 * 65536);
    let half = a >= 180 * 65536;
    let a = a % (180 * 65536);
    let a = if a > 90 * 65536 { 180 * 65536 - a } else { a };
    let i = (a / 65536) as usize;
    let f = a % 65536;
    let value =
        i64::from(SIN[i]) + (i64::from(SIN[(i + 1).min(90)]) - i64::from(SIN[i])) * f / 65536;
    if half { -(value as i32) } else { value as i32 }
}
pub(crate) fn rotation([angle, x, y]: [i32; 3]) -> Result<Transform, Error> {
    let s = sine(angle);
    let c = sine(angle.checked_add(90 * 65536).ok_or(Error::Capacity)?);
    let mut t = Transform([c, s, -s, c, 0, 0]);
    let p = t.apply(Point::new(x, y))?;
    t.0[4] = x.checked_sub(p.x).ok_or(Error::Capacity)?;
    t.0[5] = y.checked_sub(p.y).ok_or(Error::Capacity)?;
    Ok(t)
}
