//! Private metadata presentation. Storage, transport and cryptography stay in services.
use super::*;
use crate::icons::Icon;
use gen_app_contract::{AppError, Text, key_portfolio as model};
use gen_desktop::text::TextBuffer;
mod input;
mod rows;

fn recovery_abandonable(page: &model::RecoveryPage) -> bool {
    page.local.is_some_and(|local| {
        !(local.verified_local || page.server_active && page.server_digest == local.kit_digest)
    })
}
fn recovery_activatable(page: &model::RecoveryPage) -> bool {
    page.pending_epoch > 0
        && page.pending_epoch > page.server_epoch
        && page.pending_covered_keys == page.required_keys
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Refresh,
    Reload,
    Next,
    Open([u8; 32]),
    Back,
    Create(model::Algorithm),
    Rotate,
    Revoke,
    Receivers,
    NextReceivers,
    OpenReceiver([u8; 32]),
    ShareKey,
    ImportKey,
    Confirm,
    Connect,
    Retry,
    Devices,
    NextDevices,
    OpenDevice([u8; 32]),
    RevokeDevice([u8; 32]),
    History,
    NextHistory,
    OpenAudit(u64),
    Versions([u8; 32]),
    NextVersions,
    OpenVersion { id: [u8; 32], version: u16 },
    Recovery,
    RecoveryHelp,
    RevokeRecovery,
    ActivateRecovery,
    AbandonRecovery,
    AddDevice,
    ReviewDevice,
    Focus(u8),
    SubmitEnrollment,
    PollEnrollment,
    ApproveEnrollment,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Form {
    Begin,
    Review,
}

/// Only route identities enter the four transition poses. Requests, drafts and
/// page payloads each have one owner rather than being copied into every pose.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum View {
    List,
    Key { id: [u8; 32], version: u16 },
    Devices,
    Device([u8; 32]),
    History,
    Audit(u64),
    Versions([u8; 32]),
    Receivers,
    Receiver([u8; 32]),
    Recovery,
    RecoveryHelp,
    Enrollment,
    Form(Form),
    Confirm,
    Loading,
}

pub(crate) struct Portfolio {
    pub projection: model::Projection,
    pub view: View,
    pub motion: Option<crate::navigation::ContentMotion<View, 4>>,
    pending: Option<model::Request>,
    cancel: Option<model::Request>,
    scheduled: Option<model::Command>,
    confirmation: Option<model::Command>,
    confirmation_parent: View,
    generation: u64,
    reveal: bool,
    share_capacity: bool,
    input: TextBuffer<64>,
    address: TextBuffer<86>,
    focus: Option<u8>,
}
impl Portfolio {
    pub const fn new() -> Self {
        Self {
            projection: model::Projection {
                available: false,
                revision: 0,
                audit_head: [0; 32],
                page: model::Page::Keys(model::KeyPage {
                    items: [const { None }; model::PAGE],
                    next: None,
                }),
                error: None,
                pending_mutation: false,
                recovery: None,
            },
            view: View::List,
            motion: None,
            pending: None,
            cancel: None,
            scheduled: None,
            confirmation: None,
            confirmation_parent: View::List,
            generation: 0,
            reveal: false,
            share_capacity: false,
            input: TextBuffer::new(),
            address: TextBuffer::new(),
            focus: None,
        }
    }
    fn clear_draft(&mut self) {
        self.input.clear();
        self.address.clear();
        self.focus = None;
    }
    pub fn clear(&mut self) {
        if let Some(request) = self.pending.take() {
            self.cancel = Some(model::Request {
                command: model::Command::Cancel,
                ..request
            });
        }
        self.projection = Default::default();
        self.view = View::List;
        self.confirmation = None;
        self.confirmation_parent = View::List;
        self.motion = None;
        self.scheduled = None;
        self.reveal = false;
        self.share_capacity = false;
        self.clear_draft();
    }
}

