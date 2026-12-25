use super::*;
impl UiState {
    fn emit(&mut self, effect: Effect) -> Option<Effect> {
        self.invalidate();
        Some(effect)
    }
    pub fn activate(&mut self, action: Action, now: u64) -> Option<Effect> {
        if let Some(effect) = self.public_call_action(action, now) {
            return effect;
        }
        if let Some(effect) = self.power_action(action, now) {
            return effect;
        }
        if self.lock_handoff_active(now)
            && !matches!(action, Action::Lock(true) | Action::Emergency)
        {
            return None;
        }
        if self.session_covered()
            && !matches!(action, Action::Lock(true) | Action::Emergency)
            && !(self.device.screen == DeviceScreen::Challenge
                && matches!(
                    action,
                    Action::Unlock | Action::FocusUnlock | Action::Character(_) | Action::Erase
                ))
        {
            return None;
        }
        if self.project_credentials.request.is_some()
            && !matches!(
                action,
                Action::ProjectCredential(_)
                    | Action::ToggleKeyboard
                    | Action::Lock(true)
                    | Action::Emergency
                    | Action::PowerMenu
            )
        {
            return None;
        }
        if self.project_review.current.is_some()
            && !matches!(
                action,
                Action::ProjectReviewDecision(..)
                    | Action::Lock(true)
                    | Action::Emergency
                    | Action::PowerMenu
            )
        {
            return None;
        }
        match action {
            Action::ProjectCredential(control) => {
                return self.project_credential_control(control, now);
            }
            Action::AssistantIntent(control) => return self.assistant_intent_control(control, now),
            Action::ProjectReviewDecision(token, epoch, approved) => {
                return self.decide_project_review(token, epoch, approved);
            }
            Action::ToggleKeyboard => {
                if self.keyboard.focused() {
                    if self.keyboard.visible() {
                        self.keyboard.hide(now, self.reduced_motion);
                    } else {
                        self.keyboard.show(now, self.reduced_motion);
                    }
                    self.mark_dirty();
                }
            }
            Action::Desktop(which) => match which {
                desktop_shell::DesktopAction::Applications => self.navigate(
                    if self.screen == Screen::Applications {
                        Screen::Home
                    } else {
                        Screen::Applications
                    },
                    now,
                ),
                desktop_shell::DesktopAction::Overview => {
                    if self.modal == Some(Modal::Controls) {
                        self.close(now);
                    } else {
                        self.open(Modal::Controls, now);
                    }
                }
            },
            Action::DesktopSettingsBack if self.assistant_intent_visible() => {
                return self.assistant_intent_control(assistant_intent::Control::Cancel, now);
            }
            Action::DesktopSettingsBack => self.desktop_settings_back(now),
            Action::AssistantConfigure(preferences) => {
                return self.configure_assistant(preferences);
            }
            Action::CallExpand | Action::CallMinimize | Action::CallControl(_, _) => {
                unreachable!("public call action handled before session guard")
            }
            Action::Notification(token) => return self.activate_notification(token),
            Action::NotificationControl(control) => return self.notification_control(control, now),
            Action::NotificationManage(command) => return self.manage_notification(command, now),
            Action::KeyPortfolio(control) => return self.key_portfolio_action(control, now),
            Action::Connectivity(control) => return self.connectivity_action(control, now),
            Action::SettingsFocus => self.focus_settings(now),
            Action::SettingsClear => {
                self.focus_settings(now);
                return self.edit_settings(Edit::Clear, now);
            }
            Action::SettingsResult(index) => return self.activate_settings_result(index, now),
            Action::SystemPreference(value) => return self.save_system_preference(value, now),
            Action::SettingsSlider(kind, value) => {
                if !self.apply_settings_slider(kind, value) {
                    return None;
                }
                self.mark_dirty();
            }
            Action::AppearanceTheme(theme) => {
                self.desktop.apply_theme(theme);
                self.mark_dirty();
            }
            Action::GlassTintAutomatic => {
                let mut visual = self.desktop.appearance();
                visual.glass = visual.glass.with_tint(None);
                self.desktop.set_appearance(visual);
                self.mark_dirty();
            }
            Action::ResetGlass => {
                let mut visual = self.desktop.appearance();
                visual.glass = gen_desktop::appearance::GlassStyle::DEFAULT;
                self.desktop.set_appearance(visual);
                self.mark_dirty();
            }
            Action::AppearanceColor(target) => {
                self.open_appearance_color(target, now);
            }
            Action::SearchSelection(selection) => return self.select_local_search(selection, now),
            Action::SelectWidgetTag(selection) => self.select_widget_tag(selection, now),
            Action::CloseSearch => self.close_search(now),
            Action::CommunicationPrepare(id, target) => {
                return self.prepare_communication_contact(id, target);
            }
            Action::CommunicationContact(id) => {
                if let Some(id) = gen_app_contract::communication::ContactId::new(id) {
                    self.change_communication_route(
                        gen_app_contract::communication::Route::Contact(id),
                        now,
                    );
                }
            }
            Action::Communication(tab) => return self.open_communication(tab, now),
            Action::CommunicationRoute(route) => return self.open_communication_route(route, now),
            Action::CommunicationHistoryPage(next) => return self.request_history_page(next),
            Action::CommunicationMms(command) => return self.request_mms(command),
            Action::DismissCommunication => self.dismiss_communication(now),
            Action::CommunicationFavorite(id, favorite) => {
                return self.request_communication(
                    gen_app_contract::communication::Command::Favorite { id, favorite },
                );
            }
            Action::Integrations(id) => {
                self.open_integrations(id, now);
            }
            Action::PowerMenu
            | Action::PowerChoose(_)
            | Action::PowerConfirm
            | Action::PowerCancel => return None,
            Action::AutoLock => {
                let mut settings = self.system.settings;
                settings.auto_lock = settings.auto_lock.next();
                if !self.secure_storage {
                    self.system.settings = settings;
                    self.mark_dirty();
                } else if self.system.phase == gen_system::setup::BootPhase::Ready {
                    return self.emit(Effect::System(gen_system::setup::Command::Save(settings)));
                }
            }
            Action::GraphicsMode(mode) => {
                if self.preferred_graphics_mode() == mode {
                    return None;
                }
                let mut settings = self.system.settings;
                settings.graphics = mode;
                if self.secure_storage {
                    if self.system.phase == gen_system::setup::BootPhase::Ready {
                        return self
                            .emit(Effect::System(gen_system::setup::Command::Save(settings)));
                    }
                } else {
                    self.system.settings = settings;
                    self.apply_motion_policy(now);
                    self.system_changed();
                }
            }
            Action::AppEvent(
                id,
                gen_app_contract::scene::AppEvent::Activate(
                    gen_app_contract::system::ACCOUNT_ACTION,
                ),
            ) if AppId::ALL.contains(&id) => self.open_system_account(now),
            Action::SystemSettings => self.open_system_settings(now),
            Action::SystemSecurity => self.open_system_security(now),
            Action::Home => self.window_home(now, false),
            Action::CenterHome => self.navigate(Screen::Home, now),
            Action::ResumeTask(id) => {
                if layout::desktop::ENABLED && self.modal == Some(Modal::Application(id)) {
                    self.minimize_desktop_window(id, now);
                    return None;
                }
                return self.resume_task(id, None, now);
            }
            Action::CloseTask(id) => return self.close_task(id, now),
            Action::CloseTasks => return self.close_tasks(now),
            Action::InspectApp(id) => self.inspect_app(id, now),
            Action::InspectPermission(id, resource) => self.inspect_permission(id, resource, now),
            Action::PrivacySystem => {
                let source = self.route();
                let direct = self.modal.is_none() && self.screen.is_settings();
                if self.screen != Screen::Privacy || self.modal.is_some() {
                    self.navigate(Screen::Privacy, now);
                }
                self.privacy.page = PrivacyPage::System;
                self.privacy.direct = direct;
                self.privacy.scroll_mut().set_offset(0, 0);
                self.changed(now, false);
                self.start_route_transition(
                    source,
                    crate::navigation::Direction::Forward,
                    self.navigation_spec(),
                    now,
                );
            }
            Action::AppRule {
                id,
                resource,
                mode,
                seconds,
            } => {
                if self.catalog_item(id).is_some_and(|item| {
                    item.subject.is_some() && item.permissions.contains(resource)
                }) {
                    return self.emit(Effect::AppRule {
                        id,
                        resource,
                        mode,
                        seconds,
                    });
                }
            }
            Action::Store(intent) => return self.request_store(intent, now),
            Action::StorePrevious => {
                if self.modal == Some(Modal::Store) && !self.store_busy && self.store_page > 0 {
                    self.store_page -= 1;
                    self.redraw_overlay();
                }
            }
            Action::Unlock => return self.submit_authentication(now),
            Action::Uninstall(id) => {
                if self.catalog_item(id).is_none_or(|i| i.project) {
                    return None;
                }
                return self.emit(Effect::Uninstall(id));
            }
            Action::UninstallProject(id, erase_data) => {
                return self.project_uninstall(id, erase_data);
            }
            Action::ProjectConnections(control) => {
                return self.project_connection_control(control, now);
            }
            Action::AppEvent(id, event) => {
                if self.presented_app().is_some_and(|app| app.id == id) {
                    return self.emit(Effect::AppEvent(id, event));
                }
            }
            Action::FocusApplication(node) => {
                self.focus_application_input(node, now);
                return None;
            }
            Action::Navigate(screen) => self.navigate(screen, now),
            Action::Open(Modal::Account) => self.open_system_account(now),
            Action::Open(modal) => self.open(modal, now),
            Action::Preferences => return self.launch_window(AppId::Settings, None, now),
            Action::Close if self.assistant_intent_visible() => {
                return self.assistant_intent_control(assistant_intent::Control::Cancel, now);
            }
            Action::Close => self.close(now),
            Action::Launch(app) => return self.launch_window(app, None, now),
            Action::Favorite(app) => {
                if self.desktop.toggle_favorite(app) {
                    self.notify("Favoris du lanceur mis à jour.", now);
                } else {
                    self.notify(
                        "Ce niveau est complet. Regroupez des apps dans un dossier.",
                        now,
                    );
                }
            }
            Action::Folder(id) => self.enter_folder(id, now),
            Action::Orbit(action) => self.orbit_action(action, now),
            Action::Radial => self.open_search(now),
            Action::Search => {
                if let Some(effect) = self.assistant_request() {
                    return Some(effect);
                }
                self.open_search(now);
            }
            Action::SearchMode(mode) => {
                if self.search_active()
                    && (self.search_context() != gen_desktop::search::SearchContext::Widgets
                        || mode == gen_desktop::search::Mode::Simple)
                {
                    self.search.set_mode(mode);
                    self.mark_dirty();
                }
            }
            Action::SearchSuggestion(index) => return self.select_search_suggestion(index, now),
            Action::Character(c) => return self.edit_text(Edit::Insert(c), now),
            Action::Erase => return self.edit_text(Edit::Backspace, now),
            Action::FocusUnlock => {
                if self.modal == Some(Modal::Unlock) {
                    self.keyboard.show(now, self.reduced_motion);
                    self.mark_dirty();
                }
            }
            Action::FocusSearch(x) => self.focus_search(now, Some(x)),
            Action::HideKeyboard => {
                self.keyboard.hide(now, self.reduced_motion);
                self.mark_dirty();
            }
            Action::Duration(seconds) => {
                if [0, 60, 600, 3600].contains(&seconds) {
                    self.duration = seconds;
                    self.redraw_overlay();
                }
            }
            Action::ReducedMotion => {
                if self.graphics_mode().minimal_motion() {
                    return None;
                }
                self.motion_preference = !self.motion_preference;
                self.apply_motion_policy(now);
                self.changed(now, false);
            }
            Action::Contrast => {
                self.high_contrast = !self.high_contrast;
                self.changed(now, false);
            }
            Action::Refraction(level) | Action::RefractionSlider(level) => {
                if self.desktop.glass_refraction() != level.min(100) {
                    self.desktop.set_glass_refraction(level);
                    self.system_changed();
                }
            }
            Action::NavigationAnimation(animation) => {
                self.desktop.set_navigation_animation(animation);
                self.route_motion = None;
                self.changed(now, false);
            }
            Action::TerminalStartup => {
                self.desktop
                    .set_terminal_startup(!self.desktop.terminal_startup());
                self.invalidate()
            }
            Action::Handedness(handedness) => self.set_handedness(handedness, now),
            Action::Pin(control, slot) => {
                if self.controls_expanded(now) {
                    self.desktop.pin(control, slot);
                    self.redraw_overlay();
                }
            }
            Action::Unpin(control) => {
                if self.controls_expanded(now) {
                    self.desktop.unpin(control);
                    self.redraw_overlay();
                }
            }
            Action::Brightness(level) => {
                self.desktop.set_brightness(level);
                self.mark_dirty();
            }
            Action::Control(control) => {
                return match control {
                    Control::EnergySaver => self.toggle_energy_saver(now),
                    Control::Settings => self.activate(Action::Launch(AppId::Settings), now),
                    Control::Privacy => self.activate(Action::Navigate(Screen::Privacy), now),
                    Control::Motion if self.graphics_mode().minimal_motion() => {
                        self.navigate(crate::settings::SettingsPage::Graphics.screen(), now);
                        None
                    }
                    Control::Motion => self.activate(Action::ReducedMotion, now),
                    Control::Contrast => self.activate(Action::Contrast, now),
                    Control::Activity => self.activate(Action::Navigate(Screen::Activity), now),
                    Control::Wifi
                    | Control::Bluetooth
                    | Control::Location
                    | Control::Camera
                    | Control::Microphone
                    | Control::Usb
                    | Control::Lock => Some(Effect::Control(control)),
                };
            }
            Action::AddWidget(field) => match self.desktop.add_widget(field) {
                Ok(i) => {
                    self.open(Modal::WidgetEditor(Some(i)), now);
                }
                Err(_) => self.notify("La grille est complète.", now),
            },
            Action::ToggleLibraryExpanded => self.toggle_library_expanded(now),
            Action::EditWidget(i) => self.open(Modal::WidgetEditor(Some(i)), now),
            Action::EditWidgetTags => self.edit_widget_tags(now),
            Action::FocusWidgetTag(x) => self.focus_widget_tag(Some(x), now),
            Action::AddWidgetTag => {
                self.add_widget_tag(now);
            }
            Action::RemoveWidgetTag(i) => self.remove_widget_tag(i),
            Action::FinishWidgetTags => self.finish_widget_tags(now),
            Action::ResizeWidget(_) => {} // The corner gesture owns resizing; a tap keeps editing.
            Action::RemoveWidgetAt(i) => self.remove_widget_at(i, now),
            Action::MoveWidget(i, cell) => {
                if self.desktop.move_widget(i, cell).is_err() {
                    self.notify("Cet emplacement ne convient pas au widget.", now);
                }
                self.invalidate();
            }
            Action::SetWidgetAccent(_)
            | Action::SetWidgetStyle(_)
            | Action::SetWidgetSpan(_)
            | Action::SetWidgetSize(_, _)
            | Action::UnstackWidget
            | Action::WidgetAccent
            | Action::WidgetStyle
            | Action::WidgetSpan
            | Action::RemoveWidget => {
                if let Some(Modal::WidgetEditor(Some(i))) = self.modal
                    && let Some(mut widget) =
                        self.desktop.widgets().items().get(i).copied().flatten()
                {
                    match action {
                        Action::SetWidgetAccent(accent) => widget.accent = accent,
                        Action::SetWidgetStyle(style) => widget.presentation = style,
                        Action::UnstackWidget => {
                            if self.desktop.unstack_widget(i).is_ok() {
                                self.system_changed();
                            }
                            return None;
                        }
                        Action::SetWidgetSize(span, height) => {
                            if !matches!(span, 1 | 2 | 4) || !(1..=2).contains(&height) {
                                return None;
                            }
                            widget.span = span;
                            widget.height = height;
                        }
                        Action::SetWidgetSpan(span) => {
                            if !(1..=2).contains(&span) {
                                return None;
                            }
                            widget.span = span;
                            if span == 2 {
                                widget.cell -= widget.cell % 2;
                            }
                        }
                        Action::WidgetAccent => {
                            widget.accent = match widget.accent {
                                Accent::Mint => Accent::Lavender,
                                Accent::Lavender => Accent::Amber,
                                Accent::Amber => Accent::Mint,
                            }
                        }
                        Action::WidgetStyle => {
                            widget.presentation = match widget.presentation {
                                Presentation::Metric => Presentation::Gauge,
                                Presentation::Gauge => Presentation::Metric,
                                Presentation::Text => Presentation::Text,
                            }
                        }
                        Action::WidgetSpan => {
                            widget.span = 3 - widget.span;
                            if widget.span == 2 {
                                widget.cell -= widget.cell % 2;
                            }
                        }
                        _ => {}
                    }
                    let result = self.desktop.update_widget(
                        i,
                        if action == Action::RemoveWidget {
                            None
                        } else {
                            Some(widget)
                        },
                    );
                    if let Err(error) = result {
                        let message = match error {
                            gen_desktop::widgets::PlanError::Full => {
                                "Réduisez ou retirez un widget pour libérer de la place."
                            }
                            gen_desktop::widgets::PlanError::Binding => {
                                "Cet affichage ne convient pas aux données du widget."
                            }
                            _ => "Cette modification du widget n’est pas disponible.",
                        };
                        self.notify(message, now);
                    } else {
                        self.invalidate();
                        if action == Action::RemoveWidget {
                            self.close(now);
                        }
                    }
                }
            }
            Action::Profile(profile) => {
                self.desktop.set_profile(profile);
                self.invalidate();
            }
            Action::Run(app) => return self.emit(Effect::Run(app)),
            Action::Kill { resource, enabled } => {
                return self.emit(Effect::Kill { resource, enabled });
            }
            Action::Lock(locked) => return self.emit(Effect::Lock(locked)),
            Action::Emergency => return self.emit(Effect::Emergency),
            Action::Key(key) => return self.emit(Effect::Key(key)),
            Action::Grant(field, enabled) => return self.emit(Effect::Grant(field, enabled)),
            Action::Connect => return self.emit(Effect::Connect),
            Action::ExternalSearch => return self.submit_external_search(),
        }
        None
    }
}

