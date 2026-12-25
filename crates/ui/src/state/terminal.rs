//! Trusted local terminal. Tabs own their text, never an app scene or EL0 data.
use super::*;
use crate::Rect;
use alloc::{boxed::Box, collections::VecDeque, string::String};
use gen_desktop::text::TextBuffer;
use gen_system::{
    credential::{Secret, SecretBuffer},
    terminal::{self as tty, Input, Navigation as Nav, Radio, Request, Response, Ticket},
};
use zeroize::{Zeroize, Zeroizing};
mod geometry;
mod input;
mod transport;
pub(crate) use geometry::{Button, CELL, Grid, ROW};
type Text = Zeroizing<String>;

pub(super) const ITEM: CatalogItem = CatalogItem {
    id: AppId::Terminal,
    version: 1,
    project: false,
    viewport: None,
    name: gen_app_contract::Text::literal("Terminal"),
    description: gen_app_contract::Text::literal(AppId::Terminal.description()),
    subject: None,
    available: true,
    color: 0x82e6c6,
    permissions: gen_app_contract::Permissions::NONE,
    privacy_actions: false,
    removable: false,
    fields: 0,
    route_owner: native_routes::Owner {
        app: AppId::Terminal,
        artifact: [0; 32],
        generation: 0,
    },
};

/// Only a dispatched credential can put an operation in Authorizing.
/// CancelQueued survives backpressure, Cancelling waits for acknowledgement.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Idle,
    Running,
    Review,
    Authorizing,
    CancelQueued,
    Cancelling,
}

