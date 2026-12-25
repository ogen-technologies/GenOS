//! Device-independent desktop contracts. Bounded, local-first and allocation-free.
#![no_std]
#![forbid(unsafe_code)]
pub mod account;
pub mod appearance;
pub mod catalog;
pub mod controls;
pub mod data;
pub mod orbit;
pub mod preferences;
pub mod search;
pub mod text;
pub mod widgets;
pub mod windows;
use account::{Account, Profile};
pub use appearance::Handedness;
use catalog::{AppId, Control};
use data::Field;
use widgets::{Board, Plan, PlanError, Widget};

pub const SHORTCUT_CAPACITY: usize = 5;
pub const FAVORITE_CAPACITY: usize = orbit::SLOTS;

pub struct Desktop {
    controls: controls::Arrangement,
    orbit: orbit::Tree,
    widgets: Board,
    account: Account,
    brightness: u8,
    navigation_animation: appearance::NavigationAnimation,
    appearance: appearance::Visual,
    terminal_startup: bool,
    handedness: Handedness,
    revision: u64,
}
impl Default for Desktop {
    fn default() -> Self {
        Self::new()
    }
}
impl Desktop {
    pub const fn new() -> Self {
        Self {
            controls: controls::Arrangement::new(),
            orbit: orbit::Tree::new(),
            widgets: widgets::Board::new(),
            account: account::Account::new(),
            brightness: 100,
            navigation_animation: appearance::NavigationAnimation::Slide,
            appearance: appearance::Visual::DEFAULT,
            terminal_startup: false,
            handedness: Handedness::Right,
            revision: 0,
        }
    }
    pub fn shortcuts(&self) -> &[Option<Control>; SHORTCUT_CAPACITY] {
        self.controls.favorites()
    }
    pub fn controls(&self) -> &controls::Arrangement {
        &self.controls
    }
    pub fn terminal_startup(&self) -> bool {
        self.terminal_startup
    }
    pub fn set_terminal_startup(&mut self, enabled: bool) {
        if self.terminal_startup != enabled {
            self.terminal_startup = enabled;
            self.changed()
        }
    }
    pub fn handedness(&self) -> Handedness {
        self.handedness
    }
    pub fn set_handedness(&mut self, handedness: Handedness) {
        if self.handedness != handedness {
            self.handedness = handedness;
            self.changed();
        }
    }
    pub fn navigation_animation(&self) -> appearance::NavigationAnimation {
        self.navigation_animation
    }
    pub fn glass_refraction(&self) -> u8 {
        self.appearance.glass.refraction()
    }
    pub fn set_glass_refraction(&mut self, strength: u8) {
        let mut appearance = self.appearance;
        appearance.glass = appearance.glass.with_refraction(strength);
        self.set_appearance(appearance);
    }
    pub fn appearance(&self) -> appearance::Visual {
        self.appearance
    }
    pub fn set_appearance(&mut self, appearance: appearance::Visual) {
        if self.appearance != appearance {
            self.appearance = appearance;
            self.changed();
        }
    }
    pub fn set_appearance_color(
        &mut self,
        target: appearance::ColorTarget,
        color: appearance::Rgb,
    ) {
        self.set_appearance(self.appearance.with_color(target, color));
    }
    pub fn apply_theme(&mut self, theme: appearance::Theme) {
        self.set_appearance(theme.apply(self.appearance));
    }
    pub fn set_navigation_animation(&mut self, animation: appearance::NavigationAnimation) {
        if self.navigation_animation != animation {
            self.navigation_animation = animation;
            self.changed();
        }
    }
    /// Legacy root-app projection; new consumers use the typed orbit hierarchy.
    pub fn favorites(&self) -> [Option<AppId>; FAVORITE_CAPACITY] {
        self.orbit.favorites().map(|item| match item {
            Some(orbit::Item::App(id)) => Some(id),
            _ => None,
        })
    }
    pub fn orbit(&self) -> &orbit::Tree {
        &self.orbit
    }
    pub fn reconcile_library(&mut self, apps: &[AppId]) {
        if self.orbit.reconcile_catalog(apps) {
            self.changed();
        }
    }
    pub fn apply_library(&mut self, tree: orbit::Tree) -> Result<(), orbit::Error> {
        tree.validate()?;
        if tree != self.orbit {
            self.orbit = tree;
            self.changed();
        }
        Ok(())
    }
    pub fn place_in_category(
        &mut self,
        app: AppId,
        category: orbit::CategoryId,
    ) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.place_in_category(app, category))
    }
    pub fn create_category(
        &mut self,
        parent: orbit::Level,
        name: &str,
    ) -> Result<orbit::CategoryId, orbit::Error> {
        self.edit_orbit(|tree| tree.create_category(parent, name))
    }
    pub fn rename_category(
        &mut self,
        id: orbit::CategoryId,
        name: &str,
    ) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.rename_category(id, name))
    }
    pub fn delete_category(&mut self, id: orbit::CategoryId) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.remove_category(id))
    }
    pub fn reorder_library(
        &mut self,
        item: orbit::Item,
        parent: orbit::Level,
        rank: usize,
    ) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.reorder(item, parent, rank))
    }
    fn edit_orbit<T>(
        &mut self,
        edit: impl FnOnce(&mut orbit::Tree) -> Result<T, orbit::Error>,
    ) -> Result<T, orbit::Error> {
        let mut candidate = self.orbit.clone();
        let result = edit(&mut candidate)?;
        if candidate != self.orbit {
            self.orbit = candidate;
            self.changed();
        }
        Ok(result)
    }
    pub fn create_folder(
        &mut self,
        parent: orbit::Level,
        name: &str,
    ) -> Result<orbit::FolderId, orbit::Error> {
        self.edit_orbit(|tree| tree.create(parent, name))
    }
    pub fn group_favorite(
        &mut self,
        app: AppId,
        name: &str,
    ) -> Result<orbit::FolderId, orbit::Error> {
        self.edit_orbit(|tree| {
            if !tree.contains(app) {
                tree.place(orbit::Item::App(app), None)?;
            }
            tree.group(orbit::Item::App(app), name)
        })
    }
    pub fn place_shortcut(
        &mut self,
        item: orbit::Item,
        parent: orbit::Level,
    ) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.place(item, parent))
    }
    pub fn rename_folder(&mut self, id: orbit::FolderId, name: &str) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.rename(id, name))
    }
    pub fn delete_folder(&mut self, id: orbit::FolderId) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| tree.remove_folder(id))
    }
    pub fn retain_favorites(&mut self, keep: impl FnMut(AppId) -> bool) {
        if self.orbit.retain_apps(keep) {
            self.changed();
        }
    }
    pub fn widgets(&self) -> &Board {
        &self.widgets
    }
    pub fn account(&self) -> &Account {
        &self.account
    }
    /// Presentation of a supervisor-verified session, never an authentication API.
    pub fn project_account(&mut self, authenticated: bool) {
        if authenticated {
            self.account.set_profile(Profile::CloudOptional);
            let _ = self.account.authenticated();
        } else {
            self.account.disconnect();
        }
    }
    pub fn brightness(&self) -> u8 {
        self.brightness
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn set_brightness(&mut self, level: u8) {
        let level = level.clamp(35, 100);
        if self.brightness != level {
            self.brightness = level;
            self.changed();
        }
    }
    pub fn set_profile(&mut self, profile: Profile) {
        if self.account.profile() != profile {
            self.account.set_profile(profile);
            self.changed();
        }
    }
    pub fn apply_widget_plan(&mut self, plan: Plan) -> Result<(), PlanError> {
        let before = self.widgets.plan();
        self.widgets.apply(plan)?;
        if self.widgets.plan() != before {
            self.changed();
        }
        Ok(())
    }
    pub fn add_widget(&mut self, field: Field) -> Result<usize, PlanError> {
        let index = self.widgets.add(field)?;
        self.changed();
        Ok(index)
    }
    pub fn update_widget(&mut self, index: usize, widget: Option<Widget>) -> Result<(), PlanError> {
        let before = self.widgets.plan();
        self.widgets.update(index, widget)?;
        if self.widgets.plan() != before {
            self.changed();
        }
        Ok(())
    }
    pub fn unstack_widget(&mut self, slot: usize) -> Result<(), PlanError> {
        self.widgets.unstack(slot)?;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
    pub fn move_widget(&mut self, index: usize, cell: u8) -> Result<(), PlanError> {
        let before = self.widgets.plan();
        self.widgets.move_to(index, cell)?;
        if self.widgets.plan() != before {
            self.changed();
        }
        Ok(())
    }
    pub fn pin(&mut self, control: Control, slot: usize) -> bool {
        self.move_control(control, controls::Destination::Favorite(slot))
    }
    pub fn move_control(&mut self, control: Control, destination: controls::Destination) -> bool {
        let before = self.controls;
        let valid = self.controls.place(control, destination);
        if self.controls != before {
            self.changed();
        }
        valid
    }
    pub fn unpin(&mut self, control: Control) {
        let before = self.controls;
        self.controls.unpin(control);
        if self.controls != before {
            self.changed();
        }
    }
    pub fn favorite(&self, id: AppId) -> bool {
        self.orbit.favorites().contains(&Some(orbit::Item::App(id)))
    }
    pub fn toggle_favorite(&mut self, id: AppId) -> bool {
        self.toggle_favorite_item(orbit::Item::App(id)).is_ok()
    }
    pub fn toggle_favorite_item(&mut self, item: orbit::Item) -> Result<(), orbit::Error> {
        self.edit_orbit(|tree| {
            if tree.unpin(item) {
                return Ok(());
            }
            if let orbit::Item::App(id) = item
                && !tree.contains(id)
            {
                tree.place(item, None)?;
            }
            tree.pin(item)
        })
    }
    pub fn pool(&self, index: usize) -> Option<Control> {
        self.controls.pool().nth(index)
    }
}
