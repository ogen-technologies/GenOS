//! Trusted routing for live tasks and native windows. No closed-task history.
use super::*;
use crate::Rect;
use gen_app_contract::{scene::AppScene, tasks::TaskIntent};
mod destinations;
mod model;
#[cfg(test)]
mod tests;
pub use model::AppMount;
pub(crate) use model::{
    Finish, Gesture, LauncherReturn, Motion, SettingsWindow, WINDOW_MS, Workspace, interpolate,
};
pub(crate) const APP_EXIT_MIN_LIFT: i32 = 48;
pub(crate) const APP_EXIT_SLOP: i32 = 12;

impl UiState {
    pub(super) fn sync_tasks(&mut self, shell: &Shell) {
        let mut removed = [None; gen_app_contract::APP_CAPACITY];
        for (i, task) in self.workspace.tasks.iter_mut().enumerate() {
            let Some(task) = task else { continue };
            if task.id == AppId::Terminal {
                continue;
            }
            let Some(record) = shell.applications().get(task.id) else {
                removed[i] = Some(task.id);
                continue;
            };
            if task.id == AppId::Settings || !task.ready {
                continue;
            }
            if task.instance.is_some_and(|generation| {
                generation != record.instance_generation || !record.running()
            }) {
                removed[i] = Some(task.id);
            } else if record.running() {
                task.instance = Some(record.instance_generation);
            }
        }
        for id in removed.into_iter().flatten() {
            let destination = self.launcher_return();
            let owned_scene = self.task_owns_scene(id);
            self.desktop_windows.owner.close(id);
            self.workspace.remove(id);
            self.workspace.forget(id);
            if owned_scene {
                self.clear_window_scene();
                self.clear_application_input();
                self.keyboard.blur();
                if self.communication_hosts_owner(id) {
                    self.communication_owner_failed();
                }
                if self.modal == Some(Modal::Application(id)) {
                    self.restore_launcher(destination, self.last_frame);
                }
            }
            self.reconcile_open_tasks(self.last_frame);
        }
    }
    // Input presentation excludes covered/closing content. Its private scene
    // still has an owner until the host retires it, including under Controls.
    pub(crate) fn task_owns_scene(&self, id: AppId) -> bool {
        self.modal == Some(Modal::Application(id))
            || self.covered_modal() == Some(Modal::Application(id))
            || (self.communication_hosts_owner(id)
                && self
                    .workspace
                    .task(id)
                    .is_some_and(|task| matches!(task.mount, AppMount::Communication(_))))
    }
    pub(super) fn communication_hosts_owner(&self, id: AppId) -> bool {
        self.communication
            .route
            .owner()
            .is_some_and(|tab| tab.application() == id)
            && (self.modal == Some(Modal::Communication)
                || self.covered_modal() == Some(Modal::Communication))
    }

