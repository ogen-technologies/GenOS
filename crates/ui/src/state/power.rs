//! Public system cover. Confirmation is a separate capture, never a release
//! inherited from the menu opener. Keys and application scenes stay invisible.
use super::*;
use gen_system::power::{Action as PowerAction, Capabilities, Failure, Request};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerStage {
    Menu,
    Confirm(PowerAction),
    Preparing(PowerAction),
    Failed(Failure),
}
pub(crate) struct PowerPresentation {
    pub stage: Option<PowerStage>,
    pub capabilities: Capabilities,
    pub started: u64,
    pub ready: Option<Request>,
    pub prepared_at: u64,
    current: Option<Request>,
    next: u64,
    touch: Option<(Action, i32, i32)>,
}
impl PowerPresentation {
    pub const fn new() -> Self {
        Self {
            stage: None,
            capabilities: Capabilities::NONE,
            started: 0,
            ready: None,
            prepared_at: 0,
            touch: None,
            current: None,
            next: 1,
        }
    }
}
impl UiState {
    pub fn set_power_capabilities(&mut self, value: Capabilities) {
        self.power.capabilities = value;
        self.mark_dirty();
    }
    pub fn power_capabilities(&self) -> Capabilities {
        self.power.capabilities
    }
    pub fn power_stage(&self) -> Option<PowerStage> {
        self.power.stage
    }
    pub fn power_visible(&self) -> bool {
        self.power.stage.is_some()
    }
    pub fn power_progress(&self, now: u64) -> u32 {
        if self.reduced_motion {
            1024
        } else {
            let t = now.saturating_sub(self.power.started).min(240) * 1024 / 240;
            (1024 - (1024 - t).pow(3) / (1024 * 1024)) as u32
        }
    }
    pub fn open_power_menu(&mut self, now: u64) -> Option<Effect> {
        if matches!(self.power.stage, Some(PowerStage::Preparing(_))) {
            return None;
        }
        // Opening a public menu is not a request to close an authenticated
        // session. An authentication already in flight must still be cancelled.
        let cancel_auth = matches!(
            self.device.screen,
            DeviceScreen::Challenge | DeviceScreen::Opening
        ) || self.system.covered();
        if self.device.screen != DeviceScreen::Session || self.system.covered() {
            self.lock_prompt(now);
            self.device.screen = DeviceScreen::Locked;
        } else {
            self.clear_private_view(now);
            self.keyboard.blur();
        }
        self.power.stage = Some(PowerStage::Menu);
        self.reset_lock_presentation();
        self.power.started = now;
        self.power.touch = None;
        self.power.ready = None;
        self.mark_dirty();
        cancel_auth.then_some(Effect::Lock(true))
    }
    pub fn power_prepared(&mut self, request: Request, now: u64) {
        if self.power.current == Some(request)
            && self.power.stage == Some(PowerStage::Preparing(request.action))
        {
            self.power.ready = Some(request);
            self.power.prepared_at = now;
            self.mark_dirty();
        }
    }
    pub fn take_power_handoff(&mut self, now: u64) -> Option<Request> {
        if self.power.ready.is_some()
            && self.last_frame >= self.power.prepared_at
            && (self.reduced_motion || now >= self.power.started.saturating_add(280))
        {
            self.power.ready.take()
        } else {
            None
        }
    }
    pub fn power_failed(&mut self, why: Failure, now: u64) {
        self.power.ready = None;
        self.power.current = None;
        self.power.stage = Some(PowerStage::Failed(why));
        self.power.touch = None;
        self.power.started = now;
        self.mark_dirty();
    }
    pub fn power_request_failed(&mut self, request: Request, why: Failure, now: u64) {
        if self.power.current == Some(request) {
            self.power_failed(why, now);
        }
    }
    pub(super) fn power_action(&mut self, action: Action, now: u64) -> Option<Option<Effect>> {
        match action {
            Action::PowerMenu => return Some(self.open_power_menu(now)),
            Action::PowerChoose(which)
                if self.power.stage == Some(PowerStage::Menu)
                    && self.power.capabilities.supports(which) =>
            {
                self.power.stage = Some(PowerStage::Confirm(which));
                self.power.started = now;
                self.power.touch = None;
                self.mark_dirty();
            }
            Action::PowerConfirm => {
                if let Some(PowerStage::Confirm(which)) = self.power.stage
                    && self.power.capabilities.supports(which)
                {
                    let Some(next) = self.power.next.checked_add(1) else {
                        return Some(None);
                    };
                    let request = Request {
                        id: self.power.next,
                        action: which,
                    };
                    self.power.next = next;
                    self.power.current = Some(request);
                    self.lock_prompt(now);
                    self.power.stage = Some(PowerStage::Preparing(which));
                    self.power.started = now;
                    self.power.touch = None;
                    self.mark_dirty();
                    return Some(Some(Effect::Power(request)));
                }
            }
            Action::PowerCancel | Action::Close if self.power_visible() => {
                if !matches!(self.power.stage, Some(PowerStage::Preparing(_))) {
                    self.power.stage = None;
                    self.power.touch = None;
                    self.mark_dirty();
                }
            }
            Action::Lock(true) if self.power_visible() => {
                if matches!(self.power.stage, Some(PowerStage::Preparing(_))) {
                    return Some(None);
                }
                self.power.stage = None;
                return Some(self.system_button(gen_hal::SystemButton::Power, now));
            }
            _ => return self.power_visible().then_some(None),
        }
        Some(None)
    }
    fn power_hit(&self, x: i32, y: i32) -> Option<Action> {
        use crate::layout::{circle_hit, power as p};
        let y = y - p::offset(self.power_progress(self.last_frame));
        match self.power.stage? {
            PowerStage::Menu => {
                if circle_hit(p::SHUTDOWN, x, y) && self.power.capabilities.shutdown {
                    return Some(Action::PowerChoose(PowerAction::Shutdown));
                }
                if circle_hit(p::RESTART, x, y) && self.power.capabilities.restart {
                    return Some(Action::PowerChoose(PowerAction::Restart));
                }
                if circle_hit(p::SLEEP, x, y) {
                    return Some(Action::Lock(true));
                }
            }
            PowerStage::Confirm(_) if circle_hit(p::CONFIRM, x, y) => {
                return Some(Action::PowerConfirm);
            }
            PowerStage::Preparing(_) => return None,
            _ => {}
        }
        circle_hit(p::CANCEL, x, y).then_some(Action::PowerCancel)
    }
    pub(super) fn power_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.power_visible() {
            if self.screen_off() {
                return None;
            }
            let trigger = if self.system.covered() || self.device.screen != DeviceScreen::Session {
                crate::layout::power::cover_trigger(self.desktop.handedness())
            } else {
                return None;
            };
            match phase {
                Phase::Down if crate::layout::circle_hit(trigger, x, y) => {
                    self.power.touch = Some((Action::PowerMenu, x, y));
                    return Some(None);
                }
                Phase::Cancel => self.power.touch = None,
                Phase::Move if self.power.touch.is_some() => {
                    if self
                        .power
                        .touch
                        .is_some_and(|(_, sx, sy)| (x - sx).abs() > 18 || (y - sy).abs() > 18)
                    {
                        self.power.touch = None;
                    }
                    return Some(None);
                }
                Phase::Up if self.power.touch.is_some() => {
                    let (_, sx, sy) = self.power.touch.take().unwrap();
                    return Some(
                        if crate::layout::circle_hit(trigger, x, y)
                            && (x - sx).abs() <= 18
                            && (y - sy).abs() <= 18
                        {
                            self.open_power_menu(now)
                        } else {
                            None
                        },
                    );
                }
                _ => {}
            }
            return None;
        }
        match phase {
            Phase::Down => self.power.touch = self.power_hit(x, y).map(|a| (a, x, y)),
            Phase::Cancel => self.power.touch = None,
            Phase::Move => {
                if self
                    .power
                    .touch
                    .is_some_and(|(_, sx, sy)| (x - sx).abs() > 18 || (y - sy).abs() > 18)
                {
                    self.power.touch = None;
                }
            }
            Phase::Up => {
                if let Some((action, sx, sy)) = self.power.touch.take()
                    && (x - sx).abs() <= 18
                    && (y - sy).abs() <= 18
                    && self.power_hit(x, y) == Some(action)
                {
                    return self.power_action(action, now);
                }
            }
        }
        Some(None)
    }
    pub(super) fn power_key(&mut self, code: gen_hal::KeyCode, now: u64) -> Option<Option<Effect>> {
        self.power_visible().then(|| {
            if code == gen_hal::KeyCode::Escape {
                self.power_action(Action::PowerCancel, now).flatten()
            } else {
                None
            }
        })
    }
}
