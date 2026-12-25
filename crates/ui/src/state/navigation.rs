//! Bounded return destinations. Contains identities/positions, never private text.
use super::*;
const CAPACITY: usize = 12;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Destination {
    pub screen: Screen,
    pub modal: Option<Modal>,
    pub search: bool,
    pub search_token: Option<u64>,
    pub search_context: gen_desktop::search::SearchContext,
    pub communication: gen_app_contract::communication::Route,
    pub radial: Option<gen_desktop::orbit::Level>,
    pub privacy: PrivacyPage,
    pub privacy_direct: bool,
    pub offset: i32,
    pub store_page: usize,
}
#[derive(Clone)]
pub(crate) struct Navigation {
    entries: [Option<Destination>; CAPACITY],
    len: usize,
}
impl Navigation {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
            len: 0,
        }
    }
    pub fn clear(&mut self) {
        *self = Self::new();
    }
    pub fn peek(&self) -> Option<Destination> {
        self.len.checked_sub(1).and_then(|i| self.entries[i])
    }
    pub fn launcher_state(&self) -> Option<Destination> {
        self.entries[..self.len]
            .iter()
            .rev()
            .flatten()
            .copied()
            .find(|d| d.screen.index().is_some())
    }
    pub fn pop(&mut self) -> Option<Destination> {
        self.len = self.len.checked_sub(1)?;
        self.entries[self.len].take()
    }
    pub fn push(&mut self, destination: Destination) {
        if self.peek() == Some(destination) {
            return;
        }
        if self.len == CAPACITY {
            self.entries.rotate_left(1);
            self.len -= 1;
        }
        self.entries[self.len] = Some(destination);
        self.len += 1;
    }
    pub fn cover_review(&mut self) {
        if let Some(mut parent) = self.peek()
            && parent.modal == Some(Modal::Store)
        {
            parent.modal = Some(Modal::PackageReview);
            self.push(parent);
        }
    }
    pub fn cover_store(&mut self) {
        if self
            .peek()
            .is_some_and(|d| d.modal == Some(Modal::PackageReview))
        {
            self.pop();
        }
    }
    pub fn prune(&mut self, catalog: &[Option<CatalogItem>]) {
        let exists = |id| id == AppId::Terminal || catalog.iter().flatten().any(|r| r.id == id);
        let mut kept = 0;
        for i in 0..self.len {
            let Some(entry) = self.entries[i].take() else {
                continue;
            };
            let modal_app = match entry.modal {
                Some(
                    Modal::AppMenu(id)
                    | Modal::AppFields(id)
                    | Modal::ConfirmUninstall(id)
                    | Modal::Application(id)
                    | Modal::Unavailable(id),
                ) => Some(id),
                _ => None,
            };
            let privacy_app = if entry.screen == Screen::Privacy {
                match entry.privacy {
                    PrivacyPage::Application(id)
                    | PrivacyPage::Permission(id, _)
                    | PrivacyPage::Connections(id) => Some(id),
                    _ => None,
                }
            } else {
                None
            };
            if modal_app.is_some_and(|id| !exists(id)) || privacy_app.is_some_and(|id| !exists(id))
            {
                continue;
            }
            self.entries[kept] = Some(entry);
            kept += 1;
        }
        self.len = kept;
    }
}

