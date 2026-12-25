//! Presentation of a trusted session boundary. Authentication remains owned by
//! the supervisor; waking a display never emits an unlock request.
use super::*;
use crate::navigation::{Animation, Direction, Motion, Spec};
use gen_system::credential::Method;
mod authentication;
use authentication::Authentication;
pub use authentication::{AuthenticationFeedback, AuthenticationStatus};

const AUTH_MOTION_MS: u16 = 240;
#[derive(Clone, Copy, Eq, PartialEq)]
enum LockControl {
    Back,
    Recover,
    Submit,
    Field,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceScreen {
    Session,
    Locked,
    Challenge,
    Opening,
    Off,
}

pub(crate) struct DevicePresentation {
    pub screen: DeviceScreen,
    touch: Option<(i32, i32)>,
    pub active_at: u64,
    wake_tap: Option<(u64, i32, i32)>,
    // Only public geometry and route intent survive an authentication boundary.
    method: Method,
    expanded: bool,
    motion: Option<Motion<bool>>,
    handoff: Option<Motion<i32>>,
    session_accepted: bool,
    control: Option<LockControl>,
    authentication: Option<Authentication>,
}
impl DevicePresentation {
    pub const fn new() -> Self {
        Self {
            screen: DeviceScreen::Session,
            touch: None,
            active_at: 0,
            wake_tap: None,
            method: Method::Passphrase,
            expanded: false,
            motion: None,
            handoff: None,
            session_accepted: false,
            control: None,
            authentication: None,
        }
    }
}
impl UiState {
    pub fn authentication_feedback(&self, now: u64) -> Option<AuthenticationFeedback> {
        self.device
            .authentication
            .map(|a| a.feedback(now, self.reduced_motion))
    }
    pub(super) fn pattern_feedback_blocks_input(&self, now: u64) -> bool {
        self.device.authentication.is_some_and(|a| {
            a.status() == AuthenticationStatus::Rejected && a.active(now, self.reduced_motion)
        })
    }
    pub(super) fn clear_pattern_feedback(&mut self) {
        self.device.authentication = None;
    }
    pub(super) fn reject_short_pattern(&mut self, now: u64) {
        if self.system.purpose == setup::Purpose::Unlock {
            let mut a = Authentication::begin(now);
            a.resolve(false, now, self.reduced_motion);
            self.device.authentication = Some(a);
        }
    }
    pub fn lock_method(&self) -> Method {
        self.device.method
    }
    pub fn lock_progress(&self, now: u64) -> i32 {
        if let Some(m) = self.device.handoff {
            return if self.reduced_motion {
                0
            } else if m.active(now)
                && self
                    .device
                    .authentication
                    .is_some_and(|a| a.status() == AuthenticationStatus::Accepted)
            {
                m.from
            } else {
                m.from * (1024 - m.progress(now)) / 1024
            };
        }
        if self.reduced_motion {
            return if self.device.expanded { 1024 } else { 0 };
        }
        self.device
            .motion
            .map_or(if self.device.expanded { 1024 } else { 0 }, |m| {
                m.progress(now)
            })
    }
    pub fn lock_layout(&self, now: u64) -> crate::layout::lock_screen::LockLayout {
        crate::layout::lock_screen::LockLayout::new(
            self.device.method,
            self.lock_progress(now),
            self.keyboard.progress(now),
        )
        .handed(self.desktop.handedness())
    }
    pub fn lock_handoff_active(&self, now: u64) -> bool {
        !self.reduced_motion && self.device.handoff.is_some_and(|m| m.active(now))
    }
    pub fn lock_handoff_alpha(&self, now: u64) -> u8 {
        if self.reduced_motion {
            return 0;
        }
        self.device
            .handoff
            .map_or(0, |m| ((1024 - m.progress(now)) * 255 / 1024) as u8)
    }
    pub(crate) fn lock_animating(&self, now: u64) -> bool {
        !self.reduced_motion
            && (self.device.motion.is_some_and(|m| m.active(now))
                || self.lock_handoff_active(now)
                || self
                    .device
                    .authentication
                    .is_some_and(|a| a.active(now, false)))
    }
    pub(crate) fn lock_needs_frame(&self, now: u64, last: u64, interval: u64) -> bool {
        !self.reduced_motion
            && ((self.lock_animating(now) && now.saturating_sub(last) >= interval.max(1))
                || self
                    .device
                    .motion
                    .is_some_and(|m| m.active(last) && !m.active(now))
                || self
                    .device
                    .handoff
                    .is_some_and(|m| m.active(last) && !m.active(now))
                || self
                    .device
                    .authentication
                    .is_some_and(|a| a.final_frame(last, now)))
    }
    pub(crate) fn advance_device_presentation(&mut self, now: u64) {
        if self
            .device
            .authentication
            .is_some_and(|a| a.returned(now, self.reduced_motion))
        {
            self.device.authentication = None;
            self.mark_dirty();
        }
        if self
            .device
            .motion
            .is_some_and(|m| self.reduced_motion || !m.active(now))
        {
            self.device.motion = None;
            self.mark_dirty();
        }
        if self
            .device
            .handoff
            .is_some_and(|m| self.reduced_motion || !m.active(now))
        {
            self.device.handoff = None;
            self.device.authentication = None;
            self.mark_dirty();
        }
    }
    fn animate_authentication(&mut self, expanded: bool, now: u64) {
        let progress = self.lock_progress(now);
        self.device.handoff = None;
        self.device.expanded = expanded;
        if self.reduced_motion || progress == if expanded { 1024 } else { 0 } {
            self.device.motion = None;
        } else {
            let mut motion = Motion::new(
                false,
                true,
                Direction::Forward,
                Spec::new(Animation::Fade, AUTH_MOTION_MS),
                now,
            );
            motion.settle(progress, expanded, now);
            self.device.motion = Some(motion);
        }
        self.mark_dirty();
    }
    pub(super) fn cancel_authentication(&mut self, now: u64) -> Option<Effect> {
        self.device.authentication = None;
        self.system.clear_secrets();
        self.system.visible = false;
        self.secret.clear();
        self.keyboard.blur();
        self.device.touch = None;
        self.device.control = None;
        self.device.screen = DeviceScreen::Locked;
        self.animate_authentication(false, now);
        // Cancellation remains restrictive even after the service took the secret.
        Some(Effect::Lock(true))
    }
    pub(super) fn submit_authentication(&mut self, now: u64) -> Option<Effect> {
        if self.device.screen != DeviceScreen::Challenge {
            return None;
        }
        self.device.screen = DeviceScreen::Opening;
        self.system.pattern.clear();
        if self.device.method == Method::Pattern && self.secure_storage {
            self.device.authentication = Some(Authentication::begin(now));
        }
        self.device.touch = None;
        self.device.control = None;
        self.system.visible = false;
        self.keyboard.hide(now, self.reduced_motion);
        self.mark_dirty();
        Some(Effect::Unlock)
    }
    pub(crate) fn clear_lock_handoff(&mut self) {
        self.device.handoff = None;
    }
    pub(super) fn reset_lock_presentation(&mut self) {
        self.device.motion = None;
        self.device.handoff = None;
        self.device.expanded = false;
        self.device.authentication = None;
    }
    pub(super) fn reset_accepted_session(&mut self) {
        self.device.session_accepted = false;
    }
    pub fn device_screen(&self) -> DeviceScreen {
        self.device.screen
    }
    pub fn screen_off(&self) -> bool {
        self.device.screen == DeviceScreen::Off
    }
    pub fn session_covered(&self) -> bool {
        self.power_visible() || self.system.covered() || self.device.screen != DeviceScreen::Session
    }

