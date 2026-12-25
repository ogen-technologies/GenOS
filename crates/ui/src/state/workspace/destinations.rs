//! Return routes belong to tasks, independently of the current navigation stack.
use super::*;
impl UiState {
    pub(crate) fn launcher_return(&self) -> LauncherReturn {
        if let Some(saved) = self
            .foreground_window()
            .and_then(|id| self.workspace.task(id))
            .and_then(|t| t.launcher)
        {
            return saved;
        }
        let mut destination = self
            .navigation
            .launcher_state()
            .unwrap_or_else(|| self.destination());
        if self.screen.index().is_some() && matches!(self.modal, None | Some(Modal::Communication))
        {
            destination = self.destination();
        }
        if destination.screen.index().is_none() {
            destination.screen = Screen::Home;
        }
        if destination.modal != Some(Modal::Communication) {
            destination.modal = None;
        }
        LauncherReturn {
            destination,
            apps: self.app_scroll_offset(),
            widgets: self.widget_scroll_offset(),
            open_tasks: self.open_tasks.position,
        }
    }
    pub(in crate::state) fn restore_launcher(&mut self, saved: LauncherReturn, now: u64) {
        self.navigate(saved.destination.screen, now);
        self.communication
            .restore_route(saved.destination.communication);
        let restore_search = saved.destination.search
            && saved.destination.search_token.is_some()
            && saved.destination.search_token == self.search.token()
            && saved.destination.search_context == self.search.context();
        self.navigation.clear();
        if let Some(level) = saved.destination.radial
            && self.desktop.orbit().children(level).is_some()
        {
            self.launcher.restore(level, now.saturating_sub(1000));
        }
        if saved.destination.modal == Some(Modal::Communication) {
            // A restored hub still owns a launcher parent. Keep it before
            // covering the page so closing the hub restores its folder too.
            self.remember();
            let mut parent = saved;
            parent.destination.modal = None;
            self.communication.parent = Some(parent);
            self.modal = Some(Modal::Communication);
            self.shade.settle(true, now, true);
            self.communication.refresh = true;
            if let Some(tab) = self.communication.route.owner() {
                let id = tab.application();
                self.restore_task_scene(id);
                if self
                    .workspace
                    .task(id)
                    .is_some_and(|task| task.mount == AppMount::Communication(tab))
                {
                    self.communication.defer_owner_resume(tab);
                } else {
                    self.communication_owner_failed();
                }
            }
        }
        self.restore_open_task_position(saved.open_tasks, now);
        if restore_search && saved.destination.screen.index().is_some() {
            self.launcher.restore_search(now);
            // Keep results available, but returning Home never summons a keyboard.
            self.keyboard.blur();
        }
        self.app_scroll.set_offset(
            saved.apps,
            if restore_search && self.search_replaces_content() {
                self.search_scroll_max()
            } else {
                self.launcher_app_scroll_max(saved)
            },
        );
        self.widget_scroll.set_offset(
            saved.widgets,
            if restore_search
                && self.search_replaces_content()
                && saved.destination.search_context == gen_desktop::search::SearchContext::Widgets
            {
                self.search_scroll_max()
            } else {
                self.widget_scroll_max()
            },
        );
        self.route_motion = None;
        self.pager = pager::Pager::new();
        self.motion_until = now;
    }
    pub(in crate::state) fn prepare_window_background(&mut self) {
        let saved = self.launcher_return();
        self.app_scroll
            .set_offset(saved.apps, self.launcher_app_scroll_max(saved));
        self.widget_scroll
            .set_offset(saved.widgets, self.widget_scroll_max());
        if let Some(level) = saved.destination.radial
            && self.desktop.orbit().children(level).is_some()
        {
            self.launcher
                .restore(level, self.last_frame.saturating_sub(1000));
        }
        self.restore_open_task_position(saved.open_tasks, self.last_frame);
    }
    fn launcher_app_scroll_max(&self, saved: LauncherReturn) -> i32 {
        if saved.destination.search
            && self.search_replaces_content()
            && saved.destination.search_token.is_some()
            && saved.destination.search_token == self.search.token()
            && saved.destination.search_context == self.search.context()
        {
            return self.search_scroll_max();
        }
        self.library_scroll_max(self.last_frame)
    }
    pub(super) fn restore_settings(&mut self, saved: SettingsWindow, now: u64) {
        self.screen = saved.destination.screen;
        self.modal = saved.destination.modal;
        self.privacy.page = saved.destination.privacy;
        self.privacy.direct = saved.destination.privacy_direct;
        self.store_page = saved.destination.store_page;
        self.navigation = saved.history;
        self.prepare_settings_page(self.screen, now);
        self.list_scroll
            .set_offset(saved.destination.offset, self.list_max());
        self.route_motion = None;
        self.motion_until = now;
    }
}
