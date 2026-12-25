//! Local launcher hierarchy. Stable identities, bounded storage and atomic edits.
//! Folders organize shortcuts only; they never grant application permissions.
use crate::catalog::AppId;
use gen_app_contract::Text;

pub const SLOTS: usize = 6;
pub const FOLDER_APPS: usize = 12;
pub const FOLDERS: usize = 12;
pub const CATEGORIES: usize = 8;
/// One presentation-only system shortcut does not consume an installed app slot.
pub const SHORTCUTS: usize = gen_app_contract::APP_CAPACITY + 1;
pub const MAX_ENTRIES: usize = SHORTCUTS + FOLDERS + CATEGORIES;
pub const FOLDER_ENTRIES: usize = SLOTS + CATEGORIES;
pub const MAX_DEPTH: usize = 6;
pub const NAME_BYTES: usize = 32;
pub const MAX_BYTES: usize = 3100;
pub type Level = Option<FolderId>;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FolderId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CategoryId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Item {
    App(AppId),
    Folder(FolderId),
    Category(CategoryId),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Missing,
    Full,
    InvalidName,
    Cycle,
    TooDeep,
    NotEmpty,
    Invalid,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    pub id: FolderId,
    pub name: Text<NAME_BYTES>,
    children: [Option<Item>; FOLDER_ENTRIES],
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Category {
    pub id: CategoryId,
    pub name: Text<NAME_BYTES>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tree {
    root: [Option<Item>; MAX_ENTRIES],
    favorites: [Option<Item>; SLOTS],
    folders: [Option<Folder>; FOLDERS],
    categories: [Option<Category>; CATEGORIES],
    next_id: u32,
    next_category: u32,
    catalogued: bool,
}
impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}
impl Tree {
    pub const fn new() -> Self {
        let mut root = [None; MAX_ENTRIES];
        root[0] = Some(Item::App(AppId::Notes));
        root[1] = Some(Item::App(AppId::Camera));
        root[2] = Some(Item::App(AppId::Settings));
        Self {
            root,
            favorites: [
                Some(Item::App(AppId::Notes)),
                Some(Item::App(AppId::Camera)),
                Some(Item::App(AppId::Settings)),
                None,
                None,
                None,
            ],
            folders: [const { None }; FOLDERS],
            categories: [const { None }; CATEGORIES],
            next_id: 1,
            next_category: 1,
            catalogued: false,
        }
    }
    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.iter().flatten().find(|f| f.id == id)
    }
    pub fn children(&self, level: Level) -> Option<&[Option<Item>]> {
        match level {
            None => Some(&self.root),
            Some(id) => self.folder(id).map(|f| f.children.as_slice()),
        }
    }
    fn children_mut(&mut self, level: Level) -> Result<&mut [Option<Item>], Error> {
        match level {
            None => Ok(&mut self.root),
            Some(id) => self
                .folders
                .iter_mut()
                .flatten()
                .find(|f| f.id == id)
                .map(|f| f.children.as_mut_slice())
                .ok_or(Error::Missing),
        }
    }
    /// Outer Option distinguishes an absent shortcut from a shortcut at root.
    pub fn parent(&self, item: Item) -> Option<Level> {
        if self.root.contains(&Some(item)) {
            return Some(None);
        }
        self.folders
            .iter()
            .flatten()
            .find(|f| f.children.contains(&Some(item)))
            .map(|f| Some(f.id))
    }
    pub fn contains(&self, app: AppId) -> bool {
        self.parent(Item::App(app)).is_some()
    }
    pub fn count(&self, level: Level) -> usize {
        self.children(level)
            .map_or(0, |items| items.iter().flatten().count())
    }
    pub fn depth(&self, mut level: Level) -> Result<usize, Error> {
        let mut seen = [None; FOLDERS];
        let mut depth = 0;
        while let Some(id) = level {
            if seen.contains(&Some(id)) {
                return Err(Error::Cycle);
            }
            if depth >= MAX_DEPTH {
                return Err(Error::TooDeep);
            }
            if self.folder(id).is_none() {
                return Err(Error::Missing);
            }
            seen[depth] = Some(id);
            depth += 1;
            level = self.parent(Item::Folder(id)).ok_or(Error::Missing)?;
        }
        Ok(depth)
    }
    fn name(value: &str) -> Result<Text<NAME_BYTES>, Error> {
        let value = value.trim();
        if value.is_empty() {
            return Err(Error::InvalidName);
        }
        Text::new(value).map_err(|_| Error::InvalidName)
    }
    fn detach(&mut self, item: Item) -> bool {
        let Some(parent) = self.parent(item) else {
            return false;
        };
        let children = self.children_mut(parent).expect("validated parent");
        let at = children
            .iter()
            .position(|v| *v == Some(item))
            .expect("present item");
        children[at..].rotate_left(1);
        let last = children.len() - 1;
        children[last] = None;
        true
    }
    fn attach(&mut self, item: Item, parent: Level) -> Result<(), Error> {
        let children = self.children_mut(parent)?;
        if parent.is_some()
            && !matches!(item, Item::Category(_))
            && children
                .iter()
                .flatten()
                .filter(|v| !matches!(v, Item::Category(_)))
                .count()
                == FOLDER_APPS
        {
            return Err(Error::Full);
        }
        let slot = children
            .iter_mut()
            .find(|v| v.is_none())
            .ok_or(Error::Full)?;
        *slot = Some(item);
        Ok(())
    }
    fn allocate_folder(&mut self, name: &str) -> Result<FolderId, Error> {
        let name = Self::name(name)?;
        let next = self.next_id.checked_add(1).ok_or(Error::Full)?;
        let slot = self
            .folders
            .iter_mut()
            .find(|v| v.is_none())
            .ok_or(Error::Full)?;
        let id = FolderId(self.next_id);
        *slot = Some(Folder {
            id,
            name,
            children: [None; FOLDER_ENTRIES],
        });
        self.next_id = next;
        Ok(id)
    }
    pub fn create(&mut self, parent: Level, name: &str) -> Result<FolderId, Error> {
        let mut candidate = self.clone();
        let id = candidate.allocate_folder(name)?;
        candidate.attach(Item::Folder(id), parent)?;
        candidate.validate()?;
        *self = candidate;
        Ok(id)
    }
    /// Wrap an existing shortcut in place, including when its level is full.
    /// Catalogue projection is independent of category/folder membership.
    pub fn apps(&self) -> impl Iterator<Item = AppId> + '_ {
        self.root
            .iter()
            .chain(
                self.folders
                    .iter()
                    .flatten()
                    .flat_map(|f| f.children.iter()),
            )
            .filter_map(|item| match item {
                Some(Item::App(id)) => Some(*id),
                _ => None,
            })
    }
    pub fn section(&self, item: Item) -> Option<CategoryId> {
        let mut section = None;
        for entry in self.root.iter().flatten() {
            if let Item::Category(id) = entry {
                section = Some(*id);
            }
            if *entry == item {
                return section;
            }
        }
        None
    }
    /// Only an app dropped on another app/group in the same named category
    /// creates/extends a group. All edits validate on one transactional copy.
    pub fn grouped(&self, source: AppId, target: Item) -> Result<Self, Error> {
        let source = Item::App(source);
        let category = self.section(source).ok_or(Error::Invalid)?;
        if source == target || self.section(target) != Some(category) {
            return Err(Error::Invalid);
        }
        let mut next = self.clone();
        let folder = match target {
            Item::App(_) => next.group(target, "Groupe")?,
            Item::Folder(id) => id,
            Item::Category(_) => return Err(Error::Invalid),
        };
        next.place(source, Some(folder))?;
        next.validate()?;
        Ok(next)
    }
    pub fn place_in_category(&mut self, app: AppId, category: CategoryId) -> Result<(), Error> {
        let rank = self
            .root
            .iter()
            .position(|item| *item == Some(Item::Category(category)))
            .ok_or(Error::Missing)?;
        let end = self
            .root
            .iter()
            .enumerate()
            .skip(rank + 1)
            .find(|(_, i)| i.is_none() || matches!(i, Some(Item::Category(_))))
            .map_or(self.count(None), |(i, _)| i);
        let removed_before = self
            .root
            .iter()
            .position(|i| *i == Some(Item::App(app)))
            .is_some_and(|at| at < end);
        self.reorder(Item::App(app), None, end - usize::from(removed_before))
    }
    pub fn group(&mut self, item: Item, name: &str) -> Result<FolderId, Error> {
        let parent = self.parent(item).ok_or(Error::Missing)?;
        let mut candidate = self.clone();
        let id = candidate.allocate_folder(name)?;
        let slot = candidate
            .children_mut(parent)?
            .iter_mut()
            .find(|v| **v == Some(item))
            .ok_or(Error::Missing)?;
        *slot = Some(Item::Folder(id));
        for favorite in &mut candidate.favorites {
            if *favorite == Some(item) {
                *favorite = Some(Item::Folder(id));
            }
        }
        candidate.attach(item, Some(id))?;
        candidate.validate()?;
        *self = candidate;
        Ok(id)
    }
    /// An app has one shortcut in the whole hierarchy. Failed moves change nothing.
    pub fn place(&mut self, item: Item, parent: Level) -> Result<(), Error> {
        if self.parent(item) == Some(parent) {
            return Ok(());
        }
        if self.parent(item).is_some() {
            return self.reorder(item, parent, self.count(parent));
        }
        let mut candidate = self.clone();
        candidate.detach(item);
        candidate.attach(item, parent)?;
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }
    pub fn can_place(&self, item: Item, parent: Level) -> bool {
        self.clone().place(item, parent).is_ok()
    }
    pub fn rename(&mut self, id: FolderId, name: &str) -> Result<(), Error> {
        let name = Self::name(name)?;
        let folder = self
            .folders
            .iter_mut()
            .flatten()
            .find(|f| f.id == id)
            .ok_or(Error::Missing)?;
        folder.name = name;
        Ok(())
    }
    /// No recursive deletion: a folder must be empty, apps are never uninstalled.
    pub fn remove_folder(&mut self, id: FolderId) -> Result<(), Error> {
        if self
            .folder(id)
            .ok_or(Error::Missing)?
            .children
            .iter()
            .any(Option::is_some)
        {
            return Err(Error::NotEmpty);
        }
        self.detach(Item::Folder(id));
        self.unpin(Item::Folder(id));
        *self
            .folders
            .iter_mut()
            .find(|f| f.as_ref().is_some_and(|f| f.id == id))
            .ok_or(Error::Missing)? = None;
        Ok(())
    }
    pub fn remove_app(&mut self, app: AppId) -> bool {
        self.unpin(Item::App(app));
        self.detach(Item::App(app))
    }
    pub fn retain_apps(&mut self, mut keep: impl FnMut(AppId) -> bool) -> bool {
        let mut changed = false;
        for children in core::iter::once(self.root.as_mut_slice()).chain(
            self.folders
                .iter_mut()
                .flatten()
                .map(|f| f.children.as_mut_slice()),
        ) {
            let mut at = 0;
            for i in 0..children.len() {
                let Some(item) = children[i].take() else {
                    continue;
                };
                if let Item::App(id) = item
                    && !keep(id)
                {
                    changed = true;
                    continue;
                }
                children[at] = Some(item);
                at += 1;
            }
        }
        let mut at = 0;
        for i in 0..SLOTS {
            let Some(item) = self.favorites[i].take() else {
                continue;
            };
            if self.parent(item).is_some() {
                self.favorites[at] = Some(item);
                at += 1;
            } else {
                changed = true;
            }
        }
        changed
    }
    pub fn favorites(&self) -> &[Option<Item>; SLOTS] {
        &self.favorites
    }
    pub fn category(&self, id: CategoryId) -> Option<&Category> {
        self.categories.iter().flatten().find(|c| c.id == id)
    }
    pub fn pin(&mut self, item: Item) -> Result<(), Error> {
        if matches!(item, Item::Category(_)) || self.parent(item).is_none() {
            return Err(Error::Missing);
        }
        if self.favorites.contains(&Some(item)) {
            return Ok(());
        }
        *self
            .favorites
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(Error::Full)? = Some(item);
        Ok(())
    }
    pub fn unpin(&mut self, item: Item) -> bool {
        let Some(i) = self.favorites.iter().position(|s| *s == Some(item)) else {
            return false;
        };
        self.favorites[i..].rotate_left(1);
        self.favorites[SLOTS - 1] = None;
        true
    }
    pub fn create_category(&mut self, parent: Level, name: &str) -> Result<CategoryId, Error> {
        let name = Self::name(name)?;
        let mut candidate = self.clone();
        let next = candidate.next_category.checked_add(1).ok_or(Error::Full)?;
        let id = CategoryId(candidate.next_category);
        *candidate
            .categories
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(Error::Full)? = Some(Category { id, name });
        candidate.next_category = next;
        candidate.attach(Item::Category(id), parent)?;
        candidate.catalogued = true;
        candidate.validate()?;
        *self = candidate;
        Ok(id)
    }
    pub fn rename_category(&mut self, id: CategoryId, name: &str) -> Result<(), Error> {
        let name = Self::name(name)?;
        self.categories
            .iter_mut()
            .flatten()
            .find(|c| c.id == id)
            .ok_or(Error::Missing)?
            .name = name;
        Ok(())
    }
    pub fn remove_category(&mut self, id: CategoryId) -> Result<(), Error> {
        let index = self
            .categories
            .iter()
            .position(|c| c.as_ref().is_some_and(|c| c.id == id))
            .ok_or(Error::Missing)?;
        self.detach(Item::Category(id));
        self.categories[index] = None;
        Ok(())
    }
    /// A section moves with the entries up to the next separator. The insertion
    /// rank is measured after removing that block from its original level.
    pub fn placement(&self, item: Item, target: Level, rank: usize) -> Result<Self, Error> {
        let source = self.parent(item).ok_or(Error::Missing)?;
        let entries = self.children(source).ok_or(Error::Missing)?;
        let start = entries
            .iter()
            .position(|v| *v == Some(item))
            .ok_or(Error::Missing)?;
        let count = if matches!(item, Item::Category(_)) {
            1 + entries[start + 1..]
                .iter()
                .take_while(|v| v.is_some() && !matches!(v, Some(Item::Category(_))))
                .count()
        } else {
            1
        };
        let mut block = [None; MAX_ENTRIES];
        block[..count].copy_from_slice(&entries[start..start + count]);
        let mut candidate = self.clone();
        let source_items = candidate.children_mut(source)?;
        source_items[start..].rotate_left(count);
        let end = source_items.len();
        source_items[end - count..].fill(None);
        let target_items = candidate.children_mut(target)?;
        let len = target_items.iter().flatten().count();
        if len + count > target_items.len() {
            return Err(Error::Full);
        }
        let rank = rank.min(len);
        target_items[rank..len + count].rotate_right(count);
        target_items[rank..rank + count].copy_from_slice(&block[..count]);
        candidate.catalogued = true;
        candidate.validate()?;
        Ok(candidate)
    }
    pub fn reorder(&mut self, item: Item, target: Level, rank: usize) -> Result<(), Error> {
        *self = self.placement(item, target, rank)?;
        Ok(())
    }
    /// Reconcile only an authoritative registry projection. Existing manual
    /// sections/order survive additions; removed apps retire their aliases too.
    pub fn reconcile_catalog(&mut self, apps: &[AppId]) -> bool {
        if apps.iter().filter(|id| **id != AppId::Terminal).count() > gen_app_contract::APP_CAPACITY
        {
            return false;
        }
        let before = self.clone();
        self.retain_apps(|id| apps.contains(&id));
        if !self.catalogued {
            let old = self.root;
            let mut ordered = [None; MAX_ENTRIES];
            let mut n = 0;
            for id in apps.iter().take(SHORTCUTS) {
                let mut item = Item::App(*id);
                for _ in 0..MAX_DEPTH {
                    match self.parent(item) {
                        Some(Some(parent)) => item = Item::Folder(parent),
                        _ => break,
                    }
                }
                if !ordered.contains(&Some(item)) {
                    ordered[n] = Some(item);
                    n += 1;
                }
            }
            for item in old
                .into_iter()
                .flatten()
                .filter(|v| !matches!(v, Item::App(_)))
            {
                if !ordered.contains(&Some(item)) && n < MAX_ENTRIES {
                    ordered[n] = Some(item);
                    n += 1;
                }
            }
            self.root = ordered;
            self.catalogued = true;
        } else {
            for id in apps.iter().take(SHORTCUTS) {
                if !self.contains(*id) {
                    let at = self
                        .root
                        .iter()
                        .position(|v| v.is_none() || matches!(v, Some(Item::Category(_))))
                        .unwrap_or(MAX_ENTRIES);
                    if self.root[MAX_ENTRIES - 1].is_none() && at < MAX_ENTRIES {
                        self.root[at..].rotate_right(1);
                        self.root[at] = Some(Item::App(*id));
                    }
                }
            }
        }
        *self != before
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.apps().filter(|id| *id != AppId::Terminal).count() > gen_app_contract::APP_CAPACITY
        {
            return Err(Error::Full);
        }
        let mut apps = [None; SHORTCUTS];
        let mut folders = [None; FOLDERS];
        let mut categories = [None; CATEGORIES];
        for (level, entries) in core::iter::once((None, self.root.as_slice())).chain(
            self.folders
                .iter()
                .flatten()
                .map(|f| (Some(f.id), f.children.as_slice())),
        ) {
            let mut gap = false;
            let mut children = 0;
            for entry in entries {
                let Some(item) = entry else {
                    gap = true;
                    continue;
                };
                if gap {
                    return Err(Error::Invalid);
                }
                if !matches!(item, Item::Category(_)) {
                    children += 1;
                }
                match *item {
                    Item::App(id) => {
                        if id == AppId([0; 32]) || apps.contains(&Some(id)) {
                            return Err(Error::Invalid);
                        }
                        *apps.iter_mut().find(|s| s.is_none()).ok_or(Error::Full)? = Some(id);
                    }
                    Item::Folder(id) => {
                        if self.folder(id).is_none() || folders.contains(&Some(id)) {
                            return Err(Error::Invalid);
                        }
                        *folders
                            .iter_mut()
                            .find(|s| s.is_none())
                            .ok_or(Error::Full)? = Some(id);
                    }
                    Item::Category(id) => {
                        if self.category(id).is_none() || categories.contains(&Some(id)) {
                            return Err(Error::Invalid);
                        }
                        *categories
                            .iter_mut()
                            .find(|s| s.is_none())
                            .ok_or(Error::Full)? = Some(id);
                    }
                }
            }
            if level.is_some() && children > FOLDER_APPS {
                return Err(Error::Full);
            }
        }
        for (i, f) in self.folders.iter().enumerate() {
            let Some(f) = f else {
                continue;
            };
            if f.id.0 == 0
                || f.id.0 >= self.next_id
                || !folders.contains(&Some(f.id))
                || self.folders[..i].iter().flatten().any(|v| v.id == f.id)
            {
                return Err(Error::Invalid);
            }
            Self::name(f.name.as_str())?;
            self.depth(Some(f.id))?;
        }
        for (i, c) in self.categories.iter().enumerate() {
            let Some(c) = c else {
                continue;
            };
            if c.id.0 == 0
                || c.id.0 >= self.next_category
                || !categories.contains(&Some(c.id))
                || self.categories[..i].iter().flatten().any(|v| v.id == c.id)
            {
                return Err(Error::Invalid);
            }
            Self::name(c.name.as_str())?;
        }
        let mut gap = false;
        for (i, favorite) in self.favorites.iter().enumerate() {
            let Some(item) = favorite else {
                gap = true;
                continue;
            };
            if gap
                || matches!(item, Item::Category(_))
                || self.parent(*item).is_none()
                || self.favorites[..i].contains(favorite)
            {
                return Err(Error::Invalid);
            }
        }
        if self.next_id == 0 || self.next_category == 0 {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    pub(crate) fn legacy(apps: [Option<AppId>; SLOTS]) -> Result<Self, Error> {
        let mut tree = Self::new();
        tree.root.fill(None);
        tree.favorites.fill(None);
        for (i, app) in apps.into_iter().flatten().enumerate() {
            tree.root[i] = Some(Item::App(app));
            tree.favorites[i] = Some(Item::App(app));
        }
        tree.validate()?;
        Ok(tree)
    }
}
mod codec;
