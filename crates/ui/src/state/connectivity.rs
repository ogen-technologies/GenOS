//! Bounded settings interaction owner. It never makes a transport call.
use super::*;
use crate::connectivity::{
    Command, Control, Input, OperationEvent, Progress, Request, SecretInput, Stage,
};
use gen_hal::connectivity::{
    self as model, Failure, PeerId, Phase as RadioPhase, Status, WifiSecurity,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Selection {
    List,
    Esim(super::esim::View),
    Subscription(gen_app_contract::telephony::SubscriptionId),
    SimUnlock {
        id: gen_app_contract::telephony::SubscriptionId,
        puk: bool,
    },
    Wifi([u8; 6]),
    Profile(model::wifi::ProfileId),
    Bluetooth(PeerId),
    Passkey {
        peer: PeerId,
        challenge: u64,
    },
    Join {
        bssid: Option<[u8; 6]>,
        security: WifiSecurity,
    },
    Confirm(Command),
}

pub(crate) struct Connections {
    pub esim: Option<gen_app_contract::connectivity::esim::Snapshot>,
    pub esim_draft: super::esim::Draft,
    pub cellular: Option<gen_app_contract::telephony::Snapshot>,
    pub wifi: Option<model::wifi::Snapshot>,
    pub bluetooth: Option<model::bluetooth::Snapshot>,
    pub usb: Option<model::usb::Snapshot>,
    pub selection: Selection,
    pub motion: Option<crate::navigation::ContentMotion<Selection, 4>>,
    pub input: Input,
    pub focus: Option<u8>,
    pub pending: Option<Request>,
    pub failure: Option<Failure>,
    pub(super) operation: Option<model::Operation>,
    pub(super) progress: Option<Progress>,
    submitted_selection: Selection,
    pub refresh: bool,
    reveal_focus: bool,
    epoch: u64,
    next_id: u64,
    pub(super) input_taken: bool,
    saved_scroll: i32,
}
impl Connections {
    pub const fn new() -> Self {
        Self {
            esim: None,
            esim_draft: super::esim::Draft::new(),
            cellular: None,
            wifi: None,
            bluetooth: None,
            usb: None,
            selection: Selection::List,
            motion: None,
            input: Input::new(),
            focus: None,
            pending: None,
            failure: None,
            operation: None,
            progress: None,
            submitted_selection: Selection::List,
            refresh: false,
            reveal_focus: false,
            epoch: 0,
            next_id: 0,
            input_taken: false,
            saved_scroll: 0,
        }
    }
    fn scrub(&mut self) {
        self.esim = None;
        self.esim_draft.clear();
        if let Some(value) = self.wifi.as_mut() {
            value.clear_private();
        }
        if let Some(value) = self.bluetooth.as_mut() {
            value.clear_private();
        }
        self.input.name.clear();
        self.input.secret.clear();
        self.input.confirmation.clear();
    }
    pub fn clear(&mut self) {
        let epoch = self.epoch.saturating_add(1);
        let next_id = self.next_id;
        self.scrub();
        *self = Self::new();
        self.epoch = epoch;
        self.next_id = next_id;
    }
    pub fn leave(&mut self) {
        self.esim_draft.clear();
        self.selection = Selection::List;
        self.motion = None;
        self.focus = None;
        self.reveal_focus = false;
        self.input.name.clear();
        self.input.secret.clear();
        self.input.confirmation.clear();
        self.saved_scroll = 0;
    }
}
impl Drop for Connections {
    fn drop(&mut self) {
        self.scrub();
    }
}
fn newer(old: Option<Status>, new: Status) -> bool {
    old.is_none_or(|old| {
        new.generation > old.generation
            || new.generation == old.generation && new.revision > old.revision
    })
}
impl UiState {
    /// Capture this before starting asynchronous work; revoked replies fail shut.
    pub fn connectivity_epoch(&self) -> u64 {
        self.connections.epoch
    }
    pub fn apply_telephony(
        &mut self,
        value: &gen_app_contract::telephony::Snapshot,
        epoch: u64,
    ) -> bool {
        if epoch != self.connections.epoch
            || self.session_covered()
            || value.locked
            || self.connections.cellular.as_ref().is_some_and(|old| {
                value.modem_epoch < old.modem_epoch
                    || value.modem_epoch == old.modem_epoch && value.revision <= old.revision
            })
        {
            return false;
        }
        self.connections.cellular = Some(*value);
        self.mark_dirty();
        true
    }
    pub fn apply_wifi(&mut self, value: &model::wifi::Snapshot, epoch: u64) -> bool {
        if epoch != self.connections.epoch
            || self.session_covered()
            || !newer(
                self.connections.wifi.as_ref().map(|s| s.status),
                value.status,
            )
        {
            return false;
        }
        if let Some(previous) = self.connections.wifi.as_mut() {
            previous.clear_private();
        }
        self.connections.wifi = Some(*value);
        self.mark_dirty();
        true
    }
    pub fn apply_bluetooth(&mut self, value: &model::bluetooth::Snapshot, epoch: u64) -> bool {
        if epoch != self.connections.epoch
            || self.session_covered()
            || !newer(
                self.connections.bluetooth.as_ref().map(|s| s.status),
                value.status,
            )
        {
            return false;
        }
        if let Some(previous) = self.connections.bluetooth.as_mut() {
            previous.clear_private();
        }
        self.connections.bluetooth = Some(*value);
        self.mark_dirty();
        true
    }
    pub fn apply_usb(&mut self, value: &model::usb::Snapshot, epoch: u64) -> bool {
        if epoch != self.connections.epoch
            || self.session_covered()
            || !newer(
                self.connections.usb.as_ref().map(|s| s.status),
                value.status,
            )
        {
            return false;
        }
        self.connections.usb = Some(*value);
        self.mark_dirty();
        true
    }
    /// A queue acknowledgement is not a successful connection. Only the exact
    /// backend operation may finish this form; stale completions cannot move it.
    pub fn connectivity_operation(&mut self, event: OperationEvent) -> bool {
        if self.connections.pending != Some(event.request)
            || event.request.epoch != self.connections.epoch
            || self.session_covered()
            || self
                .connections
                .operation
                .is_some_and(|op| op != event.operation)
        {
            return false;
        }
        match event.stage {
            Stage::Accepted => {
                if self.connections.operation == Some(event.operation) {
                    return true;
                }
                self.connections.operation = Some(event.operation);
                self.connections.progress = Some(Progress::Working);
            }
            Stage::Progress(progress) => {
                if self.connections.operation != Some(event.operation) {
                    return false;
                }
                self.connections.progress = Some(progress);
            }
            Stage::Completed(result) => {
                // A preflight rejection may arrive before Accepted. Success
                // without admission is never evidence of a completed backend run.
                if result.is_ok() && self.connections.operation != Some(event.operation) {
                    return false;
                }
                return self.connectivity_completed(event.request, result);
            }
        }
        self.mark_dirty();
        true
    }
    /// Terminal-only compatibility entry point; transport acceptance must use
    /// connectivity_operation(Stage::Accepted), never this method.
    pub fn connectivity_completed(
        &mut self,
        request: Request,
        result: Result<(), Failure>,
    ) -> bool {
        if self.connections.pending != Some(request) || request.epoch != self.connections.epoch {
            return false;
        }
        self.connections.pending = None;
        self.connections.failure = result.err();
        self.connections.input.secret.clear();
        self.connections.input.confirmation.clear();
        self.connections.esim_draft.clear();
        if result.is_ok()
            && request.command != Command::Refresh
            && !matches!(request.command, Command::Esim(_))
            && self.connections.selection == self.connections.submitted_selection
        {
            self.close_connection();
        }
        self.connections.operation = None;
        self.connections.progress = None;
        self.connections.input_taken = false;
        self.mark_dirty();
        true
    }
    pub fn connectivity_progress(&self) -> Option<Progress> {
        self.connections.progress
    }
    pub fn take_connectivity_input(&mut self, request: Request) -> Option<SecretInput> {
        if self.connections.pending != Some(request)
            || self.connections.input_taken
            || request.epoch != self.connections.epoch
            || self.session_covered()
        {
            return None;
        }
        let input = if matches!(request.command, Command::Esim(_)) {
            SecretInput::esim(
                self.connections.esim_draft.activation.as_str(),
                self.connections.esim_draft.confirmation.as_str(),
            )
        } else {
            SecretInput::new(
                self.connections.input.name(),
                self.connections.input.secret(),
                self.connections.input.confirmation(),
            )
        }
        .ok()?;
        self.connections.esim_draft.clear();
        self.connections.input_taken = true;
        self.connections.input.secret.clear();
        self.connections.input.confirmation.clear();
        Some(input)
    }
    pub fn take_connectivity_refresh(&mut self) -> Option<Effect> {
        if !self.connections.refresh
            || self.session_covered()
            || self.connections.pending.is_some()
            || self.settings_blocked()
            || !Self::connectivity_page(self.settings_screen())
        {
            return None;
        }
        self.connections.refresh = false;
        let id = self.connections.next_id.checked_add(1)?;
        self.connections.next_id = id;
        let request = Request {
            id,
            epoch: self.connections.epoch,
            generation: 0,
            command: Command::Refresh,
        };
        self.connections.pending = Some(request);
        self.connections.operation = None;
        self.connections.progress = None;
        self.connections.submitted_selection = self.connections.selection;
        Some(Effect::Connectivity(request))
    }
    pub(crate) fn connectivity_editing(&self) -> bool {
        !self.settings_blocked()
            && self.settings_screen().is_settings()
            && self.connections.focus.is_some()
            && matches!(
                self.connections.selection,
                Selection::Join { .. }
                    | Selection::SimUnlock { .. }
                    | Selection::Passkey { .. }
                    | Selection::Esim(
                        super::esim::View::Install { .. } | super::esim::View::Operation(_)
                    )
            )
            && self.connections.pending.is_none()
    }
    /// Reveal the focused field with its next action while the shared keyboard
    /// grows. Using the current viewport avoids clamping to the previous frame.
    pub(crate) fn reveal_connectivity_focus(&mut self, now: u64) {
        if !self.connections.reveal_focus
            || !self.connectivity_editing()
            || !self.keyboard.visible()
        {
            return;
        }
        let Some(index) = self.connections.focus else {
            return;
        };
        let Some(field) = self.connectivity_target(Control::Focus(index), now) else {
            return;
        };
        let area = self.settings_viewport(now);
        let end = self.connectivity_target(Control::Submit, now).map_or(
            field.y + field.h + layout::settings::ROW_HEIGHT,
            |submit| {
                if submit.y + submit.h - field.y <= area.h - 16 {
                    submit.y + submit.h
                } else {
                    field.y + field.h
                }
            },
        );
        let offset = self.list_scroll.offset();
        let needed = (end + 8 - (area.y + area.h)).max(0);
        let above = (area.y + 8 - field.y).max(0);
        self.list_scroll
            .set_offset(offset + needed - above, self.list_max_at(now));
        if self.keyboard.progress(now) == 1024 {
            self.connections.reveal_focus = false;
        }
    }
    pub(crate) fn connectivity_status(&self) -> Option<Status> {
        use crate::settings::SettingsPage as P;
        match self.settings_screen().settings_page()? {
            P::Wifi => self.connections.wifi.as_ref().map(|s| s.status),
            P::Bluetooth => self.connections.bluetooth.as_ref().map(|s| s.status),
            P::Usb => self.connections.usb.as_ref().map(|s| s.status),
            P::Cellular => self.connections.cellular.as_ref().map(|s| Status {
                revision: s.revision,
                generation: s.modem_epoch,
                authorized: s.allowed,
                enabled: s.subscriptions.iter().flatten().any(|s| s.radio_enabled),
                phase: if s.reconciliation_required {
                    RadioPhase::Revoking
                } else if s.subscriptions.iter().all(Option::is_none) {
                    RadioPhase::Unavailable
                } else {
                    RadioPhase::Idle
                },
                pending: None,
                last_error: None,
            }),
            _ => None,
        }
    }
    pub fn connectivity_pending(&self) -> Option<Request> {
        self.connections.pending
    }
    pub fn connectivity_failure(&self) -> Option<Failure> {
        self.connections
            .failure
            .or_else(|| {
                matches!(
                    self.connections.selection,
                    Selection::Esim(_) | Selection::Confirm(Command::Esim(_))
                )
                .then(|| self.connections.esim.as_ref().and_then(|s| s.error))
                .flatten()
            })
            .or_else(|| self.connectivity_status().and_then(|s| s.last_error))
    }
    pub(crate) fn connectivity_ready(&self) -> bool {
        self.connections.pending.is_none()
            && self.connectivity_status().is_some_and(|s| {
                s.authorized && s.pending.is_none() && s.phase != RadioPhase::Unavailable
            })
    }
    fn transition_connection(&mut self, selection: Selection, now: u64) {
        if self.connections.selection == selection {
            return;
        }
        let spec = self.navigation_spec();
        if self.reduced_motion || spec.animation == crate::navigation::Animation::None {
            self.connections.motion = None;
        } else if !self
            .connections
            .motion
            .as_mut()
            .filter(|m| m.active(now))
            .is_some_and(|m| m.retarget(selection, now))
        {
            self.connections.motion = Some(crate::navigation::ContentMotion::new(
                self.connections.selection,
                selection,
                crate::navigation::Spec::new(spec.animation, spec.duration_ms().min(220)),
                now,
            ));
        }
    }
    pub(crate) fn advance_connectivity(&mut self, now: u64) {
        if self.connections.motion.is_some_and(|m| !m.active(now)) {
            self.connections.motion = None;
            self.mark_dirty();
        }
    }
    pub(crate) fn connectivity_pose(&self, now: u64) -> (i32, i32) {
        self.connections
            .motion
            .filter(|m| m.active(now))
            .and_then(|m| {
                m.layers(now)
                    .into_iter()
                    .flatten()
                    .find(|l| l.route == self.connections.selection)
            })
            .map_or((1024, 0), |l| (l.weight, l.y))
    }
    pub(crate) fn connectivity_list_restore_offset(&self) -> i32 {
        self.connections.saved_scroll
    }
    pub(super) fn select_connection(&mut self, selection: Selection, now: u64) {
        self.transition_connection(selection, now);
        if self.connections.selection == Selection::List {
            self.connections.saved_scroll = self.list_scroll_offset();
        }
        self.connections.selection = selection;
        self.connections.failure = None;
        self.connections.focus = None;
        self.keyboard.blur();
        self.list_scroll.set_offset(0, self.list_max());
        self.mark_dirty();
    }
    pub(crate) fn close_connection(&mut self) -> bool {
        if self.connections.selection == Selection::List {
            return false;
        }
        let offset = self.connections.saved_scroll;
        self.transition_connection(Selection::List, self.last_frame);
        let motion = self.connections.motion;
        self.connections.leave();
        self.connections.motion = motion;
        self.keyboard.blur();
        self.list_scroll.set_offset(offset, self.list_max());
        self.mark_dirty();
        true
    }
    pub(crate) fn connectivity_submit_enabled(&self) -> bool {
        if matches!(self.connections.selection, Selection::Esim(_)) {
            return self.esim_submit_enabled();
        }
        if let Selection::Passkey { .. } = self.connections.selection {
            let secret = self.connections.input.secret.as_str();
            return secret.len() == 6 && secret.bytes().all(|b| b.is_ascii_digit());
        }
        if let Selection::SimUnlock { puk, .. } = self.connections.selection {
            let secret = self.connections.input.secret.as_str();
            let confirmation = self.connections.input.confirmation.as_str();
            return secret.bytes().all(|b| b.is_ascii_digit())
                && if puk {
                    secret.len() == 8
                        && (4..=8).contains(&confirmation.len())
                        && confirmation.bytes().all(|b| b.is_ascii_digit())
                } else {
                    (4..=8).contains(&secret.len())
                };
        }
        let Selection::Join { security, .. } = self.connections.selection else {
            return false;
        };
        let name = self.connections.input.name.as_str();
        let secret = self.connections.input.secret.as_str();
        !name.is_empty()
            && match security {
                WifiSecurity::Open => true,
                WifiSecurity::Wpa2Personal => (8..=63).contains(&secret.len()) && secret.is_ascii(),
                WifiSecurity::Wpa3Personal => !secret.is_empty() && secret.len() <= 63,
                WifiSecurity::EnterpriseTls => false,
            }
    }
    pub(crate) fn edit_connectivity(&mut self, edit: Edit, now: u64) -> Option<Effect> {
        if !self.connectivity_editing() {
            return None;
        }
        if edit == Edit::Submit {
            return self.connectivity_action(Control::Submit, now);
        }
        if matches!(self.connections.selection, Selection::Esim(_)) {
            return self.edit_esim(edit, now);
        }
        let numeric = matches!(
            self.connections.selection,
            Selection::SimUnlock { .. } | Selection::Passkey { .. }
        );
        let max_digits = if matches!(self.connections.selection, Selection::Passkey { .. }) {
            6
        } else {
            8
        };
        let input = match self.connections.focus {
            Some(0) => &mut self.connections.input.name,
            _ => {
                if let Edit::Insert(c) = edit
                    && numeric
                    && !c.is_ascii_digit()
                {
                    return None;
                }
                if self.connections.focus == Some(2) {
                    let input = &mut self.connections.input.confirmation;
                    match edit {
                        Edit::Insert(c) => {
                            if input.as_str().len() < 8 {
                                input.insert(c);
                            }
                        }
                        Edit::Backspace => {
                            input.delete_backward();
                        }
                        Edit::Move(n) => input.move_cursor(n),
                        Edit::Clear => input.clear(),
                        Edit::Submit => {}
                    }
                    self.keyboard.reset_caret(now);
                    self.mark_dirty();
                    return None;
                }
                let input = &mut self.connections.input.secret;
                match edit {
                    Edit::Insert(c) => {
                        if !numeric || input.as_str().len() < max_digits {
                            input.insert(c);
                        }
                    }
                    Edit::Backspace => {
                        input.delete_backward();
                    }
                    Edit::Move(n) => input.move_cursor(n),
                    Edit::Clear => input.clear(),
                    Edit::Submit => {}
                }
                self.keyboard.reset_caret(now);
                self.mark_dirty();
                return None;
            }
        };
        match edit {
            Edit::Insert(c) => {
                input.insert(c);
            }
            Edit::Backspace => {
                input.delete_backward();
            }
            Edit::Move(n) => input.move_cursor(n),
            Edit::Clear => input.clear(),
            Edit::Submit => {}
        }
        self.keyboard.reset_caret(now);
        self.mark_dirty();
        None
    }
    pub(crate) fn connectivity_action(&mut self, action: Control, now: u64) -> Option<Effect> {
        if !Self::connectivity_page(self.settings_screen()) || self.settings_blocked() {
            return None;
        }
        match action {
            Control::Esim(control) => return self.esim_action(control, now),
            Control::Subscription(id) => {
                if self.settings_screen().settings_page()
                    == Some(crate::settings::SettingsPage::Cellular)
                    && self
                        .connections
                        .cellular
                        .as_ref()
                        .is_some_and(|s| s.subscriptions.iter().flatten().any(|v| v.id == id))
                {
                    self.select_connection(Selection::Subscription(id), now);
                }
            }
            Control::UnlockSim(id) if self.connectivity_ready() => {
                let subscription = self
                    .connections
                    .cellular
                    .as_ref()?
                    .subscriptions
                    .iter()
                    .flatten()
                    .find(|s| s.id == id)?;
                let puk = match subscription.sim {
                    gen_app_contract::telephony::SimState::PinRequired => false,
                    gen_app_contract::telephony::SimState::PukRequired => true,
                    _ => return None,
                };
                self.connections.input = Input::new();
                self.select_connection(Selection::SimUnlock { id, puk }, now);
            }
            Control::Wifi(id) => {
                if self.settings_screen().settings_page()
                    != Some(crate::settings::SettingsPage::Wifi)
                {
                    return None;
                }
                if self
                    .connections
                    .wifi
                    .as_ref()
                    .is_some_and(|s| s.networks.iter().flatten().any(|n| n.bssid == id))
                {
                    self.select_connection(Selection::Wifi(id), now);
                }
            }
            Control::WifiProfile(id) => {
                if self.settings_screen().settings_page()
                    != Some(crate::settings::SettingsPage::Wifi)
                {
                    return None;
                }
                if self
                    .connections
                    .wifi
                    .as_ref()
                    .is_some_and(|s| s.profiles.iter().flatten().any(|p| p.id == id))
                {
                    self.select_connection(Selection::Profile(id), now);
                }
            }
            Control::Bluetooth(id) => {
                if self.settings_screen().settings_page()
                    != Some(crate::settings::SettingsPage::Bluetooth)
                {
                    return None;
                }
                if self
                    .connections
                    .bluetooth
                    .as_ref()
                    .is_some_and(|s| s.peers.iter().flatten().any(|p| p.id == id))
                {
                    self.select_connection(Selection::Bluetooth(id), now);
                }
            }
            Control::EnterPasskey(peer) => {
                if self.settings_screen().settings_page()
                    != Some(crate::settings::SettingsPage::Bluetooth)
                {
                    return None;
                }
                let pairing = self.connections.bluetooth.as_ref()?.pairing?;
                if pairing.peer != peer
                    || pairing.answered
                    || pairing.method != model::PairingMethod::PasskeyEntry
                {
                    return None;
                }
                self.connections.input = Input::new();
                self.select_connection(
                    Selection::Passkey {
                        peer,
                        challenge: pairing.challenge,
                    },
                    now,
                );
            }
            Control::AddNetwork
                if self.connectivity_ready()
                    && self.settings_screen().settings_page()
                        == Some(crate::settings::SettingsPage::Wifi) =>
            {
                self.connections.input = Input::new();
                self.select_connection(
                    Selection::Join {
                        bssid: None,
                        security: WifiSecurity::Wpa2Personal,
                    },
                    now,
                );
            }
            Control::JoinNetwork if self.connectivity_ready() => {
                let Selection::Wifi(id) = self.connections.selection else {
                    return None;
                };
                let network = self
                    .connections
                    .wifi
                    .as_ref()?
                    .networks
                    .iter()
                    .flatten()
                    .find(|n| n.bssid == id)
                    .copied()?;
                self.connections.input = Input::new();
                if let Some(ssid) = network.ssid {
                    // Bytes outside editable UTF-8 require a saved profile; do not
                    // silently change the advertised SSID while joining.
                    let Ok(name) = core::str::from_utf8(ssid.as_bytes()) else {
                        self.connections.failure = Some(Failure::Unsupported);
                        self.mark_dirty();
                        return None;
                    };
                    for c in name.chars() {
                        if !self.connections.input.name.insert(c) {
                            self.connections.input.name.clear();
                            self.connections.failure = Some(Failure::Unsupported);
                            self.mark_dirty();
                            return None;
                        }
                    }
                }
                self.select_connection(
                    Selection::Join {
                        bssid: Some(id),
                        security: network.security,
                    },
                    now,
                );
            }
            Control::Security if self.connections.pending.is_none() => {
                if let Selection::Join {
                    bssid: None,
                    security,
                } = self.connections.selection
                {
                    let capability = self.connections.wifi.as_ref()?.capabilities;
                    let next = [
                        WifiSecurity::Wpa2Personal,
                        WifiSecurity::Wpa3Personal,
                        WifiSecurity::Open,
                    ];
                    let start = next.iter().position(|s| *s == security).unwrap_or(0);
                    if let Some(s) = (1..=next.len())
                        .map(|n| next[(start + n) % next.len()])
                        .find(|s| capability.supports(*s))
                    {
                        self.connections.selection = Selection::Join {
                            bssid: None,
                            security: s,
                        };
                        self.connections.input.secret.clear();
                        self.mark_dirty();
                    }
                }
            }
            Control::Focus(index) if index < 3 && self.connections.pending.is_none() => {
                self.connections.reveal_focus = true;
                if matches!(self.connections.selection, Selection::Esim(_)) {
                    self.focus_esim(index, now);
                } else if matches!(self.connections.selection, Selection::Passkey { .. }) {
                    if index != 1 {
                        return None;
                    }
                    self.connections.focus = Some(1);
                    self.keyboard.focus_context(
                        crate::keyboard::Context {
                            kind: crate::keyboard::InputKind::Digits,
                            sensitive: true,
                        },
                        now,
                        0,
                        self.reduced_motion,
                    );
                    self.list_scroll.set_offset(
                        layout::settings::static_height(self.settings_screen())
                            + layout::settings::GROUP_HEIGHT,
                        self.list_max(),
                    );
                    self.mark_dirty();
                } else if let Selection::SimUnlock { puk, .. } = self.connections.selection {
                    if index != 1 && !(puk && index == 2) {
                        return None;
                    }
                    self.connections.focus = Some(index);
                    self.keyboard.focus_context(
                        crate::keyboard::Context {
                            kind: crate::keyboard::InputKind::Digits,
                            sensitive: true,
                        },
                        now,
                        0,
                        self.reduced_motion,
                    );
                    self.list_scroll.set_offset(
                        layout::settings::static_height(self.settings_screen())
                            + layout::settings::GROUP_HEIGHT
                            + layout::settings::ROW_HEIGHT,
                        self.list_max(),
                    );
                    self.mark_dirty();
                } else if let Selection::Join { bssid, security } = self.connections.selection {
                    if index == 0
                        && bssid.is_some()
                        && !self.connections.input.name.as_str().is_empty()
                        || index == 1
                            && matches!(security, WifiSecurity::Open | WifiSecurity::EnterpriseTls)
                    {
                        return None;
                    }
                    self.connections.focus = Some(index);
                    self.keyboard.focus_context(
                        crate::keyboard::Context {
                            kind: crate::keyboard::InputKind::Text,
                            sensitive: index == 1,
                        },
                        now,
                        0,
                        self.reduced_motion,
                    );
                    let field_row = if index == 0 { 0 } else { 2 };
                    self.list_scroll.set_offset(
                        layout::settings::static_height(self.settings_screen())
                            + layout::settings::GROUP_HEIGHT
                            + field_row * layout::settings::ROW_HEIGHT,
                        self.list_max(),
                    );
                    self.mark_dirty();
                }
            }
            Control::Submit if self.connectivity_submit_enabled() => {
                if let Some(command) = self.esim_submit_command() {
                    return self.request_connection(Command::Esim(command));
                }
                if let Selection::Passkey { peer, challenge } = self.connections.selection {
                    return self.request_connection(Command::BluetoothPasskey { peer, challenge });
                }
                if let Selection::SimUnlock { id, puk } = self.connections.selection {
                    return self.request_connection(Command::UnlockSim { id, puk });
                }
                let Selection::Join { bssid, security } = self.connections.selection else {
                    return None;
                };
                return self.request_connection(Command::JoinWifi { bssid, security });
            }
            Control::Request(command) => return self.request_connection(command),
            Control::Confirm(command)
                if self.connectivity_ready()
                    || matches!(command, Command::Esim(_)) && self.esim_available() =>
            {
                self.select_connection(Selection::Confirm(command), now)
            }
            Control::Cancel => {
                self.close_connection();
            }
            _ => {}
        }
        None
    }
    fn connection_command_valid(&self, command: Command) -> bool {
        use crate::{
            connectivity::{DefaultService, Radio},
            settings::SettingsPage as P,
        };
        use gen_app_contract::telephony::SimState;
        let page = self.settings_screen().settings_page();
        match command {
            Command::Esim(command) => self.esim_command_valid(command),
            Command::Refresh => false,
            Command::RecoverCellular => {
                page == Some(P::Cellular)
                    && self
                        .connections
                        .cellular
                        .as_ref()
                        .is_some_and(|s| s.reconciliation_required)
            }
            Command::SetEnabled(radio, _) | Command::Scan(radio) => match radio {
                Radio::Wifi => {
                    page == Some(P::Wifi)
                        && self.connections.wifi.as_ref().is_some_and(|s| {
                            s.capabilities.present
                                && (!matches!(command, Command::Scan(_)) || s.status.enabled)
                        })
                }
                Radio::Bluetooth => {
                    page == Some(P::Bluetooth)
                        && self.connections.bluetooth.as_ref().is_some_and(|s| {
                            s.capabilities.present
                                && (!matches!(command, Command::Scan(_)) || s.status.enabled)
                        })
                }
            },
            Command::JoinWifi { bssid, security } => {
                page == Some(P::Wifi)
                    && self.connections.selection == Selection::Join { bssid, security }
                    && self.connectivity_submit_enabled()
                    && self
                        .connections
                        .wifi
                        .as_ref()
                        .is_some_and(|s| s.status.enabled && s.capabilities.supports(security))
            }
            Command::DisconnectWifi => {
                page == Some(P::Wifi)
                    && self
                        .connections
                        .wifi
                        .as_ref()
                        .is_some_and(|s| s.connected.is_some())
            }
            Command::JoinSavedWifi(id)
            | Command::ForgetWifi(id)
            | Command::WifiAutoConnect(id, _) => {
                page == Some(P::Wifi)
                    && self.connections.wifi.as_ref().is_some_and(|s| {
                        s.profiles.iter().flatten().any(|p| {
                            p.id == id
                                && (!matches!(command, Command::ForgetWifi(_))
                                    || s.connected.is_none_or(|a| {
                                        a.ssid != p.ssid || a.security != p.security
                                    }))
                        })
                    })
                    && (!matches!(command, Command::ForgetWifi(_))
                        || self.connections.selection == Selection::Confirm(command))
            }
            Command::PairBluetooth(id)
            | Command::ConnectBluetooth(id)
            | Command::DisconnectBluetooth(id)
            | Command::ForgetBluetooth(id) => {
                page == Some(P::Bluetooth)
                    && self.connections.bluetooth.as_ref().is_some_and(|s| {
                        s.status.enabled
                            && s.peers.iter().flatten().any(|p| {
                                p.id == id
                                    && match command {
                                        Command::PairBluetooth(_) => !p.bonded,
                                        Command::ConnectBluetooth(_) => {
                                            p.bonded && !s.connected.contains(&Some(id))
                                        }
                                        Command::DisconnectBluetooth(_) => {
                                            s.connected.contains(&Some(id))
                                        }
                                        Command::ForgetBluetooth(_) => {
                                            p.bonded
                                                && !s.connected.contains(&Some(id))
                                                && self.connections.selection
                                                    == Selection::Confirm(command)
                                        }
                                        _ => false,
                                    }
                            })
                    })
            }
            Command::BluetoothPasskey { peer, challenge } => {
                page == Some(P::Bluetooth)
                    && self.connections.selection == Selection::Passkey { peer, challenge }
                    && self.connectivity_submit_enabled()
                    && self.connections.bluetooth.as_ref().is_some_and(|s| {
                        s.pairing.is_some_and(|p| {
                            p.peer == peer
                                && p.challenge == challenge
                                && !p.answered
                                && p.method == model::PairingMethod::PasskeyEntry
                        })
                    })
            }
            Command::ConfirmBluetooth {
                peer,
                challenge,
                response,
            } => {
                page == Some(P::Bluetooth)
                    && self.connections.bluetooth.as_ref().is_some_and(|s| {
                        s.pairing.is_some_and(|p| {
                            p.peer == peer
                                && p.challenge == challenge
                                && !p.answered
                                && match response {
                                    model::PairingResponse::Reject => true,
                                    model::PairingResponse::Accept => matches!(
                                        p.method,
                                        model::PairingMethod::Consent
                                            | model::PairingMethod::NumericComparison(_)
                                    ),
                                    model::PairingResponse::Passkey(code) => {
                                        code <= 999_999
                                            && p.method == model::PairingMethod::PasskeyEntry
                                    }
                                }
                        })
                    })
            }
            Command::SetUsbMode { attachment, mode } => {
                page == Some(P::Usb)
                    && self.connections.usb.as_ref().is_some_and(|s| {
                        s.connection.is_some_and(|c| c.attachment == attachment)
                            && s.capabilities.supports(mode)
                            && s.mode != mode
                            && (mode == model::UsbMode::ChargeOnly
                                || s.unlocked
                                    && self.connections.selection == Selection::Confirm(command))
                    })
            }
            Command::SetCellularRadio { id, .. }
            | Command::UnlockSim { id, .. }
            | Command::SetCellularDefault { id, .. } => {
                page == Some(P::Cellular)
                    && self.connections.cellular.as_ref().is_some_and(|s| {
                        !s.reconciliation_required
                            && s.subscriptions.iter().flatten().any(|v| {
                                v.id == id
                                    && match command {
                                        Command::UnlockSim { puk, .. } => {
                                            self.connections.selection
                                                == Selection::SimUnlock { id, puk }
                                                && self.connectivity_submit_enabled()
                                                && if puk {
                                                    v.sim == SimState::PukRequired
                                                        && v.puk_remaining != Some(0)
                                                } else {
                                                    v.sim == SimState::PinRequired
                                                        && v.pin_remaining != Some(0)
                                                }
                                        }
                                        Command::SetCellularDefault { kind, .. } => match kind {
                                            DefaultService::Voice => v.capabilities.voice,
                                            DefaultService::Sms => v.capabilities.sms,
                                            DefaultService::Data => true,
                                        },
                                        _ => true,
                                    }
                            })
                    })
            }
        }
    }
    pub(super) fn request_connection(&mut self, command: Command) -> Option<Effect> {
        if !self.connection_command_valid(command) {
            return None;
        }
        let confirmation = if let Command::ConfirmBluetooth {
            peer, challenge, ..
        }
        | Command::BluetoothPasskey { peer, challenge } = command
        {
            self.connections.pending.is_none()
                && self.connections.bluetooth.as_ref().is_some_and(|s| {
                    s.status.authorized
                        && s.pairing.is_some_and(|p| {
                            p.peer == peer && p.challenge == challenge && !p.answered
                        })
                })
        } else {
            false
        };
        let recovering = command == Command::RecoverCellular && self.connections.pending.is_none();
        let esim = matches!(command, Command::Esim(command) if self.esim_available() || self.esim_can_cancel(command));
        if !self.connectivity_ready() && !confirmation && !recovering && !esim {
            return None;
        }
        let generation = if esim {
            self.connections.esim.as_ref()?.generation
        } else {
            self.connectivity_status()?.generation
        };
        let id = self.connections.next_id.checked_add(1)?;
        let request = Request {
            id,
            epoch: self.connections.epoch,
            generation,
            command,
        };
        self.connections.next_id = id;
        self.connections.pending = Some(request);
        self.connections.operation = None;
        self.connections.progress = None;
        self.connections.submitted_selection = self.connections.selection;
        self.connections.input_taken = false;
        self.connections.failure = None;
        self.connections.focus = None;
        self.keyboard.blur();
        self.mark_dirty();
        Some(Effect::Connectivity(request))
    }
}

#[cfg(test)]
mod memory_tests {
    #[test]
    fn connectivity_owner_is_bounded_and_contains_no_pixel_cache() {
        let bytes = core::mem::size_of::<super::Connections>();
        extern crate std;
        std::println!("Connectivity UI owner: {bytes} bytes");
        assert!(bytes <= 16 * 1024);
    }
}
