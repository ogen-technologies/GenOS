use super::*;
// A tap may drift this far on either axis. Crossing the same threshold starts
// gesture recognition, so header jitter cannot reveal a panel beneath a tap.
const TAP_SLOP: u32 = 14;
impl Press {
    /// The large stationary lens tolerates finger roll. Use the same threshold
    /// for feedback, gesture takeover and release, including coalesced reports.
    pub(super) fn slop(self) -> u32 {
        if self.action == Some(Action::Search) {
            24
        } else {
            TAP_SLOP
        }
    }
}
impl UiState {
    /// Collection time is exclusively motion evidence. Actions, authentication,
    /// idle timeouts and animation starts continue to use dispatch time.
    pub fn pointer_sample(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        shell: &Shell,
        observed: u64,
        now: u64,
    ) -> Option<Effect> {
        self.input_observed = Some(observed.min(now));
        let result = self.pointer(x, y, phase, shell, now);
        self.input_observed = None;
        result
    }
    pub(super) fn motion_time(&self, now: u64) -> u64 {
        self.input_observed.unwrap_or(now)
    }

    /// Input can finish a transition before the renderer commits its last
    /// frame, including when presentation is temporarily backpressured.
    pub(super) fn advance_input_transitions(&mut self, now: u64) {
        self.advance_desktop_transitions(now);
        self.native_routes.advance(now);
        if self.presented_app().is_none() {
            self.native_routes.cancel_motion();
        }
        self.advance_launcher(now);
        self.finish_controls(now);
    }