impl UiState {
    pub(super) fn destination(&self) -> Destination {
        Destination {
            screen: self.screen,
            modal: self.modal,
            search: self.search_active(),
            search_token: self.search.token(),
            search_context: self.search.context(),
            communication: self.communication.route,
            radial: (self.screen == Screen::Applications).then_some(self.library_level()),
            privacy: self.privacy_page(),
            privacy_direct: self.privacy.direct,
            offset: self.list_scroll_offset(),
            store_page: self.store_page,
        }
    }
    pub(super) fn remember(&mut self) {
        self.navigation.push(self.destination());
    }
    pub fn header_visible(&self) -> bool {
        self.window_mode() == gen_desktop::windows::Mode::Windowed
            || !matches!(self.modal, Some(Modal::Application(_)))
            || self.app_scene.as_ref().is_none_or(|scene| {
                scene.chrome.system_header == gen_app_contract::scene::Visibility::Visible
            })
    }
    pub(crate) fn header_opacity(&self, now: u64) -> u8 {
        if self.header_visible() {
            return 255;
        }
        if self.window_compositing() {
            // Follow the actual window geometry, including interrupted gestures.
            let width = self.window_rect(now).0.w;
            let distance = layout::tasks::WINDOW.w - layout::tasks::EXIT_PREVIEW.w;
            return ((layout::tasks::WINDOW.w - width) * 255 / distance).clamp(0, 255) as u8;
        }
        0
    }
    pub fn header_interactive(&self) -> bool {
        !self.session_covered()
            && self.header_visible()
            && !matches!(
                self.modal,
                Some(
                    Modal::Unlock
                        | Modal::ConfirmUninstall(_)
                        | Modal::PackageReview
                        | Modal::AppMenu(_)
                        | Modal::OrbitEditor
                )
            )
    }
    pub fn covered_modal(&self) -> Option<Modal> {
        (self.modal == Some(Modal::Controls))
            .then(|| self.navigation.peek().and_then(|d| d.modal))
            .flatten()
    }
    pub fn application_visible(&self) -> bool {
        !self.session_covered()
            && !self
                .workspace
                .motion
                .is_some_and(|m| m.finish != super::workspace::Finish::Stay)
            // Hosted windows have no application principal. Covering the terminal
            // for authentication must not suspend an unrelated instance again.
            && (self.presented_app().is_some_and(|app|!app.id.hosted())
                || matches!(self.covered_modal(), Some(Modal::Application(id)) if !id.hosted())
                || (self.covered_modal() == Some(Modal::Communication)
                    && self.communication.route.owner().is_some_and(|tab| {
                        self.workspace.task(tab.application()).is_some_and(|task| {
                            task.mount == workspace::AppMount::Communication(tab)
                        })
                    })))
    }
    pub fn store_visible(&self) -> bool {
        matches!(self.modal, Some(Modal::Store | Modal::PackageReview))
            || matches!(
                self.covered_modal(),
                Some(Modal::Store | Modal::PackageReview)
            )
    }
    pub(super) fn restore_parent(&mut self, now: u64) {
        let source = self.route();
        let controls_search = (self.modal == Some(Modal::Controls))
            .then_some(self.controls_source)
            .flatten();
        self.orbit_editor = None;
        let menu = if matches!(self.modal, Some(Modal::AppMenu(_))) {
            self.app_menu.take()
        } else {
            None
        };
        self.clear_application_input();
        self.secret.clear();
        self.keyboard.blur();
        self.closing = false;
        self.shade = shade::Shade::new();
        self.launcher.reset();
        let parent = loop {
            let Some(parent) = self.navigation.pop() else {
                break None;
            };
            let app = match parent.modal {
                Some(
                    Modal::AppMenu(id)
                    | Modal::AppFields(id)
                    | Modal::ConfirmUninstall(id)
                    | Modal::Application(id)
                    | Modal::Unavailable(id),
                ) => Some(id),
                _ => None,
            };
            if app.is_some_and(|id| self.catalog_item(id).is_none()) {
                continue;
            }
            if matches!(parent.modal, Some(Modal::Application(_)))
                && self.app_scene.is_none()
                && !(layout::desktop::ENABLED
                    && parent.modal == Some(Modal::Application(AppId::Settings))
                    && self.desktop_window(AppId::Settings).is_some())
            {
                continue;
            }
            if let Some(Modal::WidgetEditor(Some(index))) = parent.modal
                && self
                    .desktop
                    .widgets()
                    .items()
                    .get(index)
                    .is_none_or(Option::is_none)
            {
                continue;
            }
            break Some(parent);
        };
        if let Some(parent) = parent {
            self.screen = parent.screen;
            self.communication.restore_route(parent.communication);
            let restore_search = parent.search
                && parent.search_token.is_some()
                && parent.search_token == self.search.token()
                && parent.search_context == self.search.context();
            self.modal = parent.modal;
            self.privacy.page = parent.privacy;
            self.privacy.direct = parent.privacy_direct;
            if let PrivacyPage::Application(id)
            | PrivacyPage::Permission(id, _)
            | PrivacyPage::Connections(id) = parent.privacy
            {
                if let Some(app) = self.catalog_item(id) {
                    self.privacy.permissions = app.permissions;
                } else {
                    self.privacy.page = PrivacyPage::Applications;
                }
            }
            if let Some(level) = parent.radial
                && self.desktop.orbit().children(level).is_some()
            {
                self.launcher.restore(level, now);
            }
            self.store_page = parent.store_page;
            self.list_scroll.set_offset(parent.offset, self.list_max());
            if parent.modal == Some(Modal::Communication)
                || (layout::desktop::ENABLED && parent.modal == Some(Modal::Controls))
            {
                self.shade.settle(true, now, true);
                self.communication.refresh = true;
            }
            if restore_search
                && matches!(self.modal, None | Some(Modal::Communication))
                && self.screen.index().is_some()
            {
                if let Some(source) = controls_search {
                    self.launcher
                        .restore_search_from(source.search_progress, source.search, now);
                } else {
                    self.launcher.restore_search(now);
                }
                self.keyboard.blur();
            }
        } else {
            self.screen = Screen::Home;
            self.modal = None;
            self.list_scroll.set_offset(0, 0);
        }
        self.prepare_key_portfolio_page(self.screen);
        self.motion_until = now;
        self.changed(now, false);
        self.start_route_transition(
            source,
            crate::navigation::Direction::Back,
            self.navigation_spec(),
            now,
        );
        if let Some(menu) = menu
            && matches!(self.modal, None | Some(Modal::Communication))
            && self.screen.index().is_some()
            && self.search_visible()
        {
            if menu.keyboard_visible {
                self.keyboard.focus(now, 0, self.reduced_motion);
            } else {
                self.keyboard.hide(now, true);
            }
        }
    }
}