impl UiState {
    pub(super) fn edit_text(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if !self.query_active() || self.closing || !self.keyboard.focused() {
            return None;
        }
        if self.terminal_focused() {
            return self.terminal_edit(edit, now);
        }
        if self.assistant_intent_editing() {
            return self.edit_assistant_intent(edit, now);
        }
        if self.settings_searching() {
            return self.edit_settings(edit, now);
        }
        if self.connectivity_editing() {
            return self.edit_connectivity(edit, now);
        }
        if self.key_portfolio_editing() {
            return self.edit_key_portfolio(edit, now);
        }
        if self.widget_tags_editing() {
            self.edit_widget_tag_text(edit, now);
            return None;
        }
        if self.orbit_naming() {
            self.edit_orbit_name(edit, now);
            return None;
        }
        if self.modal == Some(Modal::Unlock) {
            match edit {
                Edit::Insert(c) => {
                    self.secret.insert(c);
                }
                Edit::Backspace => self.secret.delete_backward(),
                Edit::Move(n) => self.secret.move_cursor(n),
                Edit::Clear => self.secret.clear(),
                Edit::Submit => {
                    self.keyboard.cancel();
                    return self.submit_authentication(now);
                }
            }
            self.keyboard.reset_caret(now);
            self.mark_dirty();
            return None;
        }
        if !self.search_active()
            && self.app_input_focus.is_some()
            && let Some(app) = self.presented_app()
        {
            return self.edit_application_input(app.id, edit, now);
        }
        match edit {
            Edit::Insert(c) => {
                self.search.edit(|query| {
                    query.insert(c);
                });
            }
            Edit::Backspace => self.search.edit(Query::delete_backward),
            Edit::Move(steps) => self.search.edit(|query| query.move_cursor(steps)),
            Edit::Clear => self.search.edit(Query::clear),
            Edit::Submit => return self.submit_search(now),
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
}