    pub(super) fn lens_capture(&self) -> Option<Press> {
        if self.assistant_on_home() {
            return None;
        }
        self.press.filter(|p| {
            p.action == Some(Action::Search)
                && !p.moved
                && !p.held
                && p.axis == Axis::Pending
                && self.screen.index().is_some()
                && matches!(self.modal, None | Some(Modal::Communication))
                && !self.window_compositing()
                && !self.launcher.searching()
        })
    }
    pub(super) fn begin_hold(&mut self, now: u64) {
        if self.begin_widget_hold(now) {
            return;
        }
        let Some(mut p) = self.press else {
            return;
        };
        if p.moved || p.held || self.drag.is_some() || now.saturating_sub(p.started) < 450 {
            return;
        }
        if self.begin_library_hold(now) {
            return;
        }
        match p.action {
            Some(Action::Control(control)) => {
                if !self.controls_expanded(now) {
                    // Holding a closed header never edits or toggles a shortcut.
                    p.held = true;
                    self.press = Some(p);
                    self.mark_dirty();
                    return;
                }
                if self.desktop.shortcuts().contains(&Some(control)) {
                    self.desktop.unpin(control);
                    self.redraw_overlay(); // Consume the release; never toggle the control.
                    self.toast = self.tr("Raccourci replacé dans le centre de contrôle.");
                    self.toast_until = now.saturating_add(1800);
                    return;
                }
                self.begin_control_drag(control, now);
            }
            Some(Action::SearchSelection(selection)) => {
                if let Some(app) = self.search_selection_application(selection) {
                    self.open_app_menu(app, now, true);
                }
            }
            Some(Action::Folder(id)) => {
                self.orbit_action(orbit::OrbitAction::Manage(id), now);
            }
            Some(Action::Launch(app) | Action::ResumeTask(app)) => {
                self.open_app_menu(app, now, true);
            }
            _ => {}
        }
    }
    pub fn pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        shell: &Shell,
        now: u64,
    ) -> Option<Effect> {
        let observed = self.motion_time(now);
        if let Some(effect) = self.power_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.calls_pointer(x, y, phase, now) {
            return effect;
        }
        if self.lock_handoff_active(now) {
            return None;
        }
        if self.screen_off() {
            return self.device_pointer(x, y, phase, now).flatten();
        }
        if let Some(effect) = self.setup_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.device_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.project_credentials_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.project_review_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.action_pointer(x, y, phase, now) {
            return effect;
        }
        self.advance_input_transitions(now);
        self.sync_applications(shell);
        // The HAL normally filters invalid coordinates. Keep this boundary safe
        // for alternate input adapters, tests and future accessibility devices.
        let phase = if !crate::Rect::new(0, 0, crate::WIDTH as i32, crate::HEIGHT as i32)
            .contains(x, y)
            // A notice blocks a new press, but cannot steal a gesture that
            // already owns the pointer when a service publishes that notice.
            || (phase == Phase::Down
                && layout::notice(self, now).is_some_and(|r| r.contains(x, y)))
        {
            Phase::Cancel
        } else {
            phase
        };
        if phase == Phase::Down {
            self.dismiss_desktop_feedback();
        }
        if phase == Phase::Move {
            self.track_desktop_feedback(x, y, now);
            self.track_desktop_hover(x, y, now);
        }
        if matches!(phase, Phase::Down | Phase::Up) || (phase == Phase::Move && self.interacting())
        {
            self.note_interaction(now);
        }
        if let Some(effect) = self.terminal_pointer(x, y, phase, now) {
            return effect;
        }
        if !layout::desktop::ENABLED
            && let Some(effect) = self.system_pointer(x, y, phase, now)
        {
            self.back_gesture = None;
            self.native_routes.cancel_motion();
            return effect;
        }
        if (self.window_mode() == gen_desktop::windows::Mode::Windowed
            || self.app_segments.capture.is_some())
            && let Some(effect) = self.application_pointer(x, y, phase, now)
        {
            return effect;
        }
        if (self.desktop_windows_interacting()
            || !(layout::desktop::ENABLED
                && (self.desktop_shell_hit(x, y, now).is_some()
                    || y < layout::HEADER_HEIGHT
                    || self
                        .press
                        .is_some_and(|p| self.desktop_shell_hit(p.x, p.y, now).is_some()))))
            && let Some(effect) = self.desktop_pointer_with_shell(x, y, phase, now, Some(shell))
        {
            return effect;
        }
        if self.back_pointer(x, y, phase, now) {
            return None;
        }
        if let Some(effect) = self.application_pointer(x, y, phase, now) {
            return effect;
        }
        if let Some(effect) = self.app_menu_pointer(x, y, phase, now) {
            return effect;
        }
        if !layout::desktop::ENABLED
            && let Some(effect) = self.communication_pointer(x, y, phase, shell, now)
        {
            return effect;
        }
        if self.query_active()
            && !self.closing
            && (phase == Phase::Down || self.keyboard.interacting() || self.press.is_none())
            && let Some(edit) = self.keyboard.pointer(x, y, phase, now, self.reduced_motion)
        {
            self.press = None;
            self.mark_dirty();
            // Update capture/coordinates before evaluating hold deadlines.
            // A cancellation or release must never fire a pending repeat.
            let edit = edit.or_else(|| {
                if matches!(phase, Phase::Down | Phase::Move) {
                    self.keyboard.tick(now)
                } else {
                    None
                }
            });
            return edit.and_then(|e| self.edit_text(e, now));
        }
        if self.native_routes.presented() && self.back_gesture.is_none() {
            return None;
        }
        if !layout::desktop::ENABLED
            && let Some(effect) = self.open_tasks_pointer(x, y, phase, now)
        {
            return effect;
        }
        if phase == Phase::Down && self.modal == Some(Modal::Controls) && self.shade.animating(now)
        {
            // Capture at Down, before the next coalesced move can advance the
            // animation. Even an untouched release resumes this same extent.
            self.shade
                .begin_from(y, self.shade.extent(now), self.shade.opened(), observed);
            self.closing = false;
        }
        if self.closing || self.launcher.closing() {
            return None;
        }
        if !(layout::desktop::ENABLED
            && self.widget_surface_uncovered()
            && (self.launcher_layout(now).content.contains(x, y)
                || self.widget_dragging()
                || self
                    .press
                    .is_some_and(|p| self.launcher_layout(now).content.contains(p.x, p.y))))
            && let Some(effect) = self.controls_pointer(x, y, phase, shell, now)
        {
            return effect;
        }
        if let Some(effect) = self.search_pointer(x, y, phase, shell, now) {
            return effect;
        }
        if let Some(effect) = self.library_pointer(x, y, phase, now) {
            return effect;
        }
        if self.library_edit_pointer(x, y, phase, now) {
            return None;
        }
        if let Some(effect) = self.widgets_pointer(x, y, phase, now) {
            return effect;
        }
        if matches!(phase, Phase::Move | Phase::Up) {
            // A delayed/coalesced report carries movement evidence before a
            // hold deadline. Never open a menu from the old stationary press
            // and then deliver this same report to that newly opened menu.
            if phase == Phase::Move
                || (self.press.is_some_and(|p| p.last_x != x || p.last_y != y)
                    && self.drag.is_none())
            {
                self.track_pointer(x, y, now, phase == Phase::Move);
            }
            self.begin_hold(now);
            if self.library_edit_pointer(x, y, phase, now) {
                return None;
            }
            if let Some(effect) = self.widgets_pointer(x, y, phase, now) {
                return effect;
            }
        }
        if let Some(effect) = self.app_menu_pointer(x, y, phase, now) {
            return effect;
        }
        match phase {
            Phase::Cancel => {
                if self
                    .press
                    .is_some_and(|p| matches!(p.action, Some(Action::RefractionSlider(_))))
                {
                    self.system_changed();
                }
                if self.shade.tracking() {
                    self.release_controls(now, true);
                } else {
                    let offset = self.page_offset(now);
                    self.app_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        true,
                        self.library_scroll_max(now),
                    );
                    self.widget_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        true,
                        self.widget_scroll_max(),
                    );
                    let max = self.privacy_scroll_max();
                    self.privacy.scroll_mut().release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        true,
                        max,
                    );
                    self.list_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        true,
                        self.list_max(),
                    );
                    self.redraw_overlay();
                    self.widget_scroll.stop(self.widget_scroll_max());
                    self.pager.settle(offset, now, self.reduced_motion);
                }
            }
            Phase::Down => {
                let transition = self.transitioning(now);
                let target = layout::hit_at(self, shell, x, y, now);
                // Folder content can still animate while the page's search
                // control is stationary, including the Apps and Widgets rails.
                // Accept that live target once the page geometry has settled.
                let stationary_search = self.screen.index().is_some()
                    && self.modal.is_none()
                    && self.page_offset(now).abs() <= 4
                    && target == Some(Action::Search);
                let page = self.modal.is_none()
                    && self.screen.index().is_some()
                    && self.page_gesture_origin(x, y, now)
                    && y >= layout::HEADER_HEIGHT;
                if transition && !page {
                    return None;
                }
                let resumed = page && self.pager.animating(now) && !stationary_search;
                let pan_origin = if resumed { self.page_offset(now) } else { 0 };
                if resumed {
                    self.pager.track(pan_origin);
                    self.motion_until = now;
                }
                let moving_list = if self.list_origin(x, y) {
                    let moving = self.list_scroll.animating(now);
                    self.list_scroll.begin(y, observed);
                    moving
                } else if self.modal.is_none() && self.screen == Screen::Applications {
                    let moving = self.library_pan_resumed()
                        || (self.app_scroll.animating(now)
                            && self.launcher_layout(now).apps_viewport().contains(x, y));
                    self.app_scroll.begin(y, observed);
                    moving
                } else if self.widget_surface_uncovered() && self.widget_scroll_origin(y) {
                    let moving = self.widget_scroll.animating(now);
                    self.widget_scroll.begin(y, observed);
                    moving
                } else if self.screen == Screen::Privacy
                    && self.modal.is_none()
                    && layout::privacy::viewport(self).contains(x, y)
                {
                    let moving = self.privacy.scroll().animating(now);
                    self.privacy.scroll_mut().begin(y, observed);
                    moving
                } else {
                    false
                };
                self.press = Some(Press {
                    slider_origin: self.press_slider_origin(target),
                    action: if (transition && !stationary_search) || moving_list {
                        None
                    } else {
                        target
                    },
                    x,
                    y,
                    last_x: x,
                    last_y: y,
                    sampled: observed,
                    observed_start: observed,
                    velocity_x: 0,
                    motion_x: motion::History::new(x, observed),
                    pan_origin,
                    resumed,
                    started: now,
                    moved: resumed || moving_list,
                    axis: if resumed {
                        Axis::Horizontal
                    } else {
                        Axis::Pending
                    },
                    held: false,
                });
                if let Some(Action::RefractionSlider(level)) = target {
                    self.desktop.set_glass_refraction(level);
                }
                self.mark_dirty();
            }
            Phase::Move => {}
            Phase::Up => {
                if self.shade.tracking() {
                    self.shade.track(y, observed);
                    self.release_controls(now, false);
                    return None;
                }
                if self.press.is_none() && self.drag.is_none() {
                    return None;
                }
                let pressed = self.press.take();
                let pan = self.page_offset(now);
                self.pager = pager::Pager::new();
                self.mark_dirty();
                if let Some(drag) = self.drag.take() {
                    let action = match drag.item {
                        DragItem::Control(_) => None, // Controls owns its preview and commit.
                        DragItem::Widget(i) => layout::widget_cell_at(self, x, y)
                            .map(|cell| Action::MoveWidget(i, cell)),
                    };
                    if let Some(action) = action {
                        self.activate(action, now);
                    }
                    self.widget_scroll.stop(self.widget_scroll_max());
                    return None;
                }
                let p = pressed?;
                if self.modal == Some(Modal::Preferences)
                    && matches!(p.action, Some(Action::RefractionSlider(_)))
                {
                    self.desktop
                        .set_glass_refraction(layout::appearance::slider().dragged_value(
                            x,
                            (p.x, p.y),
                            p.slider_origin,
                        ));
                    // Refresh cached pages once at release. During capture only
                    // the live optical preview changes, with no repeated blur.
                    if self.desktop.glass_refraction() != p.slider_origin {
                        self.system_changed();
                    }
                    return None;
                }
                let dx = x.saturating_sub(p.x);
                let dy = y.saturating_sub(p.y);
                if self.list_layout().is_some() && p.axis == Axis::Vertical {
                    self.list_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        self.list_max(),
                    );
                    return None;
                }
                if self.modal.is_none()
                    && self.screen == Screen::Privacy
                    && p.axis == Axis::Vertical
                {
                    let max = self.privacy_scroll_max();
                    self.privacy.scroll_mut().release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        max,
                    );
                    return None;
                }
                if self.modal.is_none()
                    && p.y >= layout::HEADER_HEIGHT
                    && p.axis == Axis::Horizontal
                {
                    let recent = observed.saturating_sub(p.sampled) <= 100;
                    let fling = pan.abs() >= 28
                        && recent
                        && p.velocity_x.abs() >= 650
                        && p.velocity_x.signum() == pan.signum();
                    let distance = if p.resumed && dx.unsigned_abs() < TAP_SLOP {
                        240
                    } else {
                        crate::WIDTH as i32 / 2
                    };
                    // The captured axis owns release. Do not reject a visible
                    // horizontal drag with a second, stricter diagonal threshold.
                    if (pan.abs() > distance || fling)
                        && let Some(screen) = self
                            .screen
                            .adjacent(self.handedness().direction(-pan.signum()))
                    {
                        self.navigate(screen, now);
                        self.pager.settle(
                            (crate::WIDTH as i32 - pan.abs()) * (-pan.signum()),
                            now,
                            self.reduced_motion,
                        );
                    } else {
                        self.pager.settle(pan, now, self.reduced_motion);
                    }
                    return None;
                }
                if self.modal.is_none()
                    && self.screen == Screen::Applications
                    && p.axis == Axis::Vertical
                {
                    self.app_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        self.library_scroll_max(now),
                    );
                    return None;
                }
                if self.widget_surface_uncovered() && p.axis == Axis::Vertical {
                    self.widget_scroll.release_sampled(
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        self.widget_scroll_max(),
                    );
                    self.reveal_widget_scrollbar(now);
                    return None;
                }
                if pan != 0 {
                    self.pager.settle(pan, now, self.reduced_motion);
                }
                if !p.moved
                    && !p.held
                    && let Some(action) = p.action
                {
                    // Keep the stationary lens captured across small release
                    // drift at its perimeter. A swipe, cancellation or route
                    // change has already invalidated this capture above.
                    if action == Action::Search
                        && self.screen == Screen::Home
                        && self.modal.is_none()
                        && !self.search_visible()
                        && p.axis == Axis::Pending
                        && self.launcher_layout(now).search.inset(-14).contains(x, y)
                    {
                        return self.activate(action, now);
                    }
                    if dx.unsigned_abs() <= p.slop()
                        && dy.unsigned_abs() <= p.slop()
                        && let Some(released) = layout::hit_at(self, shell, x, y, now)
                        && (released == action
                            || matches!(
                                (action, released),
                                (Action::FocusSearch(_), Action::FocusSearch(_))
                                    | (Action::FocusWidgetTag(_), Action::FocusWidgetTag(_))
                            )
                            || matches!((action, released),
                                (Action::SettingsSlider(a, _), Action::SettingsSlider(b, _)) if a == b))
                    {
                        if let Action::Launch(id) = released {
                            let origin = self.touched_launch_origin(id, p.x, p.y, now);
                            return self.launch_window(id, Some(origin), now);
                        }
                        // A slider tap owns the value chosen at Down. Small
                        // finger roll may change hit-test quantization, but
                        // must neither discard the tap nor seek another value.
                        return self.activate(
                            if matches!(action, Action::SettingsSlider(_, _)) {
                                action
                            } else {
                                released
                            },
                            now,
                        );
                    }
                }
            }
        }
        None
    }
}

