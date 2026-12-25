//! One retained metadata page for installed-project connection settings. Views
//! never read packages, resolve slots, create instances or handle secrets.
use super::*;
use alloc::boxed::Box;
use gen_app_contract::{AppError, project_connections as model, project_credentials::Scope};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Open(AppId),
    Refresh,
    Previous,
    Next,
    Configure(u32),
}
pub(crate) struct State {
    pub projection: model::Projection,
    pub pending: Option<model::Request>,
    pub error: Option<AppError>,
    pub active_prompt: Option<Scope>,
    local_epoch: u64,
}
impl State {
    fn scrub(&mut self) {
        for item in self.projection.items.iter_mut().flatten() {
            item.name.clear();
            item.host.clear();
        }
        self.projection.items.fill(None);
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.scrub();
        self.pending = None;
        self.active_prompt = None;
    }
}

impl UiState {
    pub(crate) fn project_connection_control(
        &mut self,
        control: Control,
        now: u64,
    ) -> Option<Effect> {
        if self.session_covered() || !self.secure_storage {
            return None;
        }
        if let Control::Open(id) = control {
            let item = self.catalog_item(id).filter(|i| i.project)?;
            let artifact = item.route_owner.artifact;
            self.inspect_app(id, now);
            let source = self.route();
            self.privacy.page = PrivacyPage::Connections(id);
            self.privacy.detail = scroll::Scroll::new();
            let id_request = self.privacy.connection_counter.checked_add(1)?;
            self.privacy.connection_counter = id_request;
            let request = model::Request {
                id: id_request,
                epoch: 0,
                application: id,
                artifact,
                command: model::Command::List { page: 0 },
            };
            request.validate().ok()?;
            self.privacy.project_connections = Some(Box::new(State {
                projection: model::Projection::failure(request, AppError::Busy),
                pending: Some(request),
                error: None,
                active_prompt: None,
                local_epoch: self.connectivity_epoch(),
            }));
            self.changed(now, false);
            self.start_route_transition(
                source,
                crate::navigation::Direction::Forward,
                self.navigation_spec(),
                now,
            );
            return Some(Effect::ProjectConnections(request));
        }
        let PrivacyPage::Connections(app) = self.privacy.page else {
            return None;
        };
        let state = self.privacy.project_connections.as_ref()?;
        if state.pending.is_some()
            || state.active_prompt.is_some()
            || state.local_epoch != self.connectivity_epoch()
            || state.projection.request.application != app
            || self.catalog_item(app).is_none_or(|i| {
                !i.project || i.route_owner.artifact != state.projection.request.artifact
            })
        {
            return None;
        }
        let page = match state.projection.request.command {
            model::Command::List { page } => page,
            _ => 0,
        };
        let command = match control {
            Control::Refresh => model::Command::List { page: 0 },
            Control::Previous if state.error.is_none() && page > 0 => {
                model::Command::List { page: page - 1 }
            }
            Control::Next if state.error.is_none() && page + 1 < state.projection.page_count => {
                model::Command::List { page: page + 1 }
            }
            Control::Configure(connection)
                if state.error.is_none()
                    && state
                        .projection
                        .items
                        .iter()
                        .flatten()
                        .any(|i| i.connection == connection && i.credential.is_some()) =>
            {
                model::Command::Configure { connection }
            }
            _ => return None,
        };
        let id = self.privacy.connection_counter.checked_add(1)?;
        let request = model::Request {
            id,
            // A refresh re-discovers the supervisor epoch through the public
            // first page. Configuration and pagination remain bound to the
            // exact epoch returned by their verified metadata projection.
            epoch: if control == Control::Refresh {
                0
            } else {
                state.projection.service_epoch
            },
            application: app,
            artifact: state.projection.request.artifact,
            command,
        };
        request.validate().ok()?;
        self.privacy.connection_counter = id;
        let state = self.privacy.project_connections.as_mut()?;
        state.pending = Some(request);
        state.error = None;
        self.system_changed();
        Some(Effect::ProjectConnections(request))
    }
    pub fn apply_project_connections(&mut self, value: model::Projection) -> bool {
        if self.session_covered() || value.validate().is_err() {
            return false;
        }
        let Some(state) = self.privacy.project_connections.as_ref() else {
            return false;
        };
        if state.pending != Some(value.request)
            || state.local_epoch != self.connectivity_epoch()
            || self.privacy.page != PrivacyPage::Connections(value.request.application)
            || self
                .catalog_item(value.request.application)
                .is_none_or(|i| {
                    !i.project
                        || i.route_owner.artifact != value.request.artifact
                        || value.error.is_none() && i.version != value.version
                })
        {
            return false;
        }
        let state = self.privacy.project_connections.as_mut().unwrap();
        state.pending = None;
        state.error = value.error;
        if value.error.is_none() {
            let changed_page = state.projection.request.command != value.request.command;
            state.scrub();
            state.projection = value;
            if changed_page {
                self.privacy.detail = scroll::Scroll::new();
            }
        }
        self.system_changed();
        true
    }
    pub fn project_connections(&self) -> Option<&model::Projection> {
        self.privacy
            .project_connections
            .as_ref()
            .map(|s| &s.projection)
    }
    pub(crate) fn project_connections_busy(&self) -> bool {
        self.privacy
            .project_connections
            .as_ref()
            .is_some_and(|s| s.pending.is_some())
    }
    pub(crate) fn project_connections_error(&self) -> Option<AppError> {
        self.privacy
            .project_connections
            .as_ref()
            .and_then(|s| s.error)
    }
    pub(crate) fn prune_project_connections(&mut self) {
        let invalid = self.privacy.project_connections.as_ref().is_some_and(|s| {
            s.local_epoch != self.connectivity_epoch()
                || self
                    .catalog_item(s.projection.request.application)
                    .is_none_or(|i| {
                        !i.project || i.route_owner.artifact != s.projection.request.artifact
                    })
        });
        if invalid {
            self.privacy.project_connections = None;
            if let PrivacyPage::Connections(id) = self.privacy.page {
                self.privacy.page = PrivacyPage::Application(id);
            }
        }
    }
    pub(crate) fn project_connection_prompt_expected(&self, scope: &Scope) -> bool {
        let Some(state) = self.privacy.project_connections.as_ref() else {
            return false;
        };
        if self.session_covered()
            || self.privacy.page != PrivacyPage::Connections(scope.application)
            || state.local_epoch != self.connectivity_epoch()
            || self.catalog_item(scope.application).is_none_or(|i| {
                !i.project || i.route_owner.artifact != state.projection.request.artifact
            })
        {
            return false;
        }
        state.active_prompt == Some(*scope)
            || state.pending.is_some_and(|p| {
                p.application == scope.application
                    && p.epoch == scope.epoch
                    && p.command
                        == model::Command::Configure {
                            connection: scope.connection,
                        }
            })
    }
    pub(crate) fn project_connection_prompt_opened(&mut self, scope: &Scope) {
        if self.project_connection_prompt_expected(scope)
            && let Some(state) = &mut self.privacy.project_connections
        {
            state.pending = None;
            state.active_prompt = Some(*scope);
            self.system_changed();
        }
    }
    pub(crate) fn project_connection_prompt_closed(&mut self, scope: &Scope) {
        if let Some(state) = &mut self.privacy.project_connections
            && state.active_prompt == Some(*scope)
        {
            state.active_prompt = None;
            self.system_changed();
        }
    }
    pub(crate) fn project_uninstall(&mut self, id: AppId, erase_data: bool) -> Option<Effect> {
        if self.modal != Some(Modal::ConfirmUninstall(id)) || !self.secure_storage {
            return None;
        }
        let item = self.catalog_item(id).filter(|i| i.project && i.removable)?;
        Some(Effect::UninstallProject {
            id,
            artifact: item.route_owner.artifact,
            registry_revision: self.catalog_revision,
            erase_data,
        })
    }
}
