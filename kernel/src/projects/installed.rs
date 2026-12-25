//! Settings owns public installed-package selection. The retained Program is
//! verified by Runtime, never decoded from UI metadata; no foreground is faked.
use super::*;
use gen_app_contract::{project_connections as model, project_credentials as credential};
use gen_apps::Lifecycle;
use gen_runtime::project_credentials::Authorization;
use gen_studio::{Authentication, Program, Transport};
use gen_system::account::DataScope;

pub(super) struct Context {
    pub(super) request: model::Request,
    instance: AppInstanceId,
    data_scope: DataScope,
    policy_revision: u64,
    owned_background: bool,
    program: Box<Program>,
}
fn protocol(value: Transport) -> project_review::Transport {
    use project_review::Transport as T;
    match value {
        Transport::Http => T::Http,
        Transport::WebSocket => T::WebSocket,
        Transport::Mqtt311 => T::Mqtt311,
        Transport::Mqtt5 => T::Mqtt5,
        Transport::Tcp => T::Tcp,
        Transport::ModbusTcp => T::ModbusTcp,
    }
}
impl Projects {
    fn connection_claim(&mut self, request: model::Request) -> Result<(), AppError> {
        request.validate()?;
        if request.id <= self.connection_request_id {
            return Err(AppError::StaleInstance);
        }
        self.connection_request_id = request.id;
        Ok(())
    }
    fn installed_source(
        request: model::Request,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
    ) -> Result<(Program, u64, DataScope), AppError> {
        if !service::operation_current() || !runtime.unlocked() || shell.policy().locked() {
            return Err(AppError::Locked);
        }
        let epoch = service::epoch();
        if request.epoch != 0 && request.epoch != epoch {
            return Err(AppError::StaleInstance);
        }
        let data_scope = runtime.data_scope().ok_or(AppError::Locked)?;
        let record = shell
            .applications()
            .get(request.application)
            .ok_or(AppError::NotFound)?;
        if record.builtin
            || record.manifest.abi != PROJECT_ABI_VERSION
            || record.artifact != request.artifact
        {
            return Err(AppError::StaleInstance);
        }
        let version = record.manifest.version;
        let program = runtime.load_project_program(shell.applications(), request.application)?;
        if !service::operation_current()
            || service::epoch() != epoch
            || runtime.data_scope() != Some(data_scope)
        {
            return Err(AppError::StaleInstance);
        }
        Ok((program, version, data_scope))
    }
    pub fn list_connections(
        &mut self,
        request: model::Request,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
    ) -> Result<model::Projection, AppError> {
        let model::Command::List { page } = request.command else {
            return Err(AppError::Invalid);
        };
        self.connection_claim(request)?;
        let (program, version, _) = Self::installed_source(request, runtime, shell)?;
        let connections = &program.project().connections;
        let page_count = u8::try_from(connections.len().div_ceil(model::PAGE).max(1))
            .map_err(|_| AppError::Capacity)?;
        if page >= page_count {
            return Err(AppError::NotFound);
        }
        let mut projection = model::Projection {
            request,
            service_epoch: service::epoch(),
            version,
            page_count,
            items: [None; model::PAGE],
            error: None,
        };
        for (slot, c) in projection
            .items
            .iter_mut()
            .zip(connections.iter().skip(usize::from(page) * model::PAGE))
        {
            let credential = if c.tls && !c.allow_cleartext {
                match c.authentication {
                    Authentication::Bearer(_)
                        if matches!(c.transport, Transport::Http | Transport::WebSocket) =>
                    {
                        Some(credential::Kind::Bearer)
                    }
                    Authentication::Basic(_)
                        if matches!(
                            c.transport,
                            Transport::Http
                                | Transport::WebSocket
                                | Transport::Mqtt311
                                | Transport::Mqtt5
                        ) =>
                    {
                        Some(credential::Kind::Basic)
                    }
                    _ => None,
                }
            } else {
                None
            };
            *slot = Some(model::Entry {
                connection: c.id.0,
                name: c.name,
                host: c.host,
                port: c.port,
                transport: protocol(c.transport),
                tls: c.tls,
                requires_credential: c.authentication != Authentication::None,
                credential,
            });
        }
        projection.validate()?;
        Ok(projection)
    }
    pub fn prepare_installed_credential(
        &mut self,
        request: model::Request,
        runtime: &mut Runtime,
        shell: &mut gen_shell::Shell,
        token: u64,
        now: u64,
    ) -> Result<Authorization, AppError> {
        let model::Command::Configure { connection } = request.command else {
            return Err(AppError::Invalid);
        };
        if request.epoch == 0 || self.installed_credential.is_some() {
            return Err(AppError::Busy);
        }
        self.connection_claim(request)?;
        let (program, _, data_scope) = Self::installed_source(request, runtime, shell)?;
        let owned_background = shell
            .applications()
            .get(request.application)
            .is_some_and(|r| matches!(r.lifecycle, Lifecycle::Stopped | Lifecycle::Faulted));
        let instance = shell
            .trusted_applications_mut()
            .prepare_action(request.application)?;
        let authorization = runtime.prepare_project_credential(
            shell.applications(),
            instance,
            program.project(),
            gen_studio::Id(connection),
            request.epoch,
            token,
        );
        let authorization = match authorization {
            Ok(value) => value,
            Err(error) => {
                if owned_background {
                    let _ = shell
                        .trusted_applications_mut()
                        .finish_action(instance, now);
                }
                return Err(error);
            }
        };
        self.installed_credential = Some(Context {
            request,
            instance,
            data_scope,
            policy_revision: shell.policy().privacy_revision(),
            owned_background,
            program: Box::new(program),
        });
        Ok(authorization)
    }
    pub(super) fn installed_credential_project(
        &self,
        authorization: &Authorization,
    ) -> Result<&gen_studio::Project, AppError> {
        let current = self
            .installed_credential
            .as_ref()
            .ok_or(AppError::StaleInstance)?;
        let scope = authorization.request().scope;
        let source = current.program.project();
        if current.request.application != scope.application
            || current.request.epoch != scope.epoch
            || current.instance != scope.instance
            || scope.epoch != service::epoch()
            || !service::operation_current()
            || source.id != scope.project
            || source.revision != scope.revision
        {
            return Err(AppError::StaleInstance);
        }
        Ok(source)
    }
    pub fn credential_current(
        &self,
        authorization: &Authorization,
        runtime: &Runtime,
        shell: &gen_shell::Shell,
    ) -> bool {
        if !runtime.unlocked()
            || shell.policy().locked()
            || self.credential_project(authorization).is_err()
        {
            return false;
        }
        if authorization.request().scope.application == AppId::Studio {
            return true;
        }
        let Some(context) = self.installed_credential.as_ref() else {
            return false;
        };
        runtime.data_scope() == Some(context.data_scope)
            && shell.policy().privacy_revision() == context.policy_revision
            && shell
                .applications()
                .validate_instance(context.instance)
                .is_ok_and(|r| {
                    r.id == context.request.application
                        && r.artifact == context.request.artifact
                        && r.manifest.abi == PROJECT_ABI_VERSION
                })
    }
    pub fn finish_credential_context(
        &mut self,
        authorization: &Authorization,
        shell: &mut gen_shell::Shell,
        now: u64,
    ) {
        if self.installed_credential.as_ref().is_none_or(|c| {
            c.instance != authorization.request().scope.instance
                || c.request.application != authorization.request().scope.application
                || c.request.epoch != authorization.request().scope.epoch
        }) {
            return;
        }
        let Some(context) = self.installed_credential.take() else {
            return;
        };
        if context.owned_background
            && shell
                .applications()
                .validate_instance(context.instance)
                .is_ok_and(|r| {
                    r.id == context.request.application
                        && r.artifact == context.request.artifact
                        && r.lifecycle == Lifecycle::Background
                })
        {
            let _ = shell
                .trusted_applications_mut()
                .finish_action(context.instance, now);
        }
    }
    /// Revoke streams and pending effects before replacing resolved secrets.
    /// Values remain owned locally; only a new user event may rebind execution.
    pub fn suspend_credential_scope(&mut self, authorization: &Authorization) {
        let scope = authorization.request().scope;
        if let Some(owner) = self.sessions.iter_mut().find(|s| {
            s.scope.application == scope.application && s.scope.instance == scope.instance
        }) {
            owner.effects.suspend(&mut owner.session, &mut self.io);
            self.uncertain_mutation |= owner.collect_accepted(timer::milliseconds());
            self.io.retire_scope(owner.scope);
            owner.rebind_required = true;
            owner.save_at = None;
        }
    }
}