impl UiState {
    fn track_pointer(&mut self, x: i32, y: i32, now: u64, fine_drag: bool) {
        let observed = self.motion_time(now);
        if self.shade.tracking() {
            self.shade.track(y, observed);
            self.mark_dirty();
            return;
        }
        if let Some(drag) = &mut self.drag {
            drag.x = x;
            drag.y = y;
            self.mark_dirty();
            return;
        }
        if self.settings_slider_track(x, y, now, fine_drag) {
            return;
        }
        if let Some(mut p) = self.press {
            if self.modal == Some(Modal::Preferences)
                && matches!(p.action, Some(Action::RefractionSlider(_)))
            {
                self.desktop
                    .set_glass_refraction(layout::appearance::slider().dragged_value(
                        x,
                        (p.x, p.y),
                        p.slider_origin,
                    ));
                p.last_x = x;
                p.last_y = y;
                p.moved = true;
                self.press = Some(p);
                self.mark_dirty();
                return;
            }
            let dx = x.saturating_sub(p.x);
            let dy = y.saturating_sub(p.y);
            let opening = (p.y < layout::HEADER_HEIGHT
                || (self.screen == Screen::Home
                    && self.modal.is_none()
                    && p.action.is_none()
                    && !self.search_visible()))
                && self.modal != Some(Modal::Controls)
                && self.header_interactive()
                && dy > 0
                && dy.unsigned_abs() > TAP_SLOP;
            let closing = self.controls_expanded(now)
                && dy < 0
                && dy.unsigned_abs() > TAP_SLOP
                && self.controls_close_origin(p.x, p.y, now)
                && !(layout::desktop::ENABLED
                    && self.launcher_layout(now).content.contains(p.x, p.y)
                    && (p.action.is_some() || self.widget_scroll_max() > 0 || self.editing()))
                && !matches!(p.action, Some(Action::Brightness(_)));
            if (opening || closing) && dy.unsigned_abs() > dx.unsigned_abs() {
                if opening {
                    self.open(Modal::Controls, now);
                }
                // A new route starts at zero; a captured open panel starts at
                // its displayed endpoint. Interrupted settles are captured at
                // Down above, so this branch never resets their visible phase.
                self.shade.begin_from(
                    p.y,
                    if opening { 0 } else { self.shade.extent(now) },
                    !opening,
                    p.observed_start,
                );
                self.shade.track(y, observed);
                self.closing = false;
                p.action = None;
                p.moved = true;
                self.press = Some(p);
                self.pager = pager::Pager::new();
                self.mark_dirty();
                return;
            }
            if x != p.last_x {
                p.motion_x.observe(x, observed);
                p.velocity_x = p.motion_x.velocity(observed, 3000);
                p.sampled = observed;
            }
            p.last_x = x;
            p.last_y = y;
            let slop = p.slop();
            let displaced = dx.unsigned_abs() > slop || dy.unsigned_abs() > slop;
            if (displaced || p.moved) && p.axis == Axis::Pending {
                let horizontal = dx.unsigned_abs();
                let vertical = dy.unsigned_abs();
                // Home has no vertical content to capture. An initial
                // vertical wobble must not lock out a later horizontal swipe.
                if horizontal > slop && horizontal * 5 >= vertical * 6 {
                    p.axis = Axis::Horizontal;
                } else if (self.list_origin(p.x, p.y)
                    || (self.screen != Screen::Home
                        && (self.screen != Screen::Widgets || self.widget_scroll_origin(p.y))))
                    && vertical * 5 > horizontal * 6
                {
                    p.axis = Axis::Vertical;
                }
            }
            let cancelled = if p.action == Some(Action::Search) {
                // A vertical wobble over this stationary button has no scroll
                // owner. Keep capture until a real gesture wins or the finger
                // leaves retention; movement alone must not create a dead tap.
                p.axis != Axis::Pending
                    || !self.launcher_layout(now).search.inset(-14).contains(x, y)
            } else {
                displaced
            };
            if cancelled {
                if !p.moved {
                    self.mark_dirty();
                }
                p.moved = true;
            }
            if p.axis == Axis::Vertical && self.list_origin(p.x, p.y) {
                self.list_scroll.track(y, observed, self.list_max());
                self.mark_dirty();
            } else if (self.modal.is_none()
                || (layout::desktop::ENABLED && self.widget_surface_uncovered()))
                && p.y >= layout::HEADER_HEIGHT
            {
                if p.axis == Axis::Horizontal
                    && self.screen.index().is_some()
                    && self.page_gesture_origin(p.x, p.y, now)
                {
                    let offset = p.pan_origin.saturating_add(dx.saturating_mul(2));
                    let pan = if self
                        .screen
                        .adjacent(self.handedness().direction(-offset.signum()))
                        .is_some()
                    {
                        offset.clamp(-(crate::WIDTH as i32), crate::WIDTH as i32)
                    } else {
                        0
                    };
                    self.pager.track(pan);
                    self.mark_dirty();
                } else if p.axis == Axis::Vertical && self.screen == Screen::Applications {
                    self.app_scroll
                        .track(y, observed, self.library_scroll_max(now));
                    self.mark_dirty();
                } else if p.axis == Axis::Vertical && self.widget_surface() {
                    self.widget_scroll
                        .track(y, observed, self.widget_scroll_max());
                    self.reveal_widget_scrollbar(now);
                    self.mark_dirty();
                } else if p.axis == Axis::Vertical
                    && self.screen == Screen::Privacy
                    && layout::privacy::viewport(self).contains(p.x, p.y)
                {
                    let max = self.privacy_scroll_max();
                    self.privacy.scroll_mut().track(y, observed, max);
                    self.mark_dirty();
                }
            }
            if self.modal == Some(Modal::Controls)
                && matches!(p.action, Some(Action::Brightness(_)))
            {
                self.desktop
                    .set_brightness(self.controls_layout(now).brightness_level(x));
                self.mark_dirty();
            }
            self.press = Some(p);
        }
    }
}
