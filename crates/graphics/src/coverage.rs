//! Conservative content bounds for retained transparent surfaces.
//! Recording is allocation-free; all commands still reach the original painter.
use crate::{Command, Painter, Rect};

pub struct SurfaceRecorder<'a> {
    painter: &'a mut dyn Painter,
    coverage: SurfaceCoverage,
}

const COLUMNS: usize = 8;
const ROWS: usize = 16;

/// Conservative occupancy of a retained surface. Sixteen bytes describe up to
/// 128 cells; iteration merges equal rows and adjacent cells without allocation.
/// Regions do not overlap, so translucent content is never blended twice.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceCoverage {
    viewport: Rect,
    bounds: Option<Rect>,
    rows: [u8; ROWS],
}
impl SurfaceCoverage {
    fn new(viewport: Rect) -> Self {
        Self {
            viewport,
            bounds: None,
            rows: [0; ROWS],
        }
    }
    fn cell(&self) -> (i64, i64) {
        (
            (i64::from(self.viewport.w.max(1)) + COLUMNS as i64 - 1) / COLUMNS as i64,
            (i64::from(self.viewport.h.max(1)) + ROWS as i64 - 1) / ROWS as i64,
        )
    }
    /// Includes a logical-pixel guard for bilinear filtering at >= 1x density.
    /// The retained surface itself must still be completely cleared on rebuild.
    pub fn bounds(&self) -> Option<Rect> {
        self.bounds.map(|r| self.guarded(r))
    }
    fn guarded(&self, r: Rect) -> Rect {
        let left = (i64::from(r.x) - 1).max(i64::from(self.viewport.x));
        let top = (i64::from(r.y) - 1).max(i64::from(self.viewport.y));
        let right = (i64::from(r.x) + i64::from(r.w) + 1)
            .min(i64::from(self.viewport.x) + i64::from(self.viewport.w));
        let bottom = (i64::from(r.y) + i64::from(r.h) + 1)
            .min(i64::from(self.viewport.y) + i64::from(self.viewport.h));
        Rect::new(
            left as i32,
            top as i32,
            (right - left) as i32,
            (bottom - top) as i32,
        )
    }
    pub fn regions(&self) -> Regions<'_> {
        Regions {
            coverage: self,
            row: 0,
            end: 0,
            remaining: 0,
        }
    }
    fn include(&mut self, bounds: Rect) {
        let bounds = bounds.intersection(self.viewport);
        if bounds.w <= 0 || bounds.h <= 0 {
            return;
        }
        let guarded = self.guarded(bounds);
        let (width, height) = self.cell();
        let left = i64::from(guarded.x) - i64::from(self.viewport.x);
        let top = i64::from(guarded.y) - i64::from(self.viewport.y);
        let first = (left / width) as usize;
        let last = ((left + i64::from(guarded.w) - 1) / width) as usize;
        let mask = (((1u16 << (last - first + 1)) - 1) << first) as u8;
        let first_row = (top / height) as usize;
        let last_row = ((top + i64::from(guarded.h) - 1) / height) as usize;
        for row in &mut self.rows[first_row..=last_row] {
            *row |= mask;
        }
        self.bounds = Some(if let Some(old) = self.bounds {
            let left = old.x.min(bounds.x);
            let top = old.y.min(bounds.y);
            let right = (i64::from(old.x) + i64::from(old.w))
                .max(i64::from(bounds.x) + i64::from(bounds.w));
            let bottom = (i64::from(old.y) + i64::from(old.h))
                .max(i64::from(bounds.y) + i64::from(bounds.h));
            // Both rectangles are clipped to the same bounded viewport.
            Rect::new(
                left,
                top,
                (right - i64::from(left)) as i32,
                (bottom - i64::from(top)) as i32,
            )
        } else {
            bounds
        });
    }
}

/// At most four horizontal runs per row: 64 rectangles even for a checkerboard.
pub struct Regions<'a> {
    coverage: &'a SurfaceCoverage,
    row: usize,
    end: usize,
    remaining: u8,
}
impl Iterator for Regions<'_> {
    type Item = Rect;
    fn next(&mut self) -> Option<Rect> {
        if self.end == 0
            && (self
                .coverage
                .viewport
                .x
                .checked_add(self.coverage.viewport.w)
                .is_none()
                || self
                    .coverage
                    .viewport
                    .y
                    .checked_add(self.coverage.viewport.h)
                    .is_none())
        {
            // Rect supports i64 end points, but a split's new origin must fit
            // i32. Keep the unsplit conservative bounds for extreme viewports.
            self.end = ROWS;
            return self.coverage.bounds();
        }
        while self.remaining == 0 {
            self.row = self.end;
            if self.row == ROWS {
                return None;
            }
            self.remaining = self.coverage.rows[self.row];
            self.end = self.row + 1;
            while self.end < ROWS && self.coverage.rows[self.end] == self.remaining {
                self.end += 1;
            }
        }
        let start = self.remaining.trailing_zeros();
        let count = (self.remaining >> start).trailing_ones();
        self.remaining &= !((((1u16 << count) - 1) << start) as u8);
        let (width, height) = self.coverage.cell();
        let viewport = self.coverage.viewport;
        // Intersect in i64: the last cell can extend beyond an i32 viewport edge.
        let bounds = self.coverage.bounds()?;
        let left = (i64::from(viewport.x) + i64::from(start) * width).max(i64::from(bounds.x));
        let top = (i64::from(viewport.y) + self.row as i64 * height).max(i64::from(bounds.y));
        let right = (i64::from(viewport.x) + i64::from(start + count) * width)
            .min(i64::from(bounds.x) + i64::from(bounds.w));
        let bottom = (i64::from(viewport.y) + self.end as i64 * height)
            .min(i64::from(bounds.y) + i64::from(bounds.h));
        Some(Rect::new(
            left as i32,
            top as i32,
            (right - left) as i32,
            (bottom - top) as i32,
        ))
    }
}

impl<'a> SurfaceRecorder<'a> {
    pub fn new(painter: &'a mut dyn Painter, viewport: Rect) -> Self {
        Self {
            painter,
            coverage: SurfaceCoverage::new(viewport),
        }
    }
    pub fn bounds(&self) -> Option<Rect> {
        self.coverage.bounds()
    }
    pub fn coverage(&self) -> SurfaceCoverage {
        self.coverage
    }
}
impl Painter for SurfaceRecorder<'_> {
    fn push(&mut self, command: Command) {
        match command {
            Command::Draw(draw) if draw.alpha != 0 => {
                self.coverage.include(draw.bounds.intersection(draw.clip));
            }
            Command::Draw(_) => {}
            // Unknown/non-drawing operations must never lead to underdraw.
            _ => self.coverage.include(self.coverage.viewport),
        }
        self.painter.push(command);
    }
}
