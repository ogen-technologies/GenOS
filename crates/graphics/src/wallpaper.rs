//! Public wallpaper sampling pose. The same retained textures serve all pages.
//! No animation clock or pixel storage: the launcher supplies its own Q10 pose.
pub const MAX_X: i32 = 18;
pub const MAX_Y: i32 = 6;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Offset {
    pub x: i32,
    pub y: i32,
}
impl Offset {
    pub fn page(position: i32, reduced: bool) -> Self {
        if reduced {
            return Self::default();
        }
        let p = (position.clamp(0, 2048) - 1024).clamp(-1024, 1024);
        Self {
            x: p * MAX_X / 1024,
            y: p * p / 1024 * MAX_Y / 1024,
        }
    }
    pub fn bounded(self) -> Self {
        Self {
            x: self.x.clamp(-MAX_X, MAX_X),
            y: self.y.clamp(-MAX_Y, MAX_Y),
        }
    }
}