pub(crate) struct Row {
    pub label: Text<64>,
    pub detail: Text<96>,
    pub icon: Icon,
    pub control: Option<Control>,
    pub destructive: bool,
    pub input: Option<u8>,
}
impl Row {
    fn new(label: &str, detail: &str, icon: Icon, control: Option<Control>) -> Self {
        Self {
            label: Text::new(label).unwrap_or(Text::literal("Portefeuille")),
            detail: Text::new(detail).unwrap_or(Text::EMPTY),
            icon,
            control,
            destructive: false,
            input: None,
        }
    }
    fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

impl UiState {
    fn in_key_portfolio(&self) -> bool {
        self.settings_screen().settings_page() == Some(crate::settings::SettingsPage::KeyPortfolio)
            && !self.session_covered()
    }
    fn portfolio_local_profile(&self) -> bool {
        self.secure_storage
            && self.system.phase == gen_system::setup::BootPhase::Ready
            && matches!(self.system.session, gen_system::account::Session::Guest)
            && !self.session_covered()
    }
    fn portfolio_can_begin(&self) -> bool {
        let p = &self.key_portfolio.projection;
        !p.pending_mutation
            && (p.available && p.error.is_none()
                || !p.available
                    && self.portfolio_local_profile()
                    && matches!(p.error, None | Some(AppError::AccountRequired)))
    }
    fn portfolio_enrollment_allowed(&self) -> bool {
        match self.key_portfolio.view {
            View::Form(Form::Begin) => self.portfolio_can_begin(),
            View::Form(Form::Review) => {
                let p = &self.key_portfolio.projection;
                p.available && p.error.is_none() && !p.pending_mutation
            }
            _ => false,
        }
    }
    pub fn key_portfolio_projection(&self) -> &model::Projection {
        &self.key_portfolio.projection
    }
    pub fn key_portfolio_pending(&self) -> Option<model::Request> {
        self.key_portfolio.pending
    }
    pub(super) fn prepare_key_portfolio_page(&mut self, screen: Screen) {
        if screen.settings_page() == Some(crate::settings::SettingsPage::KeyPortfolio) {
            self.key_portfolio.scheduled = Some(model::Command::Refresh);
        } else {
            self.key_portfolio.clear();
        }
    }
    fn request_key_portfolio(&mut self, command: model::Command) -> Option<Effect> {
        if !self.in_key_portfolio() || self.key_portfolio.pending.is_some() {
            return None;
        }
        let generation = self.key_portfolio.generation.checked_add(1)?;
        self.key_portfolio.generation = generation;
        let request = model::Request {
            generation,
            epoch: self.connectivity_epoch(),
            revision: self.key_portfolio.projection.revision,
            command,
        };
        self.key_portfolio.pending = Some(request);
        self.key_portfolio.scheduled = None;
        self.mark_dirty();
        Some(Effect::KeyPortfolio(request))
    }
    pub fn defer_key_portfolio_cancel(&mut self, request: model::Request) {
        if request.command == model::Command::Cancel
            && request.generation <= self.key_portfolio.generation
            && self
                .key_portfolio
                .cancel
                .is_none_or(|old| old.generation <= request.generation)
        {
            self.key_portfolio.cancel = Some(request);
        }
    }
    pub fn take_key_portfolio_effect(&mut self) -> Option<Effect> {
        if let Some(request) = self.key_portfolio.cancel.take() {
            return Some(Effect::KeyPortfolio(request));
        }
        let command = self.key_portfolio.scheduled?;
        self.request_key_portfolio(command)
    }
    pub fn apply_key_portfolio(
        &mut self,
        request: model::Request,
        mut projection: model::Projection,
    ) -> bool {
        let guest_enrollment = self.portfolio_local_profile()
            && matches!(projection.page, model::Page::Enrollment(_))
            && projection.error.is_none();
        let retained_guest_enrollment = self.portfolio_local_profile()
            && matches!(
                self.key_portfolio.projection.page,
                model::Page::Enrollment(_)
            )
            && projection.error.is_some()
            && !matches!(
                projection.error,
                Some(AppError::Locked | AppError::AccountRequired | AppError::Authentication)
            );
        let denied = !projection.available && !guest_enrollment && !retained_guest_enrollment
            || matches!(
                projection.error,
                Some(AppError::Locked | AppError::AccountRequired | AppError::Authentication)
            );
        if !self.in_key_portfolio()
            || request.epoch != self.connectivity_epoch()
            || self.key_portfolio.pending != Some(request)
            || projection.revision < self.key_portfolio.projection.revision && !denied
        {
            return false;
        }
        self.key_portfolio.pending = None;
        self.key_portfolio.motion = None;
        self.key_portfolio.reveal = false;
        self.key_portfolio.share_capacity = projection.error == Some(AppError::Capacity)
            && !projection.pending_mutation
            && matches!(request.command, model::Command::ShareKey { .. });
        let previous = if self.key_portfolio.view == View::Confirm {
            self.key_portfolio.confirmation_parent
        } else {
            self.key_portfolio.view
        };
        let focused_key = match request.command {
            model::Command::ShareKey { id, .. } | model::Command::ImportKey { id, .. } => Some(id),
            _ => match previous {
                View::Key { id, .. } => Some(id),
                _ => None,
            },
        };
        if matches!(
            projection.error,
            Some(AppError::Locked | AppError::AccountRequired | AppError::Authentication)
        ) {
            projection.available = false;
            projection.page = model::Page::Keys(model::KeyPage::default());
            projection.recovery = None;
            projection.audit_head.fill(0);
        }
        if denied {
            projection.revision = projection
                .revision
                .max(self.key_portfolio.projection.revision);
            projection.page = model::Page::Keys(model::KeyPage::default());
            projection.recovery = None;
        }
        // A failed read or an uncertain mutation does not erase the metadata the
        // user was reviewing. Permission/session loss always removes that page.
        if retained_guest_enrollment
            || (projection.available
                && self.key_portfolio.projection.available
                && projection.error.is_some()
                && !matches!(
                    projection.error,
                    Some(AppError::Locked | AppError::AccountRequired | AppError::Authentication)
                ))
        {
            let retained = &mut self.key_portfolio.projection;
            retained.revision = projection.revision;
            retained.error = projection.error;
            retained.pending_mutation = projection.pending_mutation;
            self.key_portfolio.view = previous;
        } else {
            self.key_portfolio.projection = projection;
            let view = match &self.key_portfolio.projection.page {
                model::Page::Keys(page) => focused_key
                    .filter(|id| page.items.iter().flatten().any(|k| k.id == *id))
                    .map_or(View::List, |id| View::Key { id, version: 0 }),
                model::Page::Devices(page) => match previous {
                    View::Device(id) if page.items.iter().flatten().any(|d| d.id == id) => {
                        View::Device(id)
                    }
                    _ => View::Devices,
                },
                model::Page::History(_) => View::History,
                model::Page::Versions(page) => View::Versions(page.key),
                model::Page::Receivers(_) => View::Receivers,
                model::Page::Recovery(_) => View::Recovery,
                model::Page::Enrollment(_) => View::Enrollment,
            };
            self.key_portfolio.view = if self.key_portfolio.projection.available || guest_enrollment
            {
                view
            } else {
                View::List
            };
            self.key_portfolio.reveal = previous != self.key_portfolio.view && !self.reduced_motion;
            self.key_portfolio.clear_draft();
            self.keyboard.blur();
        }
        self.key_portfolio.confirmation = None;
        self.list_scroll.set_offset(0, self.list_max());
        self.mark_dirty();
        true
    }

