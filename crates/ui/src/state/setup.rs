//! Trusted configuration presentation. Effects contain decisions; owned secret
//! buffers are moved separately to the supervisor and erased on every exit.
use super::*;
use gen_system::{
    credential::{Method, Pattern, Secret},
    locale::{KeyboardLayout, Language},
    setup::{BootPhase, Command, Projection, Settings, Stage},
    time::TimeZone,
};

mod feedback;
mod input;
mod navigation;
mod pattern;
mod presentation;
mod regions;
pub(crate) use presentation::Page;
use regions::ZoneList;
pub(crate) const STEP_MS: u64 = 280;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AccountPage {
    Choices,
    SignIn,
    Register,
    Code,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Message {
    None,
    Failed,
    Length,
    Mismatch,
    Unavailable,
    InvalidAddress,
    DeviceRequired,
    RegistrationUsed,
    CodeExpired,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Purpose {
    Terminal,
    Install,
    Regional,
    Change,
    Recover,
    Unlock,
    Account,
}
pub(crate) struct SetupUi {
    pub feedback: feedback::Feedback,
    pub cloud_available: bool,
    pub sample: gen_desktop::text::TextBuffer<48>,
    pub motion: Option<crate::navigation::Motion<Page>>,
    pub handoff_at: Option<u64>,
    presented_page: Option<Page>,
    last_projection: Option<Projection>,
    pub session: gen_system::account::Session,
    original_method: Method,
    pub phase: BootPhase,
    retry_until: u64,
    pub settings: Settings,
    regional_baseline: Settings,
    pub method: Method,
    pub stage: Stage,
    pub visible: bool,
    pub purpose: Purpose,
    pub input: Secret,
    confirm: Secret,
    pub previous: Secret,
    pending: Secret,
    pub recovery: Secret,
    pub pattern: Pattern,
    pub message: Message,
    pub message_at: u64,
    pub account_page: AccountPage,
    pub account_pending: bool,
    pub account_name: gen_desktop::text::TextBuffer<96>,
    pub zone_query: gen_desktop::text::TextBuffer<64>,
    pub zones: ZoneList,
    pub backwards: bool,
    zone_dragged: bool,
    pub transition_at: u64,
    touch: Option<(i32, i32)>,
}
impl SetupUi {
    pub const fn new() -> Self {
        Self {
            feedback: feedback::Feedback::new(),
            cloud_available: false,
            sample: gen_desktop::text::TextBuffer::new(),
            motion: None,
            handoff_at: None,
            presented_page: None,
            last_projection: None,
            session: gen_system::account::Session::Guest,
            original_method: Method::Passphrase,
            phase: BootPhase::Ready,
            retry_until: 0,
            settings: Settings::DEFAULT,
            regional_baseline: Settings::DEFAULT,
            method: Method::Passphrase,
            stage: Stage::Welcome,
            visible: false,
            purpose: Purpose::Install,
            input: Secret::new(),
            confirm: Secret::new(),
            previous: Secret::new(),
            pending: Secret::new(),
            recovery: Secret::new(),
            pattern: Pattern::new(),
            message: Message::None,
            message_at: 0,
            account_page: AccountPage::Choices,
            account_pending: false,
            account_name: gen_desktop::text::TextBuffer::new(),
            zone_query: gen_desktop::text::TextBuffer::new(),
            zones: ZoneList::new(),
            backwards: false,
            zone_dragged: false,
            transition_at: 0,
            touch: None,
        }
    }
    pub fn clear_secrets(&mut self) {
        self.feedback = feedback::Feedback::new();
        self.motion = None;
        self.handoff_at = None;
        self.presented_page = None;
        self.sample.clear();
        self.account_pending = false;
        self.account_page = AccountPage::Choices;
        self.zones.scroll.stop(i32::MAX);
        self.account_name.clear();
        self.input.clear();
        self.confirm.clear();
        self.previous.clear();
        self.pending.clear();
        self.recovery.clear();
        self.pattern.clear();
        self.touch = None;
    }
    pub fn covered(&self) -> bool {
        self.visible
            || matches!(
                self.phase,
                BootPhase::Loading
                    | BootPhase::FirstRun
                    | BootPhase::Resume
                    | BootPhase::StorageError
                    | BootPhase::IncompatibleStorage
                    | BootPhase::EntropyError
            )
    }
    pub fn pressed(&self, rect: crate::Rect) -> bool {
        !self.zone_dragged && self.touch.is_some_and(|(x, y)| rect.contains(x, y))
    }
    pub fn interacting(&self) -> bool {
        self.touch.is_some() || self.pattern.active()
    }
    pub fn busy(&self) -> bool {
        self.account_pending
            || self.phase == BootPhase::Loading
            || matches!(self.stage, Stage::Creating | Stage::Finishing) && self.visible
    }
    pub fn can_back(&self) -> bool {
        if self.busy() || matches!(self.stage, Stage::Welcome | Stage::Recovery) {
            return false;
        }
        !(self.stage == Stage::Account
            && self.account_page == AccountPage::Choices
            && self.purpose == Purpose::Install)
    }
    pub fn animate_step(&mut self, now: u64, backwards: bool) {
        let to = self.page();
        if self.presented_page.is_none() {
            self.feedback.arrive(now);
        }
        if let Some(from) = self.presented_page
            && !from.same_route(to)
        {
            self.feedback.clear_response();
            if let Some(m) = &mut self.motion
                && m.active(now)
                && m.source().same_route(to)
            {
                m.reverse(now);
            } else {
                self.motion = Some(crate::navigation::Motion::new(
                    from,
                    to,
                    if backwards {
                        crate::navigation::Direction::Back
                    } else {
                        crate::navigation::Direction::Forward
                    },
                    crate::navigation::Spec::default(),
                    now,
                ));
            }
            self.transition_at = now;
            if to.stage != Stage::Keyboard {
                self.sample.clear();
            }
        }
        self.presented_page = Some(to);
        self.backwards = backwards;
        self.touch = None;
        self.pattern.clear();
        self.zone_dragged = false;
    }
    pub fn refresh_page(&mut self) {
        self.presented_page = Some(self.page());
    }
    pub fn error_alpha(&self, now: u64, reduced: bool) -> u8 {
        if reduced {
            255
        } else {
            (super::pager::ease(now.saturating_sub(self.message_at), 120) * 255 / 1024) as u8
        }
    }
    pub fn handoff_alpha(&self, now: u64) -> u8 {
        self.handoff_at.map_or(0, |start| {
            ((1024 - super::pager::ease(now.saturating_sub(start), STEP_MS)) * 150 / 1024) as u8
        })
    }
}
impl UiState {
    /// Public fixture/accessibility metadata only: no address, challenge, code,
    /// account identifier or credential is exposed by these bounded targets.
    pub fn account_setup_state(&self) -> Option<(&'static str, bool)> {
        if !self.system.visible || self.system.stage != Stage::Account {
            return None;
        }
        let page = match self.system.account_page {
            AccountPage::Choices => "choices",
            AccountPage::SignIn => "sign-in",
            AccountPage::Register => "register",
            AccountPage::Code => "code",
        };
        Some((page, self.system.busy()))
    }
    pub fn cloud_account_active(&self) -> bool {
        matches!(
            self.system.session,
            gen_system::account::Session::Account(_)
        )
    }
    pub fn account_setup_targets(&self, now: u64) -> [Option<(&'static str, crate::Rect)>; 5] {
        let mut targets = [None; 5];
        let end_session = self.system.visible && self.system.stage == Stage::EndSession;
        if (self.account_setup_state().is_none() && !end_session)
            || self.system.busy()
            || self.screen_off()
            || now < self.system.transition_at
            || (!self.reduced_motion && self.system.motion.is_some_and(|motion| motion.active(now)))
        {
            return targets;
        }
        use crate::layout::setup as g;
        targets[0] = Some(("setup_back", g::back(self.handedness())));
        if end_session {
            if self.system.primary_enabled() {
                targets[2] = Some((
                    "setup_primary",
                    crate::layout::desktop::form(g::primary(self.keyboard.progress(now))),
                ));
            }
            return targets;
        }
        let offset = g::body_offset(self.keyboard.progress(now));
        let shifted = |mut r: crate::Rect| {
            r.y += offset;
            crate::layout::desktop::form(r)
        };
        if self.system.account_page == AccountPage::Choices {
            if self.system.cloud_available {
                targets[1] = Some(("setup_sign-in", shifted(g::row(1))));
                targets[2] = Some(("setup_register", shifted(g::row(2))));
            }
            if self.cloud_account_active() {
                targets[3] = Some(("setup_sign-out", shifted(g::row(0))));
            }
        } else {
            targets[1] = Some(("setup_input", shifted(g::INPUT)));
            if self.system.primary_enabled() {
                targets[2] = Some((
                    "setup_primary",
                    crate::layout::desktop::form(g::primary(self.keyboard.progress(now))),
                ));
            }
        }
        targets
    }
    pub fn system_settings(&self) -> Settings {
        self.system.settings
    }
    pub fn language(&self) -> Language {
        self.system.settings.language
    }
    pub(crate) fn tr<'a>(&self, label: &'a str) -> &'a str {
        gen_system::messages::UiMessage::translate(self.language(), label)
    }
    pub fn local_date(&self) -> Option<gen_hal::status::Date> {
        gen_hal::status::utc_date(
            self.system
                .settings
                .timezone
                .local_seconds(self.status.utc_seconds?)?,
        )
    }
    pub fn authentication_retry_seconds(&self, now: u64) -> u64 {
        self.system.retry_until.saturating_sub(now).div_ceil(1000)
    }
    pub fn setup_stage(&self) -> Option<Stage> {
        self.system.visible.then_some(self.system.stage)
    }
    pub fn system_projection(&mut self, projection: Projection, now: u64) {
        if self.system.last_projection == Some(projection)
            && self.system.visible
            && !self.screen_off()
            && !self.system.busy()
        {
            return;
        }
        let saving_settings = self.settings_ui.pending.is_some();
        self.system.last_projection = Some(projection);
        self.system.cloud_available = projection.cloud_available;
        let from = self.system.visible.then(|| self.system.page());
        let previous = self.system.phase;
        let previous_session = self.system.session;
        let credential_input_changed = self.system.original_method != projection.method
            || self.system.settings.keyboard != projection.settings.keyboard;
        self.system.phase = projection.phase;
        self.system.retry_until =
            now.saturating_add(u64::from(projection.retry_after_seconds) * 1000);
        self.system.settings = projection.settings;
        if projection.phase == BootPhase::Ready {
            self.settings_acknowledged(projection.settings);
        }
        self.system.method = projection.method;
        self.system.original_method = projection.method;
        self.system.session = projection.session;
        self.desktop.project_account(matches!(
            projection.session,
            gen_system::account::Session::Account(_)
        ));
        self.motion_preference = projection.settings.reduced_motion;
        self.apply_motion_policy(now);
        self.high_contrast = projection.settings.high_contrast;
        self.keyboard.set_layout(projection.settings.keyboard);
        self.secure_storage =
            !matches!(projection.phase, BootPhase::Temporary | BootPhase::Loading);
        if !matches!(projection.phase, BootPhase::Locked | BootPhase::Ready) {
            // Installation recovery and storage faults have their own cover;
            // the credential loader must not outlive that ownership transfer.
            self.clear_pattern_feedback();
        }
        match projection.phase {
            BootPhase::Loading
            | BootPhase::StorageError
            | BootPhase::IncompatibleStorage
            | BootPhase::EntropyError => {
                self.system.visible = true;
                self.system.clear_secrets();
                self.keyboard.blur();
            }
            BootPhase::FirstRun => {
                self.system.visible = true;
                self.system.purpose = Purpose::Install;
                self.system.stage = Stage::Welcome;
                self.system.clear_secrets();
                self.keyboard.blur();
            }
            BootPhase::Resume => {
                self.system.visible = true;
                self.system.purpose = Purpose::Install;
                self.system.stage = Stage::Recovery;
                self.system.clear_secrets();
                self.keyboard.blur();
            }
            BootPhase::Locked | BootPhase::Temporary => {
                self.system.visible = false;
                self.system.clear_secrets();
                self.lock_prompt(now);
            }
            BootPhase::Ready
                if previous == BootPhase::Ready
                    && previous_session == projection.session
                    && self.system.visible
                    && self.system.purpose == Purpose::Terminal =>
            {
                // A background settings acknowledgement is not consent to leave
                // the credential screen. A different input method cancels the
                // pending challenge without giving subsequent keys to the shell.
                if credential_input_changed {
                    self.invalidate_terminal_review();
                }
                self.system_changed();
                return;
            }
            BootPhase::Ready => {
                let installed = self.system.visible
                    && self.system.purpose == Purpose::Install
                    && previous == BootPhase::Resume;
                self.system.visible = false;
                self.system.clear_secrets();
                if !saving_settings
                    || previous != BootPhase::Ready
                    || from.is_some()
                    || previous_session != projection.session
                {
                    self.keyboard.blur();
                }
                if previous_session != projection.session {
                    self.notifications.clear();
                    self.reset_accepted_session();
                }
                if previous != BootPhase::Ready || previous_session != projection.session {
                    self.session_opened(now);
                }
                if installed && !self.reduced_motion {
                    self.system.handoff_at = Some(now);
                }
            }
        }
        if self.system.visible {
            self.system.presented_page = from;
        }
        self.system.animate_step(now, false);
        self.system_changed();
    }
    pub fn setup_recovery(&mut self, bytes: &[u8]) {
        self.system.recovery.clear();
        if self.system.visible && self.system.stage == Stage::Recovery && bytes.len() == 72 {
            for b in bytes {
                let _ = self.system.recovery.push(*b);
            }
        }
        self.system_changed();
    }
    pub fn take_system_secrets(&mut self) -> (Secret, Secret) {
        (self.system.pending.take(), self.system.previous.take())
    }
    pub fn account_status(&mut self, status: gen_system::account::Status, now: u64) {
        if !self.system.visible || self.system.stage != Stage::Account {
            return;
        }
        self.system.message_at = now;
        self.system.account_pending = false;
        self.system.input.clear();
        self.system.message = match status {
            gen_system::account::Status::CodeSent => {
                self.system.account_page = AccountPage::Code;
                self.keyboard.focus(now, 0, self.reduced_motion);
                Message::None
            }
            gen_system::account::Status::Idle => Message::None,
            gen_system::account::Status::Unavailable => Message::Unavailable,
            gen_system::account::Status::Invalid => Message::InvalidAddress,
            gen_system::account::Status::DeviceUnsupported => Message::DeviceRequired,
            gen_system::account::Status::RegistrationUsed => Message::RegistrationUsed,
            gen_system::account::Status::Expired => {
                self.system.account_page = AccountPage::SignIn;
                Message::CodeExpired
            }
            _ => {
                if self.system.account_page == AccountPage::Code {
                    self.system.account_page = AccountPage::SignIn;
                }
                Message::Failed
            }
        };
        self.setup_arrived(now, false);
    }
    pub fn system_failed(&mut self, now: u64) {
        if self.settings_failed() {
            return;
        }
        if self.device.screen == DeviceScreen::Opening && self.lock_method() == Method::Pattern {
            self.lock_prompt(now);
            return;
        }
        self.system.message_at = now;
        self.system.message = Message::Failed;
        if self.system.stage == Stage::Creating {
            self.system.stage = Stage::Credential;
        }
        if self.system.stage == Stage::Finishing {
            self.system.stage = if self.system.purpose == Purpose::Regional {
                Stage::TimeZone
            } else {
                Stage::Account
            };
        }
        self.system.clear_secrets();
        if self.system.purpose == Purpose::Change {
            self.system.stage = Stage::Authenticate;
            self.system.method = self.system.original_method;
        }
        if self.system.purpose == Purpose::Recover {
            self.system.stage = Stage::RecoveryInput;
            self.keyboard.focus(now, 0, self.reduced_motion);
        }
        self.setup_arrived(now, false);
    }
    pub(super) fn begin_system_view(&mut self, purpose: Purpose, stage: Stage, now: u64) {
        self.end_edit();
        self.press = None;
        self.drag = None;
        self.workspace.gesture = None;
        self.cancel_menu_touch();
        self.keyboard.cancel();
        self.system.clear_secrets();
        self.system.visible = true;
        self.system.purpose = purpose;
        self.system.stage = stage;
        self.system.method = self.system.original_method;
        self.system.message = Message::None;
        self.setup_arrived(now, false);
    }
    pub(super) fn open_system_settings(&mut self, now: u64) {
        self.system.settings.reduced_motion = self.motion_preference;
        self.system.settings.high_contrast = self.high_contrast;
        self.system.regional_baseline = self.system.settings;
        self.begin_system_view(Purpose::Regional, Stage::Language, now);
    }
    pub(super) fn open_system_account(&mut self, now: u64) {
        self.begin_system_view(Purpose::Account, Stage::Account, now);
    }
    pub(super) fn open_system_authentication(&mut self, now: u64) {
        self.begin_system_view(Purpose::Unlock, Stage::Credential, now);
    }
    pub(super) fn open_system_security(&mut self, now: u64) {
        self.begin_system_view(Purpose::Change, Stage::Authenticate, now);
    }
    pub(super) fn open_recovery(&mut self, now: u64) {
        self.reset_lock_presentation();
        self.device.screen = DeviceScreen::Challenge;
        self.secret.clear();
        self.begin_system_view(Purpose::Recover, Stage::RecoveryInput, now);
    }
    pub(super) fn setup_arrived(&mut self, now: u64, backwards: bool) {
        self.system.animate_step(now, backwards);
        self.system.zones.scroll.stop(i32::MAX);
        let context = (matches!(
            self.system.stage,
            Stage::RecoveryInput | Stage::RecoveryConfirm
        ) || (self.system.stage == Stage::Authenticate
            && self.system.method == Method::Passphrase)
            || (self.system.stage == Stage::Account
                && self.system.account_page != AccountPage::Choices))
            .then(|| self.system.input_context());
        self.keyboard.cancel();
        if let Some(context) = context {
            self.keyboard
                .focus_context(context, now, 0, self.reduced_motion);
        } else {
            self.keyboard.hide(now, self.reduced_motion);
        }
        if self.system.stage == Stage::TimeZone {
            self.system.zones.refresh(
                self.system.zone_query.as_str(),
                self.system.settings.timezone,
                crate::layout::setup::zone_viewport(self.keyboard.visible()),
            );
        }
        self.system_changed();
    }
    pub(super) fn setup_needs_frame(&self, now: u64, last: u64, interval: u64) -> bool {
        self.dirty
            || (self.system.purpose == Purpose::Unlock
                && (now / 1000 != last / 1000
                    || self.authentication_retry_seconds(now)
                        != self.authentication_retry_seconds(last)))
            || self.keyboard.needs_frame(now, last)
            || (self.animating(now) && now.saturating_sub(last) >= interval.max(1))
            || (!self.reduced_motion
                && self
                    .system
                    .motion
                    .is_some_and(|m| m.active(last) && !m.active(now)))
            || (!self.reduced_motion
                && self.system.message != Message::None
                && last < self.system.message_at.saturating_add(120)
                && now >= self.system.message_at.saturating_add(120))
            || self.system.zones.scroll.final_frame(now, last)
            || (!self.reduced_motion && self.system.feedback.final_frame(last, now))
    }
    pub(super) fn advance_setup(&mut self, now: u64) {
        if self.system.motion.is_some_and(|m| !m.active(now)) {
            self.system.motion = None;
        }
        if self.keyboard.focused() && !self.keyboard.visible() && self.keyboard.progress(now) == 0 {
            self.keyboard.blur();
        }
        let max = self
            .system
            .zones
            .max(crate::layout::setup::zone_viewport_at(
                self.keyboard.progress(now),
            ));
        if self.system.stage == Stage::TimeZone {
            self.system.zones.scroll.advance(now, max);
        }
        if !self.system.busy()
            && let Some(edit) = self.keyboard.tick(now)
        {
            self.setup_edit(edit, now);
        }
    }
}
