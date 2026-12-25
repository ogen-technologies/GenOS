//! Nine-node credential recognizer, independent of display density and UI.
//! Coordinates use a 1024-unit grid pitch. Crossing a node counts even when
//! input reports are coalesced. Paths never implement Debug, Clone or Copy.
use super::Secret;
use crate::Error;
use zeroize::Zeroize;

pub struct Pattern {
    nodes: Secret,
    selected: u16,
    contact: Option<(i32, i32)>,
}
impl Default for Pattern {
    fn default() -> Self {
        Self::new()
    }
}
impl Pattern {
    pub const RADIUS: i32 = 256;
    pub const fn new() -> Self {
        Self {
            nodes: Secret::new(),
            selected: 0,
            contact: None,
        }
    }
    pub fn nodes(&self) -> &[u8] {
        self.nodes.as_bytes()
    }
    pub fn contact(&self) -> Option<(i32, i32)> {
        self.contact
    }
    pub fn active(&self) -> bool {
        self.contact.is_some()
    }
    pub const fn position(node: u8) -> (i32, i32) {
        ((node % 3) as i32 * 1024, (node / 3) as i32 * 1024)
    }
    fn midpoint(from: u8, to: u8) -> Option<u8> {
        let (x, y) = Self::position(from);
        let (tx, ty) = Self::position(to);
        let (dx, dy) = ((tx - x).abs(), (ty - y).abs());
        ((dx == 2048 && (dy == 0 || dy == 2048)) || (dy == 2048 && dx == 0))
            .then_some(((x + tx) / 2048 + (y + ty) / 2048 * 3) as u8)
    }
    pub fn valid(nodes: &[u8]) -> bool {
        if !(6..=9).contains(&nodes.len()) {
            return false;
        }
        let mut selected = 0u16;
        let mut previous = None;
        for &node in nodes {
            if node >= 9 || selected & (1 << node) != 0 {
                return false;
            }
            if let Some(from) = previous
                && Self::midpoint(from, node).is_some_and(|mid| selected & (1 << mid) == 0)
            {
                return false;
            }
            selected |= 1 << node;
            previous = Some(node);
        }
        true
    }
    fn add(&mut self, node: u8) {
        if self.selected & (1 << node) != 0 {
            return;
        }
        if let Some(&previous) = self.nodes.as_bytes().last()
            && let Some(mid) = Self::midpoint(previous, node)
            && self.selected & (1 << mid) == 0
        {
            let _ = self.nodes.push(mid);
            self.selected |= 1 << mid;
        }
        let _ = self.nodes.push(node);
        self.selected |= 1 << node;
    }
    fn bounded(x: i32, y: i32) -> bool {
        (-4096..=6144).contains(&x) && (-4096..=6144).contains(&y)
    }
    pub fn begin(&mut self, x: i32, y: i32) {
        self.clear();
        if !Self::bounded(x, y) {
            return;
        }
        self.contact = Some((x, y));
        self.motion(x, y);
    }
    pub fn motion(&mut self, x: i32, y: i32) {
        if !Self::bounded(x, y) {
            self.clear();
            return;
        }
        let Some((sx, sy)) = self.contact.replace((x, y)) else {
            self.contact = None;
            return;
        };
        let (dx, dy) = (i64::from(x - sx), i64::from(y - sy));
        let length = dx * dx + dy * dy;
        let mut crossed = [(i64::MAX, 0u8); 9];
        let mut count = 0;
        for node in 0..9 {
            if self.selected & (1 << node) != 0 {
                continue;
            }
            let (nx, ny) = Self::position(node);
            let (px, py) = (i64::from(nx - sx), i64::from(ny - sy));
            let t = (px * dx + py * dy).clamp(0, length);
            let radius = i64::from(Self::RADIUS).pow(2);
            let hit = if length == 0 {
                px * px + py * py <= radius
            } else {
                // Distance to the bounded segment, with no floating point or sqrt.
                if t == 0 {
                    px * px + py * py <= radius
                } else if t == length {
                    (px - dx).pow(2) + (py - dy).pow(2) <= radius
                } else {
                    (px * dy - py * dx).pow(2) <= radius * length
                }
            };
            if hit {
                crossed[count] = (t, node);
                count += 1;
            }
        }
        crossed[..count].sort_unstable();
        for &(_, node) in &crossed[..count] {
            self.add(node);
        }
    }
    pub fn finish(&mut self) -> Result<Secret, Error> {
        let valid = Self::valid(self.nodes());
        self.contact.zeroize();
        self.selected.zeroize();
        if valid {
            Ok(self.nodes.take())
        } else {
            self.nodes.clear();
            Err(Error::Invalid)
        }
    }
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.selected.zeroize();
        self.contact.zeroize();
    }
}
impl Drop for Pattern {
    fn drop(&mut self) {
        self.clear();
    }
}
