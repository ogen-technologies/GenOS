//! Trusted input owner. Secret buffers are never copied into text fields,
//! scenes, diagnostic projections, effects or the assistant context.
use super::*;
use gen_app_contract::project_credentials::{
    Command, Decision, Kind, Request, SECRET_BYTES, USERNAME_BYTES,
};
use gen_system::credential::SecretBuffer;
pub type Secrets = (SecretBuffer<USERNAME_BYTES>, SecretBuffer<SECRET_BYTES>);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Username,
    Secret,
    Submit,
    Delete,
    Confirm,
    Back,
    Cancel,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Page {
    Destination,
    Input,
    Replace,
    Delete,
}
pub(crate) struct State {
    pub request: Option<alloc::boxed::Box<Request>>,
    username: SecretBuffer<USERNAME_BYTES>,
    secret: SecretBuffer<SECRET_BYTES>,
    pub page: Page,
    pub field: Control,
    pub pending: bool,
    pub failed: bool,
    overflow: [bool; 2],
    pub touch: Option<(i32, i32)>,
    pub started: u64,
    armed: bool,
    taken: bool,
    decision: Option<Decision>,
    watermark: (u64, u64),
}
impl State {
    pub const fn new() -> Self {
        Self {
            request: None,
            username: SecretBuffer::new(),
            secret: SecretBuffer::new(),
            page: Page::Input,
            field: Control::Secret,
            pending: false,
            failed: false,
            overflow: [false; 2],
            touch: None,
            started: 0,
            armed: false,
            taken: false,
            decision: None,
            watermark: (0, 0),
        }
    }
    pub fn clear(&mut self) {
        self.request = None;
        self.username.clear();
        self.secret.clear();
        self.page = Page::Input;
        self.field = Control::Secret;
        self.pending = false;
        self.failed = false;
        self.overflow = [false; 2];
        self.touch = None;
        self.armed = false;
        self.taken = false;
        self.decision = None;
    }
    pub fn counts(&self) -> (usize, usize) {
        (self.username.as_bytes().len(), self.secret.as_bytes().len())
    }
    pub fn alpha(&self, now: u64, reduced: bool) -> u8 {
        if reduced {
            255
        } else {
            (super::pager::ease(now.saturating_sub(self.started), 160) * 255 / 1024) as u8
        }
    }
}
impl UiState {
    pub fn project_credentials(&self) -> Option<&Request> {
        self.project_credentials_visible()
            .then_some(self.project_credentials.request.as_deref())
            .flatten()
    }
    pub(crate) fn project_credentials_visible(&self) -> bool {
        self.project_credentials.request.is_some()
            && !self.session_covered()
            && !self.public_calls_expanded()
    }
    pub fn project_credentials_pending(&self) -> bool {
        self.project_credentials.pending
    }
    pub(super) fn clear_project_credential_owner(&mut self) {
        if let Some(scope) = self.project_credentials.request.as_ref().map(|r| r.scope) {
            self.project_connection_prompt_closed(&scope);
        }
        self.project_credentials.clear();
    }
    pub fn show_project_credentials(&mut self, request: Request, now: u64) -> bool {
        if self.session_covered()
            || request.validate().is_err()
            || self.workspace.task(request.scope.application).is_none()
                && !self.project_connection_prompt_expected(&request.scope)
        {
            return false;
        }
        let identity = (request.scope.epoch, request.token);
        if let Some(old) = self.project_credentials.request.as_ref()
            && (old.scope.epoch, old.token) == identity
        {
            return **old == request;
        }
        if identity <= self.project_credentials.watermark {
            return false;
        }
        self.clear_project_credential_owner();
        self.project_credentials.watermark = identity;
        self.project_credentials.field = if request.kind == Kind::Basic {
            Control::Username
        } else {
            Control::Secret
        };
        let g = layout::project_credentials::layout(self.handedness(), false);
        if crate::components::flow_text_height(
            request.host.as_str(),
            g.destination.w,
            crate::Font::Body,
        ) > 48
        {
            self.project_credentials.page = Page::Destination;
        }
        let scope = request.scope;
        self.project_credentials.request = Some(alloc::boxed::Box::new(request));
        self.project_connection_prompt_opened(&scope);
        self.project_credentials.started = now;
        self.assistant_intent.clear(true);
        self.project_review.clear();
        self.press = None;
        self.back_gesture = None;
        self.app_input.clear();
        self.app_input_focus = None;
        self.native_routes.cancel_motion();
        self.cancel_application_pointer(now);
        if self.project_credentials.page == Page::Input {
            self.focus_project_credential(now);
        } else {
            self.keyboard.blur();
        }
        self.system_changed();
        true
    }
    fn focus_project_credential(&mut self, now: u64) {
        self.keyboard.blur();
        self.keyboard.focus_context(
            crate::keyboard::Context {
                kind: crate::keyboard::InputKind::Text,
                sensitive: true,
            },
            now,
            0,
            self.reduced_motion || self.graphics_mode().minimal_motion(),
        );
    }
    pub fn finish_project_credentials(&mut self, token: u64, epoch: u64, _now: u64) -> bool {
        if self
            .project_credentials
            .request
            .as_ref()
            .is_none_or(|r| r.token != token || r.scope.epoch != epoch)
        {
            return false;
        }
        self.clear_project_credential_owner();
        self.keyboard.blur();
        self.system_changed();
        true
    }
    pub fn retry_project_credentials(&mut self, token: u64, epoch: u64, now: u64) -> bool {
        if !self.project_credentials.pending
            || self
                .project_credentials
                .request
                .as_ref()
                .is_none_or(|r| r.token != token || r.scope.epoch != epoch)
        {
            return false;
        }
        self.project_credentials.username.clear();
        self.project_credentials.secret.clear();
        self.project_credentials.pending = false;
        self.project_credentials.failed = true;
        self.project_credentials.overflow = [false; 2];
        self.project_credentials.page = Page::Input;
        self.project_credentials.taken = false;
        self.project_credentials.decision = None;
        self.project_credentials.touch = None;
        self.focus_project_credential(now);
        self.system_changed();
        true
    }
    /// Move exactly one pending Save into the supervisor's private handoff.
    /// Cancel/Delete never carry a secret and stale commands cannot drain input.
    pub fn take_project_credential_secrets(&mut self, command: Command) -> Option<Secrets> {
        if !self.project_credentials_visible()
            || command.decision != Decision::Save
            || self.project_credentials.decision != Some(Decision::Save)
            || !self.project_credentials.pending
            || self.project_credentials.taken
            || self
                .project_credentials
                .request
                .as_ref()
                .is_none_or(|r| r.token != command.token || r.scope.epoch != command.epoch)
        {
            return None;
        }
        self.project_credentials.taken = true;
        Some((
            self.project_credentials.username.take(),
            self.project_credentials.secret.take(),
        ))
    }
    pub(super) fn prune_project_credentials(&mut self) {
        if self.project_credentials.request.as_ref().is_some_and(|r| {
            self.workspace.task(r.scope.application).is_none()
                && !self.project_connection_prompt_expected(&r.scope)
                || self.catalog_item(r.scope.application).is_none()
        }) {
            self.clear_project_credential_owner();
            self.keyboard.blur();
            self.system_changed();
        }
    }
    pub(super) fn project_credentials_presented(&mut self, now: u64) {
        if self.project_credentials_visible()
            && self.project_credentials.alpha(
                now,
                self.reduced_motion || self.graphics_mode().minimal_motion(),
            ) == 255
        {
            self.project_credentials.armed = true;
        }
    }
    pub(crate) fn project_credential_can_submit(&self) -> bool {
        let Some(request) = self.project_credentials() else {
            return false;
        };
        let s = &self.project_credentials;
        s.page == Page::Input
            && !s.pending
            && s.armed
            && !s.overflow.iter().any(|value| *value)
            && gen_app_contract::project_credentials::validate_input(
                request.kind,
                s.username.as_bytes(),
                s.secret.as_bytes(),
            )
            .is_ok()
    }
    pub(crate) fn project_credential_input_error(&self) -> Option<bool> {
        let request = self.project_credentials()?;
        let s = &self.project_credentials;
        if s.overflow.iter().any(|value| *value) {
            return Some(true);
        }
        if s.page == Page::Input
            && (s.counts() != (0, 0))
            && gen_app_contract::project_credentials::validate_input(
                request.kind,
                s.username.as_bytes(),
                s.secret.as_bytes(),
            )
            .is_err()
        {
            return Some(false);
        }
        None
    }
    pub(crate) fn project_credential_field_error(&self, field: Control) -> Option<bool> {
        let request = self.project_credentials()?;
        let state = &self.project_credentials;
        let user = field == Control::Username;
        if state.overflow[usize::from(!user)] {
            return Some(true);
        }
        let bytes = if user {
            state.username.as_bytes()
        } else {
            state.secret.as_bytes()
        };
        if bytes.is_empty() {
            return None;
        }
        let result = if user {
            gen_app_contract::project_credentials::validate_input(Kind::Basic, bytes, b"")
        } else if request.kind == Kind::Bearer {
            gen_app_contract::project_credentials::validate_input(Kind::Bearer, b"", bytes)
        } else {
            gen_app_contract::project_credentials::validate_input(Kind::Basic, b"_", bytes)
        };
        result.err().map(|_| false)
    }
    pub fn project_credential_target(&self, control: Control) -> Option<crate::Rect> {
        if !self.project_credentials_visible() || self.project_credentials.pending {
            return None;
        }
        let g = layout::project_credentials::layout(self.handedness(), self.keyboard.visible());
        Some(match control {
            Control::Username => {
                if self.project_credentials.request.as_ref()?.kind != Kind::Basic {
                    return None;
                }
                g.username
            }
            Control::Secret => {
                if self.project_credentials.request.as_ref()?.kind == Kind::Basic {
                    g.secret
                } else {
                    g.username
                }
            }
            Control::Submit | Control::Confirm => g.save,
            Control::Delete => g.delete,
            Control::Back | Control::Cancel => g.back,
        })
    }
    fn credential_effect(&mut self, decision: Decision) -> Option<Effect> {
        let request = self.project_credentials.request.as_ref()?;
        let command = Command {
            token: request.token,
            epoch: request.scope.epoch,
            decision,
        };
        self.project_credentials.pending = true;
        self.project_credentials.decision = Some(decision);
        self.project_credentials.failed = false;
        self.project_credentials.touch = None;
        if decision != Decision::Save {
            self.project_credentials.username.clear();
            self.project_credentials.secret.clear();
        }
        self.keyboard.blur();
        self.system_changed();
        Some(Effect::ProjectCredential(command))
    }
    pub(super) fn project_credential_control(
        &mut self,
        control: Control,
        now: u64,
    ) -> Option<Effect> {
        if !self.project_credentials_visible() || self.project_credentials.pending {
            return None;
        }
        match control {
            Control::Cancel => return self.credential_effect(Decision::Cancel),
            Control::Back if self.project_credentials.page == Page::Input => {
                return self.credential_effect(Decision::Cancel);
            }
            Control::Back => {
                self.project_credentials.page = Page::Input;
                self.focus_project_credential(now);
            }
            Control::Username | Control::Secret if self.project_credentials.page == Page::Input => {
                if control == Control::Username
                    && self.project_credentials.request.as_ref()?.kind != Kind::Basic
                {
                    return None;
                }
                self.project_credentials.field = control;
                self.focus_project_credential(now);
            }
            Control::Submit if self.project_credential_can_submit() => {
                if self.project_credentials.request.as_ref()?.stored_revision == 0 {
                    return self.credential_effect(Decision::Save);
                }
                self.project_credentials.page = Page::Replace;
                self.project_credentials.armed = false;
                self.keyboard.blur();
            }
            Control::Delete
                if !self.keyboard.visible()
                    && self.project_credentials.armed
                    && self.project_credentials.request.as_ref()?.stored_revision != 0 =>
            {
                self.project_credentials.username.clear();
                self.project_credentials.secret.clear();
                self.project_credentials.overflow = [false; 2];
                self.project_credentials.page = Page::Delete;
                self.project_credentials.armed = false;
                self.keyboard.blur();
            }
            Control::Confirm if self.project_credentials.armed => {
                match self.project_credentials.page {
                    Page::Replace => return self.credential_effect(Decision::Save),
                    Page::Delete => return self.credential_effect(Decision::Delete),
                    Page::Destination => {
                        self.project_credentials.page = Page::Input;
                        self.focus_project_credential(now);
                    }
                    Page::Input => {}
                }
            }
            _ => return None,
        }
        self.project_credentials.touch = None;
        self.system_changed();
        None
    }
    pub(super) fn edit_project_credential(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if !self.project_credentials_visible()
            || self.project_credentials.pending
            || self.project_credentials.page != Page::Input
        {
            return None;
        }
        self.project_credentials.failed = false;
        match edit {
            Edit::Submit => {
                if self.project_credentials.field == Control::Username {
                    self.project_credentials.field = Control::Secret;
                    self.focus_project_credential(now);
                } else {
                    return self.project_credential_control(Control::Submit, now);
                }
            }
            Edit::Insert(c) => {
                let field = usize::from(self.project_credentials.field != Control::Username);
                let result = if field == 0 {
                    self.project_credentials.username.push_char(c)
                } else {
                    self.project_credentials.secret.push_char(c)
                };
                if result.is_err() {
                    self.project_credentials.overflow[field] = true;
                }
            }
            Edit::Backspace => {
                if self.project_credentials.field == Control::Username {
                    self.project_credentials.username.pop_char();
                    if self.project_credentials.username.as_bytes().is_empty() {
                        self.project_credentials.overflow[0] = false;
                    }
                } else {
                    self.project_credentials.secret.pop_char();
                    if self.project_credentials.secret.as_bytes().is_empty() {
                        self.project_credentials.overflow[1] = false;
                    }
                }
            }
            Edit::Clear => {
                if self.project_credentials.field == Control::Username {
                    self.project_credentials.username.clear();
                    self.project_credentials.overflow[0] = false;
                } else {
                    self.project_credentials.secret.clear();
                    self.project_credentials.overflow[1] = false;
                }
            }
            _ => {}
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
    pub(super) fn project_credentials_key(
        &mut self,
        code: gen_hal::KeyCode,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.project_credentials_visible() {
            return None;
        }
        if self.project_credentials.pending {
            return Some(None);
        }
        Some(match code {
            gen_hal::KeyCode::Escape => self.project_credential_control(Control::Back, now),
            gen_hal::KeyCode::Tab if self.project_credentials.page == Page::Input => {
                let next = if self.project_credentials.field == Control::Username {
                    Control::Secret
                } else {
                    Control::Username
                };
                self.project_credential_control(next, now)
            }
            gen_hal::KeyCode::Enter if self.project_credentials.page != Page::Input => {
                self.project_credential_control(Control::Confirm, now)
            }
            gen_hal::KeyCode::Enter => self.edit_project_credential(Edit::Submit, now),
            gen_hal::KeyCode::Backspace => self.edit_project_credential(Edit::Backspace, now),
            _ => code
                .character()
                .and_then(|c| self.edit_project_credential(Edit::Insert(c), now)),
        })
    }
    pub(super) fn project_credentials_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.project_credentials_visible() {
            return None;
        }
        if self.project_credentials.pending {
            return Some(None);
        }
        if self.project_credentials.page == Page::Input
            && let Some(edit) = self.keyboard.pointer(x, y, phase, now, self.reduced_motion)
        {
            self.project_credentials.touch = None;
            self.mark_dirty();
            return Some(edit.and_then(|edit| self.edit_project_credential(edit, now)));
        }
        match phase {
            Phase::Down => self.project_credentials.touch = Some((x, y)),
            Phase::Cancel => self.project_credentials.touch = None,
            Phase::Move => {}
            Phase::Up => {
                let Some((sx, sy)) = self.project_credentials.touch.take() else {
                    return Some(None);
                };
                if x.abs_diff(sx) > 12 || y.abs_diff(sy) > 12 {
                    return Some(None);
                }
                let g =
                    layout::project_credentials::layout(self.handedness(), self.keyboard.visible());
                let hit = |r: crate::Rect| r.contains(sx, sy) && r.contains(x, y);
                let control = if hit(g.back) {
                    Some(Control::Back)
                } else if hit(g.save) {
                    Some(if self.project_credentials.page == Page::Input {
                        Control::Submit
                    } else {
                        Control::Confirm
                    })
                } else if self.project_credentials.page != Page::Input {
                    None
                } else if hit(g.username) {
                    Some(
                        if self
                            .project_credentials
                            .request
                            .as_ref()
                            .is_some_and(|r| r.kind == Kind::Basic)
                        {
                            Control::Username
                        } else {
                            Control::Secret
                        },
                    )
                } else if hit(g.secret)
                    || self
                        .project_credentials
                        .request
                        .as_ref()
                        .is_some_and(|r| r.kind == Kind::Bearer)
                        && hit(g.username)
                {
                    Some(Control::Secret)
                } else if hit(g.delete) {
                    Some(Control::Delete)
                } else {
                    None
                };
                return Some(
                    control.and_then(|control| self.project_credential_control(control, now)),
                );
            }
        }
        Some(None)
    }
    pub(super) fn advance_project_credentials(&mut self, now: u64) {
        if self.project_credentials_visible()
            && !self.project_credentials.pending
            && self.project_credentials.page == Page::Input
            && let Some(edit) = self.keyboard.tick(now)
        {
            let _ = self.edit_project_credential(edit, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_owner_is_bounded_and_clear_erases_both_fields() {
        assert!(core::mem::size_of::<State>() + core::mem::size_of::<Request>() <= 2048);
        let mut state = State::new();
        state.username.push_char('u').unwrap();
        state.secret.push_char('p').unwrap();
        state.clear();
        assert_eq!(state.counts(), (0, 0));
    }
}
