//! App-scoped navigation and scrolling. Browsing never changes the foreground
//! application or the policy's legacy console selection.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrivacyPage {
    Applications,
    Application(AppId),
    Connections(AppId),
    Permission(AppId, Resource),
    System,
}

pub(crate) struct PrivacyNavigation {
    pub page: PrivacyPage,
    pub direct: bool,
    pub order: [Option<AppId>; gen_app_contract::APP_CAPACITY],
    pub count: usize,
    pub permissions: gen_app_contract::Permissions,
    pub project: bool,
    pub project_connections: Option<alloc::boxed::Box<super::project_connections::State>>,
    pub connection_counter: u64,
    list: scroll::Scroll,
    pub(super) detail: scroll::Scroll,
}
impl PrivacyNavigation {
    pub const fn new() -> Self {
        Self {
            page: PrivacyPage::Applications,
            direct: false,
            order: [None; gen_app_contract::APP_CAPACITY],
            count: 0,
            permissions: gen_app_contract::Permissions::NONE,
            project: false,
            project_connections: None,
            connection_counter: 0,
            list: scroll::Scroll::new(),
            detail: scroll::Scroll::new(),
        }
    }
    pub fn scroll(&self) -> &scroll::Scroll {
        if self.page == PrivacyPage::Applications {
            &self.list
        } else {
            &self.detail
        }
    }
    pub fn scroll_mut(&mut self) -> &mut scroll::Scroll {
        if self.page == PrivacyPage::Applications {
            &mut self.list
        } else {
            &mut self.detail
        }
    }
    pub fn rows(&self) -> usize {
        match self.page {
            PrivacyPage::Applications => self.count,
            PrivacyPage::Application(_) => {
                Resource::ALL
                    .into_iter()
                    .filter(|r| self.permissions.contains(*r))
                    .count()
                    + usize::from(self.project)
            }
            PrivacyPage::Connections(_) => self
                .project_connections
                .as_ref()
                .map_or(0, |s| s.projection.items.iter().flatten().count()),
            PrivacyPage::System => Resource::ALL.len(),
            PrivacyPage::Permission(..) => 0,
        }
    }
}

