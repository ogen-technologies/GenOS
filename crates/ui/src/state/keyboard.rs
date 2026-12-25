//! Physical keys use the same action dispatcher and modal ownership as touch.
use super::*;
use gen_hal::KeyCode;

impl UiState {
    /// The field owner projects readiness. The renderer must not infer it from
    /// a particular app or modal, especially during first-run/authentication.
    pub(crate) fn keyboard_submit_enabled(&self) -> bool {
        if self.system.covered() || self.device.screen == DeviceScreen::Challenge {
            return self.system.primary_enabled();
        }
        if self.project_credentials_visible() {
            return self.project_credential_can_submit();
        }
        if self.terminal_focused() {
            return self.terminal.can_submit();
        }
        if self.search_active() {
            return self.can_submit_search();
        }
        if self.assistant_intent_editing() {
            return self.assistant_intent_can_submit();
        }
        if self.widget_tags_editing() {
            return self.widget_tag_has_draft();
        }
        if self.settings_searching() {
            return self.settings_result_count() > 0
                || self.settings_screen().settings_page()
                    == Some(crate::settings::SettingsPage::TimeZone);
        }
        if self.connectivity_editing() {
            return self.connectivity_submit_enabled();
        }
        if self.key_portfolio_editing() {
            return self.key_portfolio_submit_enabled();
        }
        if self.orbit_naming() {
            return self
                .orbit_editor
                .as_ref()
                .is_some_and(|e| !e.name.as_str().trim().is_empty());
        }
        if self.modal == Some(Modal::Unlock) {
            return !self.secret.as_str().is_empty();
        }
        self.presented_app().is_some() && self.app_input_focus.is_some()
    }

    pub fn key(&mut self, code: KeyCode, now: u64) -> Option<Effect> {
        let reverse_tab = matches!(code,KeyCode::Physical{code:15,modifiers} if modifiers&3!=0);
        if let Some(effect) = self.power_key(code, now) {
            return effect;
        }
        if self.screen_off() || self.lock_handoff_active(now) {
            return None;
        }
        if let Some(result) = self.terminal_key(code, now) {
            return result;
        }
        let code = if let KeyCode::Physical { code, modifiers } = code {
            // Numeric unlock surfaces interpret number-row positions directly.
            if (self.system.visible || self.device.screen == DeviceScreen::Locked)
                && self.system.method == gen_system::credential::Method::Pin
                && (self.device.screen == DeviceScreen::Locked
                    || matches!(
                        self.system.stage,
                        gen_system::setup::Stage::Authenticate
                            | gen_system::setup::Stage::Credential
                            | gen_system::setup::Stage::Confirm
                    ))
                && (2..=11).contains(&code)
            {
                KeyCode::Character(b"1234567890"[usize::from(code - 2)] as char)
            } else {
                gen_hal::input::keyboard::translate(code, modifiers, self.system.settings.keyboard)?
            }
        } else {
            code
        };
        if code == KeyCode::Escape && self.desktop_windows_interacting() {
            return self
                .desktop_pointer_with_shell(0, 0, Phase::Cancel, now, None)
                .flatten();
        }
        if self.public_calls_expanded() {
            if code == KeyCode::Escape {
                self.expand_calls(false, now);
            }
            return None;
        }
        if let Some(effect) = self.setup_key(code, now) {
            return effect;
        }
        if let Some(effect) = self.device_key(code, now) {
            return effect;
        }
        if let Some(effect) = self.project_credentials_key(code, now) {
            return effect;
        }
        if let Some(effect) = self.project_review_key(code, reverse_tab, now) {
            return effect;
        }
        if self.action_center.active() {
            return if code == KeyCode::Escape {
                self.dismiss_action()
            } else {
                None
            };
        }
        self.advance_input_transitions(now);
        self.note_interaction(now);
        // Do not type or activate content in a sheet that is being dismissed.
        if self.closing || self.launcher.closing() {
            return None;
        }
        if code == KeyCode::Escape {
            if (self.search_active() || self.settings_searching()) && self.keyboard.visible() {
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty();
                return None;
            }
            return self.activate(Action::Close, now);
        }
        if self.native_routes.presented() || self.navigation_motion(now).is_some() {
            return None;
        }
        if matches!(self.modal, Some(Modal::AppMenu(_))) {
            return self.app_menu_key(code, now);
        }
        if let Some(effect) = self.desktop_key(code, reverse_tab, now) {
            return effect;
        }
        if self.query_active() {
            let edit = if let Some(c) = code.character() {
                Some(Edit::Insert(c))
            } else {
                match code {
                    KeyCode::Backspace => Some(Edit::Backspace),
                    KeyCode::Left => Some(Edit::Move(-1)),
                    KeyCode::Right => Some(Edit::Move(1)),
                    KeyCode::Enter => Some(Edit::Submit),
                    _ => None,
                }
            };
            return edit.and_then(|e| self.edit_text(e, now));
        }
        if matches!(code, KeyCode::Up | KeyCode::Down) && self.list_layout().is_some() {
            let delta = self.list_layout().map_or(0, |l| l.row_height)
                * if code == KeyCode::Up { -1 } else { 1 };
            self.list_scroll
                .set_offset(self.list_scroll_offset() + delta, self.list_max());
            self.system_changed();
            return None;
        }
        // Modal input is exclusive. A list of applications never grants a
        // permission to an unrelated console/foreground selection.
        if self.modal.is_some() {
            return None;
        }
        if self.screen == Screen::Privacy {
            if matches!(code, KeyCode::Up | KeyCode::Down) {
                let offset =
                    self.privacy.scroll().offset() + if code == KeyCode::Up { -76 } else { 76 };
                let max = self.privacy_scroll_max();
                self.privacy.scroll_mut().set_offset(offset, max);
                self.system_changed();
                return None;
            }
            let action = match (self.privacy_page(), code) {
                (
                    PrivacyPage::Permission(id, resource),
                    KeyCode::One | KeyCode::Two | KeyCode::Three | KeyCode::D,
                ) => Action::AppRule {
                    id,
                    resource,
                    seconds: self.duration,
                    mode: match code {
                        KeyCode::One => Mode::Once,
                        KeyCode::Two => Mode::Foreground,
                        KeyCode::Three => Mode::Always,
                        _ => Mode::Deny,
                    },
                },
                (PrivacyPage::Applications | PrivacyPage::System, KeyCode::P) => Action::Emergency,
                (PrivacyPage::System, KeyCode::Space) => Action::Key(Key::Lock),
                _ => {
                    return match code {
                        KeyCode::H => self.activate(Action::Navigate(Screen::Home), now),
                        KeyCode::C => self.activate(Action::Navigate(Screen::Privacy), now),
                        KeyCode::J => self.activate(Action::Navigate(Screen::Activity), now),
                        _ => None,
                    };
                }
            };
            return self.activate(action, now);
        }
        let action = match code {
            KeyCode::H => Action::Navigate(Screen::Home),
            KeyCode::C => Action::Navigate(Screen::Privacy),
            KeyCode::J => Action::Navigate(Screen::Activity),
            _ => return None,
        };
        self.activate(action, now)
    }
}
