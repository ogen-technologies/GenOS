//! Shared display/input transform. Letterbox margins never become UI targets.
pub struct Viewport {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    logical_width: usize,
    logical_height: usize,
    native_width: usize,
    native_height: usize,
}
impl Viewport {
    pub const fn fit(
        width: usize,
        height: usize,
        logical_width: usize,
        logical_height: usize,
    ) -> Option<Self> {
        let mut i = 0;
        let dimensions = [width, height, logical_width, logical_height];
        while i < dimensions.len() {
            if dimensions[i] == 0 || dimensions[i] > 8192 {
                return None;
            }
            i += 1;
        }
        let (w, h) = if width * logical_height <= height * logical_width {
            (width, logical_height * width / logical_width)
        } else {
            (logical_width * height / logical_height, height)
        };
        let w = if w == 0 { 1 } else { w };
        let h = if h == 0 { 1 } else { h };
        Some(Self {
            left: (width - w) / 2,
            top: (height - h) / 2,
            width: w,
            height: h,
            logical_width,
            logical_height,
            native_width: width,
            native_height: height,
        })
    }
    pub fn logical_point(&self, x: u32, y: u32) -> Option<(i32, i32)> {
        let x = x as usize;
        let y = y as usize;
        if x < self.left
            || y < self.top
            || x >= self.left + self.width
            || y >= self.top + self.height
        {
            return None;
        }
        Some((
            ((x - self.left) * self.logical_width / self.width) as i32,
            ((y - self.top) * self.logical_height / self.height) as i32,
        ))
    }
    /// Continue a captured drag through letterboxing, without creating a new
    /// input target there. Invalid physical coordinates still fail closed.
    pub fn logical_drag_point(&self, x: u32, y: u32) -> Option<(i32, i32)> {
        if x as usize >= self.native_width || y as usize >= self.native_height {
            return None;
        }
        self.logical_point(
            (x as usize).clamp(self.left, self.left + self.width - 1) as u32,
            (y as usize).clamp(self.top, self.top + self.height - 1) as u32,
        )
    }
}
