//! Shared bounded geometry for catalogue, circular category shelves and groups.
use crate::{Rect, launcher_space::LauncherLayout};
use gen_desktop::orbit::{CATEGORIES, CategoryId, Item, Level, Tree};
pub const COLLAPSED: usize = 12;
pub const ROW_HEIGHT: i32 = 108;
pub const SHELF_HEIGHT: i32 = 138;
pub const GROUP_PAGE: usize = 9;
/// The twelve-unit margins hold non-interactive direction hints. Row captures
/// extend into these margins; icon pixels and app hit targets keep their clip.
pub fn content_bounds(l: LauncherLayout) -> Rect {
    Rect::new(l.content.x - 12, l.content.y, l.content.w + 24, l.content.h)
}
pub fn shelf_gesture_viewport(l: LauncherLayout) -> Rect {
    let r = l.apps_viewport();
    Rect::new(r.x - 12, r.y, r.w + 24, r.h)
}
pub fn shelf_hints(l: LauncherLayout, header: Rect) -> [Rect; 2] {
    let y = header.y + 42 + 26 - 7;
    [
        Rect::new(l.content.x - 10, y, 8, 14),
        Rect::new(l.content.x + l.content.w + 2, y, 8, 14),
    ]
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LibraryPlacement {
    pub index: usize,
    pub parent: Level,
    pub rank: usize,
    pub depth: usize,
    pub item: Item,
    pub icon: Rect,
    pub target: Rect,
    /// None is catalogue; named categories own their circular rows.
    pub category: Option<CategoryId>,
    pub catalogue: bool,
}
pub(crate) fn edit_identity(item: Item) -> u32 {
    match item {
        Item::App(id) => {
            id.0.iter()
                .fold(0_u32, |n, b| n.rotate_left(3) ^ u32::from(*b))
        }
        Item::Folder(id) => id.0 ^ 0x1000,
        Item::Category(id) => id.0 ^ 0x2000,
    }
}
pub fn section(tree: &Tree, index: usize) -> Option<CategoryId> {
    tree.children(None)?
        .iter()
        .flatten()
        .filter_map(|i| {
            if let Item::Category(id) = i {
                Some(*id)
            } else {
                None
            }
        })
        .nth(index)
}
pub fn section_items(
    tree: &Tree,
    section: Option<CategoryId>,
) -> impl Iterator<Item = (usize, Item)> + '_ {
    tree.children(None)
        .into_iter()
        .flatten()
        .enumerate()
        .scan(None, move |current, (rank, item)| {
            let result = if let Some(item) = item {
                if let Item::Category(id) = item {
                    *current = Some(*id);
                    None
                } else if *current == section
                    && (section.is_some() || matches!(item, Item::Folder(_)))
                {
                    Some((rank, *item))
                } else {
                    None
                }
            } else {
                None
            };
            Some(result)
        })
        .flatten()
}

