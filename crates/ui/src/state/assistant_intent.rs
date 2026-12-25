//! Bounded native intention/progress in the existing Assistant settings view.
use super::*;
use gen_system::assistant::intent as model;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Open(model::Source),
    Focus,
    Submit,
    Cancel,
    Confirm(bool),
    Refresh,
    Purpose(model::Purpose),
}
pub(crate) struct State {
    pub projection: Option<alloc::boxed::Box<model::Projection>>,
    pub draft: gen_desktop::text::TextBuffer<512>,
    pub visible: bool,
    pub focused: bool,
    pub pending: bool,
    pub available: bool,
    pub error: Option<gen_system::Error>,
    purpose: model::Purpose,
    current: Option<model::Request>,
    source: model::Source,
    generation: u64,
    loaded_epoch: Option<u64>,
    cancel: bool,
    input_taken: bool,
    deferred_navigation: Option<Effect>,
}
impl State {
    pub const fn new() -> Self {
        Self {
            projection: None,
            draft: gen_desktop::text::TextBuffer::new(),
            visible: false,
            focused: false,
            pending: false,
            available: false,
            error: None,
            purpose: model::Purpose::Question,
            current: None,
            source: model::Source::Home,
            generation: 0,
            loaded_epoch: None,
            cancel: false,
            input_taken: false,
            deferred_navigation: None,
        }
    }
    pub fn clear(&mut self, cancel: bool) {
        if cancel {
            self.deferred_navigation = None;
        }
        self.cancel |= cancel
            && (self.visible
                || self.projection.as_ref().is_some_and(|p| p.run != 0)
                || self.pending
                    && self
                        .current
                        .is_some_and(|r| r.command != model::Command::Refresh));
        if let Some(p) = self.projection.as_mut() {
            p.clear();
        }
        self.projection = None;
        self.draft.clear();
        self.visible = false;
        self.focused = false;
        self.pending = false;
        self.available = false;
        self.current = None;
        self.loaded_epoch = None;
        self.source = model::Source::Home;
        self.purpose = model::Purpose::Question;
        self.input_taken = false;
        self.error = None;
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.clear(false);
    }
}
impl UiState {
    pub fn assistant_intent_available(&self) -> bool {
        self.assistant_intent.available
            && self.assistant_intent.loaded_epoch == Some(self.connectivity_epoch())
            && !self.session_covered()
    }
    pub fn assistant_intent_visible(&self) -> bool {
        self.assistant_intent.visible
            && !self.session_covered()
            && self.settings_screen().settings_page()
                == Some(crate::settings::SettingsPage::Assistant)
    }
    pub fn assistant_intent_projection(&self) -> Option<&model::Projection> {
        self.assistant_intent_visible()
            .then_some(self.assistant_intent.projection.as_deref())
            .flatten()
    }
    pub fn assistant_intent_pending(&self) -> bool {
        self.assistant_intent.pending
    }
    pub fn assistant_intent_purpose(&self) -> model::Purpose {
        self.assistant_intent.purpose
    }
    pub fn assistant_intent_target(&self, control: Control, now: u64) -> Option<crate::Rect> {
        layout::assistant_intent::target(self, control, now)
    }
    pub(crate) fn assistant_intent_accepts_input(&self) -> bool {
        self.assistant_intent_visible()
            && self.assistant_intent_available()
            && !self.assistant_intent.pending
            && self.assistant_intent.projection.as_ref().is_some_and(|p| {
                matches!(
                    p.phase,
                    model::Phase::Input | model::Phase::Complete | model::Phase::Failed
                )
            })
    }
    pub fn assistant_intent_can_submit(&self) -> bool {
        self.assistant_intent_accepts_input()
            && !self.assistant_intent.draft.as_str().trim().is_empty()
    }
    pub(crate) fn assistant_intent_input(&self) -> (&str, usize, bool) {
        (
            self.assistant_intent.draft.as_str(),
            self.assistant_intent.draft.cursor(),
            self.assistant_intent.focused,
        )
    }
    pub fn assistant_intent_navigation(
        &mut self,
        request: model::Request,
        destination: model::Destination,
        now: u64,
    ) -> bool {
        if self.assistant_intent.current != Some(request)
            || request.epoch != self.connectivity_epoch()
            || !self.assistant_intent_available()
            || self.project_review.current.is_some()
            || self.assistant_intent.deferred_navigation.is_some()
        {
            return false;
        }
        match destination {
            model::Destination::Home => self.navigate(Screen::Home, now),
            model::Destination::Applications => self.navigate(Screen::Applications, now),
            model::Destination::Supervision => self.navigate(Screen::Widgets, now),
            model::Destination::Settings => self.open_system_settings(now),
            model::Destination::Communication => {
                self.navigate(Screen::Home, now);
                self.assistant_intent.deferred_navigation =
                    self.open_communication(gen_app_contract::communication::Tab::Calls, now);
            }
        }
        true
    }
    pub(crate) fn assistant_intent_editing(&self) -> bool {
        self.assistant_intent_visible()
            && self.assistant_intent.focused
            && !self.assistant_intent.pending
    }
    pub fn assistant_intent_request(
        &mut self,
        command: model::Command,
        now: u64,
    ) -> Option<Effect> {
        if (self.session_covered() || self.assistant_intent.pending)
            && command != model::Command::Cancel
        {
            return None;
        }
        if self.project_review.current.is_some() && command != model::Command::Cancel {
            return None;
        }
        if self.project_credentials.request.is_some() && command != model::Command::Cancel {
            return None;
        }
        if command == model::Command::Submit && !self.assistant_intent_can_submit() {
            return None;
        }
        if let model::Command::Confirm {
            run,
            step,
            approved,
        } = command
            && (!self.assistant_intent_visible()
                || self.assistant_intent.projection.as_ref().is_none_or(|p| {
                    p.phase != model::Phase::Review
                        || p.review.as_ref().is_none_or(|r| {
                            r.run != run
                                || r.step != step
                                || approved && (!r.complete || !self.assistant_intent_available())
                        })
                }))
        {
            return None;
        }
        let generation = self.assistant_intent.generation.checked_add(1)?;
        let request = model::Request {
            generation,
            epoch: self.connectivity_epoch(),
            command,
        };
        request.validate().ok()?;
        if let model::Command::Open(source) = command {
            if !self.assistant_intent.visible || self.assistant_intent.source != source {
                self.assistant_intent.purpose = if matches!(source, model::Source::Studio { .. }) {
                    model::Purpose::Change
                } else {
                    model::Purpose::Question
                };
            }
            self.assistant_intent.source = source;
            self.assistant_intent.visible = true;
            self.navigate(
                Screen::Setting(crate::settings::SettingsPage::Assistant),
                now,
            );
        }
        if command == model::Command::Cancel {
            self.assistant_intent.clear(false);
            self.assistant_intent.cancel = false;
        }
        self.assistant_intent.generation = generation;
        self.assistant_intent.current = Some(request);
        self.assistant_intent.pending = true;
        self.assistant_intent.input_taken = false;
        self.assistant_intent.error = None;
        self.assistant_intent.focused = false;
        self.keyboard.hide(now, self.reduced_motion);
        self.mark_dirty();
        Some(Effect::AssistantIntent(request))
    }
    pub fn take_assistant_intent_input(&mut self, request: model::Request) -> Option<model::Input> {
        if self.session_covered()
            || self.assistant_intent.current != Some(request)
            || !self.assistant_intent.pending
            || self.assistant_intent.input_taken
            || request.command != model::Command::Submit
        {
            return None;
        }
        let input = model::Input::with_purpose(
            self.assistant_intent.draft.as_str(),
            self.assistant_intent.purpose,
        )
        .ok()?;
        self.assistant_intent.input_taken = true;
        Some(input)
    }
    pub fn apply_assistant_intent(&mut self, mut projection: model::Projection) -> bool {
        let request = projection.request;
        if request.epoch != self.connectivity_epoch()
            || self.assistant_intent.current != Some(request)
        {
            projection.clear();
            return false;
        }
        if self.session_covered() {
            projection.clear();
            if request.command != model::Command::Cancel {
                return false;
            }
            self.assistant_intent.pending = false;
            self.assistant_intent.current = None;
            return true;
        }
        if projection.error == Some(gen_system::Error::Busy) {
            if !self.assistant_intent.pending {
                projection.clear();
                return false;
            }
            self.assistant_intent.pending = false;
            self.assistant_intent.error = projection.error;
            self.assistant_intent.loaded_epoch = Some(request.epoch);
            if request.command == model::Command::Cancel {
                self.assistant_intent.cancel = true;
            }
            projection.clear();
            self.mark_dirty();
            return true;
        }
        if projection.completed > projection.task_count
            || projection.source.validate().is_err()
            || projection
                .review
                .as_ref()
                .is_some_and(|r| r.run == 0 || r.step == 0 || r.run != projection.run)
            || self
                .assistant_intent
                .projection
                .as_ref()
                .is_some_and(|old| old.request == request && projection.revision <= old.revision)
            || matches!(request.command,model::Command::Open(source) if projection.available&&projection.source!=source)
        {
            projection.clear();
            return false;
        }
        self.assistant_intent.available = projection.available;
        if projection.available {
            self.assistant_intent.source = projection.source;
        }
        self.assistant_intent.loaded_epoch = Some(request.epoch);
        self.assistant_intent.pending = false;
        self.assistant_intent.error = projection.error;
        if let Some(previous) = self.assistant_intent.projection.as_mut() {
            previous.clear();
        }
        self.assistant_intent.projection = Some(alloc::boxed::Box::new(projection));
        self.mark_dirty();
        true
    }
    pub(super) fn assistant_intent_control(
        &mut self,
        control: Control,
        now: u64,
    ) -> Option<Effect> {
        match control {
            Control::Purpose(purpose) => {
                if self.assistant_intent_accepts_input() {
                    self.assistant_intent.purpose = purpose;
                    self.mark_dirty();
                }
                None
            }
            Control::Focus => {
                if !self.assistant_intent_accepts_input() {
                    return None;
                }
                self.assistant_intent.focused = true;
                self.keyboard.focus_context(
                    crate::keyboard::Context {
                        kind: crate::keyboard::InputKind::Text,
                        sensitive: true,
                    },
                    now,
                    0,
                    self.reduced_motion,
                );
                self.mark_dirty();
                None
            }
            Control::Open(source) => {
                self.assistant_intent_request(model::Command::Open(source), now)
            }
            Control::Submit => self.assistant_intent_request(model::Command::Submit, now),
            Control::Cancel => self.assistant_intent_request(model::Command::Cancel, now),
            Control::Refresh => self
                .assistant_intent_request(model::Command::Open(self.assistant_intent.source), now),
            Control::Confirm(approved) => {
                let review = self.assistant_intent.projection.as_ref()?.review.as_ref()?;
                if approved && (!review.complete || !self.assistant_intent_available()) {
                    return None;
                }
                self.assistant_intent_request(
                    model::Command::Confirm {
                        run: review.run,
                        step: review.step,
                        approved,
                    },
                    now,
                )
            }
        }
    }
    pub(super) fn edit_assistant_intent(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if !self.assistant_intent_editing() {
            return None;
        }
        match edit {
            Edit::Insert(c) => {
                self.assistant_intent.draft.insert(c);
            }
            Edit::Backspace => self.assistant_intent.draft.delete_backward(),
            Edit::Move(n) => self.assistant_intent.draft.move_cursor(n),
            Edit::Clear => self.assistant_intent.draft.clear(),
            Edit::Submit => return self.assistant_intent_control(Control::Submit, now),
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
    pub(super) fn take_assistant_intent_request(&mut self, refresh: bool) -> Option<Effect> {
        if self
            .assistant_intent
            .current
            .is_some_and(|r| r.epoch != self.connectivity_epoch())
        {
            self.assistant_intent.clear(true);
        }
        if self.assistant_intent.cancel {
            return self.assistant_intent_request(model::Command::Cancel, self.last_frame);
        }
        if self.assistant_intent.visible
            && (!self.assistant_intent_visible() || self.session_covered())
        {
            return self.assistant_intent_request(model::Command::Cancel, self.last_frame);
        }
        if refresh
            && !self.session_covered()
            && !self.assistant_intent.pending
            && self.assistant_intent.loaded_epoch != Some(self.connectivity_epoch())
        {
            return self.assistant_intent_request(model::Command::Refresh, self.last_frame);
        }
        None
    }
    pub(super) fn invalidate_assistant_intent(&mut self) {
        self.assistant_intent.clear(true);
    }
    pub(super) fn take_assistant_intent_navigation(&mut self) -> Option<Effect> {
        if self.session_covered() {
            self.assistant_intent.deferred_navigation = None;
            return None;
        }
        self.assistant_intent.deferred_navigation.take()
    }
}
