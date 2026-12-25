//! Folder navigation and editing are local presentation intents, never app effects.
use super::*;
use crate::Rect;
use gen_desktop::orbit::{CategoryId, Error, FolderId, Item, Level, NAME_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrbitAction {
    Add,
    Done,
    NewFolder,
    NewCategory,
    CategoryApps(CategoryId),
    ManageCategory(CategoryId),
    Group(AppId),
    Manage(FolderId),
    Rename,
    Move,
    Delete,
    Parent,
    Destination(FolderId),
    Place,
    ToggleApp(AppId),
    ToggleFavorite(Item),
    FocusName,
    SaveName,
}
#[derive(Clone, Copy)]
pub(crate) enum NameTarget {
    Rename(FolderId),
    CreateCategory(Level),
    RenameCategory(CategoryId),
}
#[derive(Clone, Copy)]
pub(crate) enum EditorMode {
    CategoryApps(CategoryId),
    Folder(FolderId),
    Category(CategoryId),
    Name(NameTarget),
    Move { item: Item, target: Level },
}
pub(crate) struct OrbitEditor {
    pub mode: EditorMode,
    pub name: gen_desktop::text::TextBuffer<NAME_BYTES>,
}
pub(crate) struct EditSession {
    pub active: bool,
    started: u64,
    pub library: super::library::LibraryEdit,
}
impl EditSession {
    pub const fn new() -> Self {
        Self {
            active: false,
            started: 0,
            library: super::library::LibraryEdit::new(),
        }
    }
}
impl UiState {
    pub fn editing(&self) -> bool {
        self.library_edit.active
    }
    /// Public interactive geometry, without folder names or application content.
    /// Uses the same list projection and enabled actions as pointer hit testing.
    pub fn orbit_targets(&self) -> impl Iterator<Item = (OrbitAction, Rect)> + '_ {
        let list = layout::orbit::LIST;
        let count = if self.modal == Some(Modal::OrbitEditor)
            && !self.orbit_naming()
            && !self.closing
            && !self.session_covered()
        {
            self.list_count()
        } else {
            0
        };
        list.visible(count, self.list_scroll_offset())
            .filter_map(move |index| {
                let action = self.orbit_row_action(index)?;
                let rect = list
                    .row(index, self.list_scroll_offset())
                    .intersection(list.viewport);
                self.orbit_row_enabled(action).then_some((action, rect))
            })
    }
    pub(crate) fn begin_edit(&mut self, now: u64) {
        if !self.editing() {
            self.library_edit.active = true;
            self.library_edit.started = now;
            self.system_changed();
        }
    }
    pub(crate) fn end_edit(&mut self) {
        self.cancel_library_edit();
        self.cancel_widget_edit();
        self.library_edit.active = false;
        self.system_changed();
    }
    pub(crate) fn edit_offset(&self, identity: u32, now: u64) -> (i32, i32) {
        if !self.edit_animating() {
            return (0, 0);
        }
        let (x, y, entrance) = self.edit_wave(identity, now);
        let rounded = |value: i32| (value * entrance / 1024 + 512).div_euclid(1024);
        (rounded(x * 3), rounded(y * 2))
    }
    /// Q10 continuous poses and a shared entrance envelope. No 120 ms stair
    /// steps; identity changes phase only, never the cadence of the renderer.
    fn edit_wave(&self, identity: u32, now: u64) -> (i32, i32, i32) {
        let elapsed = now.saturating_sub(self.library_edit.started);
        let phase = ((elapsed % 960 + u64::from(identity) * 97) % 960) as i32;
        let wave = |phase: i32| {
            let phase = phase % 960;
            let t = i64::from(if phase < 480 { phase } else { 960 - phase });
            // Evaluate in the time domain before rounding to Q10. Quantizing t
            // first would give an uneven velocity even with a smooth polynomial.
            (t * t * (1440 - 2 * t) * 2048 / (480 * 480 * 480)) as i32 - 1024
        };
        let entrance = crate::navigation::Motion::new(
            (),
            (),
            crate::navigation::Direction::Forward,
            crate::navigation::Spec::new(crate::navigation::Animation::Fade, 240),
            self.library_edit.started,
        )
        .progress(now);
        (wave(phase), wave(phase + 240), entrance)
    }
    pub(crate) fn edit_elevation(&self, identity: u32, now: u64) -> u8 {
        if !self.edit_animating() {
            return 0;
        }
        let (_, y, entrance) = self.edit_wave(identity, now);
        ((32 + (y + 1024) * 24 / 2048) * entrance / 1024) as u8
    }
    pub(crate) fn edit_animating(&self) -> bool {
        self.editing()
            && !self.reduced_motion
            && (self.modal.is_none()
                || (layout::desktop::ENABLED && self.widget_surface_uncovered()))
            && !self.session_covered()
            && !self.library_dragging()
            && !self.widget_dragging()
            && (self.screen == Screen::Applications || self.widget_surface())
    }
    pub(super) fn reconcile_library(&mut self) {
        let mut apps = [AppId([0; 32]); gen_desktop::orbit::SHORTCUTS];
        let mut n = 0;
        for item in self.catalog.iter().flatten() {
            apps[n] = item.id;
            n += 1;
        }
        if apps[..n].contains(&AppId::Settings) {
            apps[n] = AppId::Terminal;
            n += 1;
        }
        self.desktop.reconcile_library(&apps[..n]);
    }
    pub(crate) fn library_level(&self) -> Level {
        if let Some(level) = self
            .foreground_window()
            .and_then(|id| self.workspace.task(id))
            .and_then(|task| task.launcher)
            .and_then(|saved| saved.destination.radial)
        {
            return level;
        }
        if self.modal.is_some() {
            self.navigation
                .peek()
                .and_then(|p| p.radial)
                .unwrap_or(self.launcher.level)
        } else {
            self.launcher.level
        }
    }
    pub fn radial_level(&self) -> Level {
        self.launcher.level
    }
    pub fn radial_expanded(&self) -> bool {
        self.screen == Screen::Applications && !self.search_visible()
    }
    pub fn radial_items(&self) -> &[Option<Item>] {
        self.desktop
            .orbit()
            .children(self.launcher.level)
            .unwrap_or_else(|| self.desktop.orbit().children(None).expect("root"))
    }
    pub(crate) fn radial_action(item: Item) -> Action {
        match item {
            Item::App(id) => Action::Launch(id),
            Item::Folder(id) => Action::Folder(id),
            Item::Category(id) => Action::Orbit(OrbitAction::ManageCategory(id)),
        }
    }
    pub(super) fn enter_folder(&mut self, id: FolderId, now: u64) {
        if self.modal.is_none()
            && self.screen == Screen::Applications
            && (self
                .desktop
                .orbit()
                .children(self.launcher.level)
                .is_some_and(|items| items.contains(&Some(Item::Folder(id))))
                || (0..self.library_item_count())
                    .any(|i| self.library_item(i) == Some(Item::Folder(id)))
                || self
                    .desktop
                    .orbit()
                    .favorites()
                    .contains(&Some(Item::Folder(id))))
        {
            let expanded = self.launcher.level;
            let mut ancestor = expanded;
            let mut already_open = false;
            for _ in 0..gen_desktop::orbit::MAX_DEPTH {
                let Some(current) = ancestor else { break };
                already_open |= current == id;
                ancestor = self.desktop.orbit().parent(Item::Folder(current)).flatten();
            }
            let next = if already_open {
                self.desktop.orbit().parent(Item::Folder(id)).flatten()
            } else {
                Some(id)
            };
            self.unfold_library(next, now);
        }
    }
    pub(super) fn radial_back(&mut self, now: u64) -> bool {
        if self.screen == Screen::Applications
            && self.modal.is_none()
            && let Some(id) = self.launcher.level
        {
            let parent = self.desktop.orbit().parent(Item::Folder(id)).flatten();
            self.unfold_library(parent, now);
            true
        } else {
            false
        }
    }
    pub(crate) fn orbit_naming(&self) -> bool {
        self.modal == Some(Modal::OrbitEditor)
            && self
                .orbit_editor
                .as_ref()
                .is_some_and(|e| matches!(e.mode, EditorMode::Name(_)))
    }
    pub(crate) fn orbit_editor_mode(&self) -> Option<EditorMode> {
        (self.modal == Some(Modal::OrbitEditor))
            .then(|| self.orbit_editor.as_ref().map(|e| e.mode))
            .flatten()
    }
    fn edit_orbit_mode(&mut self, mode: EditorMode, now: u64) {
        if matches!(self.modal, Some(Modal::AppMenu(_))) {
            self.restore_parent(now);
        }
        if self.modal.is_some() && self.modal != Some(Modal::OrbitEditor) {
            return;
        }
        if self.modal != Some(Modal::OrbitEditor) {
            self.remember();
        }
        self.keyboard.blur();
        let mut name = gen_desktop::text::TextBuffer::new();
        if let EditorMode::Name(NameTarget::Rename(id)) = mode
            && let Some(folder) = self.desktop.orbit().folder(id)
        {
            for c in folder.name.as_str().chars() {
                name.push(c);
            }
        }
        if let EditorMode::Name(NameTarget::RenameCategory(id)) = mode
            && let Some(category) = self.desktop.orbit().category(id)
        {
            for c in category.name.as_str().chars() {
                name.push(c);
            }
        }
        self.orbit_editor = Some(OrbitEditor { mode, name });
        self.modal = Some(Modal::OrbitEditor);
        self.closing = false;
        self.list_scroll.set_offset(0, 0);
        self.changed(now, true);
        if matches!(mode, EditorMode::Name(_)) {
            self.keyboard.focus(now, 0, self.reduced_motion);
        }
    }
    fn orbit_error(&mut self, error: Error, now: u64) {
        self.notify(
            match error {
                Error::Full => "Ce niveau est complet.",
                Error::TooDeep => "Profondeur maximale atteinte.",
                Error::InvalidName => "Nom vide, trop long ou contenant des caractères invalides.",
                Error::NotEmpty => "Déplacez les éléments avant de supprimer le dossier.",
                Error::Cycle => "Un dossier ne peut pas se contenir lui-même.",
                Error::Missing | Error::Invalid => "Cet élément n’est plus disponible.",
            },
            now,
        );
    }
    pub(super) fn orbit_action(&mut self, action: OrbitAction, now: u64) {
        use OrbitAction::*;
        let mode = self.orbit_editor_mode();
        match action {
            Done => self.end_edit(),
            Add if self.modal.is_none() && self.screen == Screen::Applications => {
                self.begin_edit(now);
                self.edit_orbit_mode(EditorMode::Name(NameTarget::CreateCategory(None)), now)
            }
            ManageCategory(id)
                if self.editing()
                    && self.modal.is_none()
                    && self.desktop.orbit().category(id).is_some() =>
            {
                self.edit_orbit_mode(EditorMode::Category(id), now);
            }
            Manage(id)
                if self.modal.is_none()
                    && ((0..self.library_item_count())
                        .any(|i| self.library_item(i) == Some(Item::Folder(id)))
                        || self
                            .desktop
                            .orbit()
                            .favorites()
                            .contains(&Some(Item::Folder(id)))) =>
            {
                self.edit_orbit_mode(EditorMode::Folder(id), now)
            }
            Group(_) | NewFolder => {}
            NewCategory if self.screen == Screen::Applications && self.modal.is_none() => {
                self.edit_orbit_mode(EditorMode::Name(NameTarget::CreateCategory(None)), now)
            }
            CategoryApps(id) if self.desktop.orbit().category(id).is_some() => {
                self.edit_orbit_mode(EditorMode::CategoryApps(id), now)
            }
            Rename => {
                if let Some(EditorMode::Folder(id)) = mode {
                    self.edit_orbit_mode(EditorMode::Name(NameTarget::Rename(id)), now);
                }
                if let Some(EditorMode::Category(id)) = mode {
                    self.edit_orbit_mode(EditorMode::Name(NameTarget::RenameCategory(id)), now);
                }
            }
            Move => {
                if let Some(EditorMode::Folder(id)) = mode {
                    self.edit_orbit_mode(
                        EditorMode::Move {
                            item: Item::Folder(id),
                            target: self.desktop.orbit().parent(Item::Folder(id)).flatten(),
                        },
                        now,
                    );
                }
                if let Some(EditorMode::Category(id)) = mode {
                    self.edit_orbit_mode(
                        EditorMode::Move {
                            item: Item::Category(id),
                            target: self.desktop.orbit().parent(Item::Category(id)).flatten(),
                        },
                        now,
                    );
                }
            }
            Delete => {
                if let Some(EditorMode::Folder(id)) = mode {
                    match self.desktop.delete_folder(id) {
                        Ok(()) => self.close(now),
                        Err(e) => self.orbit_error(e, now),
                    }
                }
                if let Some(EditorMode::Category(id)) = mode {
                    match self.desktop.delete_category(id) {
                        Ok(()) => self.close(now),
                        Err(e) => self.orbit_error(e, now),
                    }
                }
            }
            Parent => {
                if let Some(EditorMode::Move {
                    item,
                    target: Some(id),
                }) = mode
                {
                    self.edit_orbit_mode(
                        EditorMode::Move {
                            item,
                            target: self.desktop.orbit().parent(Item::Folder(id)).flatten(),
                        },
                        now,
                    );
                }
            }
            Destination(id) => {
                if let Some(EditorMode::Move { item, target }) = mode
                    && self.move_destination(id, item, target)
                {
                    self.edit_orbit_mode(
                        EditorMode::Move {
                            item,
                            target: Some(id),
                        },
                        now,
                    );
                }
            }
            Place => {
                if let Some(EditorMode::Move { item, target }) = mode {
                    match self.desktop.place_shortcut(item, target) {
                        Ok(()) => self.close(now),
                        Err(e) => self.orbit_error(e, now),
                    }
                }
            }
            ToggleApp(id) => {
                if let Some(EditorMode::CategoryApps(category)) = mode
                    && self.catalog_item(id).is_some()
                    && self.desktop.orbit().section(Item::App(id)) != Some(category)
                {
                    match self.desktop.place_in_category(id, category) {
                        Ok(()) => self.redraw_overlay(),
                        Err(e) => self.orbit_error(e, now),
                    }
                }
            }
            ToggleFavorite(item) if self.editing() => {
                match self.desktop.toggle_favorite_item(item) {
                    Ok(()) => self.close(now),
                    Err(e) => self.orbit_error(e, now),
                }
            }
            FocusName if self.orbit_naming() => {
                self.keyboard.show(now, self.reduced_motion);
                self.mark_dirty();
            }
            SaveName => self.save_orbit_name(now),
            _ => {}
        }
    }
    pub(crate) fn move_destination(&self, id: FolderId, item: Item, target: Level) -> bool {
        if !self
            .desktop
            .orbit()
            .children(target)
            .is_some_and(|items| items.contains(&Some(Item::Folder(id))))
        {
            return false;
        }
        let mut ancestor = Some(id);
        for _ in 0..=gen_desktop::orbit::MAX_DEPTH {
            let Some(a) = ancestor else {
                return true;
            };
            if item == Item::Folder(a) {
                return false;
            }
            ancestor = self.desktop.orbit().parent(Item::Folder(a)).flatten();
        }
        false
    }
    pub(crate) fn orbit_row_action(&self, index: usize) -> Option<OrbitAction> {
        match self.orbit_editor_mode()? {
            EditorMode::CategoryApps(_) => self
                .catalog
                .get(index)?
                .map(|app| OrbitAction::ToggleApp(app.id)),
            EditorMode::Folder(_) => [OrbitAction::Rename, OrbitAction::Move, OrbitAction::Delete]
                .get(index)
                .copied(),
            EditorMode::Category(id) => [
                OrbitAction::Rename,
                OrbitAction::CategoryApps(id),
                OrbitAction::Move,
                OrbitAction::Delete,
            ]
            .get(index)
            .copied(),
            EditorMode::Move { item, target } => {
                if index == 0 {
                    return Some(OrbitAction::Place);
                }
                self.desktop
                    .orbit()
                    .children(target)?
                    .iter()
                    .flatten()
                    .filter_map(|i| match i {
                        Item::Folder(id) if self.move_destination(*id, item, target) => {
                            Some(OrbitAction::Destination(*id))
                        }
                        _ => None,
                    })
                    .nth(index - 1)
            }
            EditorMode::Name(_) => None,
        }
    }
    pub(crate) fn orbit_row_enabled(&self, action: OrbitAction) -> bool {
        match (self.orbit_editor_mode(), action) {
            (Some(EditorMode::Folder(id)), OrbitAction::Delete) => {
                self.desktop.orbit().count(Some(id)) == 0
            }
            (Some(EditorMode::Move { item, target }), OrbitAction::Place) => {
                self.desktop.orbit().can_place(item, target)
            }
            (Some(EditorMode::CategoryApps(category)), OrbitAction::ToggleApp(id)) => {
                self.desktop.orbit().section(Item::App(id)) != Some(category)
            }
            (_, OrbitAction::ToggleFavorite(item)) => {
                self.desktop.orbit().favorites().contains(&Some(item))
                    || self.desktop.orbit().favorites().iter().any(Option::is_none)
            }
            _ => true,
        }
    }
    fn save_orbit_name(&mut self, now: u64) {
        let Some(EditorMode::Name(target)) = self.orbit_editor_mode() else {
            return;
        };
        let name = self.orbit_editor.as_ref().expect("editor").name;
        let result = match target {
            NameTarget::Rename(id) => self.desktop.rename_folder(id, name.as_str()).map(|()| None),
            NameTarget::CreateCategory(level) => self
                .desktop
                .create_category(level, name.as_str())
                .map(|_| None),
            NameTarget::RenameCategory(id) => self
                .desktop
                .rename_category(id, name.as_str())
                .map(|()| None),
        };
        match result {
            Err(error) => self.orbit_error(error, now),
            Ok(folder) => {
                self.restore_parent(now);
                if let Some(id) = folder {
                    self.keyboard.blur();
                    self.search.cancel();
                    if self.screen != Screen::Applications {
                        self.navigate(Screen::Applications, now);
                    }
                    let parent = self.desktop.orbit().parent(Item::Folder(id)).flatten();
                    self.launcher.restore(parent, now);
                    self.unfold_library(Some(id), now);
                }
            }
        }
    }
    pub(super) fn edit_orbit_name(&mut self, edit: Edit, now: u64) {
        let Some(editor) = self.orbit_editor.as_mut() else {
            return;
        };
        match edit {
            Edit::Insert(c) => {
                editor.name.insert(c);
            }
            Edit::Backspace => editor.name.delete_backward(),
            Edit::Move(n) => editor.name.move_cursor(n),
            Edit::Clear => editor.name.clear(),
            Edit::Submit => {
                self.save_orbit_name(now);
                return;
            }
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    #[test]
    fn edit_float_has_a_continuous_wave_bounded_pose_and_static_fallback() {
        let mut ui = UiState::new();
        ui.navigate(Screen::Widgets, 0);
        ui.advance(300);
        ui.begin_edit(1000);
        for id in 0..12 {
            assert_eq!(ui.edit_offset(id, 1000), (0, 0));
            assert_eq!(ui.edit_elevation(id, 1000), 0);
            let mut previous = ui.edit_wave(id, 1300);
            for now in 1301..=3220 {
                let pose = ui.edit_wave(id, now);
                assert!((pose.0 - previous.0).abs() <= 8);
                assert!((pose.1 - previous.1).abs() <= 8);
                let (x, y) = ui.edit_offset(id, now);
                assert!(x.abs() <= 3 && y.abs() <= 2);
                assert!((32..=56).contains(&ui.edit_elevation(id, now)));
                previous = pose;
            }
        }
        ui.activate(Action::ReducedMotion, 3300);
        assert_eq!(ui.edit_offset(0, 3500), (0, 0));
        assert_eq!(ui.edit_elevation(0, 3500), 0);
        assert!(!ui.edit_animating());
        ui.activate(Action::ReducedMotion, 3600);
        ui.open(Modal::WidgetEditor(Some(0)), 3700);
        assert!(!ui.edit_animating(), "a covered board must be still");
        ui.clear_private_view(4000);
        assert!(!ui.edit_animating());
    }
}