impl UiState {
    pub fn privacy_page(&self) -> PrivacyPage {
        self.privacy.page
    }
    pub fn privacy_scroll_offset(&self) -> i32 {
        self.privacy.scroll().offset()
    }
    pub(crate) fn privacy_scroll_max(&self) -> i32 {
        if let PrivacyPage::Permission(id, _) = self.privacy.page {
            let count = Resource::ALL
                .into_iter()
                .filter(|r| self.privacy.permissions.contains(*r))
                .count();
            return layout::privacy::scroll_max(
                layout::privacy::application_viewport(self, id),
                count,
            );
        }
        layout::privacy::scroll_max(layout::privacy::viewport(self), self.privacy.rows())
    }
    pub(super) fn sync_privacy(&mut self, shell: &Shell) {
        let manager = shell.applications();
        self.privacy.order.fill(None);
        self.privacy.count = manager.len();
        for (slot, app) in self.privacy.order.iter_mut().zip(manager.records()) {
            *slot = Some(app.id);
        }
        self.privacy.order[..self.privacy.count].sort_unstable_by(|a, b| {
            let name = |id: Option<AppId>| {
                id.and_then(|id| manager.get(id))
                    .map_or("", |r| r.manifest.name.as_str())
            };
            name(*a)
                .chars()
                .flat_map(char::to_lowercase)
                .cmp(name(*b).chars().flat_map(char::to_lowercase))
                .then_with(|| a.cmp(b))
        });
        if let PrivacyPage::Application(id)
        | PrivacyPage::Permission(id, _)
        | PrivacyPage::Connections(id) = self.privacy.page
        {
            if let Some(record) = manager.get(id) {
                self.privacy.permissions = record.manifest.permissions;
                self.privacy.project =
                    !record.builtin && record.manifest.abi == gen_app_contract::PROJECT_ABI_VERSION;
                if matches!(self.privacy.page, PrivacyPage::Connections(_)) && !self.privacy.project
                {
                    self.privacy.page = PrivacyPage::Application(id);
                }
                if let PrivacyPage::Permission(_, resource) = self.privacy.page
                    && !record.manifest.permissions.contains(resource)
                {
                    self.privacy.page = PrivacyPage::Application(id);
                }
            } else {
                self.privacy.page = PrivacyPage::Applications;
                self.privacy.direct = false;
                self.privacy.permissions = gen_app_contract::Permissions::NONE;
                self.privacy.project = false;
                if matches!(
                    self.modal,
                    Some(Modal::AppFields(_) | Modal::ConfirmUninstall(_))
                ) {
                    self.modal = None;
                }
            }
        }
        self.prune_project_connections();
        let max = self.privacy_scroll_max();
        self.privacy.scroll_mut().stop(max);
    }
    pub(super) fn enter_privacy(&mut self) {
        self.privacy.page = PrivacyPage::Applications;
        self.privacy.direct = false;
        self.system_changed();
    }
    pub(super) fn inspect_app(&mut self, id: AppId, now: u64) {
        let Some(item) = self.catalog_item(id) else {
            return;
        };
        let permissions = item.permissions;
        let project = item.project;
        if self.modal.is_none()
            && self.screen == Screen::Privacy
            && self.privacy.page == PrivacyPage::Application(id)
        {
            return;
        }
        let source = self.route();
        let direct = self.modal.is_none() && self.screen.is_settings();
        let from_list =
            self.screen == Screen::Privacy && self.privacy.page == PrivacyPage::Applications;
        if self.screen != Screen::Privacy {
            self.navigate(Screen::Privacy, now);
        }
        if direct || from_list {
            self.privacy.direct = direct;
        }
        self.privacy.page = PrivacyPage::Application(id);
        self.privacy.permissions = permissions;
        self.privacy.project = project;
        self.privacy.detail = scroll::Scroll::new();
        self.modal = None;
        self.changed(now, false);
        self.start_route_transition(
            source,
            crate::navigation::Direction::Forward,
            self.navigation_spec(),
            now,
        );
    }
    pub(super) fn inspect_permission(&mut self, id: AppId, resource: Resource, now: u64) {
        if self
            .catalog_item(id)
            .is_none_or(|item| item.subject.is_none() || !item.permissions.contains(resource))
        {
            return;
        }
        if self.modal.is_none()
            && self.screen == Screen::Privacy
            && self.privacy.page == PrivacyPage::Permission(id, resource)
        {
            return;
        }
        let source = self.route();
        if self.privacy.page != PrivacyPage::Application(id) {
            self.inspect_app(id, now);
        }
        self.privacy.page = PrivacyPage::Permission(id, resource);
        self.changed(now, false);
        self.start_route_transition(
            source,
            crate::navigation::Direction::Forward,
            self.navigation_spec(),
            now,
        );
    }
    pub(super) fn privacy_parent_route(&self) -> Option<crate::navigation::Route> {
        if self.screen != Screen::Privacy || self.privacy_returns_to_settings() {
            return None;
        }
        let mut route = self.route()?;
        route.privacy = match self.privacy.page {
            PrivacyPage::Permission(id, _) | PrivacyPage::Connections(id) => {
                PrivacyPage::Application(id)
            }
            PrivacyPage::Application(_) | PrivacyPage::System => PrivacyPage::Applications,
            _ => return None,
        };
        if route.privacy == PrivacyPage::Applications {
            route.scroll = self.privacy.list.offset();
        }
        Some(route)
    }
    pub(super) fn privacy_back(&mut self, now: u64) {
        if self.privacy_returns_to_settings() {
            self.restore_parent(now);
            return;
        }
        let source = self.route();
        match self.privacy.page {
            PrivacyPage::Connections(id) => {
                self.privacy.page = PrivacyPage::Application(id);
                self.privacy.project_connections = None;
            }
            PrivacyPage::Permission(id, _) => self.privacy.page = PrivacyPage::Application(id),
            PrivacyPage::Application(_) | PrivacyPage::System => {
                self.privacy.page = PrivacyPage::Applications;
                self.privacy.direct = false;
            }
            PrivacyPage::Applications => {
                self.restore_parent(now);
                return;
            }
        }
        self.changed(now, false);
        self.start_route_transition(
            source,
            crate::navigation::Direction::Back,
            self.navigation_spec(),
            now,
        );
    }
    fn privacy_returns_to_settings(&self) -> bool {
        matches!(
            self.privacy.page,
            PrivacyPage::Application(_) | PrivacyPage::System
        ) && self.privacy.direct
    }
}
