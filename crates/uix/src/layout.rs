//! Checked content-local layout. Insets are applied once by the OS.
//! Exhaustion returns None; no wrapping, allocation or hidden resizing.
use crate::Bounds;

pub struct Row {
    bounds: Bounds,
    gap: u16,
    used: u32,
}
pub struct Column {
    bounds: Bounds,
    gap: u16,
    used: u32,
}
impl Row {
    pub const fn new(bounds: Bounds, gap: u16) -> Self {
        Self {
            bounds,
            gap,
            used: 0,
        }
    }
    pub fn take(&mut self, width: u16) -> Option<Bounds> {
        let [x, y, w, h] = self.bounds.rect;
        let end = self.used.checked_add(u32::from(width))?;
        if width == 0 || end > u32::from(w) || u32::from(x) + end > u32::from(u16::MAX) {
            return None;
        }
        let result = Bounds {
            rect: [(u32::from(x) + self.used) as u16, y, width, h],
            flags: self.bounds.flags,
        };
        self.used = end + u32::from(self.gap);
        Some(result)
    }
}
impl Column {
    pub const fn new(bounds: Bounds, gap: u16) -> Self {
        Self {
            bounds,
            gap,
            used: 0,
        }
    }
    pub fn take(&mut self, height: u16) -> Option<Bounds> {
        let [x, y, w, h] = self.bounds.rect;
        let end = self.used.checked_add(u32::from(height))?;
        if height == 0 || end > u32::from(h) || u32::from(y) + end > u32::from(u16::MAX) {
            return None;
        }
        let result = Bounds {
            rect: [x, (u32::from(y) + self.used) as u16, w, height],
            flags: self.bounds.flags,
        };
        self.used = end + u32::from(self.gap);
        Some(result)
    }
}
pub struct Grid {
    bounds: Bounds,
    cell: [u16; 2],
    gap: [u16; 2],
    columns: u16,
}
impl Grid {
    pub const fn new(bounds: Bounds, cell: [u16; 2], gap: [u16; 2], columns: u16) -> Self {
        Self {
            bounds,
            cell,
            gap,
            columns,
        }
    }
    pub fn cell(&self, index: u16) -> Option<Bounds> {
        if self.columns == 0 || self.cell.contains(&0) {
            return None;
        }
        let [x, y, w, h] = self.bounds.rect;
        let dx = u32::from(index % self.columns)
            .checked_mul(u32::from(self.cell[0]) + u32::from(self.gap[0]))?;
        let dy = u32::from(index / self.columns)
            .checked_mul(u32::from(self.cell[1]) + u32::from(self.gap[1]))?;
        let right = dx.checked_add(u32::from(self.cell[0]))?;
        let bottom = dy.checked_add(u32::from(self.cell[1]))?;
        if right > u32::from(w)
            || bottom > u32::from(h)
            || u32::from(x) + right > u32::from(u16::MAX)
            || u32::from(y) + bottom > u32::from(u16::MAX)
        {
            return None;
        }
        Some(Bounds {
            rect: [
                u16::try_from(u32::from(x) + dx).ok()?,
                u16::try_from(u32::from(y) + dy).ok()?,
                self.cell[0],
                self.cell[1],
            ],
            flags: self.bounds.flags,
        })
    }
}
