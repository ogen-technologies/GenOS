//! Studio's Background owner. Views emit typed intents; this owner alone saves,
//! signs, reviews and installs. It never treats a preview or a build as consent.
use super::{effects::Effects, io::Io};
use crate::{platform, service};
use alloc::{boxed::Box, format, sync::Arc, vec::Vec};
use gen_app_contract::{
    AppError, AppId, AppInstanceId, Resource, Text,
    scene::{
        AppEvent, AppScene, ViewportMetrics,
        segmented::{ScenePool, SceneSet},
    },
};
use gen_project_connectors::admitted::{Completion, Scope};
use gen_project_runtime::{Cancellation, Failure as IoFailure, Host, Ticket as IoTicket};
use gen_runtime::{InstallReview, Publisher};
use gen_shell::Shell;
use gen_studio::{Command, Project, Workspace};
use gen_studio_app::{
    Artifact, Editor, Effect, Failure, Hand, Operation, Outcome, ReviewInfo, Ticket,
    browser::{self, Browser, ProjectItem},
};
use gen_system::account::DataScope;
use zeroize::Zeroizing;

type Runtime = gen_runtime::Runtime<platform::Block>;
/// The single Background owner lends these services for one admitted edit.
pub(super) struct EditContext<'a> {
    pub runtime: &'a mut Runtime,
    pub shell: &'a mut Shell,
    pub io: &'a mut Io,
    pub now: u64,
}
/// Public metadata for the separate protected OS credential prompt. The prompt
/// must resolve its own authorization again; this is never a secret or grant.
pub(super) struct CredentialRequest {
    pub instance: AppInstanceId,
    pub epoch: u64,
    pub scope: DataScope,
    pub project: gen_app_contract::authoring::ports::ProjectRevision,
    pub connection: gen_studio::Id,
    pub slot: u16,
    pub kind: gen_studio_app::CredentialKind,
}
const AUTOSAVE_MS: u64 = 750;
const REVIEW_MS: u64 = 120_000;
const RUNNER: &[u8] = include_bytes!(env!("GEN_OS_PROJECT_ELF"));
#[cfg(feature = "el0-selftest")]
#[path = "studio_tests.rs"]
mod tests;
#[cfg(feature = "el0-selftest")]
pub(crate) use tests::run as selftest;

struct Built {
    artifact: Artifact,
    bytes: Zeroizing<Vec<u8>>,
}
struct Reviewed {
    token: Zeroizing<[u8; 32]>,
    artifact: Artifact,
    review: Box<InstallReview>,
    expires: u64,
}
#[derive(Clone, Copy)]
struct Save {
    project: [u8; 32],
    revision: u64,
    deadline: u64,
}
/// Explicit offline behavior, never a successful mock connector. Preview reads
/// use the real scoped I/O owner only after a separate user admission.
struct Offline;
impl Host for Offline {
    fn submit(&mut self, _: IoTicket, _: gen_project_runtime::Effect) -> Result<(), IoFailure> {
        Err(IoFailure::Denied)
    }
    fn cancel(&mut self, _: IoTicket) -> Cancellation {
        Cancellation::Cancelled
    }
}