pub(crate) struct Tab {
    pub ticket: Ticket,
    pub line: TextBuffer<{ tty::LINE }>,
    pub history: VecDeque<Text>,
    pub transcript: Text,
    pub cwd: Text,
    job: Job,
    pub code: i32,
    pub scroll: usize,
    pub selection: Option<(usize, usize)>,
    pub history_index: Option<usize>,
    draft: TextBuffer<{ tty::LINE }>,
    pub review: Text,
    pub ctrl: bool,
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.line.clear();
        self.draft.clear()
    }
}
impl Tab {
    fn new(index: usize, session: u64) -> Box<Self> {
        let mut tab = Box::new(Self {
            ticket: Ticket {
                tab: index as u8,
                session,
                command: 0,
            },
            line: TextBuffer::new(),
            history: VecDeque::with_capacity(tty::HISTORY),
            transcript: Zeroizing::new(String::with_capacity(tty::SCROLLBACK)),
            cwd: private("/home"),
            job: Job::Idle,
            code: 0,
            scroll: 0,
            selection: None,
            history_index: None,
            draft: TextBuffer::new(),
            review: private(""),
            ctrl: false,
        });
        tab.append("OGEN Shell · help pour les commandes\n");
        tab
    }
    fn append(&mut self, value: &str) {
        self.selection = None;
        let value = &value[value.ceil_char_boundary(value.len().saturating_sub(tty::SCROLLBACK))..];
        let excess = (self.transcript.len() + value.len()).saturating_sub(tty::SCROLLBACK);
        if excess != 0 {
            let cut = self.transcript.ceil_char_boundary(excess);
            self.transcript.drain(..cut);
        }
        self.transcript.push_str(value);
    }
    fn clear_display(&mut self) {
        self.transcript.zeroize();
        self.scroll = 0;
        self.selection = None;
    }
    pub fn busy(&self) -> bool {
        self.job != Job::Idle
    }
    fn cancel(&mut self) {
        if matches!(self.job, Job::Running | Job::Review | Job::Authorizing) {
            self.job = Job::CancelQueued;
        }
    }
    fn set_line(&mut self, value: &str) {
        self.edit_line(TextBuffer::new(), value.chars());
    }
    /// Preserve the live line if even a single character cannot be represented.
    fn edit_line(
        &mut self,
        mut candidate: TextBuffer<{ tty::LINE }>,
        mut chars: impl Iterator<Item = char>,
    ) {
        if chars.all(|c| tty::visible_character(c) && candidate.insert(c)) {
            self.line = candidate;
            self.history_index = None;
        } else {
            self.newline();
            self.append("! Saisie refusée. Longueur ou caractère non admis.\n");
        }
        candidate.clear();
    }
    fn newline(&mut self) {
        if !self.transcript.is_empty() && !self.transcript.ends_with('\n') {
            self.append("\n")
        }
    }
}
fn private(s: &str) -> Text {
    Zeroizing::new(String::from(s))
}
pub(crate) struct Terminal {
    pub tabs: [Option<Box<Tab>>; tty::TABS],
    pub active: usize,
    pub full: bool,
    serial: u64,
    epoch: u64,
    out: Option<Box<Request>>,
    retire: [Option<Ticket>; tty::TABS],
    pub(super) effect: Option<Effect>,
    auth: Option<Ticket>,
    clipboard: Option<Text>,
    capture: Option<input::Capture>,
    pub(super) startup: bool,
}
impl Terminal {
    pub const fn new() -> Self {
        Self {
            tabs: [const { None }; tty::TABS],
            active: 0,
            full: false,
            serial: 0,
            epoch: 0,
            out: None,
            retire: [None; tty::TABS],
            effect: None,
            auth: None,
            clipboard: None,
            capture: None,
            startup: false,
        }
    }
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs[self.active].as_deref()
    }
    fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs[self.active].as_deref_mut()
    }
    fn add(&mut self) {
        if let Some(i) = self.tabs.iter().position(Option::is_none)
            && let Some(session) = self.serial.checked_add(1)
        {
            self.serial = session;
            self.tabs[i] = Some(Tab::new(i, session));
            self.active = i
        }
    }
    pub fn can_submit(&self) -> bool {
        self.tab()
            .is_some_and(|t| !t.busy() && !t.line.as_str().trim().is_empty())
    }
    fn remove(&mut self, i: usize) {
        if let Some(t) = self.tabs[i].take() {
            self.retire[i] = Some(t.ticket);
            if self.out.as_ref().is_some_and(|r| r.ticket == t.ticket) {
                self.out = None
            }
        }
        self.capture = None;
    }
    fn submit(&mut self, complete: bool) {
        if self.out.is_some() {
            return;
        }
        let Some(t) = self.tab_mut() else { return };
        if t.busy() || !complete && t.line.as_str().trim().is_empty() {
            return;
        }
        let Some(n) = t.ticket.command.checked_add(1) else {
            return;
        };
        let mut input = SecretBuffer::new();
        if t.line
            .as_str()
            .chars()
            .try_for_each(|c| input.push_char(c))
            .is_err()
        {
            return;
        }
        t.ticket.command = n;
        t.scroll = 0;
        t.job = Job::Running;
        t.ctrl = false;
        let cmd = if complete {
            Input::Complete(input)
        } else {
            t.newline();
            let line = private(t.line.as_str());
            let cwd = t.cwd.clone();
            t.append(&cwd);
            t.append(" $ ");
            t.append(&line);
            t.append("\n");
            let first = line.split_whitespace().next();
            if first == Some("sudo") {
                t.review = line
            } else if first != Some("history") && t.history.back() != Some(&line) {
                if t.history.len() == tty::HISTORY {
                    t.history.pop_front();
                }
                t.history.push_back(line);
            }
            t.line.clear();
            t.draft.clear();
            t.history_index = None;
            Input::Execute(input)
        };
        self.out = Some(Box::new(Request {
            ticket: t.ticket,
            input: cmd,
        }))
    }
}
impl UiState {
    pub fn terminal_private(&self) -> bool {
        self.terminal.tabs.iter().any(Option::is_some) || self.terminal.auth.is_some()
    }
    pub(crate) fn terminal_focused(&self) -> bool {
        self.modal == Some(Modal::Application(AppId::Terminal))
            && !self.closing
            && !self.session_covered()
            && !self.project_credentials_visible()
            && !self.project_review_visible()
            && !self.action_center.active()
            && !self.public_calls_expanded()
            && self.terminal.tab().is_some()
    }
    pub fn terminal_fullscreen(&self) -> bool {
        self.terminal.full && self.terminal_focused()
    }
    pub(super) fn enter_terminal(&mut self, now: u64) {
        if self.terminal.tab().is_none() {
            self.terminal.add()
        }
        self.keyboard.focus(now, 0, self.reduced_motion);
        self.system_changed();
    }
    pub(super) fn revoke_terminal(&mut self) {
        if self.terminal.auth.take().is_some() {
            self.end_terminal_auth()
        }
        for i in 0..tty::TABS {
            self.terminal.remove(i)
        }
        self.terminal.full = false;
        self.terminal.clipboard = None;
        self.terminal.effect = None;
        self.terminal.out = None;
    }
    /// Keep the system surface between a late key event and the shell prompt.
    /// No new field is necessary: the service retires the busy ticket on expiry.
    pub(crate) fn terminal_review_expired(&self) -> bool {
        self.system.purpose == setup::Purpose::Terminal
            && self.terminal.auth.is_none_or(|t| {
                !self
                    .terminal
                    .tab()
                    .is_some_and(|tab| tab.ticket == t && tab.job == Job::Review)
            })
    }
    pub(super) fn invalidate_terminal_review(&mut self) {
        if let Some(ticket) = self.terminal.auth
            && let Some(tab) = self.terminal.tabs[usize::from(ticket.tab)].as_deref_mut()
            && tab.ticket == ticket
        {
            tab.cancel();
        }
        self.system.clear_secrets();
        self.system.message = setup::Message::None;
        self.keyboard.blur();
    }
    fn end_terminal_auth(&mut self) {
        if self.system.purpose == setup::Purpose::Terminal {
            self.system.clear_secrets();
            self.system.visible = false;
            self.system.purpose = setup::Purpose::Install;
            self.keyboard.blur();
        }
    }
    pub(super) fn terminal_auth(&mut self, secret: Option<Secret>, now: u64) {
        let Some(ticket) = self.terminal.auth.take() else {
            return;
        };
        self.end_terminal_auth();
        let focused = self.terminal_focused();
        let index = usize::from(ticket.tab);
        if let Some(tab) = self.terminal.tabs[index].as_deref_mut()
            && tab.ticket == ticket
            && tab.job == Job::Review
        {
            if let Some(secret) = secret
                && focused
                && index == self.terminal.active
                && self.terminal.out.is_none()
            {
                self.terminal.out = Some(Box::new(Request {
                    ticket,
                    input: Input::Authorize(secret),
                }))
            } else {
                tab.cancel()
            }
        }
        if focused {
            self.keyboard.focus(now, 0, self.reduced_motion);
        }
        self.system_changed();
    }
    fn terminal_navigate(&mut self, nav: Nav, now: u64) -> Option<Effect> {
        match nav {
            Nav::Open(id) => {
                self.terminal.full = false;
                self.launch_window(AppId(id), None, now)
            }
            Nav::Close(id) => self.close_task_now(AppId(id), now),
            Nav::Desktop => {
                self.terminal.full = false;
                if layout::desktop::ENABLED {
                    self.minimize_desktop_window(AppId::Terminal, now);
                } else {
                    self.window_home(now, false)
                }
                None
            }
            Nav::Fullscreen => {
                self.terminal.full = true;
                None
            }
            Nav::Exit => self.exit_tab(now),
            Nav::Lock => Some(Effect::Lock(true)),
            Nav::Privacy => {
                self.terminal.full = false;
                self.activate(Action::PrivacySystem, now)
            }
            Nav::Power(which) => {
                self.open_power_menu(now);
                self.activate(Action::PowerChoose(which), now)
            }
            Nav::Energy(v) => {
                if self.energy_saver() == v {
                    None
                } else {
                    self.toggle_energy_saver(now)
                }
            }
            Nav::Rule {
                app,
                resource,
                allow,
                seconds,
            } => Some(Effect::AppRule {
                id: AppId(app),
                resource: *Resource::ALL.get(resource as usize)?,
                mode: if allow { Mode::Foreground } else { Mode::Deny },
                seconds: seconds as u64,
            }),
            Nav::RadioPolicy(control, enabled) => Some(Effect::Kill {
                resource: match control {
                    Radio::Wifi => Resource::Wifi,
                    Radio::Bluetooth => Resource::Bluetooth,
                    Radio::Usb => Resource::Usb,
                },
                enabled: !enabled,
            }),
            Nav::Connectivity(r) => {
                self.terminal.full = false;
                use crate::settings::SettingsPage as Page;
                self.activate(
                    Action::Navigate(Screen::Setting(match r {
                        Radio::Wifi => Page::Wifi,
                        Radio::Bluetooth => Page::Bluetooth,
                        Radio::Usb => Page::Usb,
                    })),
                    now,
                )
            }
        }
    }
}
#[cfg(test)]
mod tests;