    pub(super) fn clear_window_scene(&mut self) {
        self.app_segments.clear();
        if let Some(scene) = self.app_scene.as_mut() {
            scene.clear();
        }
        self.app_scene = None;
        self.app_text.clear();
    }
    pub(super) fn restore_task_scene(&mut self, id: AppId) {
        self.clear_window_scene();
        self.app_scene = self.workspace.preview(id).copied();
        self.app_segments.active = self
            .workspace
            .presentation(id)
            .and_then(|p| p.segments.clone())
            .map(|s| (id, s));
        if let Some(p) = self.workspace.presentation_mut(id)
            && let Some(resources) = p.resources.as_mut()
        {
            self.app_text = core::mem::take(&mut resources.text);
            if resources.vectors.owns(id) {
                self.vectors = core::mem::take(&mut resources.vectors);
            }
        }
        if let Some(scene) = self.app_scene.as_ref() {
            self.app_text
                .update(id, scene, Some(scene), &mut self.app_stats);
        }
    }
    pub fn fail_application(&mut self, id: AppId, request: u64, now: u64) {
        if self
            .workspace
            .task(id)
            .is_none_or(|task| task.request != request)
        {
            return;
        }
        let owned_scene = self.task_owns_scene(id);
        self.desktop_windows.owner.close(id);
        self.workspace.remove(id);
        self.workspace.forget(id);
        self.reconcile_open_tasks(now);
        if owned_scene {
            self.clear_window_scene();
            self.clear_application_input();
            self.keyboard.blur();
            if self.communication_hosts_owner(id) {
                self.communication_owner_failed();
            }
        }
        if self.modal == Some(Modal::Application(id)) {
            self.workspace.motion = None;
            self.restore_parent(now);
            self.open(Modal::Unavailable(id), now);
        }
        self.mark_dirty();
    }
    pub fn navigation_available(&self) -> bool {
        !self.session_covered() && self.modal != Some(Modal::Unlock)
    }
    pub(crate) fn foreground_window(&self) -> Option<AppId> {
        match self.modal.or(self.covered_modal()) {
            Some(Modal::Application(id)) => Some(id),
            Some(Modal::Controls) => match self.covered_modal() {
                Some(Modal::Application(id)) => Some(id),
                _ if self.screen.index().is_none() => Some(AppId::Settings),
                _ => None,
            },
            _ if self.screen.index().is_none() => Some(AppId::Settings),
            _ => None,
        }
    }
    pub(crate) fn window_compositing(&self) -> bool {
        self.workspace.motion.is_some()
            || self.workspace.gesture.is_some_and(|gesture| {
                !gesture.pending
                    && (gesture.y - gesture.last_y > 8 || gesture.window_origin.is_some())
                    && self.foreground_window().is_some()
            })
    }
    pub(crate) fn window_background(&self) -> Screen {
        self.workspace.motion.map_or_else(
            || self.launcher_return().destination.screen,
            |motion| motion.background,
        )
    }
    pub(crate) fn window_rect(&self, now: u64) -> (Rect, i32) {
        if let Some(motion) = self.workspace.motion {
            return (motion.rect(now), motion.radius(now));
        }
        let lift = self
            .workspace
            .gesture
            .map_or(0, |gesture| (gesture.y - gesture.last_y).clamp(0, 280));
        let target = layout::tasks::EXIT_PREVIEW;
        let (origin, radius) = self
            .workspace
            .gesture
            .and_then(|gesture| gesture.window_origin)
            .unwrap_or((layout::tasks::WINDOW, 0));
        (
            interpolate(origin, target, lift * 1024 / 280),
            radius + (28 - radius) * lift / 280,
        )
    }
    pub(crate) fn window_presentation(&self, now: u64) -> crate::composition::WindowPresentation {
        let (bounds, radius) = self.window_rect(now);
        let origin = self.foreground_window().map_or(bounds, |id| {
            self.workspace
                .task(id)
                .map_or(self.home_origin(id), |task| task.origin)
        });
        crate::composition::WindowPresentation::new(bounds, radius, origin.w)
    }
    pub(crate) fn touched_launch_origin(&self, id: AppId, x: i32, y: i32, now: u64) -> Rect {
        if self.search_replaces_content() {
            return self.launch_origin(id, now);
        }
        let l = self.launcher_layout(now);
        if self.screen == Screen::Applications && self.modal.is_none() {
            if let Some(r) = self.group_item_bounds(gen_desktop::orbit::Item::App(id), now) {
                return r;
            }
            if let Some(r) = self.favorite_origin(id, l, now)
                && r.contains(x, y)
            {
                return r;
            }
            if let Some(placement) = (0..self.library_item_count())
                .filter_map(|i| self.library_placement(i, now))
                .find(|placement| {
                    placement.item == gen_desktop::orbit::Item::App(id)
                        && placement.target.contains(x, y)
                })
            {
                return placement.icon;
            }
        }
        self.launch_origin(id, now)
    }
    pub(crate) fn launch_origin(&self, id: AppId, now: u64) -> Rect {
        if !self.search_replaces_content()
            && self.modal.is_none()
            && self.screen == Screen::Applications
        {
            let l = self.launcher_layout(now);
            if let Some(r) = self.group_item_bounds(gen_desktop::orbit::Item::App(id), now) {
                return r;
            }
            if let Some(placement) = (0..self.library_item_count())
                .filter_map(|i| self.library_placement(i, now))
                .find(|placement| placement.item == gen_desktop::orbit::Item::App(id))
            {
                let r = placement.icon;
                if l.apps_viewport().contains(r.x + r.w / 2, r.y + r.h / 2) {
                    return r;
                }
            }
            if let Some(r) = self.favorite_origin(id, l, now) {
                return r;
            }
        }
        if self.search_visible()
            && let Some(i) = (0..self.local_search_count())
                .find(|i| self.local_result(*i).and_then(|result| result.application) == Some(id))
        {
            let search = self.search_layout(now);
            let r = search.result(i, self.local_search_count());
            let icon = Rect::new(r.x + (r.w - 56) / 2, r.y, 56, 56);
            if icon.intersection(search.results) == icon {
                return icon;
            }
        }
        if id == AppId::Settings
            && let Some(i) = self
                .desktop
                .shortcuts()
                .iter()
                .position(|c| *c == Some(Control::Settings))
        {
            return self.header_layout().slot(i);
        }
        self.home_origin(id)
    }
    fn favorite_origin(
        &self,
        id: AppId,
        layout: crate::launcher_space::LauncherLayout,
        now: u64,
    ) -> Option<Rect> {
        (0..6)
            .filter_map(|i| self.favorite_placement_for(i, layout, now))
            .find_map(|(item, rect)| (item == gen_desktop::orbit::Item::App(id)).then_some(rect))
    }
    fn home_origin(&self, id: AppId) -> Rect {
        if id == AppId::Settings
            && let Some(i) = self
                .desktop
                .shortcuts()
                .iter()
                .position(|c| *c == Some(Control::Settings))
        {
            return self.header_layout().slot(i);
        }
        self.launcher_layout(self.last_frame).communication
    }