pub(crate) struct Studio {
    instance: AppInstanceId,
    epoch: u64,
    data_scope: DataScope,
    viewport: ViewportMetrics,
    hand: Hand,
    reduced_motion: bool,
    scenes: ScenePool,
    scene_scratch: Box<AppScene>,
    publication_dirty: bool,
    credential: Option<CredentialRequest>,
    browser: Browser,
    editor: Option<Editor>,
    saved_revision: Option<u64>,
    autosave: Option<Save>,
    built: Option<Built>,
    reviewed: Option<Reviewed>,
    effects: Effects,
    scope: Option<Scope>,
    policy_revision: Option<u64>,
    preview_deadline: Option<u64>,
    active: bool,
    closed: bool,
}
impl Studio {
    pub fn new(
        runtime: &mut Runtime,
        instance: AppInstanceId,
        epoch: u64,
        metrics: ViewportMetrics,
        _: u64,
    ) -> Result<Self, AppError> {
        if epoch == 0 || epoch != service::epoch() || !runtime.unlocked() {
            return Err(AppError::Locked);
        }
        let data_scope = runtime.data_scope().ok_or(AppError::Locked)?;
        let mut browser = Browser::new().map_err(app)?;
        browser
            .configure(metrics, Hand::Right, false)
            .map_err(app)?;
        let mut value = Self {
            instance,
            epoch,
            data_scope,
            viewport: metrics,
            hand: Hand::Right,
            reduced_motion: false,
            scenes: ScenePool::new()?,
            scene_scratch: Box::new(AppScene::default()),
            publication_dirty: false,
            credential: None,
            browser,
            editor: None,
            saved_revision: None,
            autosave: None,
            built: None,
            reviewed: None,
            effects: Effects::new(),
            scope: None,
            policy_revision: None,
            preview_deadline: None,
            active: true,
            closed: false,
        };
        value.refresh(runtime)?;
        Ok(value)
    }
    fn current(&self, runtime: &Runtime, shell: &Shell) -> Result<(), AppError> {
        if self.closed || self.epoch != service::epoch() || !service::operation_current() {
            return Err(AppError::StaleInstance);
        }
        if !runtime.unlocked() || shell.applications().policy().locked() {
            return Err(AppError::Locked);
        }
        if runtime.data_scope() != Some(self.data_scope) {
            return Err(AppError::Denied);
        }
        let record = shell.applications().validate_instance(self.instance)?;
        if record.id != AppId::Studio {
            return Err(AppError::Denied);
        }
        Ok(())
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
    pub fn configure(
        &mut self,
        viewport: ViewportMetrics,
        hand: Hand,
        reduced_motion: bool,
    ) -> Result<(), AppError> {
        self.viewport = viewport;
        self.hand = hand;
        self.reduced_motion = reduced_motion;
        self.browser
            .configure(viewport, hand, reduced_motion)
            .map_err(app)?;
        if let Some(editor) = &mut self.editor {
            editor
                .configure(viewport, hand, reduced_motion, self.epoch)
                .map_err(app)?;
        }
        Ok(())
    }
    fn refresh(&mut self, runtime: &mut Runtime) -> Result<(), AppError> {
        let mut summaries = runtime.projects()?;
        let mut items = Vec::with_capacity(summaries.len());
        for p in &mut summaries {
            items.push(ProjectItem {
                id: p.id,
                revision: p.revision,
                version: p.version,
                name: p.name,
            });
            p.name.clear();
            p.id.fill(0);
            p.digest.fill(0);
            p.revision = 0;
            p.version = 0;
            p.bytes = 0;
        }
        let result = self.browser.update(&items).map_err(app);
        for item in &mut items {
            item.name.clear();
            item.id.fill(0);
            item.revision = 0;
            item.version = 0;
        }
        result
    }
    fn open(&mut self, runtime: &mut Runtime, id: [u8; 32], revision: u64) -> Result<(), AppError> {
        let project = runtime.load_project(id)?;
        if project.revision != revision {
            return Err(AppError::StaleInstance);
        }
        let mut editor = Editor::new_with_epoch(Workspace::new(project).map_err(app)?, self.epoch)
            .map_err(app)?;
        editor.set_segmented(true).map_err(app)?;
        editor
            .configure(self.viewport, self.hand, self.reduced_motion, self.epoch)
            .map_err(app)?;
        self.browser.show_projects().map_err(app)?;
        self.editor = Some(editor);
        self.saved_revision = Some(revision);
        self.autosave = None;
        self.built = None;
        self.reviewed = None;
        Ok(())
    }
    fn create(&mut self, runtime: &mut Runtime, name: Text<48>) -> Result<(), AppError> {
        let mut id = [0; 32];
        gen_crypto::random(&mut id).map_err(|_| AppError::Authentication)?;
        if id == [0; 32] {
            return Err(AppError::Authentication);
        }
        let suffix = u64::from_be_bytes(id[..8].try_into().map_err(|_| AppError::Invalid)?);
        let bundle = format!("app.local.p{suffix:016x}");
        let project = Project::new(id, &bundle, name.as_str()).map_err(app)?;
        let saved = runtime.save_project(&project, None)?;
        self.refresh(runtime)?;
        self.open(runtime, saved.id, saved.revision)
    }
    fn save(&mut self, runtime: &mut Runtime) -> Result<(), AppError> {
        let editor = self.editor.as_ref().ok_or(AppError::NotFound)?;
        let project = editor.workspace().project();
        if self.saved_revision != Some(project.revision) {
            let saved = runtime.save_project(project, self.saved_revision)?;
            self.saved_revision = Some(saved.revision);
        }
        self.autosave = None;
        Ok(())
    }
    fn save_background(&mut self, runtime: &mut Runtime) -> Result<(), AppError> {
        let revision = self
            .editor
            .as_ref()
            .ok_or(AppError::NotFound)?
            .workspace()
            .project()
            .revision;
        let result = self.save(runtime);
        if let Some(editor) = &mut self.editor {
            editor
                .background_save(revision, result.map_err(failure))
                .map_err(app)?;
        }
        self.autosave = None; // No retry loop on a failed or uncertain write.
        result
    }
    fn ticket_current(&self, ticket: Ticket) -> Result<(), AppError> {
        let editor = self.editor.as_ref().ok_or(AppError::StaleInstance)?;
        let project = editor.workspace().project();
        if editor.pending() != Some(ticket)
            || ticket.epoch != self.epoch
            || ticket.project != project.id
            || ticket.revision != project.revision
        {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    fn operation(
        &mut self,
        ticket: Ticket,
        artifact: Option<Artifact>,
        review: Option<[u8; 32]>,
        runtime: &mut Runtime,
        shell: &mut Shell,
        now: u64,
    ) -> Result<Outcome, AppError> {
        self.current(runtime, shell)?;
        self.ticket_current(ticket)?;
        match ticket.operation {
            Operation::Save => {
                self.save(runtime)?;
                Ok(Outcome::Saved)
            }
            Operation::Build => {
                self.save(runtime)?;
                let bytes = Zeroizing::new(runtime.build_project(
                    ticket.project,
                    ticket.revision,
                    RUNNER,
                )?);
                self.current(runtime, shell)?;
                self.ticket_current(ticket)?;
                let artifact = Artifact {
                    digest: gen_crypto::digest(&bytes),
                    revision: ticket.revision,
                };
                self.built = Some(Built { artifact, bytes });
                self.reviewed = None;
                Ok(Outcome::Built(artifact))
            }
            Operation::ReviewInstall => {
                let built = self
                    .built
                    .as_ref()
                    .filter(|b| {
                        Some(b.artifact) == artifact && b.artifact.revision == ticket.revision
                    })
                    .ok_or(AppError::StaleInstance)?;
                if gen_crypto::digest(&built.bytes) != built.artifact.digest {
                    return Err(AppError::Authentication);
                }
                let approved = runtime.review(shell.applications(), &built.bytes)?;
                if approved.artifact != built.artifact.digest {
                    return Err(AppError::Authentication);
                }
                let mut token = Zeroizing::new([0; 32]);
                gen_crypto::random(token.as_mut()).map_err(|_| AppError::Authentication)?;
                if *token == [0; 32] {
                    return Err(AppError::Authentication);
                }
                self.current(runtime, shell)?;
                self.ticket_current(ticket)?;
                let info = ReviewInfo {
                    artifact: built.artifact,
                    application: approved.id,
                    label: approved.manifest.name,
                    bundle: approved.manifest.bundle,
                    version: approved.manifest.version,
                    publisher: approved.publisher,
                    permissions: approved.manifest.permissions,
                    trusted_publisher: approved.trusted,
                };
                self.editor
                    .as_mut()
                    .ok_or(AppError::StaleInstance)?
                    .set_review_info(info)
                    .map_err(app)?;
                let result = Outcome::Reviewed {
                    artifact: built.artifact,
                    review: *token,
                };
                self.reviewed = Some(Reviewed {
                    token,
                    artifact: built.artifact,
                    review: Box::new(approved),
                    expires: now.saturating_add(REVIEW_MS),
                });
                Ok(result)
            }
            Operation::Install => {
                let lease = self.reviewed.take().ok_or(AppError::StaleInstance)?;
                let built = self
                    .built
                    .as_ref()
                    .filter(|b| Some(b.artifact) == artifact && b.artifact == lease.artifact)
                    .ok_or(AppError::StaleInstance)?;
                if review != Some(*lease.token)
                    || lease.expires <= now
                    || gen_crypto::digest(&built.bytes) != built.artifact.digest
                {
                    return Err(AppError::StaleInstance);
                }
                let mut current = runtime.review(shell.applications(), &built.bytes)?;
                if current != *lease.review {
                    return Err(AppError::StaleInstance);
                }
                // This branch is reachable only from the exact final native
                // review action, explicitly labelled for an untrusted publisher.
                if !current.trusted {
                    runtime.approve_publisher(
                        shell.applications(),
                        Publisher {
                            fingerprint: current.publisher,
                            label: Text::literal("Création Studio locale"),
                        },
                    )?;
                    current = runtime.review(shell.applications(), &built.bytes)?;
                    if !current.trusted {
                        return Err(AppError::UntrustedPublisher);
                    }
                }
                self.current(runtime, shell)?;
                self.ticket_current(ticket)?;
                let application = runtime.install(
                    shell.trusted_applications_mut(),
                    &built.bytes,
                    &current,
                    now / 1000,
                )?;
                Ok(Outcome::Installed {
                    artifact: built.artifact,
                    application,
                    version: current.manifest.version,
                })
            }
        }
    }
    fn stop_preview(&mut self, io: &mut Io) {
        if let Some(editor) = &mut self.editor {
            if let Some(session) = editor.preview_mut() {
                self.effects.revoke(session, io);
            }
            editor.preview_stopped();
        }
        if let Some(scope) = self.scope.take() {
            io.retire_scope(scope);
        }
        self.policy_revision = None;
        self.preview_deadline = None;
    }
    fn preview_event(
        &mut self,
        event: Option<AppEvent>,
        io: &mut Io,
        now: u64,
    ) -> Result<bool, AppError> {
        let editor = self.editor.as_mut().ok_or(AppError::NotFound)?;
        let Some(session) = editor.preview_mut() else {
            return Ok(false);
        };
        if let Some(scope) = self.scope {
            self.effects
                .run(session, event, scope, io, now)
                .map_err(app)?;
        } else {
            match event {
                Some(event) => session.on_event(event, now, &mut Offline).map_err(app)?,
                None => {
                    session.poll(now, self.epoch, &mut Offline).map_err(app)?;
                }
            }
        }
        let mut changed = false;
        while session.take_event().is_some() {
            changed = true;
        }
        self.preview_deadline = session.next_deadline();
        if changed {
            editor.refresh_preview_projection().map_err(app)?;
        }
        Ok(changed)
    }
    fn preview_online(
        &mut self,
        enabled: bool,
        shell: &mut Shell,
        io: &mut Io,
        now: u64,
    ) -> Result<(), AppError> {
        if !enabled {
            let preview = self
                .editor
                .as_ref()
                .is_some_and(|e| e.mode() == gen_studio_app::Mode::Preview);
            self.stop_preview(io);
            if preview {
                self.editor
                    .as_mut()
                    .ok_or(AppError::NotFound)?
                    .intent(gen_studio_app::Intent::Preview)
                    .map_err(app)?;
            }
            return Ok(());
        }
        let editor = self.editor.as_mut().ok_or(AppError::NotFound)?;
        let Some((project, session)) = editor.preview_context() else {
            return Err(AppError::NotFound);
        };
        let (id, epoch) = session.identity();
        let policy = shell.trusted_applications_mut().trusted_policy_mut();
        if policy
            .open(self.instance.subject, Resource::Internet, now / 1000)
            .is_err()
        {
            editor.set_preview_online(false).map_err(app)?;
            return Err(AppError::Denied);
        }
        self.scope = Some(Scope {
            application: AppId::Studio,
            instance: self.instance,
            epoch,
            session: id,
            project: project.id,
            revision: project.revision,
        });
        self.policy_revision = Some(policy.privacy_revision());
        editor.set_preview_online(true).map_err(app)
    }
    fn handle_effects(
        &mut self,
        effects: impl IntoIterator<Item = Effect>,
        runtime: &mut Runtime,
        shell: &mut Shell,
        io: &mut Io,
        now: u64,
    ) -> Result<(), AppError> {
        for effect in effects {
            match effect {
                Effect::Operation {
                    ticket,
                    artifact,
                    review,
                } => {
                    let _ =
                        self.dispatch_operation(ticket, artifact, review, runtime, shell, now)?;
                }
                Effect::Changed { project, revision } => {
                    self.credential = None;
                    self.built = None;
                    self.reviewed = None;
                    self.stop_preview(io);
                    self.autosave = Some(Save {
                        project,
                        revision,
                        deadline: now.saturating_add(AUTOSAVE_MS),
                    });
                    // Background acceptance metadata only; no document or input
                    // content. The QMP probe can distinguish an accepted edit
                    // from an ordinary command overtaken by a priority lock.
                    {
                        use core::fmt::Write;
                        let _ = writeln!(
                            crate::console::Console,
                            "STUDIO_ACCEPTED revision={revision} at_ms={now}"
                        );
                    }
                }
                Effect::Cancel(_) => {
                    self.reviewed = None;
                    self.built = None;
                }
                Effect::CancelReview(token) => {
                    if self.reviewed.as_ref().is_some_and(|r| *r.token == token) {
                        self.reviewed = None;
                    }
                }
                Effect::PreviewEvent(event) => {
                    self.preview_event(Some(event), io, now)?;
                }
                Effect::StopPreview => self.stop_preview(io),
                Effect::PreviewOnline(enabled) => {
                    if let Err(error) = self.preview_online(enabled, shell, io, now)
                        && error != AppError::Denied
                    {
                        return Err(error);
                    }
                }
                Effect::ProjectBrowser => {
                    if self.save_background(runtime).is_ok() {
                        self.credential = None;
                        self.stop_preview(io);
                        self.editor = None;
                        self.saved_revision = None;
                        self.built = None;
                        self.reviewed = None;
                        self.refresh(runtime)?;
                        self.browser.show_projects().map_err(app)?;
                    }
                }
                Effect::ConfigureCredential {
                    connection,
                    slot,
                    kind,
                } => {
                    self.prepare_credential(connection, slot, kind, runtime, shell)?;
                }
            }
        }
        Ok(())
    }
    /// The inner result is a business outcome already projected into Editor;
    /// the outer error represents a mismatched/retired completion invariant.
    fn dispatch_operation(
        &mut self,
        ticket: Ticket,
        artifact: Option<Artifact>,
        review: Option<[u8; 32]>,
        runtime: &mut Runtime,
        shell: &mut Shell,
        now: u64,
    ) -> Result<Result<Outcome, AppError>, AppError> {
        let result = self.operation(ticket, artifact, review, runtime, shell, now);
        self.editor
            .as_mut()
            .ok_or(AppError::StaleInstance)?
            .complete(
                ticket,
                result.map_err(|error| {
                    if ticket.operation == Operation::Install && error == AppError::Storage {
                        // A block transaction may already have reached disk.
                        Failure::Indeterminate
                    } else {
                        failure(error)
                    }
                }),
            )
            .map_err(app)?;
        Ok(result)
    }
    pub fn event(
        &mut self,
        event: AppEvent,
        runtime: &mut Runtime,
        shell: &mut Shell,
        io: &mut Io,
        now: u64,
    ) -> Result<Arc<SceneSet>, AppError> {
        if matches!(event, AppEvent::Stop | AppEvent::Suspend) {
            self.credential = None;
            if self.current(runtime, shell).is_ok() && self.editor.is_some() {
                let _ = self.save_background(runtime);
            }
            self.stop_preview(io);
            self.built = None;
            self.reviewed = None;
            self.active = false;
            if let Some(editor) = &mut self.editor {
                let _ = editor.handle(event);
            } else {
                let _ = self.browser.handle(event);
            }
            if event == AppEvent::Stop {
                self.retire(io);
            }
            return self.publication();
        }
        self.current(runtime, shell)?;
        if event == AppEvent::Resume {
            self.active = true;
            if self.editor.is_none() {
                self.browser = Browser::new().map_err(app)?;
                self.browser
                    .configure(self.viewport, self.hand, self.reduced_motion)
                    .map_err(app)?;
                self.refresh(runtime)?;
            }
        } else if !self.active {
            return Err(AppError::Denied);
        }
        if let AppEvent::ViewportChanged(viewport) = event {
            self.viewport = viewport;
        }
        if self.scope.is_some()
            && self.policy_revision != Some(shell.applications().policy().privacy_revision())
        {
            self.preview_online(false, shell, io, now)?;
        }
        if let Some(editor) = &mut self.editor {
            let effects = editor.handle(event).map_err(app)?;
            self.handle_effects(effects, runtime, shell, io, now)?;
        } else {
            let effects = self.browser.handle(event).map_err(app)?;
            for effect in effects {
                let result = match effect {
                    browser::Effect::Create { name } => self.create(runtime, name),
                    browser::Effect::Open { id, revision } => self.open(runtime, id, revision),
                    browser::Effect::Delete { id, revision } => runtime
                        .delete_project(id, revision)
                        .and_then(|()| self.refresh(runtime)),
                    browser::Effect::Close => {
                        self.retire(io);
                        Ok(())
                    }
                };
                if let Err(error) = result {
                    self.browser.failure(failure(error)).map_err(app)?;
                }
            }
        }
        self.publication()
    }
    pub fn preview_scope(&self) -> Option<Scope> {
        self.scope
    }
    pub fn preview_policy_revision(&self) -> Option<u64> {
        self.policy_revision
    }
    pub fn completion(&mut self, completion: Completion, now: u64) -> bool {
        if !self.active || self.scope != Some(completion.scope) {
            return false;
        }
        let Some(editor) = &mut self.editor else {
            return false;
        };
        let Some(session) = editor.preview_mut() else {
            return false;
        };
        if session
            .complete(completion.ticket, completion.result, now)
            .is_err()
        {
            return false;
        }
        self.preview_deadline = Some(now);
        // The parent polls after completing I/O; the engine then commits values
        // and terminal job outcomes before publishing another scene.
        true
    }
    pub fn poll(
        &mut self,
        runtime: &mut Runtime,
        shell: &mut Shell,
        io: &mut Io,
        now: u64,
    ) -> Result<Option<Arc<SceneSet>>, AppError> {
        self.current(runtime, shell)?;
        if !self.active {
            return Ok(None);
        }
        if self.scope.is_some()
            && self.policy_revision != Some(shell.applications().policy().privacy_revision())
        {
            self.preview_online(false, shell, io, now)?;
            return self.publication().map(Some);
        }
        let mut changed = false;
        if let Some(save) = self.autosave.filter(|s| s.deadline <= now) {
            if self.editor.as_ref().is_some_and(|e| {
                e.workspace().project().id == save.project
                    && e.workspace().project().revision == save.revision
            }) {
                let _ = self.save_background(runtime);
                changed = true;
            } else {
                self.autosave = None;
            }
        }
        if self
            .editor
            .as_ref()
            .is_some_and(|e| e.mode() == gen_studio_app::Mode::Preview)
        {
            changed |= self.preview_event(None, io, now)?;
        }
        if changed || self.publication_dirty {
            self.publication().map(Some)
        } else {
            Ok(None)
        }
    }
    pub fn delay_ms(&self, now: u64) -> Option<u64> {
        if !self.active || self.closed {
            return None;
        }
        let save = self.autosave.map(|s| s.deadline);
        // Preview's deadline is available without waking rendering at rest.
        let due = match (save, self.preview_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        due.map(|deadline| deadline.saturating_sub(now))
    }
    pub fn publication_pending(&self) -> bool {
        self.publication_dirty
    }
    pub fn publication(&mut self) -> Result<Arc<SceneSet>, AppError> {
        let begin = if let Some(editor) = &self.editor {
            editor.publication(&mut self.scene_scratch)
        } else {
            self.browser.publication(&mut self.scene_scratch)
        };
        let begin = match begin {
            Ok(begin) => begin,
            Err(error) => {
                self.scene_scratch.clear();
                self.publication_dirty = false;
                return Err(app(error));
            }
        };
        let scratch = &self.scene_scratch;
        let editor = &self.editor;
        let browser = &self.browser;
        let result = self.scenes.publish(begin, |index, scene| {
            if index == 0 {
                *scene = **scratch;
                return Ok(());
            }
            if let Some(editor) = editor {
                editor.compose_segment(index, scene)
            } else {
                browser.compose_segment(index, scene)
            }
            .map_err(app)
        });
        self.scene_scratch.clear();
        self.publication_dirty = matches!(result, Err(AppError::Busy));
        result
    }
    pub fn retire(&mut self, io: &mut Io) {
        self.stop_preview(io);
        self.autosave = None;
        self.built = None;
        self.reviewed = None;
        self.editor = None;
        let _ = self.browser.handle(AppEvent::Stop);
        self.saved_revision = None;
        self.active = false;
        self.closed = true;
        self.credential = None;
        self.scene_scratch.clear();
        self.publication_dirty = false;
    }
    /// Flush only commands already accepted into this owner's document. This
    /// does not admit a new action after epoch retirement, or change Runtime's
    /// normal operation probe. The caller must flush before withdrawing it.
    pub fn flush_on_close(&mut self, runtime: &mut Runtime, shell: &Shell) -> Result<(), AppError> {
        if self.editor.is_none() {
            return Ok(());
        }
        if !runtime.unlocked() {
            return Err(AppError::Locked);
        }
        if runtime.data_scope() != Some(self.data_scope) {
            return Err(AppError::Denied);
        }
        let record = shell
            .applications()
            .get(AppId::Studio)
            .ok_or(AppError::StaleInstance)?;
        if record.subject != Some(self.instance.subject)
            || record.instance_generation != self.instance.generation
        {
            return Err(AppError::StaleInstance);
        }
        let result = self.save(runtime);
        self.autosave = None;
        result
    }
    fn prepare_credential(
        &mut self,
        connection: gen_studio::Id,
        slot: u16,
        kind: gen_studio_app::CredentialKind,
        runtime: &mut Runtime,
        shell: &Shell,
    ) -> Result<(), AppError> {
        self.current(runtime, shell)?;
        if self.credential.is_some() {
            return Err(AppError::Busy);
        }
        let editor = self.editor.as_ref().ok_or(AppError::NotFound)?;
        if editor.mode() == gen_studio_app::Mode::Preview || slot == 0 {
            return Err(AppError::Denied);
        }
        let configuration = editor
            .workspace()
            .project()
            .connections
            .iter()
            .find(|c| c.id == connection)
            .ok_or(AppError::NotFound)?;
        let expected = match kind {
            gen_studio_app::CredentialKind::Basic => gen_studio::Authentication::Basic(slot),
            gen_studio_app::CredentialKind::Bearer => gen_studio::Authentication::Bearer(slot),
        };
        if configuration.authentication != expected
            || !configuration.tls
            || configuration.allow_cleartext
        {
            return Err(AppError::Denied);
        }
        self.save_background(runtime)?;
        self.current(runtime, shell)?;
        let source = self
            .editor
            .as_ref()
            .ok_or(AppError::NotFound)?
            .workspace()
            .project();
        let canonical = Zeroizing::new(gen_studio::codec::encode(source).map_err(app)?);
        self.credential = Some(CredentialRequest {
            instance: self.instance,
            epoch: self.epoch,
            scope: self.data_scope,
            project: gen_app_contract::authoring::ports::ProjectRevision {
                project: source.id,
                revision: source.revision,
                source_digest: gen_crypto::digest(&canonical),
            },
            connection,
            slot,
            kind,
        });
        Ok(())
    }
    pub fn take_credential_request(&mut self) -> Option<CredentialRequest> {
        self.credential.take()
    }
    /// Trusted assistant composition calls this only after its own exact patch
    /// review. It uses the same validated editor commands and autosave path.
    pub fn assistant_project(&self) -> Option<&Project> {
        self.editor
            .as_ref()
            .map(|editor| editor.workspace().project())
    }
    #[cfg(feature = "el0-selftest")]
    fn apply_commands(
        &mut self,
        project: [u8; 32],
        revision: u64,
        commands: &[Command],
        mut context: EditContext<'_>,
    ) -> Result<Arc<SceneSet>, AppError> {
        self.apply_edit(project, revision, commands, &mut context)?;
        self.publication()
    }
    fn apply_edit(
        &mut self,
        project: [u8; 32],
        revision: u64,
        commands: &[Command],
        context: &mut EditContext<'_>,
    ) -> Result<(), AppError> {
        self.current(context.runtime, context.shell)?;
        let editor = self.editor.as_mut().ok_or(AppError::NotFound)?;
        if editor.workspace().project().id != project
            || editor.workspace().project().revision != revision
        {
            return Err(AppError::StaleInstance);
        }
        match editor.mode() {
            gen_studio_app::Mode::Preview => return Err(AppError::Denied),
            gen_studio_app::Mode::Inspect => {
                // This entry is private to trusted composition, after the
                // exact assistant patch's explicit native acceptance.
                editor
                    .intent(gen_studio_app::Intent::ToggleEdit)
                    .map_err(app)?;
            }
            gen_studio_app::Mode::Edit => {}
        }
        let effects = editor.apply_commands(revision, commands).map_err(app)?;
        self.handle_effects(
            effects,
            context.runtime,
            context.shell,
            context.io,
            context.now,
        )
    }
    pub fn apply_commands_saved(
        &mut self,
        project: [u8; 32],
        revision: u64,
        commands: &[Command],
        mut context: EditContext<'_>,
    ) -> Result<
        (
            Option<Arc<SceneSet>>,
            gen_runtime::authoring::ProjectSummary,
        ),
        AppError,
    > {
        // One command path, with no intermediate publication or second Workspace.
        self.apply_edit(project, revision, commands, &mut context)?;
        let editor = self.editor.as_ref().ok_or(AppError::NotFound)?;
        let current_revision = editor.workspace().project().revision;
        let saved = context
            .runtime
            .save_project(editor.workspace().project(), self.saved_revision);
        self.autosave = None; // A failed write is uncertain, not an automatic retry.
        let feedback = self
            .editor
            .as_mut()
            .ok_or(AppError::NotFound)?
            .background_save(
                current_revision,
                saved.as_ref().map(|_| ()).map_err(|error| failure(*error)),
            );
        let summary = saved?;
        self.saved_revision = Some(summary.revision);
        // Projection availability cannot change a durable mutation's result.
        // Old epochs still receive no view; the trusted caller owns the receipt.
        let scene = if feedback.is_ok() && self.current(context.runtime, context.shell).is_ok() {
            self.publication().ok()
        } else {
            None
        };
        Ok((scene, summary))
    }
    /// Called by the trusted broker after its exact tool/patch review. Authoring
    /// is not an installation or publication capability.
    pub fn assistant_authoring(
        &mut self,
        request: gen_app_contract::authoring::ports::Request,
        mut context: EditContext<'_>,
    ) -> Result<
        (
            Option<Arc<SceneSet>>,
            gen_app_contract::authoring::ports::ResultEvent,
        ),
        AppError,
    > {
        use gen_app_contract::authoring::ports::{Operation as Requested, ResultEvent};
        request.validate()?;
        self.current(context.runtime, context.shell)?;
        let source = self.source_current(request.project)?;
        let result = match request.operation {
            Requested::Validate => {
                let _ = gen_studio::Program::compile(source.clone()).map_err(app)?;
                self.current(context.runtime, context.shell)?;
                return Ok((None, ResultEvent::Validated(request.project)));
            }
            Requested::Build(architecture) => {
                if context.runtime.execution_target().architecture != architecture {
                    return Err(AppError::Unsupported);
                }
                let outcome = self.authoring_operation(Operation::Build, &mut context)?;
                let Outcome::Built(artifact) = outcome else {
                    return Err(AppError::Invalid);
                };
                let built = self
                    .built
                    .as_ref()
                    .filter(|b| b.artifact == artifact)
                    .ok_or(AppError::StaleInstance)?;
                let parts = gen_package::PackageParts::parse(&built.bytes)?;
                ResultEvent::Built {
                    project: request.project,
                    architecture,
                    manifest_digest: gen_crypto::digest(parts.encoded),
                    artifact: artifact.digest,
                }
            }
            Requested::Review => {
                let built = self
                    .built
                    .as_ref()
                    .filter(|b| {
                        Some(b.artifact.digest) == request.artifact
                            && b.artifact.revision == request.project.revision
                    })
                    .ok_or(AppError::StaleInstance)?;
                let artifact = built.artifact.digest;
                if !matches!(self.authoring_operation(Operation::ReviewInstall, &mut context)?,
                    Outcome::Reviewed { artifact: reviewed, .. } if reviewed.digest == artifact)
                {
                    return Err(AppError::Invalid);
                }
                ResultEvent::Reviewed {
                    project: request.project,
                    artifact,
                }
            }
            // Submission needs the separate authenticated Cloud publisher
            // delegation. The real companion supplies that path; Studio does
            // not borrow a Cloud login or invent a successful Store receipt.
            Requested::Submit | Requested::Reconcile => return Err(AppError::Unsupported),
        };
        let scene = if self.current(context.runtime, context.shell).is_ok() {
            self.publication().ok()
        } else {
            None
        };
        Ok((scene, result))
    }
    fn source_current(
        &self,
        revision: gen_app_contract::authoring::ports::ProjectRevision,
    ) -> Result<&Project, AppError> {
        revision.validate()?;
        let editor = self.editor.as_ref().ok_or(AppError::NotFound)?;
        if editor.mode() == gen_studio_app::Mode::Preview {
            return Err(AppError::Denied);
        }
        let source = editor.workspace().project();
        let canonical = Zeroizing::new(gen_studio::codec::encode(source).map_err(app)?);
        if source.id != revision.project
            || source.revision != revision.revision
            || gen_crypto::digest(&canonical) != revision.source_digest
        {
            return Err(AppError::StaleInstance);
        }
        Ok(source)
    }
    pub fn assistant_navigate(
        &mut self,
        revision: gen_app_contract::authoring::ports::ProjectRevision,
        page: gen_studio::Id,
        context: EditContext<'_>,
    ) -> Result<Option<Arc<SceneSet>>, AppError> {
        self.current(context.runtime, context.shell)?;
        page.validate().map_err(app)?;
        let source = self.source_current(revision)?;
        let editor = self.editor.as_ref().ok_or(AppError::NotFound)?;
        let previous = source
            .pages
            .iter()
            .position(|p| p.id == editor.page())
            .ok_or(AppError::Invalid)?;
        let selected = source
            .pages
            .iter()
            .position(|p| p.id == page)
            .ok_or(AppError::NotFound)?;
        let delta = i8::try_from(
            i16::try_from(selected).map_err(|_| AppError::Capacity)?
                - i16::try_from(previous).map_err(|_| AppError::Capacity)?,
        )
        .map_err(|_| AppError::Capacity)?;
        if delta == 0 {
            return Ok(None);
        }
        let effects = self
            .editor
            .as_mut()
            .ok_or(AppError::NotFound)?
            .intent(gen_studio_app::Intent::PageProject(delta))
            .map_err(app)?;
        self.handle_effects(
            effects,
            context.runtime,
            context.shell,
            context.io,
            context.now,
        )?;
        self.current(context.runtime, context.shell)?;
        match self.publication() {
            Ok(scene) => Ok(Some(scene)),
            Err(AppError::Busy) => Ok(None),
            Err(error) => Err(error),
        }
    }
    fn authoring_operation(
        &mut self,
        operation: Operation,
        context: &mut EditContext<'_>,
    ) -> Result<Outcome, AppError> {
        let effects = self
            .editor
            .as_mut()
            .ok_or(AppError::NotFound)?
            .intent(gen_studio_app::Intent::Operation(operation))
            .map_err(app)?;
        let mut outcome = None;
        for effect in effects {
            if let Effect::Operation {
                ticket,
                artifact,
                review,
            } = effect
            {
                if outcome.is_some() {
                    return Err(AppError::Invalid);
                }
                outcome = Some(self.dispatch_operation(
                    ticket,
                    artifact,
                    review,
                    context.runtime,
                    context.shell,
                    context.now,
                )??);
            } else {
                self.handle_effects(
                    core::iter::once(effect),
                    context.runtime,
                    context.shell,
                    context.io,
                    context.now,
                )?;
            }
        }
        outcome.ok_or(AppError::Invalid)
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        self.scene_scratch.clear();
    }
}
fn app(error: gen_studio::Error) -> AppError {
    match error {
        gen_studio::Error::Capacity => AppError::Capacity,
        gen_studio::Error::Stale => AppError::StaleInstance,
        gen_studio::Error::Denied => AppError::Denied,
        gen_studio::Error::Busy => AppError::Busy,
        gen_studio::Error::Unsupported => AppError::Unsupported,
        _ => AppError::Invalid,
    }
}
fn failure(error: AppError) -> Failure {
    match error {
        AppError::Locked
        | AppError::Denied
        | AppError::AccountRequired
        | AppError::UntrustedPublisher => Failure::Denied,
        AppError::Storage | AppError::Authentication => Failure::Storage,
        AppError::StaleInstance | AppError::Downgrade => Failure::Stale,
        AppError::Busy | AppError::Capacity => Failure::Busy,
        AppError::Unsupported => Failure::Unavailable,
        _ => Failure::Invalid,
    }
}
