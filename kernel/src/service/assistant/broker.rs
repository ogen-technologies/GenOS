//! One staged typed operation. submit/poll never perform I/O; the Background
//! owner executes the operation after its inference quantum has unwound.
use super::super::*;
use gen_assistant::{
    self as a,
    ports::*,
    tools::{self, Call, Permit, ToolRequest},
};
use gen_system::assistant::intent;
struct Job {
    id: ToolId,
    stamp: a::Stamp,
    call: Call,
    permit: Permit,
}
pub(super) struct Broker {
    next: u64,
    job: Option<Job>,
    receipt: Option<(ToolId, Box<ToolReceipt>)>,
    fatal: bool,
}
pub(super) struct Host<'a> {
    pub runtime: &'a mut Runtime,
    pub shell: &'a mut Shell,
    pub projects: &'a mut crate::projects::Projects,
    pub tasks: &'a mut Tasks,
    pub port: &'a mut Port,
    pub principal: gen_app_contract::AppInstanceId,
    pub request: intent::Request,
    pub source: intent::SourceContextScoped,
    pub scope: a::Scope,
}
impl Broker {
    pub fn new() -> Self {
        Self {
            next: 0,
            job: None,
            receipt: None,
            fatal: false,
        }
    }
    pub fn fatal(&self) -> bool {
        self.fatal
    }
    pub fn changed_scope(&self) -> Option<a::Scope> {
        self.receipt
            .as_ref()
            .and_then(|(_, receipt)| receipt.changed)
    }
    pub fn pending(&self) -> bool {
        self.job.is_some() || self.receipt.is_some()
    }
    pub fn execute(&mut self, mut host: Host<'_>) {
        let Some(job) = self.job.take() else {
            return;
        };
        let mut changed = None;
        let result = (|| -> Result<(a::Outcome, a::Words<384>), AppError> {
            let authority = host.runtime.authorize_assistant_tool(
                host.shell.applications(),
                job.call,
                job.permit,
                gen_runtime::assistant::ToolContext {
                    principal: host.principal,
                    source: host.source,
                    epoch: epoch(),
                    now_seconds: timer::seconds(),
                },
            )?;
            let mut authority = authority;
            let ticket = if authority.call().tool.kind().mutation() {
                Some(host.runtime.begin_assistant_mutation(
                    host.shell.applications(),
                    &mut authority,
                    epoch(),
                    timer::seconds(),
                )?)
            } else {
                None
            };
            let result = execute(authority, &mut host, &mut changed);
            if let Some(ticket) = ticket {
                use gen_runtime::assistant::MutationOutcome as M;
                let outcome = match &result {
                    Ok((a::Outcome::Committed, _)) => M::Committed,
                    Ok((a::Outcome::Indeterminate, _)) => M::Indeterminate,
                    Err(AppError::Denied | AppError::Locked | AppError::StaleInstance) => M::Denied,
                    Err(AppError::Storage | AppError::Authentication) => M::Indeterminate,
                    _ => M::Failed,
                };
                if host
                    .runtime
                    .finish_assistant_mutation(ticket, outcome)
                    .is_err()
                {
                    self.fatal = true;
                    return Ok((
                        a::Outcome::Indeterminate,
                        a::Words::new("Résultat incertain ; aucune répétition automatique.")
                            .expect("fixed receipt"),
                    ));
                }
            }
            result
        })();
        let (outcome, summary) = match result {
            Ok(value) => value,
            Err(error) => {
                self.fatal |= matches!(error, AppError::Storage | AppError::Authentication);
                (
                    a::Outcome::Failed(error_code(error)),
                    a::Words::new("Opération refusée ou indisponible. Aucun succès n'est présumé.")
                        .expect("fixed receipt"),
                )
            }
        };
        self.receipt = Some((
            job.id,
            Box::new(ToolReceipt {
                stamp: job.stamp,
                outcome,
                changed,
                summary,
            }),
        ));
    }
}
impl ToolBroker for Broker {
    fn submit(&mut self, request: ToolRequest<'_>, permit: Permit) -> a::Result<ToolId> {
        if self.pending() {
            return Err(a::Error::Busy);
        }
        if !permit.permits(&request) {
            return Err(a::Error::Denied);
        }
        self.next = self.next.checked_add(1).ok_or(a::Error::Capacity)?;
        let id = ToolId(self.next);
        self.job = Some(Job {
            id,
            stamp: request.stamp,
            call: request.call.clone(),
            permit,
        });
        Ok(id)
    }
    fn poll(&mut self, id: ToolId) -> a::Result<ToolPoll> {
        if self
            .receipt
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            return Ok(ToolPoll::Complete(
                self.receipt.take().ok_or(a::Error::Stale)?.1,
            ));
        }
        if self.job.as_ref().is_some_and(|job| job.id == id) {
            Ok(ToolPoll::Pending)
        } else {
            Err(a::Error::Stale)
        }
    }
    fn cancel(&mut self, id: ToolId) -> a::Result<Cancellation> {
        // execute owns no asynchronous mutation. Cancellation can remove only a
        // staged operation or a completed receipt, never an in-flight Rust stack.
        if self.job.as_ref().is_some_and(|job| job.id == id) {
            self.job = None;
            return Ok(Cancellation::Complete);
        }
        if self
            .receipt
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            let receipt = self.receipt.take().ok_or(a::Error::Stale)?.1;
            return Ok(
                if matches!(
                    receipt.outcome,
                    a::Outcome::Indeterminate | a::Outcome::Committed
                ) {
                    Cancellation::Indeterminate
                } else {
                    Cancellation::Complete
                },
            );
        }
        Ok(Cancellation::Complete)
    }
    fn poll_cancel(&mut self, id: ToolId) -> a::Result<Cancellation> {
        self.cancel(id)
    }
    fn next_deadline_ms(&self) -> Option<u64> {
        self.pending().then(timer::milliseconds)
    }
}
fn words(args: core::fmt::Arguments<'_>) -> Result<a::Words<384>, AppError> {
    // Bounded metadata only, once per operation outside rendering. A formatter
    // overflow refuses the read instead of exporting an incomplete private view.
    struct Text {
        bytes: [u8; 384],
        len: usize,
    }
    impl core::fmt::Write for Text {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let end = self
                .len
                .checked_add(s.len())
                .filter(|end| *end <= 384)
                .ok_or(core::fmt::Error)?;
            self.bytes[self.len..end].copy_from_slice(s.as_bytes());
            self.len = end;
            Ok(())
        }
    }
    impl Drop for Text {
        fn drop(&mut self) {
            self.bytes.zeroize();
        }
    }
    let mut text = Text {
        bytes: [0; 384],
        len: 0,
    };
    text.write_fmt(args).map_err(|_| AppError::Capacity)?;
    a::Words::new(core::str::from_utf8(&text.bytes[..text.len]).map_err(|_| AppError::Invalid)?)
        .map_err(|_| AppError::Capacity)
}
fn selected(
    projects: &crate::projects::Projects,
    reference: gen_app_contract::authoring::ports::ProjectRevision,
) -> Result<&gen_studio::Project, AppError> {
    let (_, project) = projects.assistant_project().ok_or(AppError::NotFound)?;
    if project.id != reference.project || project.revision != reference.revision {
        return Err(AppError::StaleInstance);
    }
    Ok(project)
}
fn execute(
    authority: gen_runtime::assistant::ToolAuthority,
    host: &mut Host<'_>,
    changed: &mut Option<a::Scope>,
) -> Result<(a::Outcome, a::Words<384>), AppError> {
    host.runtime.validate_assistant_tool(
        host.shell.applications(),
        &authority,
        epoch(),
        timer::seconds(),
    )?;
    use tools::{Control, Tool, Topic};
    match &authority.call().tool {
        Tool::OsInspect(topic) => {
            let summary = match topic {
                Topic::Capabilities => words(format_args!(
                    "OGEN local ; outil typé ; aucun réseau, micro, coffre, notification ou application privée n'est lu implicitement."
                ))?,
                Topic::Controls => words(format_args!(
                    "Économie={}; WiFi autorisé={}; Bluetooth autorisé={}; réseau mobile autorisé={}",
                    host.runtime.system_settings().energy_saver,
                    !host.shell.policy().killed(Resource::Wifi),
                    !host.shell.policy().killed(Resource::Bluetooth),
                    !host.shell.policy().killed(Resource::Cellular)
                ))?,
                Topic::Applications => words(format_args!(
                    "Applications système publiques : Paramètres, Communication, Studio. Le catalogue privé installé exige une sélection explicite supplémentaire."
                ))?,
                Topic::CurrentView => words(format_args!(
                    "Source utilisateur explicitement sélectionnée : {:?}",
                    host.source.source
                ))?,
            };
            Ok((a::Outcome::Read, summary))
        }
        Tool::OsNavigate(screen) => {
            let destination = match screen {
                tools::Screen::Home => intent::Destination::Home,
                tools::Screen::Applications => intent::Destination::Applications,
                tools::Screen::Supervision => intent::Destination::Supervision,
                tools::Screen::Settings => intent::Destination::Settings,
                tools::Screen::Communication => intent::Destination::Communication,
            };
            host.port
                .send(Event::AssistantNavigate(host.request, destination));
            Ok((
                a::Outcome::Navigated,
                words(format_args!("Navigation demandée : {destination:?}"))?,
            ))
        }
        Tool::OsControl { control, enabled } => {
            match control {
                Control::EnergySaver => {
                    if *enabled && scheduler::energy_admission().is_err() {
                        return Err(AppError::Unsupported);
                    }
                    let mut settings = host.runtime.system_settings();
                    settings.energy_saver = *enabled;
                    host.runtime.save_system_settings(settings)?;
                    scheduler::set_energy_saver(*enabled);
                    host.port.system_projection(host.runtime.projection());
                }
                Control::Wifi | Control::Bluetooth => return Err(AppError::Unsupported),
                // An atomic multi-radio change requires the radio coordinator's
                // own transaction. Never claim a partial sequence as mode avion.
                Control::Airplane => return Err(AppError::Unsupported),
            }
            Ok((
                a::Outcome::Committed,
                words(format_args!("Contrôle OS {control:?} appliqué : {enabled}"))?,
            ))
        }
        Tool::OsAction(_) => {
            let execution = host.runtime.execute_reviewed_assistant_action(
                host.shell.trusted_applications_mut(),
                authority,
                epoch(),
                timer::seconds(),
            )?;
            let mut completion = host.tasks.run_action(host.shell, host.runtime, execution);
            let result = if completion.result.is_ok() {
                Ok((
                    a::Outcome::Committed,
                    words(format_args!(
                        "Action confirmée exécutée. Le résultat privé n'est pas exporté implicitement."
                    ))?,
                ))
            } else {
                Ok((
                    a::Outcome::Indeterminate,
                    words(format_args!(
                        "Exécution interrompue ; son éventuel effet doit être vérifié avant toute nouvelle demande."
                    ))?,
                ))
            };
            completion.clear();
            result
        }
        Tool::StudioInspect(reference) => {
            let project = selected(host.projects, *reference)?;
            Ok((
                a::Outcome::Read,
                words(format_args!(
                    "Projet {} révision{} : pages={} éléments={} providers={} connexions={} requêtes={} mémoires={} contrôleurs={}",
                    project.name.as_str(),
                    project.revision,
                    project.pages.len(),
                    project.nodes.len(),
                    project.providers.len(),
                    project.connections.len(),
                    project.requests.len(),
                    project.memories.len(),
                    project.controllers.len()
                ))?,
            ))
        }
        Tool::StudioValidate(reference) => {
            let project = selected(host.projects, *reference)?;
            gen_studio::validate::project(project).map_err(|_| AppError::Invalid)?;
            Ok((
                a::Outcome::Read,
                words(format_args!(
                    "Document validé ; cette validation ne crée aucune autorisation réseau."
                ))?,
            ))
        }
        Tool::StudioNavigate { project, page } => {
            if let Some(publication) = host.projects.assistant_navigate(
                *project,
                *page,
                host.runtime,
                host.shell,
                timer::milliseconds(),
            )? {
                host.port.application_request = publication.request;
                host.port.show_application_shared(
                    publication.application,
                    publication.scene,
                    publication.assets,
                );
            }
            Ok((
                a::Outcome::Navigated,
                words(format_args!(
                    "Page {} sélectionnée dans le projet courant.",
                    page.0
                ))?,
            ))
        }
        Tool::StudioPatch { project, commands } => {
            let context_revision = host
                .scope
                .context_revision
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            let (publication, revision) = host.projects.apply_studio_commands(
                project.project,
                project.revision,
                commands,
                host.runtime,
                host.shell,
                timer::milliseconds(),
            )?;
            if let Some(publication) = publication {
                host.port.application_request = publication.request;
                host.port.show_application_shared(
                    publication.application,
                    publication.scene,
                    publication.assets,
                );
            }
            *changed = Some(a::Scope {
                context_revision,
                project: Some(revision),
                ..host.scope
            });
            Ok((
                a::Outcome::Committed,
                words(format_args!(
                    "Document enregistré atomiquement à la révision {} ; ancien plan abandonné.",
                    revision.revision
                ))?,
            ))
        }
        Tool::StudioAuthoring(request) => {
            use gen_app_contract::authoring::ports::ResultEvent;
            let (publication, result) = host.projects.assistant_authoring(
                *request,
                host.runtime,
                host.shell,
                timer::milliseconds(),
            )?;
            if let Some(publication) = publication {
                host.port.application_request = publication.request;
                host.port.show_application_shared(
                    publication.application,
                    publication.scene,
                    publication.assets,
                );
            }
            let summary = match result {
                ResultEvent::Validated(project) if project == request.project => {
                    words(format_args!(
                        "Source compilée et validée ; aucune installation ni permission ajoutée."
                    ))?
                }
                ResultEvent::Built {
                    project,
                    architecture,
                    artifact,
                    ..
                } if project == request.project => {
                    let mut id = [0; 64];
                    let hex = b"0123456789abcdef";
                    for (pair, byte) in id.chunks_exact_mut(2).zip(artifact) {
                        pair[0] = hex[usize::from(byte >> 4)];
                        pair[1] = hex[usize::from(byte & 15)];
                    }
                    words(format_args!(
                        "Paquet construit pour {architecture:?} ; artifact={} ; aucune installation confirmée.",
                        core::str::from_utf8(&id).map_err(|_| AppError::Invalid)?
                    ))?
                }
                ResultEvent::Reviewed { project, .. } if project == request.project => {
                    words(format_args!(
                        "Fiche locale du paquet prête. L'installation exige encore sa confirmation native distincte ; rien n'est publié au Store."
                    ))?
                }
                ResultEvent::Failed { error, .. } => return Err(error),
                ResultEvent::Validated(_)
                | ResultEvent::Built { .. }
                | ResultEvent::Reviewed { .. }
                | ResultEvent::Publication(_) => return Err(AppError::StaleInstance),
            };
            Ok((a::Outcome::Committed, summary))
        }
    }
}
pub(super) fn error_code(error: AppError) -> a::Error {
    match error {
        AppError::Capacity => a::Error::Capacity,
        AppError::Busy => a::Error::Busy,
        AppError::Unsupported | AppError::NotFound => a::Error::Unavailable,
        AppError::StaleInstance => a::Error::Stale,
        AppError::Invalid => a::Error::Invalid,
        AppError::Storage | AppError::Authentication => a::Error::Indeterminate,
        _ => a::Error::Denied,
    }
}
