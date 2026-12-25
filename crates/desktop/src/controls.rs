//! Bounded, persistent free placement. Presentation never changes authority.
use crate::{SHORTCUT_CAPACITY, catalog::Control};

/// Public placement metadata only: 64 cells, including deliberate empty cells.
/// Tall or narrow viewports scroll to retained positions; no control is lost.
pub const GRID_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Favorite(usize),
    Grid(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Arrangement {
    favorites: [Option<Control>; SHORTCUT_CAPACITY],
    grid: [Option<Control>; GRID_CAPACITY],
}
impl Default for Arrangement {
    fn default() -> Self {
        Self::new()
    }
}
impl Arrangement {
    pub const fn new() -> Self {
        let mut grid = [None; GRID_CAPACITY];
        grid[0] = Some(Control::Bluetooth);
        grid[1] = Some(Control::Usb);
        grid[2] = Some(Control::Lock);
        grid[3] = Some(Control::Motion);
        grid[4] = Some(Control::Contrast);
        grid[5] = Some(Control::Privacy);
        grid[6] = Some(Control::Activity);
        grid[7] = Some(Control::EnergySaver);
        Self {
            favorites: [
                Some(Control::Wifi),
                Some(Control::Camera),
                Some(Control::Microphone),
                Some(Control::Location),
                Some(Control::Settings),
            ],
            grid,
        }
    }
    /// Migrate v1–v6 preferences, preserving their compact visible ordering.
    pub fn restore(
        favorites: [Option<Control>; SHORTCUT_CAPACITY],
        order: [Control; Control::ALL.len()],
    ) -> Option<Self> {
        if order
            .iter()
            .enumerate()
            .any(|(i, c)| order[..i].contains(c))
        {
            return None;
        }
        let mut grid = [None; GRID_CAPACITY];
        let mut at = 0;
        for control in order {
            if !favorites.contains(&Some(control)) {
                grid[at] = Some(control);
                at += 1;
            }
        }
        Self::restore_grid(favorites, grid)
    }
    pub fn restore_grid(
        favorites: [Option<Control>; SHORTCUT_CAPACITY],
        grid: [Option<Control>; GRID_CAPACITY],
    ) -> Option<Self> {
        if Control::ALL.into_iter().any(|control| {
            favorites
                .iter()
                .chain(grid.iter())
                .filter(|slot| **slot == Some(control))
                .count()
                != 1
        }) {
            return None;
        }
        Some(Self { favorites, grid })
    }
    pub fn favorites(&self) -> &[Option<Control>; SHORTCUT_CAPACITY] {
        &self.favorites
    }
    pub fn grid(&self) -> &[Option<Control>; GRID_CAPACITY] {
        &self.grid
    }
    pub fn pool(&self) -> impl Iterator<Item = Control> + '_ {
        self.grid.iter().flatten().copied()
    }
    pub fn pool_count(&self) -> usize {
        self.pool().count()
    }
    /// Extent, not item count: holes must survive rendering, resizing and scroll.
    pub fn pool_span(&self) -> usize {
        self.grid
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1)
    }
    pub fn pool_index(&self, control: Control) -> Option<usize> {
        self.grid.iter().position(|c| *c == Some(control))
    }
    pub fn is_pinned(&self, control: Control) -> bool {
        self.favorites.contains(&Some(control))
    }
    /// Occupied destinations exchange identities; empty ones preserve the gap.
    /// A move has no authority over the control's active state or permissions.
    pub fn place(&mut self, control: Control, destination: Destination) -> bool {
        let displaced = match destination {
            Destination::Favorite(i) => match self.favorites.get(i) {
                Some(c) => *c,
                None => return false,
            },
            Destination::Grid(i) => match self.grid.get(i) {
                Some(c) => *c,
                None => return false,
            },
        };
        if let Some(from) = self.favorites.iter().position(|c| *c == Some(control)) {
            self.favorites[from] = displaced;
        } else if let Some(from) = self.pool_index(control) {
            self.grid[from] = displaced;
        } else {
            return false;
        }
        match destination {
            Destination::Favorite(i) => self.favorites[i] = Some(control),
            Destination::Grid(i) => self.grid[i] = Some(control),
        }
        true
    }
    pub fn unpin(&mut self, control: Control) {
        if self.is_pinned(control)
            && let Some(index) = self.grid.iter().position(Option::is_none)
        {
            self.place(control, Destination::Grid(index));
        }
    }
}
