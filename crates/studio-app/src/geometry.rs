//! Public logical geometry, shared by scene generation and pointer capture.
use gen_studio::{Error, Result};
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}
impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= i32::from(self.x)
            && y >= i32::from(self.y)
            && x < i32::from(self.x) + i32::from(self.w)
            && y < i32::from(self.y) + i32::from(self.h)
    }
    pub fn translate(self, x: u16, y: u16) -> Result<Self> {
        Ok(Self {
            x: self.x.checked_add(x).ok_or(Error::Capacity)?,
            y: self.y.checked_add(y).ok_or(Error::Capacity)?,
            ..self
        })
    }
    pub fn bounds(self) -> gen_uix::Bounds {
        gen_uix::Bounds::new(self.x, self.y, self.w, self.h)
    }
}
impl From<gen_project_runtime::layout::Rect> for Rect {
    fn from(r: gen_project_runtime::layout::Rect) -> Self {
        Self::new(r.x, r.y, r.width, r.height)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub toolbar: Rect,
    pub tabs: Option<Rect>,
    pub canvas: Rect,
    pub tree: Rect,
    pub properties: Rect,
    pub status: Rect,
    pub previous: Rect,
    pub next: Rect,
    pub desktop: bool,
}
impl Layout {
    pub fn new(width: u16, height: u16) -> Result<Self> {
        if !(320..=1600).contains(&width) || !(320..=1200).contains(&height) {
            return Err(Error::Unsupported);
        }
        let desktop = width >= 960;
        let top = if desktop { 68 } else { 132 };
        let h = height - top - 80;
        let content = Rect::new(12, top, width - 24, h);
        let (tree, canvas, properties) = if desktop {
            let tree = Rect::new(12, top, 184, h);
            let properties = Rect::new(width - 252, top, 240, h);
            (tree, Rect::new(208, top, width - 476, h), properties)
        } else {
            (content, content, content)
        };
        Ok(Self {
            toolbar: Rect::new(12, 8, width - 24, 44),
            tabs: (!desktop).then_some(Rect::new(12, 60, width - 24, 44)),
            canvas,
            tree,
            properties,
            status: Rect::new(12, height - 28, width - 24, 24),
            previous: Rect::new(canvas.x, top + h + 8, 44, 44),
            next: Rect::new(canvas.x + canvas.w - 44, top + h + 8, 44, 44),
            desktop,
        })
    }
    pub fn tool(self, index: u16) -> Rect {
        Rect::new(self.toolbar.x + index * 48, self.toolbar.y, 44, 44)
    }
    pub fn tab(self, index: u16) -> Rect {
        let r = self.tabs.unwrap_or_default();
        let w = r.w / 5;
        Rect::new(r.x + index * w, r.y, w, 44)
    }
}

/// Q16 point persists across viewport/scale changes without storing pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Anchor {
    pub x: u16,
    pub y: u16,
}
impl Anchor {
    pub const fn centered() -> Self {
        Self { x: 32767, y: 32767 }
    }
    pub fn from_point(x: i32, y: i32, width: u16, height: u16) -> Self {
        Self {
            x: (i64::from(x.clamp(0, i32::from(width))) * 65535 / i64::from(width.max(1))) as u16,
            y: (i64::from(y.clamp(0, i32::from(height))) * 65535 / i64::from(height.max(1))) as u16,
        }
    }
    pub fn point(self, width: u16, height: u16) -> [i32; 2] {
        [
            (u32::from(self.x) * u32::from(width) / 65535) as i32,
            (u32::from(self.y) * u32::from(height) / 65535) as i32,
        ]
    }
}