pub fn title(l: LauncherLayout) -> Rect {
    Rect::new(l.content.x, l.content.y + 44, l.content.w - 4, 44)
}
pub fn expand(l: LauncherLayout, editing: bool) -> Rect {
    let mut row = if editing {
        l.library_actions()
    } else {
        title(l)
    };
    if editing {
        for _ in 0..2 {
            row = crate::layout::navigation::title(row, l.handedness);
        }
    }
    crate::layout::navigation::back(row, l.handedness)
}
pub fn add(l: LauncherLayout) -> Rect {
    l.library_add()
}
fn reserve_actions(mut row: Rect, l: LauncherLayout, editing: bool, expandable: bool) -> Rect {
    for _ in 0..2 * usize::from(editing) + usize::from(expandable) {
        row = crate::layout::navigation::title(row, l.handedness);
    }
    row
}
pub fn heading(l: LauncherLayout, editing: bool, expandable: bool) -> Rect {
    let row = Rect::new(l.content.x, l.content.y, l.content.w - 4, 44);
    if editing {
        reserve_actions(row, l, true, expandable)
    } else {
        row
    }
}
pub fn section_title(l: LauncherLayout, editing: bool, expandable: bool) -> Rect {
    reserve_actions(title(l), l, editing, expandable)
}
pub fn group_panel(l: LauncherLayout) -> Rect {
    let h = 390.min(l.content.h);
    Rect::new(
        (crate::WIDTH as i32 - 416) / 2,
        (crate::HEIGHT as i32 - h) / 2,
        416,
        h,
    )
}
pub fn group_item(panel: Rect, index: usize) -> Rect {
    Rect::new(
        panel.x + 34 + (index % 3) as i32 * 116,
        panel.y + 64 + (index / 3) as i32 * 96,
        60,
        60,
    )
}
pub fn group_search(panel: Rect) -> Rect {
    Rect::new(panel.x + panel.w - 100, panel.y + 8, 44, 44)
}
/// At most 12 catalogue cells and 9 shelves × (header + 7 clipped cells),
/// or 64 expanded catalogue cells. No duplicated backing lists/allocations.
pub struct Projection<'a> {
    tree: &'a Tree,
    layout: LauncherLayout,
    scroll: i32,
    expanded: bool,
    offsets: [i32; CATEGORIES],
    next: usize,
}
impl<'a> Projection<'a> {
    pub fn new(
        tree: &'a Tree,
        _level: Level,
        layout: LauncherLayout,
        _editing: bool,
        scroll: i32,
    ) -> Self {
        Self {
            tree,
            layout,
            scroll,
            expanded: false,
            offsets: [0; CATEGORIES],
            next: 0,
        }
    }
    pub fn configured(mut self, expanded: bool, offsets: [i32; CATEGORIES]) -> Self {
        self.expanded = expanded;
        self.offsets = offsets;
        self
    }
    pub fn height(&self) -> i32 {
        let apps = self.tree.apps().count();
        let rows = if self.expanded {
            apps.div_ceil(crate::layout::APP_COLUMNS)
        } else {
            apps.min(COLLAPSED).div_ceil(crate::layout::APP_COLUMNS)
        };
        let shelves = if self.expanded {
            0
        } else {
            self.tree
                .children(None)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|i| matches!(i, Item::Category(_)))
                .count()
                + usize::from(section_items(self.tree, None).next().is_some())
        };
        rows as i32 * ROW_HEIGHT + shelves as i32 * SHELF_HEIGHT
    }
    fn at(&self, mut index: usize) -> Option<LibraryPlacement> {
        let flat = index;
        let total = self.tree.apps().count();
        let apps = if self.expanded {
            total
        } else {
            total.min(COLLAPSED)
        };
        let l = self.layout;
        if index < apps {
            let id = self.tree.apps().nth(index)?;
            let r = l.app(index, self.scroll);
            return Some(LibraryPlacement {
                index: flat,
                parent: None,
                rank: index,
                depth: 0,
                item: Item::App(id),
                icon: r,
                target: Rect::new(r.x - 10, r.y, 80, 100),
                category: None,
                catalogue: true,
            });
        }
        if self.expanded {
            return None;
        }
        index -= apps;
        let legacy = section_items(self.tree, None).next().is_some();
        for shelf in 0..CATEGORIES + usize::from(legacy) {
            let category = if legacy && shelf == 0 {
                None
            } else {
                Some(section(self.tree, shelf - usize::from(legacy))?)
            };
            let count = section_items(self.tree, category).count();
            let cells = if count > 5 { 7 } else { count };
            let y = l.apps_viewport().y
                + apps.div_ceil(crate::layout::APP_COLUMNS) as i32 * ROW_HEIGHT
                + shelf as i32 * SHELF_HEIGHT
                - self.scroll;
            if index == 0 {
                let item = category
                    .map(Item::Category)
                    .unwrap_or_else(|| section_items(self.tree, None).next().unwrap().1);
                let r = Rect::new(l.content.x, y, l.content.w, 36);
                return Some(LibraryPlacement {
                    index: flat,
                    parent: None,
                    rank: 0,
                    depth: 0,
                    item,
                    icon: r,
                    // An empty shelf is a real drop target, not just its title.
                    target: Rect::new(r.x, r.y, r.w, if count == 0 { SHELF_HEIGHT } else { r.h }),
                    category,
                    catalogue: false,
                });
            }
            if index <= cells {
                let step = l.content.w / 5;
                let offset = if category.is_some() {
                    self.offsets[shelf - usize::from(legacy)]
                } else {
                    0
                };
                let position = if count > 5 {
                    index as i32 - 2
                } else {
                    index as i32 - 1
                };
                let virtual_index = offset.div_euclid(step) + position;
                let (rank, item) = section_items(self.tree, category)
                    .nth(virtual_index.rem_euclid(count as i32) as usize)?;
                let px = l.content.x + position * step - offset.rem_euclid(step) + (step - 52) / 2;
                let x = if l.handedness.mirrored() {
                    l.content.x + l.content.w - (px - l.content.x) - 52
                } else {
                    px
                };
                let r = Rect::new(x, y + 42, 52, 52);
                return Some(LibraryPlacement {
                    index: flat,
                    parent: None,
                    rank,
                    depth: 0,
                    item,
                    icon: r,
                    target: Rect::new(r.x - 6, r.y, 64, 92),
                    category,
                    catalogue: false,
                });
            }
            index -= 1 + cells;
        }
        None
    }
}
impl Iterator for Projection<'_> {
    type Item = LibraryPlacement;
    fn next(&mut self) -> Option<Self::Item> {
        let p = self.at(self.next)?;
        self.next += 1;
        Some(p)
    }
}
pub fn count(tree: &Tree, _level: Level) -> usize {
    Projection::new(tree, None, LauncherLayout::new(2048, 0), false, 0).count()
}
pub fn placement(
    tree: &Tree,
    level: Level,
    l: LauncherLayout,
    editing: bool,
    scroll: i32,
    index: usize,
) -> Option<LibraryPlacement> {
    Projection::new(tree, level, l, editing, scroll).nth(index)
}
pub fn extent(tree: &Tree, level: Level, editing: bool) -> i32 {
    Projection::new(tree, level, LauncherLayout::new(2048, 0), editing, 0).height()
}