    fn portfolio_key(&self, id: [u8; 32], version: u16) -> Option<&model::Key> {
        let items = match &self.key_portfolio.projection.page {
            model::Page::Keys(page) => &page.items,
            model::Page::Versions(page) if page.key == id => &page.items,
            _ => return None,
        };
        items
            .iter()
            .flatten()
            .find(|k| k.id == id && (version == 0 || k.version == version))
    }
    fn portfolio_device(&self, id: [u8; 32]) -> Option<&model::Device> {
        let model::Page::Devices(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        page.items.iter().flatten().find(|d| d.id == id)
    }
    fn portfolio_read(&self) -> model::Command {
        use model::Command;
        match self.key_portfolio.view {
            View::Form(Form::Begin) if !self.key_portfolio.projection.available => Command::Refresh,
            View::Devices | View::Device(_) | View::Form(_) => Command::Devices { after: None },
            View::History | View::Audit(_) => Command::History { after: 0 },
            View::Versions(id) => Command::Versions { id, after: 0 },
            View::Key { id, version } if version != 0 => Command::Versions { id, after: 0 },
            View::Recovery => Command::RecoveryStatus,
            View::Receivers | View::Receiver(_) => {
                let model::Page::Receivers(page) = &self.key_portfolio.projection.page else {
                    return Command::Refresh;
                };
                Command::Receivers {
                    id: page.key,
                    version: page.version,
                    after: None,
                }
            }
            View::Enrollment => Command::PollEnrollment,
            _ => Command::Refresh,
        }
    }
    fn portfolio_confirm(&mut self, command: model::Command) {
        self.key_portfolio.confirmation_parent = self.key_portfolio.view;
        self.key_portfolio.confirmation = Some(command);
        self.key_portfolio.view = View::Confirm;
    }
    pub fn key_portfolio_action(&mut self, control: Control, now: u64) -> Option<Effect> {
        use model::Command;
        if !self.in_key_portfolio()
            || self.settings_blocked()
            || self.key_portfolio.pending.is_some()
            || self.key_portfolio.scheduled.is_some()
                && !matches!(control, Control::Back | Control::Connect)
        {
            return None;
        }
        let p = &self.key_portfolio.projection;
        let local_submit =
            control == Control::SubmitEnrollment && self.portfolio_enrollment_allowed();
        let local_control = match control {
            Control::Refresh | Control::Reload | Control::Back | Control::Connect => true,
            Control::AddDevice => self.portfolio_can_begin(),
            Control::Focus(_) | Control::SubmitEnrollment => self.portfolio_enrollment_allowed(),
            Control::PollEnrollment => {
                self.portfolio_local_profile()
                    && self.key_portfolio.view == View::Enrollment
                    && matches!(p.page, model::Page::Enrollment(_))
            }
            _ => false,
        };
        if !p.available && !local_control {
            return None;
        }
        let mutation = matches!(
            control,
            Control::Create(_)
                | Control::Rotate
                | Control::Revoke
                | Control::ShareKey
                | Control::ImportKey
                | Control::RevokeDevice(_)
                | Control::RevokeRecovery
                | Control::ActivateRecovery
                | Control::AbandonRecovery
                | Control::SubmitEnrollment
                | Control::ApproveEnrollment
        );
        if mutation && !local_submit && (!p.available || p.error.is_some() || p.pending_mutation) {
            return None;
        }
        if control == Control::Confirm
            && (p.error.is_some() || p.pending_mutation)
            && self.key_portfolio.confirmation != Some(Command::RetryPending)
        {
            return None;
        }
        let from = self.key_portfolio.view;
        match control {
            Control::Refresh => return self.request_key_portfolio(Command::Refresh),
            Control::Reload => return self.request_key_portfolio(self.portfolio_read()),
            Control::Devices => {
                return self.request_key_portfolio(Command::Devices { after: None });
            }
            Control::NextDevices => {
                let model::Page::Devices(page) = &p.page else {
                    return None;
                };
                return self.request_key_portfolio(Command::Devices {
                    after: Some(page.next?),
                });
            }
            Control::OpenDevice(id) => {
                self.portfolio_device(id)?;
                self.key_portfolio.view = View::Device(id);
            }
            Control::RevokeDevice(id) => {
                let device = self
                    .portfolio_device(id)
                    .filter(|d| d.active && !d.current)?;
                self.portfolio_confirm(Command::RevokeDevice {
                    id,
                    epoch: device.epoch,
                });
            }
            Control::Next => {
                let model::Page::Keys(page) = &p.page else {
                    return None;
                };
                return self.request_key_portfolio(Command::Next(page.next?));
            }
            Control::Open(id) => {
                if !matches!(p.page, model::Page::Keys(_)) {
                    return None;
                }
                self.portfolio_key(id, 0)?;
                self.key_portfolio.view = View::Key { id, version: 0 };
            }
            Control::History => return self.request_key_portfolio(Command::History { after: 0 }),
            Control::NextHistory => {
                let model::Page::History(page) = &p.page else {
                    return None;
                };
                return self.request_key_portfolio(Command::History { after: page.next? });
            }
            Control::OpenAudit(sequence) => {
                let model::Page::History(page) = &p.page else {
                    return None;
                };
                page.items
                    .iter()
                    .flatten()
                    .find(|e| e.sequence == sequence)?;
                self.key_portfolio.view = View::Audit(sequence);
            }
            Control::Versions(id) => {
                self.portfolio_key(id, 0)?;
                return self.request_key_portfolio(Command::Versions { id, after: 0 });
            }
            Control::NextVersions => {
                let model::Page::Versions(page) = &p.page else {
                    return None;
                };
                return self.request_key_portfolio(Command::Versions {
                    id: page.key,
                    after: page.next?,
                });
            }
            Control::Receivers => {
                let View::Key { id, version: 0 } = from else {
                    return None;
                };
                if !matches!(p.page, model::Page::Keys(_)) {
                    return None;
                }
                let key = self
                    .portfolio_key(id, 0)
                    .filter(|key| key.state == model::State::Active)?;
                return self.request_key_portfolio(Command::Receivers {
                    id,
                    version: key.version,
                    after: None,
                });
            }
            Control::NextReceivers => {
                let model::Page::Receivers(page) = &p.page else {
                    return None;
                };
                return self.request_key_portfolio(Command::Receivers {
                    id: page.key,
                    version: page.version,
                    after: Some(page.devices.next?),
                });
            }
            Control::OpenReceiver(id) => {
                let model::Page::Receivers(page) = &p.page else {
                    return None;
                };
                page.devices
                    .items
                    .iter()
                    .flatten()
                    .find(|device| device.id == id)?;
                self.key_portfolio.view = View::Receiver(id);
            }
            Control::ShareKey => {
                let View::Receiver(id) = from else {
                    return None;
                };
                let model::Page::Receivers(page) = &p.page else {
                    return None;
                };
                let device = page
                    .devices
                    .items
                    .iter()
                    .flatten()
                    .find(|device| device.id == id && device.active && !device.current)?;
                self.portfolio_confirm(Command::ShareKey {
                    id: page.key,
                    version: page.version,
                    device: id,
                    device_epoch: device.epoch,
                    receiving_fingerprint: device.receiving_fingerprint?,
                });
            }
            Control::ImportKey => {
                let View::Key { id, version: 0 } = from else {
                    return None;
                };
                if !matches!(p.page, model::Page::Keys(_)) {
                    return None;
                }
                let key = self.portfolio_key(id, 0).filter(|key| {
                    key.state == model::State::Active
                        && key.local == model::LocalKeyState::Absent
                        && key.importable
                })?;
                self.portfolio_confirm(Command::ImportKey {
                    id,
                    version: key.version,
                });
            }
            Control::OpenVersion { id, version } => {
                if !matches!(p.page, model::Page::Versions(_)) {
                    return None;
                }
                self.portfolio_key(id, version)?;
                self.key_portfolio.view = View::Key { id, version };
            }
            Control::Recovery => return self.request_key_portfolio(Command::RecoveryStatus),
            Control::RecoveryHelp => {
                if !matches!(p.page, model::Page::Recovery(_)) {
                    return None;
                }
                self.key_portfolio.view = View::RecoveryHelp;
            }
            Control::RevokeRecovery => {
                let model::Page::Recovery(page) = &p.page else {
                    return None;
                };
                if !page.server_active {
                    return None;
                }
                self.portfolio_confirm(Command::RevokeRecovery {
                    epoch: page.server_epoch,
                    digest: page.server_digest,
                });
            }
            Control::ActivateRecovery => {
                let model::Page::Recovery(page) = &p.page else {
                    return None;
                };
                if !recovery_activatable(page) {
                    return None;
                }
                self.portfolio_confirm(Command::ActivateRecovery {
                    epoch: page.pending_epoch,
                    digest: page.pending_digest,
                });
            }
            Control::AbandonRecovery => {
                let model::Page::Recovery(page) = &p.page else {
                    return None;
                };
                let local = page.local.filter(|_| recovery_abandonable(page))?;
                self.portfolio_confirm(Command::AbandonRecovery {
                    digest: local.kit_digest,
                });
            }
            Control::AddDevice | Control::ReviewDevice => {
                if control == Control::AddDevice && !self.portfolio_can_begin()
                    || control == Control::ReviewDevice && !p.available
                {
                    return None;
                }
                self.key_portfolio.clear_draft();
                self.key_portfolio.view = View::Form(if control == Control::AddDevice {
                    Form::Begin
                } else {
                    Form::Review
                });
            }
            Control::Focus(index) => {
                let View::Form(form) = from else { return None };
                if index > 1 || index == 1 && form != Form::Begin {
                    return None;
                }
                self.key_portfolio.focus = Some(index);
                self.keyboard.focus_context(
                    crate::keyboard::Context {
                        kind: if form == Form::Review {
                            crate::keyboard::InputKind::Hex
                        } else {
                            crate::keyboard::InputKind::Text
                        },
                        sensitive: form == Form::Review,
                    },
                    now,
                    0,
                    self.reduced_motion,
                );
            }
            Control::SubmitEnrollment => {
                let command = self.portfolio_enrollment_command()?;
                self.key_portfolio.clear_draft();
                self.keyboard.hide(now, self.reduced_motion);
                return self.request_key_portfolio(command);
            }
            Control::PollEnrollment => {
                if !matches!(p.page, model::Page::Enrollment(_)) {
                    return None;
                }
                return self.request_key_portfolio(Command::PollEnrollment);
            }
            Control::ApproveEnrollment => {
                let model::Page::Enrollment(page) = &p.page else {
                    return None;
                };
                if page.state != model::EnrollmentState::Review {
                    return None;
                }
                self.portfolio_confirm(Command::ApproveEnrollment {
                    code: page.code,
                    device: page.device,
                });
            }
            Control::Retry => {
                if !p.pending_mutation {
                    return None;
                }
                self.key_portfolio.projection.error = None;
                self.portfolio_confirm(Command::RetryPending);
            }
            Control::Create(algorithm) => self.portfolio_confirm(Command::Create(algorithm)),
            Control::Rotate | Control::Revoke => {
                let View::Key { id, version: 0 } = from else {
                    return None;
                };
                // An old historical version is never a mutation head.
                if !matches!(p.page, model::Page::Keys(_)) {
                    return None;
                }
                let key = self
                    .portfolio_key(id, 0)
                    .filter(|k| k.state == model::State::Active)?;
                let version = key.version;
                self.portfolio_confirm(if control == Control::Rotate {
                    Command::Rotate { id, version }
                } else {
                    Command::Revoke { id, version }
                });
            }
            Control::Confirm => {
                if from != View::Confirm {
                    return None;
                }
                return self.request_key_portfolio(self.key_portfolio.confirmation?);
            }
            Control::Back => {
                self.portfolio_back(now);
                return None;
            }
            Control::Connect => {
                self.open_system_account(now);
                return None;
            }
        }
        self.animate_key_portfolio(from, now);
        if !matches!(control, Control::Focus(_)) {
            self.list_scroll.set_offset(0, self.list_max());
        }
        self.mark_dirty();
        None
    }
    fn portfolio_back(&mut self, now: u64) {
        let from = self.key_portfolio.view;
        self.key_portfolio.focus = None;
        self.keyboard.hide(now, self.reduced_motion);
        let (to, command) = match from {
            View::Confirm => (self.key_portfolio.confirmation_parent, None),
            View::Key { version, .. } if version != 0 => {
                let model::Page::Versions(page) = &self.key_portfolio.projection.page else {
                    return;
                };
                (View::Versions(page.key), None)
            }
            View::Key { .. } => (View::List, None),
            View::Device(_) => (View::Devices, None),
            View::Receiver(_) => (View::Receivers, None),
            View::Audit(_) => (View::History, None),
            View::RecoveryHelp => (View::Recovery, None),
            View::Enrollment | View::Form(Form::Begin)
                if !self.key_portfolio.projection.available =>
            {
                self.key_portfolio.projection.page = model::Page::Keys(model::KeyPage::default());
                (View::List, None)
            }
            View::Form(_)
                if matches!(self.key_portfolio.projection.page, model::Page::Devices(_)) =>
            {
                (View::Devices, None)
            }
            View::Enrollment | View::Form(_) => {
                (View::Loading, Some(model::Command::Devices { after: None }))
            }
            View::List | View::Loading => (View::List, None),
            _ => (View::Loading, Some(model::Command::Refresh)),
        };
        if matches!(from, View::Form(_)) {
            self.key_portfolio.clear_draft();
        }
        // Keep the authorized page visible until an asynchronous read replaces
        // it. A failed Back request must leave a usable retry path.
        self.key_portfolio.view = if command.is_some() { from } else { to };
        self.key_portfolio.scheduled = command;
        self.animate_key_portfolio(from, now);
        self.list_scroll.set_offset(0, self.list_max());
        self.mark_dirty();
    }
    pub(super) fn close_key_portfolio(&mut self, now: u64) -> bool {
        if self.in_key_portfolio()
            && !self.settings_blocked()
            && self.key_portfolio.view != View::List
        {
            if self.key_portfolio.scheduled.is_some() && self.key_portfolio.pending.is_none() {
                self.key_portfolio.clear();
                self.keyboard.blur();
                return false;
            }
            if self.key_portfolio.pending.is_some() {
                self.key_portfolio.clear();
                self.key_portfolio.scheduled = Some(model::Command::Refresh);
                self.keyboard.blur();
                self.mark_dirty();
            } else {
                self.portfolio_back(now);
            }
            true
        } else {
            false
        }
    }
    fn animate_key_portfolio(&mut self, from: View, now: u64) {
        let to = self.key_portfolio.view;
        if from == to {
            return;
        }
        if self.reduced_motion {
            self.key_portfolio.motion = None;
            return;
        }
        let spec = self.navigation_spec();
        if spec.animation == crate::navigation::Animation::None {
            self.key_portfolio.motion = None;
            return;
        }
        if self
            .key_portfolio
            .motion
            .as_mut()
            .filter(|m| m.active(now))
            .is_some_and(|m| m.retarget(to, now))
        {
            return;
        }
        self.key_portfolio.motion = Some(crate::navigation::ContentMotion::new(
            from,
            to,
            crate::navigation::Spec::new(spec.animation, spec.duration_ms().min(220)),
            now,
        ));
    }
    pub(crate) fn advance_key_portfolio(&mut self, now: u64) {
        if self.key_portfolio.reveal {
            self.key_portfolio.reveal = false;
            self.animate_key_portfolio(View::Loading, now);
        }
        if self.key_portfolio.motion.is_some_and(|m| !m.active(now)) {
            self.key_portfolio.motion = None;
            self.mark_dirty();
        }
    }
    pub(crate) fn key_portfolio_pose(&self, now: u64) -> (i32, i32) {
        self.key_portfolio
            .motion
            .filter(|m| m.active(now))
            .and_then(|m| {
                m.layers(now)
                    .into_iter()
                    .flatten()
                    .find(|layer| layer.route == self.key_portfolio.view)
            })
            .map_or((1024, 0), |layer| (layer.weight, layer.y))
    }
    /// Public interactive geometry only; no metadata enters diagnostic logs.
    pub fn key_portfolio_target(&self, control: Control, now: u64) -> Option<crate::Rect> {
        if !self.in_key_portfolio() || self.settings_blocked() {
            return None;
        }
        let area = self.settings_viewport(now);
        let (weight, shift) = self.key_portfolio_pose(now);
        if weight < 512 {
            return None;
        }
        let geometry = crate::layout::key_portfolio::Rows::new(
            area,
            area.y - self.list_scroll_offset() + shift,
            self.settings_screen(),
            self.key_portfolio_rows(),
        );
        (0..self.key_portfolio_rows()).find_map(|index| {
            if self.key_portfolio_row(index)?.control != Some(control) {
                return None;
            }
            let rect = geometry.row(index);
            (rect.y >= area.y && rect.y + rect.h <= area.y + area.h).then_some(rect)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portfolio_retains_metadata_and_four_public_poses_within_its_fixed_budget() {
        extern crate std;
        let bytes = core::mem::size_of::<super::Portfolio>();
        std::println!(
            "Key portfolio UI owner: {bytes} bytes; one exclusive eight-record page, two bounded input fields, four identity poses"
        );
        assert!(bytes <= 4 * 1024);
    }
    #[test]
    fn route_interruptions_keep_bounded_public_poses_and_no_animation_keeps_no_clock() {
        let mut ui = UiState::new();
        for (index, view) in [
            View::Devices,
            View::Device([1; 32]),
            View::Confirm,
            View::Devices,
        ]
        .into_iter()
        .enumerate()
        {
            let now = 1000 + index as u64 * 40;
            let previous = ui.key_portfolio.view;
            ui.key_portfolio.view = view;
            ui.animate_key_portfolio(previous, now);
            let layers = ui.key_portfolio.motion.unwrap().layers(now);
            assert!(layers.iter().flatten().count() <= 4);
            assert_eq!(
                layers
                    .iter()
                    .flatten()
                    .map(|layer| layer.weight)
                    .sum::<i32>(),
                1024
            );
        }
        ui.advance_key_portfolio(2000);
        assert!(ui.key_portfolio.motion.is_none());
        ui.activate(
            Action::NavigationAnimation(crate::navigation::Animation::None),
            2100,
        );
        ui.key_portfolio.view = View::List;
        ui.animate_key_portfolio(View::Devices, 2200);
        assert!(ui.key_portfolio.motion.is_none());
    }
    #[test]
    fn account_drafts_and_exact_confirmation_are_cleared_with_the_private_owner() {
        let mut owner = Portfolio::new();
        owner.input.insert('A');
        owner.address.insert('B');
        owner.confirmation = Some(model::Command::ApproveEnrollment {
            code: Text::literal("abcdef0123456789abcdef0123456789"),
            device: [9; 32],
        });
        owner.view = View::Form(Form::Begin);
        owner.clear();
        assert_eq!(owner.input.as_str(), "");
        assert_eq!(owner.address.as_str(), "");
        assert!(owner.confirmation.is_none());
        assert!(owner.focus.is_none());
        assert!(owner.view == View::List);
    }
    #[test]
    fn transfer_capacity_has_an_explicit_native_message_and_never_claims_success() {
        let mut ui = UiState::new();
        ui.key_portfolio.share_capacity = true;
        ui.key_portfolio.projection.error = Some(AppError::Capacity);
        let row = ui.key_portfolio_row(0).unwrap();
        assert_eq!(
            row.label.as_str(),
            "Capacité de transfert de cette clé atteinte"
        );
        assert_eq!(
            row.detail.as_str(),
            "Aucune autorisation n’a été ajoutée à ce profil."
        );
    }
    #[test]
    fn a_capacity_error_with_an_uncertain_journal_does_not_claim_no_authorization_was_added() {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        ui.navigate(
            Screen::Setting(crate::settings::SettingsPage::KeyPortfolio),
            10,
        );
        let Some(Effect::KeyPortfolio(initial)) = ui.take_key_portfolio_effect() else {
            panic!("initial request")
        };
        let mut p = model::Projection {
            available: true,
            ..model::Projection::default()
        };
        p.pending_mutation = true;
        p.error = Some(AppError::Capacity);
        let share = model::Request {
            command: model::Command::ShareKey {
                id: [1; 32],
                version: 1,
                device: [2; 32],
                device_epoch: 1,
                receiving_fingerprint: [3; 32],
            },
            ..initial
        };
        ui.key_portfolio.pending = Some(share);
        assert!(ui.apply_key_portfolio(share, p));
        assert!(!ui.key_portfolio.share_capacity);
        let row = ui.key_portfolio_row(0).unwrap();
        assert_eq!(row.control, Some(Control::Retry));
        assert_eq!(row.label.as_str(), "Résultat à réconcilier");
        assert!(!row.detail.as_str().contains("Aucune autorisation"));
    }
}
