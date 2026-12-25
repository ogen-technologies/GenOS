//! Secret-bearing handoffs stay on the supervisor owner. Only destination
//! metadata reaches the presentation actor; every authorization is single use.
use super::*;
use gen_app_contract::project_credentials::{Command, Decision};
use gen_runtime::project_credentials::Authorization;

const REVIEW_MS: u64 = 120_000;

pub(super) struct Credentials {
    current: Option<Authorization>,
    started: u64,
    deadline: Option<u64>,
    counter: u64,
}
impl Credentials {
    pub const fn new() -> Self {
        Self {
            current: None,
            started: 0,
            deadline: None,
            counter: 0,
        }
    }
    pub fn active(&self) -> bool {
        self.current.is_some()
    }
    pub fn clear(&mut self) {
        self.current = None;
        self.started = 0;
        self.deadline = None;
    }
    pub fn delay_us(&self) -> Option<u64> {
        self.deadline.map(|at| {
            at.saturating_sub(timer::milliseconds())
                .saturating_mul(1000)
        })
    }
}

impl Service {
    pub(super) fn next_project_credential_token(&self) -> Option<u64> {
        if self.project_credentials.active() {
            None
        } else {
            self.project_credentials.counter.checked_add(1)
        }
    }
    fn finish_project_credentials(&mut self) {
        if let Some(old) = self.project_credentials.current.take() {
            let revision = self.shell.applications().revision();
            self.projects
                .finish_credential_context(&old, &mut self.shell, timer::seconds());
            if self.shell.applications().revision() != revision {
                self.port.changed(&self.shell, false);
            }
            let request = old.request();
            self.port.send(Event::ProjectCredentialsFinished(
                request.token,
                request.scope.epoch,
            ));
        }
        self.project_credentials.deadline = None;
        self.project_credentials.started = 0;
    }
    pub(super) fn poll_project_credentials(&mut self) {
        let now = timer::milliseconds();
        if let Some(current) = &self.project_credentials.current {
            let valid = self.runtime.as_ref().is_some_and(|r| r.unlocked())
                && !self.shell.policy().locked()
                && operation_current()
                && current.request().scope.epoch == epoch()
                && self
                    .shell
                    .applications()
                    .validate_instance(current.request().scope.instance)
                    .is_ok_and(|record| record.id == current.request().scope.application)
                && now >= self.project_credentials.started
                && self.project_credentials.deadline.is_some_and(|at| now < at)
                && self.runtime.as_ref().is_some_and(|runtime| {
                    self.projects
                        .credential_current(current, runtime, &self.shell)
                });
            if !valid {
                self.finish_project_credentials();
            }
        }
        if self.project_credentials.active() || self.shell.policy().locked() || !operation_current()
        {
            return;
        }
        let Some(token) = self.next_project_credential_token() else {
            return;
        };
        let Some(runtime) = self.runtime.as_deref_mut().filter(|r| r.unlocked()) else {
            return;
        };
        let authorization = match self
            .projects
            .prepare_credential(runtime, &self.shell, token)
        {
            Ok(Some(value)) => value,
            Ok(None) => return,
            Err(_) => {
                self.port
                    .notify("Cette configuration n’est plus disponible.");
                return;
            }
        };
        self.begin_project_credentials(authorization);
    }
    pub(super) fn begin_project_credentials(&mut self, authorization: Authorization) {
        self.finish_project_credentials();
        // Retire tasks holding an already resolved credential. Their uncertain
        // external writes retain Indeterminate; no request is replayed.
        self.projects.suspend_credential_scope(&authorization);
        if let Some((token, review_epoch)) = self.projects.defer_review() {
            self.port
                .send(Event::ProjectReviewFinished(token, review_epoch));
        }
        self.assistant
            .suspend_for_protected_input(self.runtime.as_deref_mut());
        let request = authorization.request().clone();
        self.project_credentials.counter = request.token;
        let now = timer::milliseconds();
        self.project_credentials.started = now;
        self.project_credentials.deadline = now.checked_add(REVIEW_MS);
        self.project_credentials.current = Some(authorization);
        self.port.send(Event::ProjectCredentials(Box::new(request)));
    }
    pub(super) fn credential_presented(&mut self, token: u64, request_epoch: u64, shown: bool) {
        if !shown
            && self.project_credentials.current.as_ref().is_some_and(|a| {
                a.request().token == token && a.request().scope.epoch == request_epoch
            })
        {
            self.finish_project_credentials();
        }
    }
    pub(super) fn project_credential_command(
        &mut self,
        command: Command,
        secrets: Option<Box<gen_ui::ProjectCredentialSecrets>>,
    ) {
        let Some(current) = self.project_credentials.current.as_ref() else {
            return;
        };
        if current.request().token != command.token
            || current.request().scope.epoch != command.epoch
        {
            return;
        }
        // Consume before I/O, including CAS failure. Retrying a changed record
        // requires a new destination review and a fresh authorization.
        let Some(authorization) = self.project_credentials.current.take() else {
            return;
        };
        let now = timer::milliseconds();
        let deadline = self.project_credentials.deadline.take();
        let timely = now >= self.project_credentials.started && deadline.is_some_and(|at| now < at);
        self.project_credentials.started = 0;
        let result = (|| {
            if !timely
                || command.epoch != epoch()
                || !operation_current()
                || self.shell.policy().locked()
            {
                return Err(AppError::StaleInstance);
            }
            if command.decision == Decision::Cancel {
                return Ok(());
            }
            let runtime = self
                .runtime
                .as_deref_mut()
                .filter(|r| r.unlocked())
                .ok_or(AppError::Locked)?;
            let project = self.projects.credential_project(&authorization)?;
            match command.decision {
                Decision::Save => {
                    let input = secrets.as_deref().ok_or(AppError::Invalid)?;
                    runtime.save_project_credential(
                        self.shell.applications(),
                        &authorization,
                        project,
                        epoch(),
                        input.0.as_bytes(),
                        input.1.as_bytes(),
                    )
                }
                Decision::Delete => runtime.delete_project_credential(
                    self.shell.applications(),
                    &authorization,
                    project,
                    epoch(),
                ),
                Decision::Cancel => Ok(()),
            }
        })();
        drop(secrets);
        let revision = self.shell.applications().revision();
        self.projects
            .finish_credential_context(&authorization, &mut self.shell, timer::seconds());
        if self.shell.applications().revision() != revision {
            self.port.changed(&self.shell, false);
        }
        self.port.send(Event::ProjectCredentialsFinished(
            command.token,
            command.epoch,
        ));
        match result {
            Ok(()) if command.decision == Decision::Save => {
                self.port.notify("Identifiants enregistrés dans le coffre.")
            }
            Ok(()) if command.decision == Decision::Delete => {
                self.port.notify("Identifiants supprimés.")
            }
            Ok(()) => {}
            Err(AppError::Busy | AppError::StaleInstance) => self
                .port
                .notify("La configuration a changé. Ouvre-la de nouveau."),
            Err(AppError::Storage | AppError::Authentication) => self.port.notify(
                "Enregistrement non confirmé. Rouvre le coffre puis vérifie la configuration.",
            ),
            Err(_) => self.port.notify("Les identifiants n’ont pas été modifiés."),
        }
        self.settle_vault_loss();
    }
}