    /// Fresh shortcuts establish a new return destination, even for an existing identity.
    pub(super) fn launch_window(
        &mut self,
        id: AppId,
        origin: Option<Rect>,
        now: u64,
    ) -> Option<Effect> {
        // These identities own native content inside the communication space;
        // every public shortcut uses that space, never a second standalone UI.
        if let Some(tab) = gen_app_contract::communication::Tab::ALL
            .into_iter()
            .find(|tab| tab.application() == id && !layout::desktop::ENABLED)
        {
            if self.session_covered() {
                return None;
            }
            if self.editing() {
                self.end_edit();
            }
            if self.screen.index().is_none() {
                self.save_window();
                self.restore_launcher(self.launcher_return(), now);
            }
            return self.open_communication(tab, now);
        }
        self.open_window(id, origin, false, now)
    }
    /// Resume the instance/subroute, but return to the view used for this activation.
    pub(super) fn resume_task(
        &mut self,
        id: AppId,
        origin: Option<Rect>,
        now: u64,
    ) -> Option<Effect> {
        let task = self.workspace.task(id)?;
        if let AppMount::Communication(tab) = task.mount {
            if self.editing() {
                self.end_edit();
            }
            self.save_window();
            self.communication.parent = Some(self.launcher_return());
            self.remember();
            self.restore_communication_owner(tab, now);
            return self.launch_communication_owner(tab, now);
        }
        self.open_window(id, origin, true, now)
    }
    fn open_window(
        &mut self,
        id: AppId,
        origin: Option<Rect>,
        resume: bool,
        now: u64,
    ) -> Option<Effect> {
        if id == AppId::Terminal && self.session_covered() {
            return None;
        }
        if layout::desktop::ENABLED && id == AppId::Settings {
            self.open_desktop_settings(
                if resume {
                    self.desktop_shell.settings
                } else {
                    Screen::Settings
                },
                now,
            );
            return None;
        }
        if self.window_mode() == gen_desktop::windows::Mode::Windowed && id != AppId::Settings {
            if self.session_covered()
                || !self.catalog_item(id).is_some_and(|app| {
                    app.available && (id == AppId::Terminal || app.subject.is_some())
                })
            {
                return None;
            }
            let origin = origin.unwrap_or_else(|| self.launch_origin(id, now));
            return self.open_desktop_window(id, origin, now);
        }
        self.route_motion = None;
        if id != AppId::Settings
            && !self.catalog_item(id).is_some_and(|app| {
                app.available && (id == AppId::Terminal || app.subject.is_some())
            })
        {
            self.open(Modal::Unavailable(id), now);
            return None;
        }
        let origin = origin.unwrap_or_else(|| {
            if resume {
                self.open_task_placements(now)
                    .find(|placement| placement.app == id)
                    .map(|placement| placement.icon)
                    .unwrap_or_else(|| self.home_origin(id))
            } else {
                self.launch_origin(id, now)
            }
        });
        if self.editing() {
            self.end_edit();
        }
        let launcher = self.launcher_return();
        self.save_window();
        let settings = (resume && id == AppId::Settings)
            .then(|| self.workspace.settings.clone())
            .flatten();
        let defer_rail = launcher.destination.screen == Screen::Applications
            && self.workspace.task(id).is_none_or(|t| t.rail_after != 0);
        let request = self.workspace.open(id, origin)?;
        let task = self.workspace.tasks[0].as_mut()?;
        task.launcher = Some(launcher);
        if defer_rail {
            task.rail_after = now.saturating_add(500);
        }
        self.workspace.gesture = None;
        self.reconcile_open_tasks(now);
        if id == AppId::Settings {
            self.navigate(Screen::Settings, now);
            if let Some(settings) = settings {
                self.restore_settings(settings, now);
            }
        } else {
            self.restore_task_scene(id);
            self.open(Modal::Application(id), now);
        }
        self.start_window_motion(
            origin,
            layout::tasks::WINDOW,
            origin.w.min(origin.h) / 2,
            0,
            Finish::Stay,
            now,
        );
        self.queue_desktop_viewport(id);
        if id == AppId::Terminal {
            self.enter_terminal(now);
        }
        (!id.hosted()).then_some(Effect::Task(TaskIntent::Open { app: id, request }))
    }
    pub(super) fn launch_communication_owner(
        &mut self,
        tab: gen_app_contract::communication::Tab,
        now: u64,
    ) -> Option<Effect> {
        let id = tab.application();
        if !self
            .catalog_item(id)
            .is_some_and(|app| app.available && app.subject.is_some())
        {
            self.communication_owner_failed();
            return None;
        }
        if self.editing() {
            self.end_edit();
        }
        self.save_window();
        let mut launcher = self.communication.parent.unwrap_or_else(|| {
            let mut launcher = self.launcher_return();
            if let Some(parent) = self.navigation.launcher_state() {
                launcher.destination = parent;
            }
            // The embedded mount returns outside Communication, never to itself.
            if launcher.destination.modal == Some(Modal::Communication) {
                launcher.destination.modal = None;
            }
            launcher
        });
        if launcher.destination.modal == Some(Modal::Communication) {
            if let Some(parent) = self
                .navigation
                .launcher_state()
                .filter(|parent| parent.modal != Some(Modal::Communication))
            {
                launcher.destination = parent;
            } else {
                launcher.destination.modal = None;
            }
        }
        let origin = self.home_origin(id);
        let request = self.workspace.open(id, origin)?;
        let task = self.workspace.tasks[0].as_mut()?;
        task.mount = AppMount::Communication(tab);
        task.launcher = Some(launcher);
        self.restore_communication_owner(tab, now);
        self.restore_task_scene(id);
        self.reconcile_open_tasks(now);
        Some(Effect::Task(TaskIntent::Open { app: id, request }))
    }
    pub(crate) fn save_window(&mut self) {
        if let Some(presented) = self.presented_app()
            && let Some(scene) = self.app_scene
        {
            let segments = self
                .app_segments
                .active
                .as_ref()
                .filter(|(id, _)| *id == presented.id)
                .map(|(_, set)| set.clone());
            self.workspace.save_segments(presented.id, scene, segments);
            if self.window_mode() == gen_desktop::windows::Mode::Windowed
                && self.desktop_windows.owner.get(presented.id).is_some()
            {
                self.workspace.ensure_resources(presented.id);
                if let Some(resources) = self
                    .workspace
                    .presentation_mut(presented.id)
                    .and_then(|p| p.resources.as_mut())
                {
                    if self.app_text.owns(presented.id) {
                        resources.text = core::mem::take(&mut self.app_text);
                    }
                    if self.vectors.owns(presented.id) {
                        resources.vectors = core::mem::take(&mut self.vectors);
                    }
                }
            }
            if matches!(presented.mount, AppMount::Communication(_)) {
                self.native_routes.remember_scroll(
                    presented.id,
                    scene.navigation.route,
                    self.communication.scroll.offset(),
                );
            }
        } else if self.foreground_window() == Some(AppId::Settings) {
            self.workspace.settings = Some(SettingsWindow {
                destination: self.destination(),
                history: self.navigation.clone(),
            });
        }
    }
    fn start_window_motion(
        &mut self,
        from: Rect,
        to: Rect,
        from_radius: i32,
        to_radius: i32,
        finish: Finish,
        now: u64,
    ) {
        self.prepare_window_background();
        self.workspace.motion = Some(Motion {
            from,
            to,
            from_radius,
            to_radius,
            finish,
            start: now,
            background: self.launcher_return().destination.screen,
        });
        self.motion_until = now;
        self.mark_dirty();
        if self.reduced_motion {
            self.advance_workspace(now.saturating_add(WINDOW_MS));
        }
    }
    pub(super) fn window_home(&mut self, now: u64, parent: bool) {
        if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && let Some(id) = self.foreground_window()
            && self.minimize_desktop_window(id, now)
        {
            return;
        }
        if let Some(id) = self.foreground_window() {
            self.save_window();
            self.clear_application_input();
            self.keyboard.blur();
            let (from, radius) = self.window_rect(now);
            let target = self
                .workspace
                .task(id)
                .map_or(self.home_origin(id), |task| task.origin);
            self.start_window_motion(
                from,
                target,
                radius,
                target.w.min(target.h) / 2,
                if parent { Finish::Parent } else { Finish::Home },
                now,
            );
            self.workspace.gesture = None;
        } else {
            self.workspace.gesture = None;
            self.restore_launcher(self.launcher_return(), now);
        }
    }
    pub(super) fn close_task(&mut self, id: AppId, now: u64) -> Option<Effect> {
        if self.animate_desktop_close(id, now) {
            return None;
        }
        self.close_task_now(id, now)
    }
    pub(super) fn close_task_now(&mut self, id: AppId, now: u64) -> Option<Effect> {
        let task = self.workspace.task(id)?;
        if id == AppId::Terminal {
            self.revoke_terminal()
        }
        self.desktop_windows.owner.close(id);
        if layout::desktop::ENABLED && id == AppId::Settings {
            self.desktop_shell.reset_settings();
            self.settings_ui.clear();
            self.prepare_settings_page(Screen::Home, now);
        }
        let presented = self.presented_app().is_some_and(|app| app.id == id)
            || self.foreground_window() == Some(id);
        self.workspace.remove(id);
        self.workspace.forget(id);
        self.advance_desktop_shell(now);
        if presented {
            self.clear_window_scene();
            self.clear_application_input();
            self.keyboard.blur();
            if layout::desktop::ENABLED {
                self.modal = None;
            }
            if let Some(launcher) = task.launcher {
                self.restore_launcher(launcher, now);
            }
        }
        self.reconcile_open_tasks(now);
        self.mark_dirty();
        (id != AppId::Terminal).then_some(Effect::Task(TaskIntent::Close(id)))
    }
    pub(super) fn close_tasks(&mut self, now: u64) -> Option<Effect> {
        if self.modal.is_some() || self.screen.index().is_none() || self.workspace.count() == 0 {
            return None;
        }
        self.revoke_terminal();
        self.begin_open_tasks_close(now);
        self.desktop_windows.clear();
        self.workspace.queue_closes();
        self.clear_window_scene();
        self.mark_dirty();
        self.take_pending_task_close()
    }
    pub(super) fn take_pending_task_close(&mut self) -> Option<Effect> {
        self.workspace
            .take_pending_close()
            .map(|id| Effect::Task(TaskIntent::Close(id)))
    }
    /// Drain at most one previously authorized individual task close per service slot.
    pub fn take_deferred_effect(&mut self) -> Option<Effect> {
        self.terminal
            .effect
            .take()
            .or_else(|| self.take_desktop_close())
            .or_else(|| self.take_assistant_intent_navigation())
            .or_else(|| self.take_key_portfolio_effect())
            .or_else(|| self.take_notification_management())
            .or_else(|| self.take_pending_task_close())
            .or_else(|| self.take_connectivity_refresh())
            .or_else(|| self.take_notification_refresh())
    }
    pub fn complete_application(
        &mut self,
        id: AppId,
        request: u64,
        mut scene: AppScene,
        now: u64,
    ) -> bool {
        if self
            .workspace
            .task(id)
            .is_none_or(|task| task.request != request)
            || scene.validate().is_err()
            || !self.admit_application_scene(id, request, &scene)
        {
            scene.clear();
            return false;
        }
        if let Some(task) = self
            .workspace
            .tasks
            .iter_mut()
            .flatten()
            .find(|task| task.id == id)
        {
            task.ready = true;
        }
        self.workspace.save(id, scene);
        if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && self.desktop_windows.owner.get(id).is_some()
        {
            self.workspace.ensure_resources(id);
        }
        if self.window_mode() == gen_desktop::windows::Mode::Windowed {
            self.desktop_scene_committed(id, &scene);
        }
        self.show_application(id, scene, now);
        self.queue_desktop_viewport(id);
        true
    }
    pub(super) fn advance_workspace(&mut self, now: u64) {
        if let Some(motion) = self.workspace.motion
            && now >= motion.start.saturating_add(WINDOW_MS)
        {
            self.workspace.motion = None;
            match motion.finish {
                Finish::Stay => {}
                Finish::Parent | Finish::Home => {
                    self.restore_launcher(self.launcher_return(), now);
                }
            }
            self.motion_until = now;
            self.pager = super::pager::Pager::new();
            self.mark_dirty();
        }
    }
}
