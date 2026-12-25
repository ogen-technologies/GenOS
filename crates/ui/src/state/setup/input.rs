use super::*;
impl UiState {
    pub(in crate::state) fn setup_edit(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if self.terminal_review_expired() {
            return None;
        }
        self.keyboard.reset_caret(now);
        let s = &mut self.system;
        s.message = Message::None;
        s.feedback.respond(now);
        match edit {
            Edit::Submit => return self.setup_next(now),
            Edit::Insert(c) => match s.stage {
                Stage::Keyboard if !c.is_control() => {
                    s.sample.insert(c);
                }
                Stage::TimeZone if c.is_ascii() => {
                    s.zone_query.insert(c);
                }
                Stage::Account
                    if s.account_page == AccountPage::Code
                        && c.is_ascii_digit()
                        && s.input.as_bytes().len() < 12 =>
                {
                    let _ = s.input.push(c as u8);
                }
                Stage::Account
                    if s.account_page != AccountPage::Code
                        && (c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                        && s.account_name.as_str().len() < 64 =>
                {
                    s.account_name.insert(c);
                }
                Stage::Authenticate | Stage::Credential | Stage::Confirm
                    if s.method == Method::Pin
                        && c.is_ascii_digit()
                        && s.input.as_bytes().len() < 12 =>
                {
                    let _ = s.input.push(c as u8);
                }
                Stage::Authenticate if s.method == Method::Passphrase => {
                    let _ = s.input.push_char(c);
                }
                Stage::RecoveryInput if c.is_ascii_hexdigit() && s.input.as_bytes().len() < 72 => {
                    let _ = s.input.push(c.to_ascii_lowercase() as u8);
                }
                Stage::RecoveryConfirm if c.is_ascii_hexdigit() && s.input.as_bytes().len() < 6 => {
                    let _ = s.input.push(c.to_ascii_lowercase() as u8);
                }
                _ => {}
            },
            Edit::Backspace => match s.stage {
                Stage::Keyboard => s.sample.delete_backward(),
                Stage::TimeZone => {
                    s.zone_query.delete_backward();
                }
                Stage::Account if s.account_page != AccountPage::Code => {
                    s.account_name.delete_backward()
                }
                Stage::Authenticate if s.method == Method::Passphrase => s.input.pop_char(),
                _ => {
                    s.input.pop();
                }
            },
            Edit::Clear => {
                s.sample.clear();
                s.input.clear();
                s.pattern.clear();
                s.zone_query.clear();
                s.account_name.clear();
            }
            Edit::Move(delta) if s.stage == Stage::Keyboard => s.sample.move_cursor(delta),
            Edit::Move(delta) if s.stage == Stage::TimeZone => s.zone_query.move_cursor(delta),
            Edit::Move(delta)
                if s.stage == Stage::Account && s.account_page != AccountPage::Code =>
            {
                s.account_name.move_cursor(delta)
            }
            _ => {}
        }
        if s.stage == Stage::TimeZone && !matches!(edit, Edit::Move(_)) {
            s.zones.refresh(
                s.zone_query.as_str(),
                s.settings.timezone,
                crate::layout::setup::zone_viewport(self.keyboard.visible()),
            );
        }
        self.system_changed();
        None
    }
    pub(in crate::state) fn setup_key(
        &mut self,
        code: gen_hal::KeyCode,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.system.covered() {
            return None;
        }
        if self.screen_off()
            || self.system.busy()
            || matches!(
                self.system.phase,
                BootPhase::StorageError | BootPhase::IncompatibleStorage | BootPhase::EntropyError
            )
        {
            return Some(None);
        }
        if code == gen_hal::KeyCode::Escape {
            if self.keyboard.visible() {
                self.keyboard.hide(now, self.reduced_motion);
                self.system.touch = None;
                self.system_changed();
                return Some(None);
            }
            return Some(self.setup_back(now));
        }
        if code == gen_hal::KeyCode::Enter {
            return Some(self.setup_next(now));
        }
        if code == gen_hal::KeyCode::Backspace {
            return Some(self.setup_edit(Edit::Backspace, now));
        }
        Some(
            code.character()
                .and_then(|c| self.setup_edit(Edit::Insert(c), now)),
        )
    }
    pub(in crate::state) fn setup_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.system.covered() {
            return None;
        }
        if self.screen_off()
            || self.system.busy()
            || matches!(
                self.system.phase,
                BootPhase::StorageError | BootPhase::IncompatibleStorage | BootPhase::EntropyError
            )
        {
            return Some(None);
        }
        let phase = if crate::layout::CANVAS.contains(x, y) {
            phase
        } else {
            Phase::Cancel
        };
        use crate::layout::setup as g;
        // Desktop credential forms translate as one column; the system
        // keyboard remains a screen-wide input surface in physical UI units.
        if crate::layout::desktop::ENABLED
            && (self.keyboard.interacting()
                || self.system.touch.is_none()
                    && self.keyboard.visible()
                    && y >= crate::keyboard::layout::PANEL.y)
        {
            let edit = self
                .keyboard
                .pointer(x, y, phase, now, self.reduced_motion)
                .flatten();
            self.system_changed();
            return Some(edit.and_then(|edit| self.setup_edit(edit, now)));
        }
        let mut x = x;
        let mut y = y;
        let body_bottom = g::next_at(self.keyboard.progress(now)).y - 12;
        let authentication = self.system.purpose == Purpose::Unlock;
        if authentication {
            let l = self.lock_layout(now);
            if self.pattern_feedback_blocks_input(now) && !l.back.contains(x, y) {
                // The empty grid and recovery link return together. A moving
                // destination is not a live touch target; Back stays available.
                return Some(None);
            }
            let mut controls = [
                (l.back, g::BACK),
                (l.submit, g::next_at(self.keyboard.progress(now))),
                (l.recover, g::RECOVER),
            ];
            if self.system.method == Method::Pattern {
                controls[1].0 = crate::Rect::new(0, 0, 0, 0);
            }
            if l.progress == 0 && phase != Phase::Cancel {
                return Some(None);
            }
            if let Some((source, target)) = controls.into_iter().find(|(r, _)| r.contains(x, y)) {
                x += target.x - source.x;
                y += target.y - source.y;
            } else if let Some((tx, ty)) = l.tool_point(x, y) {
                x = tx;
                y = ty;
            } else {
                self.system.touch = None;
                self.system.pattern.clear();
                if self.system.method == Method::Pattern {
                    self.system.input.clear();
                }
                self.system_changed();
                return Some(None);
            }
        }
        if !authentication {
            let back = g::back(self.handedness());
            if back.contains(x, y) {
                x += g::BACK.x - back.x;
            } else if g::BACK.contains(x, y) && back != g::BACK {
                // The old right-hand position is not an invisible target.
                self.system.touch = None;
                return Some(None);
            } else {
                x -= crate::layout::desktop::FORM_OFFSET_X;
            }
        }
        if self.terminal_review_expired() && !g::BACK.contains(x, y) {
            self.system.touch = None;
            return Some(None);
        }
        if !authentication
            && (122..body_bottom).contains(&y)
            && !self.reduced_motion
            && now >= self.system.transition_at
            && let Some(m) = self.system.motion.filter(|m| m.active(now))
        {
            let style = m.style(now).with_handedness(self.handedness());
            let layer = if m.from.same_route(self.system.page()) {
                style.from
            } else {
                style.to
            };
            if !layer.clip.contains(x, y) {
                self.system.touch = None;
                self.system.pattern.clear();
                return Some(None);
            }
            x -= layer.x;
        }
        if !authentication && (122..body_bottom).contains(&y) {
            y -= g::body_offset(self.keyboard.progress(now));
        }
        if let Some(effect) = self.pattern_pointer(x, y, phase, now) {
            return Some(effect);
        }
        if self.keyboard.interacting()
            || (self.system.touch.is_none()
                && self.keyboard.visible()
                && y >= crate::keyboard::layout::PANEL.y)
        {
            let edit = self
                .keyboard
                .pointer(x, y, phase, now, self.reduced_motion)
                .flatten();
            self.system_changed();
            return Some(edit.and_then(|edit| self.setup_edit(edit, now)));
        }
        if self.system.stage == Stage::TimeZone {
            let observed = self.motion_time(now);
            let viewport = g::zone_viewport_at(self.keyboard.progress(now));
            let captured = self
                .system
                .touch
                .is_some_and(|(_, sy)| sy >= viewport.y && sy < viewport.y + viewport.h);
            let max = self.system.zones.max(viewport);
            if phase == Phase::Down && viewport.contains(x, y) {
                self.system.touch = Some((x, y));
                self.system.zone_dragged = false;
                self.system.zones.scroll.begin(y, observed);
                return Some(None);
            }
            if captured {
                let (sx, sy) = self.system.touch.unwrap();
                self.system.zone_dragged |= (y - sy).abs() > 8 || (x - sx).abs() > 18;
                match phase {
                    Phase::Move if self.system.zone_dragged => {
                        self.system.zones.scroll.track(y, observed, max)
                    }
                    Phase::Up | Phase::Cancel => {
                        self.system.zones.scroll.release_at_sampled(
                            y,
                            observed,
                            now,
                            self.reduced_motion,
                            phase == Phase::Cancel || !self.system.zone_dragged,
                            max,
                        );
                        if phase == Phase::Up
                            && !self.system.zone_dragged
                            && viewport.contains(x, y)
                        {
                            let index = ((y - viewport.y + self.system.zones.scroll.offset()) / 46)
                                as usize;
                            if let Some(zone) = self.system.zones.get(index) {
                                self.system.settings.timezone = zone;
                                self.system.feedback.respond(now);
                            }
                        }
                        self.system.touch = None;
                    }
                    _ => {}
                }
                self.system_changed();
                return Some(None);
            }
        }
        match phase {
            Phase::Down => {
                self.system.touch = Some((x, y));
                self.system_changed();
            }
            Phase::Cancel => {
                self.system.touch = None;
                self.system_changed();
            }
            Phase::Up => {
                let Some((sx, sy)) = self.system.touch.take() else {
                    return Some(None);
                };
                self.system_changed();
                let hit = |r: crate::Rect| r.contains(sx, sy) && r.contains(x, y);
                if (x - sx).abs() > 18 || (y - sy).abs() > 18 {
                    return Some(None);
                } else if hit(g::RECOVER) && self.system.purpose == Purpose::Unlock {
                    self.open_recovery(now);
                } else if hit(g::BACK) {
                    return Some(self.setup_back(now));
                } else if hit(g::primary(self.keyboard.progress(now))) {
                    return Some(if self.system.primary_enabled() {
                        self.setup_next(now)
                    } else {
                        None
                    });
                } else {
                    match self.system.stage {
                        Stage::Welcome => {
                            if hit(g::welcome_option(0)) {
                                self.system.settings.reduced_motion =
                                    !self.system.settings.reduced_motion;
                                self.motion_preference = self.system.settings.reduced_motion;
                                self.apply_motion_policy(now);
                            }
                            if hit(g::welcome_option(1)) {
                                self.system.settings.high_contrast =
                                    !self.system.settings.high_contrast;
                                self.high_contrast = self.system.settings.high_contrast;
                            }
                        }
                        Stage::Language => {
                            for (i, language) in [Language::French, Language::English]
                                .into_iter()
                                .enumerate()
                            {
                                if hit(g::method_row(i)) {
                                    self.system.settings.language = language;
                                }
                            }
                        }
                        Stage::Keyboard => {
                            if hit(g::KEYBOARD_SAMPLE) {
                                self.keyboard.focus_context(
                                    self.system.input_context(),
                                    now,
                                    0,
                                    self.reduced_motion,
                                );
                            }
                            for (i, layout) in [KeyboardLayout::Azerty, KeyboardLayout::Qwerty]
                                .into_iter()
                                .enumerate()
                            {
                                if hit(g::keyboard_row(i)) {
                                    self.system.settings.keyboard = layout;
                                    self.keyboard.set_layout(layout);
                                }
                            }
                        }
                        Stage::TimeZone => {
                            if !self.keyboard.visible() && hit(g::CLOCK_FORMAT) {
                                self.system.settings.hour_24 = !self.system.settings.hour_24;
                            }
                            if hit(g::INPUT) {
                                self.keyboard.focus_context(
                                    self.system.input_context(),
                                    now,
                                    0,
                                    self.reduced_motion,
                                );
                            }
                        }
                        Stage::Method => {
                            if hit(g::method_row(0)) {
                                self.system.method = Method::Pattern;
                            }
                        }
                        Stage::Authenticate | Stage::Credential | Stage::Confirm => {
                            if self.system.method == Method::Pin {
                                for i in 0..12 {
                                    if hit(g::pin(i)) {
                                        return Some(match i {
                                            9 => self.setup_edit(Edit::Clear, now),
                                            10 => self.setup_edit(Edit::Insert('0'), now),
                                            11 => self.setup_edit(Edit::Backspace, now),
                                            _ => self.setup_edit(
                                                Edit::Insert((b'1' + i as u8) as char),
                                                now,
                                            ),
                                        });
                                    }
                                }
                            }
                        }
                        Stage::RecoveryInput | Stage::RecoveryConfirm => {
                            if hit(g::SECRET_INPUT) {
                                self.keyboard.focus_context(
                                    self.system.input_context(),
                                    now,
                                    0,
                                    self.reduced_motion,
                                );
                            }
                        }
                        Stage::Account => {
                            if self.system.purpose == Purpose::Account
                                && self.system.account_page == AccountPage::Choices
                                && hit(g::SESSION_END)
                                && self.system.session == gen_system::account::Session::Guest
                            {
                                self.system.stage = Stage::EndSession;
                                self.setup_arrived(now, false);
                                return Some(None);
                            }
                            if self.system.account_page == AccountPage::Choices {
                                for i in 0..3 {
                                    if hit(g::row(i)) {
                                        if i == 0 {
                                            if self.system.session
                                                != gen_system::account::Session::Guest
                                            {
                                                self.system.stage = Stage::EndSession;
                                                self.setup_arrived(now, false);
                                                return Some(None);
                                            }
                                            return Some(None);
                                        }
                                        if !self.system.cloud_available {
                                            return Some(None);
                                        }
                                        self.system.account_page = if i == 1 {
                                            AccountPage::SignIn
                                        } else {
                                            AccountPage::Register
                                        };
                                        self.setup_arrived(now, false);
                                    }
                                }
                            } else if hit(g::INPUT) {
                                self.keyboard.focus_context(
                                    self.system.input_context(),
                                    now,
                                    0,
                                    self.reduced_motion,
                                );
                            }
                        }
                        _ => {}
                    }
                }
                self.system.refresh_page();
                self.system.feedback.respond(now);
                self.system_changed();
            }
            Phase::Move => {}
        }
        Some(None)
    }
}
