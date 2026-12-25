//! Explicit Settings commands. Public package metadata is separate from the
//! protected, single-use credential authorization and from data-erasure consent.
use super::*;
use gen_app_contract::{PROJECT_ABI_VERSION, project_connections as model};

impl Service {
    pub(super) fn request_project_connections(&mut self, request: model::Request) {
        let registry_before = self.shell.applications().revision();
        let result = (|| {
            request.validate()?;
            if !operation_current() || self.shell.policy().locked() {
                return Err(AppError::Locked);
            }
            let token = if matches!(request.command, model::Command::Configure { .. }) {
                if self.project_credentials.active() {
                    return Err(AppError::Busy);
                }
                self.next_project_credential_token()
                    .ok_or(AppError::Capacity)?
            } else {
                0
            };
            let runtime = self
                .runtime
                .as_deref_mut()
                .filter(|r| r.unlocked())
                .ok_or(AppError::Locked)?;
            match request.command {
                model::Command::List { .. } => self
                    .projects
                    .list_connections(request, runtime, &self.shell)
                    .map(Some),
                model::Command::Configure { .. } => {
                    let authorization = self.projects.prepare_installed_credential(
                        request,
                        runtime,
                        &mut self.shell,
                        token,
                        timer::seconds(),
                    )?;
                    self.begin_project_credentials(authorization);
                    Ok(None)
                }
            }
        })();
        match result {
            Ok(Some(projection)) => self
                .port
                .send(Event::ProjectConnections(Box::new(projection))),
            Ok(None) => {}
            Err(error) => self.port.send(Event::ProjectConnections(Box::new(
                model::Projection::failure(request, error),
            ))),
        }
        if self.shell.applications().revision() != registry_before {
            self.port.changed(&self.shell, false);
        }
        self.settle_vault_loss();
    }
    pub(super) fn uninstall_project(
        &mut self,
        id: AppId,
        artifact: [u8; 32],
        registry_revision: u64,
        erase_data: bool,
    ) {
        let result = (|| {
            if !operation_current() || self.shell.policy().locked() {
                return Err(AppError::Locked);
            }
            if self.shell.applications().revision() != registry_revision {
                return Err(AppError::StaleInstance);
            }
            let record = self
                .shell
                .applications()
                .get(id)
                .ok_or(AppError::NotFound)?;
            if record.builtin
                || record.manifest.abi != PROJECT_ABI_VERSION
                || artifact == [0; 32]
                || record.artifact != artifact
            {
                return Err(AppError::StaleInstance);
            }
            let runtime = self
                .runtime
                .as_deref_mut()
                .filter(|r| r.unlocked())
                .ok_or(AppError::Locked)?;
            // Only the explicitly reviewed target may flush accepted memory
            // under the removal retirement. No VM/network step is performed.
            if !erase_data {
                self.projects
                    .flush_for_remove(runtime, &self.shell, id, artifact)?;
            }
            self.projects.close(id);
            // The UI's restrictive snapshot has already retired its windows.
            // Registry publication and the success message wait for the commit.
            runtime.uninstall_project(
                self.shell.trusted_applications_mut(),
                id,
                erase_data,
                timer::seconds(),
            )
        })();
        match result {
            Ok(()) => {
                self.shell.clear_publications(id);
                self.port.changed(&self.shell, false);
                self.port.notify(if erase_data {
                    "Application et données locales effacées."
                } else {
                    "Application retirée. Ses données sont conservées."
                });
            }
            Err(AppError::Storage | AppError::Authentication) => self
                .port
                .notify("Retrait non confirmé. Rouvre le coffre et vérifie son état."),
            Err(_) => self
                .port
                .notify("Retrait non confirmé. Actualise la fiche avant de réessayer."),
        }
        self.settle_vault_loss();
    }
}