    pub fn system_button(&mut self, button: gen_hal::SystemButton, now: u64) -> Option<Effect> {
        if matches!(self.power.stage, Some(PowerStage::Preparing(_))) {
            return None;
        }
        match button {
            gen_hal::SystemButton::PowerMenu => self.open_power_menu(now),
            gen_hal::SystemButton::Power if self.screen_off() => {
                self.wake_screen();
                self.device.touch = None;
                self.mark_dirty();
                None
            }
            gen_hal::SystemButton::Power => {
                self.power.stage = None;
                self.lock_prompt(now);
                self.device.screen = DeviceScreen::Off;
                self.reset_lock_presentation();
                self.secret.clear();
                self.keyboard.blur();
                self.mark_dirty();
                // Also cancels an authentication already in flight, through the
                // service's restrictive epoch, even if the session was locked.
                Some(Effect::Lock(true))
            }
        }
    }
    pub fn lock_prompt(&mut self, now: u64) {
        let rejection = self.device.authentication.filter(|_| {
            self.secure_storage
                && self.device.method == Method::Pattern
                && matches!(
                    self.device.screen,
                    DeviceScreen::Opening | DeviceScreen::Challenge
                )
        });
        self.end_edit();
        self.system.clear_secrets();
        self.system.visible = false;
        let previous = self.device.screen;
        self.clear_private_view_inner(now, true);
        self.open(Modal::Unlock, now);
        self.device.screen = match previous {
            DeviceScreen::Off => DeviceScreen::Off,
            DeviceScreen::Challenge if self.secure_storage => DeviceScreen::Challenge,
            DeviceScreen::Opening if rejection.is_some() => DeviceScreen::Challenge,
            _ => DeviceScreen::Locked,
        };
        self.device.touch = None;
        self.device.control = None;
        self.device.session_accepted = false;
        self.toast = "";
        self.toast_until = 0;
        self.motion_until = now;
        if self.device.screen != DeviceScreen::Challenge {
            self.keyboard.blur();
        }
        if self.device.screen == DeviceScreen::Off {
            self.reset_lock_presentation();
        } else {
            self.animate_authentication(self.device.screen == DeviceScreen::Challenge, now);
        }
        self.device.authentication = None;
        if let Some(mut a) = rejection {
            self.open_system_authentication(now);
            self.system.message = setup::Message::Failed;
            self.system.message_at = now;
            a.resolve(false, now, self.reduced_motion);
            self.device.authentication = Some(a);
        }
        self.mark_dirty();
    }
    /// Called only after the trusted service accepted authentication (or an
    /// explicit unauthenticated development-session opening without a vault).
    pub fn session_opened(&mut self, now: u64) {
        if self.device.session_accepted && self.device.screen == DeviceScreen::Session {
            return;
        }
        let was_locked = self.device.screen != DeviceScreen::Session;
        let progress = self.lock_progress(now);
        let mut authentication = self.device.authentication;
        if let Some(a) = authentication.as_mut() {
            a.resolve(true, now, self.reduced_motion);
        }
        self.system.clear_secrets();
        self.system.visible = false;
        self.secret.clear();
        self.keyboard.blur();
        self.clear_private_view_inner(now, true);
        self.device.screen = DeviceScreen::Session;
        self.terminal.startup = self.desktop.terminal_startup();
        self.device.session_accepted = true;
        self.device.touch = None;
        self.device.control = None;
        self.device.wake_tap = None;
        self.device.motion = None;
        self.device.expanded = false;
        self.device.authentication = if self.reduced_motion {
            None
        } else {
            authentication
        };
        self.device.handoff = (was_locked && !self.reduced_motion).then(|| {
            Motion::new(
                progress,
                0,
                Direction::Back,
                Spec::new(Animation::Fade, AUTH_MOTION_MS),
                now.saturating_add(if authentication.is_some() {
                    u64::from(authentication::ACCEPT_MS)
                } else {
                    0
                }),
            )
        });
        self.device.active_at = now;
        // The public handoff is the only arrival transition, including Ready +
        // Unlocked acknowledgements delivered together by the trusted service.
        self.motion_until = now;
        self.route_motion = None;
        self.mark_dirty();
    }
    pub(super) fn wake_screen(&mut self) {
        self.device.screen = if self.system.visible
            && matches!(
                self.system.phase,
                gen_system::setup::BootPhase::FirstRun
                    | gen_system::setup::BootPhase::Resume
                    | gen_system::setup::BootPhase::StorageError
                    | gen_system::setup::BootPhase::EntropyError
                    | gen_system::setup::BootPhase::Loading
                    | gen_system::setup::BootPhase::IncompatibleStorage
            ) {
            DeviceScreen::Session
        } else {
            DeviceScreen::Locked
        };
        self.device.wake_tap = None;
        self.device.touch = None;
        self.mark_dirty();
    }
    /// Poll outside rendering: idle security cannot depend on GPU availability.
    pub fn poll_device(&mut self, now: u64) -> Option<Effect> {
        if matches!(self.power.stage, Some(PowerStage::Preparing(_)))
            && now >= self.power.started.saturating_add(10_000)
        {
            self.power_failed(gen_system::power::Failure::Storage, now);
        }
        if (!self.session_covered()
            || self.power_visible() && self.device.screen == DeviceScreen::Session)
            && !self.interacting()
            && now.saturating_sub(self.device.active_at)
                >= self.system.settings.auto_lock.milliseconds()
        {
            self.system_button(gen_hal::SystemButton::Power, now)
        } else {
            None
        }
    }
    fn begin_authentication(&mut self, now: u64) -> Option<Effect> {
        if self.authentication_retry_seconds(now) > 0 {
            self.mark_dirty();
            return None;
        }
        self.device.screen = DeviceScreen::Challenge;
        self.device.authentication = None;
        self.device.method = self.system.method;
        self.device.session_accepted = false;
        self.device.touch = None;
        self.device.control = None;
        self.modal = Some(Modal::Unlock);
        self.animate_authentication(true, now);
        if self.secure_storage {
            if self.system.method != gen_system::credential::Method::Passphrase {
                self.open_system_authentication(now);
            } else {
                self.keyboard.focus_context(
                    crate::keyboard::Context {
                        kind: crate::keyboard::InputKind::Text,
                        sensitive: true,
                    },
                    now,
                    0,
                    self.reduced_motion,
                );
            }
            None
        } else {
            self.submit_authentication(now)
        }
    }
    pub(super) fn device_key(
        &mut self,
        code: gen_hal::KeyCode,
        now: u64,
    ) -> Option<Option<Effect>> {
        match self.device.screen {
            DeviceScreen::Off => Some(None),
            DeviceScreen::Locked => {
                if code == gen_hal::KeyCode::Enter
                    || (self.secure_storage && code.character().is_some())
                {
                    let effect = self.begin_authentication(now);
                    if let Some(c) = code.character().filter(|_| {
                        self.secure_storage && self.device.screen == DeviceScreen::Challenge
                    }) {
                        if self.system.visible {
                            self.setup_edit(Edit::Insert(c), now);
                        } else {
                            self.edit_text(Edit::Insert(c), now);
                        }
                    }
                    Some(effect)
                } else {
                    Some(None)
                }
            }
            DeviceScreen::Challenge | DeviceScreen::Opening if code == gen_hal::KeyCode::Escape => {
                Some(self.cancel_authentication(now))
            }
            DeviceScreen::Opening => Some(None),
            _ => None,
        }
    }
    pub(super) fn device_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        let phase = if crate::layout::CANVAS.contains(x, y) {
            phase
        } else {
            Phase::Cancel
        };
        if self.device.screen == DeviceScreen::Opening
            || (self.device.screen == DeviceScreen::Challenge && !self.system.visible)
        {
            let live = self.device.screen == DeviceScreen::Challenge;
            if live
                && (self.keyboard.interacting()
                    || self.keyboard.visible() && y >= crate::keyboard::layout::PANEL.y)
            {
                let edit = self
                    .keyboard
                    .pointer(x, y, phase, now, self.reduced_motion)
                    .flatten();
                self.mark_dirty();
                return Some(edit.and_then(|e| self.edit_text(e, now)));
            }
            let l = self.lock_layout(now);
            let hit = if l.progress == 0 || !self.secure_storage {
                None
            } else if l.back.contains(x, y) {
                Some(LockControl::Back)
            } else if live && l.recover.contains(x, y) {
                Some(LockControl::Recover)
            } else if live && l.submit.contains(x, y) {
                Some(LockControl::Submit)
            } else if live && l.surface.contains(x, y) {
                Some(LockControl::Field)
            } else {
                None
            };
            match phase {
                Phase::Down => {
                    self.device.control = hit;
                    self.device.touch = hit.map(|_| (x, y));
                }
                Phase::Move => {
                    if self
                        .device
                        .touch
                        .is_some_and(|(sx, sy)| (x - sx).abs() > 18 || (y - sy).abs() > 18)
                    {
                        self.device.control = None;
                        self.device.touch = None;
                    }
                }
                Phase::Cancel => {
                    self.device.control = None;
                    self.device.touch = None;
                    self.keyboard.cancel();
                }
                Phase::Up => {
                    let control = self.device.control.take();
                    let accepted = self
                        .device
                        .touch
                        .take()
                        .is_some_and(|(sx, sy)| (x - sx).abs() <= 18 && (y - sy).abs() <= 18);
                    if accepted && control == hit {
                        return Some(match control {
                            Some(LockControl::Back) => self.cancel_authentication(now),
                            Some(LockControl::Submit) => self.submit_authentication(now),
                            Some(LockControl::Recover) => {
                                self.open_recovery(now);
                                None
                            }
                            Some(LockControl::Field) => {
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
                            None => None,
                        });
                    }
                }
            }
            return Some(None);
        }
        match self.device.screen {
            DeviceScreen::Off => {
                match phase {
                    Phase::Down => self.device.touch = Some((x, y)),
                    Phase::Cancel => {
                        self.device.touch = None;
                        self.device.wake_tap = None;
                    }
                    Phase::Move => {
                        if self
                            .device
                            .touch
                            .is_some_and(|(sx, sy)| (x - sx).abs() > 18 || (y - sy).abs() > 18)
                        {
                            self.device.touch = None;
                            self.device.wake_tap = None;
                        }
                    }
                    Phase::Up => {
                        if let Some((sx, sy)) = self.device.touch.take()
                            && (x - sx).abs() <= 18
                            && (y - sy).abs() <= 18
                        {
                            if self.device.wake_tap.is_some_and(|(at, tx, ty)| {
                                now.saturating_sub(at) <= 360
                                    && (x - tx).abs() <= 36
                                    && (y - ty).abs() <= 36
                            }) {
                                self.wake_screen();
                            } else {
                                self.device.wake_tap = Some((now, x, y));
                            }
                        }
                    }
                }
                return Some(None);
            }
            DeviceScreen::Session | DeviceScreen::Challenge => return None,
            DeviceScreen::Locked => {}
            _ => return Some(None),
        }
        match phase {
            Phase::Down => self.device.touch = Some((x, y)),
            Phase::Cancel => self.device.touch = None,
            Phase::Up => {
                if let Some((sx, sy)) = self.device.touch.take() {
                    let dx = (x - sx).abs();
                    let dy = sy - y;
                    if self.secure_storage
                        && dx <= 14
                        && dy.abs() <= 14
                        && self.lock_layout(now).recover.contains(sx, sy)
                        && self.lock_layout(now).recover.contains(x, y)
                    {
                        self.open_recovery(now);
                        return Some(None);
                    }
                    let button = self.lock_layout(now).surface;
                    if (dy >= 56 && dy > dx)
                        || (dx <= 14
                            && dy.abs() <= 14
                            && button.contains(sx, sy)
                            && button.contains(x, y))
                    {
                        return Some(self.begin_authentication(now));
                    }
                }
            }
            Phase::Move => {}
        }
        Some(None)
    }
}

#[cfg(test)]
mod presentation_budget {
    extern crate std;
    #[test]
    fn lock_presentation_is_bounded_public_metadata() {
        let bytes = core::mem::size_of::<super::DevicePresentation>();
        assert!(bytes <= 184, "lock presentation: {bytes} bytes");
        assert!(core::mem::size_of::<super::Authentication>() <= 56);
        std::eprintln!("lock presentation metadata: {bytes} bytes");
        std::eprintln!("UiState={}", core::mem::size_of::<crate::UiState>());
    }
}
