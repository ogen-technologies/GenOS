//! Native project services. Trusted interpreter state, network adapters and
//! Studio documents live on the Background owner, outside paint and EL0 SVC.
pub(super) mod effects;
pub(crate) mod io;
mod persistence;
pub(crate) use persistence::Retirement;
#[cfg(feature = "el0-selftest")]
pub(crate) use persistence::selftest as project_persistence_selftest;
mod installed;
mod studio;
use crate::{platform, service, timer};
use alloc::{boxed::Box, format, sync::Arc, vec::Vec};
use gen_app_contract::{
    scene::{
        AppEvent, AppScene, ViewportMetrics,
        segmented::{Begin, ScenePool, SceneSet},
    },
    *,
};
use gen_project_connectors::admitted::Scope;
use gen_project_runtime::{Event as ProjectEvent, Session};
#[cfg(feature = "el0-selftest")]
pub(crate) use studio::selftest as studio_selftest;
type Runtime = gen_runtime::Runtime<platform::Block>;
const RESIDENTS: usize = 2;
pub(crate) struct Publication {
    pub application: AppId,
    pub request: u64,
    pub scene: Arc<SceneSet>,
    pub assets: Option<vector::Assets>,
}
struct Hosted {
    scope: Scope,
    data_scope: gen_system::account::DataScope,
    policy_revision: u64,
    request: u64,
    session: Session,
    effects: effects::Effects,
    viewport: ViewportMetrics,
    generation: u64,
    dirty: bool,
    viewport_admitted: bool,
    save_at: Option<u64>,
    data_dirty: bool,
    publication_waiting: bool,
    rebind_required: bool,
    pool: ScenePool,
    assets: vector::Assets,
}
struct Authoring {
    instance: AppInstanceId,
    epoch: u64,
    request: u64,
    viewport: ViewportMetrics,
    viewport_admitted: bool,
    layout_dirty: bool,
    tool: studio::Studio,
}
struct PendingReview {
    token: u64,
    scope: Scope,
    ticket: gen_project_runtime::Ticket,
}
pub(crate) enum ReviewChange {
    Show(Box<gen_app_contract::project_review::Review>),
    Finish(u64, u64),
}
pub(crate) struct Projects {
    studio: Option<Box<Authoring>>,
    sessions: Vec<Hosted>,
    io: io::Io,
    bindings: io::Bindings,
    next_session: u64,
    cursor: usize,
    review: Option<PendingReview>,
    review_counter: u64,
    hand: gen_studio_app::Hand,
    reduced_motion: bool,
    uncertain_mutation: bool,
    installed_credential: Option<installed::Context>,
    connection_request_id: u64,
}
impl Projects {
    pub fn new() -> Self {
        Self {
            studio: None,
            sessions: Vec::with_capacity(RESIDENTS),
            io: io::Io::new(),
            bindings: io::Bindings::configured().unwrap_or_else(|_| {
                use core::fmt::Write as _;
                let _ = writeln!(
                    crate::console::Console,
                    "PROJECT_BINDINGS: invalid deployment table; network default deny"
                );
                io::Bindings::empty()
            }),
            next_session: 0,
            cursor: 0,
            review: None,
            review_counter: 0,
            hand: gen_studio_app::Hand::Right,
            reduced_motion: false,
            uncertain_mutation: false,
            installed_credential: None,
            connection_request_id: 0,
        }
    }
    pub fn take_feedback(&mut self) -> Option<&'static str> {
        core::mem::take(&mut self.uncertain_mutation).then_some(
            "Une écriture distante a été interrompue. Vérifie son résultat avant de recommencer.",
        )
    }
    pub fn preferences(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        let (desktop, reduced_motion, _) = gen_desktop::Desktop::decode_preferences(bytes)?;
        let hand = match desktop.handedness() {
            gen_desktop::Handedness::Left => gen_studio_app::Hand::Left,
            gen_desktop::Handedness::Right => gen_studio_app::Hand::Right,
        };
        if hand != self.hand || reduced_motion != self.reduced_motion {
            self.hand = hand;
            self.reduced_motion = reduced_motion;
            if let Some(owner) = &mut self.studio {
                owner.layout_dirty = true;
            }
        }
        Ok(())
    }
    pub fn handles(record: &gen_apps::AppRecord) -> bool {
        record.id == AppId::Studio || record.manifest.abi == PROJECT_ABI_VERSION
    }
    pub fn launch(
        &mut self,
        shell: &mut gen_shell::Shell,
        runtime: &mut Runtime,
        instance: AppInstanceId,
        event: AppEvent,
        request: u64,
    ) -> Result<Publication, AppError> {
        let (id, title, publisher) = shell
            .applications()
            .validate_instance(instance)
            .map(|record| (record.id, record.manifest.name, record.publisher))?;
        if shell.policy().locked() || !runtime.unlocked() || !service::operation_current() {
            return Err(AppError::Locked);
        }
        let now = timer::milliseconds();
        let epoch = service::epoch();
        if let AppEvent::Activate(node) = &event {
            use core::fmt::Write;
            // Accepted control identity only. Never log TextChanged, request
            // bodies, project contents or protected credential handoffs.
            let _ = writeln!(crate::console::Console, "PROJECT_ACTIVATE node={node}");
        }
        if id == AppId::Studio {
            if self
                .studio
                .as_ref()
                .is_some_and(|s| s.instance != instance || s.epoch != epoch)
                && let Some(mut old) = self.studio.take()
            {
                old.tool.retire(&mut self.io);
            }
            if self.studio.is_none() {
                self.reduced_motion = runtime.system_settings().reduced_motion;
                match runtime.read_preferences() {
                    Ok(bytes) => self.preferences(&bytes)?,
                    Err(AppError::NotFound) => {}
                    Err(error) => return Err(error),
                }
                self.studio = Some(Box::new(Authoring {
                    instance,
                    epoch,
                    request,
                    viewport: initial_viewport(),
                    viewport_admitted: false,
                    layout_dirty: true,
                    tool: studio::Studio::new(runtime, instance, epoch, initial_viewport(), now)?,
                }));
            }
            let owner = self.studio.as_mut().ok_or(AppError::Invalid)?;
            owner.request = request;
            if let AppEvent::ViewportChanged(viewport) = event {
                owner.viewport = viewport;
                owner.viewport_admitted = true;
                owner.layout_dirty = true;
            }
            if !owner.viewport_admitted {
                return bootstrap(id, title, request);
            }
            if owner.layout_dirty {
                owner
                    .tool
                    .configure(owner.viewport, self.hand, self.reduced_motion)?;
                owner.layout_dirty = false;
            }
            let scene = owner.tool.event(event, runtime, shell, &mut self.io, now)?;
            return Ok(Publication {
                application: id,
                request,
                scene,
                assets: None,
            });
        }
        if !runtime.publisher_trusted(publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        if let Some(at) = self.sessions.iter().position(|s| s.scope.application == id)
            && (self.sessions[at].scope.instance != instance
                || self.sessions[at].scope.epoch != epoch
                || runtime.data_scope() != Some(self.sessions[at].data_scope))
        {
            let mut previous = self.sessions.remove(at);
            previous.effects.revoke(&mut previous.session, &mut self.io);
            self.io.retire_scope(previous.scope);
        }
        let at = if let Some(at) = self.sessions.iter().position(|s| s.scope.application == id) {
            at
        } else {
            if self.sessions.len() == RESIDENTS {
                return Err(AppError::Capacity);
            }
            let (program, assets) = runtime.load_project_image(shell.applications(), id)?;
            self.next_session = self.next_session.checked_add(1).ok_or(AppError::Capacity)?;
            let project = program.project();
            let scope = Scope {
                application: id,
                instance,
                epoch,
                session: self.next_session,
                project: project.id,
                revision: project.revision,
            };
            let saved = runtime.read_project_values(shell.applications(), id, program.project())?;
            let data_scope = runtime.data_scope().ok_or(AppError::Locked)?;
            let mut session = Session::new(program, scope.session, epoch, false).map_err(map)?;
            session.restore(&saved, now).map_err(map)?;
            self.sessions.push(Hosted {
                scope,
                data_scope,
                policy_revision: shell.policy().privacy_revision(),
                request,
                session,
                effects: effects::Effects::new(),
                viewport: initial_viewport(),
                generation: 0,
                dirty: true,
                viewport_admitted: false,
                save_at: None,
                assets,
                data_dirty: false,
                publication_waiting: false,
                rebind_required: false,
                pool: ScenePool::new()?,
            });
            self.sessions.len() - 1
        };
        let owner = &mut self.sessions[at];
        owner.request = request;
        if let AppEvent::ViewportChanged(viewport) = event {
            owner.viewport = viewport;
            owner.viewport_admitted = true;
        }
        if !owner.viewport_admitted {
            return bootstrap(id, title, request);
        }
        if owner.rebind_required || owner.policy_revision != shell.policy().privacy_revision() {
            owner.effects.suspend(&mut owner.session, &mut self.io);
            self.io.retire_scope(owner.scope);
            self.next_session = self.next_session.checked_add(1).ok_or(AppError::Capacity)?;
            owner
                .session
                .rebind(self.next_session, epoch)
                .map_err(map)?;
            owner.scope.session = self.next_session;
            owner.policy_revision = shell.policy().privacy_revision();
            owner.rebind_required = false;
            if owner.data_dirty {
                owner.save_at = now.checked_add(750);
            }
        }
        let result = owner.effects.run(
            &mut owner.session,
            Some(event),
            owner.scope,
            &mut self.io,
            now,
        );
        self.uncertain_mutation |= owner.collect_accepted(now);
        result.map_err(map)?;
        owner.dirty = true;
        owner.publication()
    }
    pub fn close(&mut self, id: AppId) {
        if id == AppId::Studio
            && let Some(mut owner) = self.studio.take()
        {
            owner.tool.retire(&mut self.io);
        }
        if let Some(at) = self.sessions.iter().position(|s| s.scope.application == id) {
            let mut owner = self.sessions.remove(at);
            owner.effects.revoke(&mut owner.session, &mut self.io);
            self.uncertain_mutation |= owner.collect_accepted(timer::milliseconds());
            self.io.retire_scope(owner.scope);
        }
    }
    /// Ordinary CloseAll retains a coalesced public uncertain-write outcome.
    pub fn close_all(&mut self) {
        self.review = None;
        if let Some(mut owner) = self.studio.take() {
            owner.tool.retire(&mut self.io);
        }
        for mut owner in self.sessions.drain(..) {
            owner.effects.revoke(&mut owner.session, &mut self.io);
            self.uncertain_mutation |= owner.collect_accepted(timer::milliseconds());
            self.io.retire_scope(owner.scope);
        }
        // Dropping the revoked queue erases residual receipt values as well.
        self.io = io::Io::new();
    }
    /// A complete security retirement erases metadata from the old scope.
    pub fn clear(&mut self) {
        self.installed_credential = None;
        self.close_all();
        self.uncertain_mutation = false;
    }
    pub fn poll(
        &mut self,
        runtime: &mut Runtime,
        shell: &mut gen_shell::Shell,
        network: &mut service::network::Network,
    ) -> Option<Publication> {
        let now = timer::milliseconds();
        let epoch = service::epoch();
        if shell.policy().locked() || !runtime.unlocked() {
            self.clear();
            return None;
        }
        // A queued restrictive intent already withdrew pixels and cancelled
        // the old service authority. Keep accepted values owned until its
        // priority handler chooses graceful flush or full security retirement.
        if !service::operation_current() {
            return None;
        }
        if self.studio.as_ref().is_some_and(|s| {
            s.epoch != epoch || shell.applications().validate_instance(s.instance).is_err()
        }) {
            self.close(AppId::Studio);
        }
        let mut i = 0;
        while i < self.sessions.len() {
            if self.sessions[i].scope.epoch != epoch
                || runtime.data_scope() != Some(self.sessions[i].data_scope)
                || shell
                    .applications()
                    .validate_instance(self.sessions[i].scope.instance)
                    .is_err()
            {
                let id = self.sessions[i].scope.application;
                self.close(id);
            } else {
                i += 1;
            }
        }
        let policy_revision = shell.policy().privacy_revision();
        let mut scopes = [None; RESIDENTS + 1];
        for (i, owner) in self.sessions.iter().enumerate() {
            if !owner.rebind_required && owner.policy_revision == policy_revision {
                scopes[i] = Some(owner.scope);
            }
        }
        if let Some(owner) = &self.studio
            && owner.tool.preview_policy_revision() == Some(policy_revision)
        {
            scopes[RESIDENTS] = owner.tool.preview_scope();
        }
        let current = |scope| scopes.contains(&Some(scope));
        let mut backend = io::Backend {
            runtime,
            applications: shell.trusted_applications_mut(),
            network,
            bindings: &self.bindings,
            policy_revision,
            scope_current: &current,
        };
        if let Some(receipt) = self.io.poll(now, &mut backend) {
            if let Some(owner) = self.sessions.iter_mut().find(|s| s.scope == receipt.scope) {
                let _ = owner.session.complete(receipt.ticket, receipt.result, now);
                self.uncertain_mutation |= owner.collect_accepted(now);
                owner.dirty = true;
            } else if let Some(owner) = &mut self.studio {
                let _ = owner.tool.completion(receipt, now);
            }
        }
        if let Some(owner) = &mut self.studio
            && owner.viewport_admitted
        {
            if owner.layout_dirty {
                if owner
                    .tool
                    .configure(owner.viewport, self.hand, self.reduced_motion)
                    .is_err()
                {
                    self.close(AppId::Studio);
                    return None;
                }
                owner.layout_dirty = false;
                if let Ok(scene) = owner.tool.event(
                    AppEvent::ViewportChanged(owner.viewport),
                    runtime,
                    shell,
                    &mut self.io,
                    now,
                ) {
                    return Some(Publication {
                        application: AppId::Studio,
                        request: owner.request,
                        scene,
                        assets: None,
                    });
                }
            }
            match owner.tool.poll(runtime, shell, &mut self.io, now) {
                Ok(Some(scene)) => {
                    return Some(Publication {
                        application: AppId::Studio,
                        request: owner.request,
                        scene,
                        assets: None,
                    });
                }
                Ok(None) => {}
                Err(_) => {
                    self.close(AppId::Studio);
                }
            }
        }
        if self.sessions.is_empty() {
            return None;
        }
        let count = self.sessions.len();
        self.cursor %= count;
        let at = self.cursor;
        self.cursor = (self.cursor + 1) % count;
        let owner = &mut self.sessions[at];
        if owner.rebind_required {
            return None;
        }
        if owner.policy_revision != policy_revision {
            owner.effects.suspend(&mut owner.session, &mut self.io);
            self.uncertain_mutation |= owner.collect_accepted(now);
            self.io.retire_scope(owner.scope);
            owner.save_at = None;
            return None;
        }
        let result = owner
            .effects
            .run(&mut owner.session, None, owner.scope, &mut self.io, now);
        self.uncertain_mutation |= owner.collect_accepted(now);
        if result.is_err() {
            return None;
        }
        if owner.save_at.is_some_and(|at| now >= at) {
            owner.save_at = None;
            let result = owner.flush_values(runtime, shell);
            if result.is_err() {
                return None;
            }
        }
        if owner.dirty && owner.viewport_admitted {
            owner.publication().ok()
        } else {
            None
        }
    }
    pub fn delay_us(&self) -> Option<u64> {
        let now = timer::milliseconds();
        let sessions = self
            .sessions
            .iter()
            .filter(|s| !s.rebind_required)
            .filter_map(|s| s.session.next_deadline().into_iter().chain(s.save_at).min());
        sessions
            .chain(self.io.next_deadline_ms())
            .chain(
                self.studio
                    .as_ref()
                    .and_then(|s| s.tool.delay_ms(now))
                    .map(|d| now.saturating_add(d)),
            )
            .min()
            .map(|at| at.saturating_sub(now).saturating_mul(1000))
    }
    /// Hide the current prompt while a protected credential editor owns input.
    /// The pending I/O review itself remains queued and gets a fresh token later.
    pub fn defer_review(&mut self) -> Option<(u64, u64)> {
        self.review.take().map(|r| (r.token, r.scope.epoch))
    }
    pub fn review_change(&mut self) -> Option<ReviewChange> {
        let Some(pending) = self.io.review() else {
            return self
                .review
                .take()
                .map(|old| ReviewChange::Finish(old.token, old.scope.epoch));
        };
        if self
            .review
            .as_ref()
            .is_some_and(|r| r.scope == pending.scope && r.ticket == pending.ticket)
        {
            return None;
        }
        self.review_counter = self.review_counter.checked_add(1)?;
        use gen_app_contract::project_review::Transport as T;
        let transport = match pending.connection.transport {
            gen_studio::Transport::Http => T::Http,
            gen_studio::Transport::WebSocket => T::WebSocket,
            gen_studio::Transport::Mqtt311 => T::Mqtt311,
            gen_studio::Transport::Mqtt5 => T::Mqtt5,
            gen_studio::Transport::Tcp => T::Tcp,
            gen_studio::Transport::ModbusTcp => T::ModbusTcp,
        };
        let operation = match pending.request.kind {
            gen_studio::RequestKind::Http { method, .. } => {
                format!("Envoyer une requête HTTP {method:?}")
            }
            gen_studio::RequestKind::WebSocket { .. } => "Envoyer un message WebSocket".into(),
            gen_studio::RequestKind::Mqtt { .. } => "Publier un message MQTT".into(),
            gen_studio::RequestKind::Tcp { .. } => "Envoyer des données TCP".into(),
            gen_studio::RequestKind::Modbus {
                function,
                address,
                count,
                ..
            } => format!("Modbus fonction {function} · adresse {address} · {count} valeur(s)"),
        };
        let input_summary = match pending.input {
            gen_studio::Value::Text(v) => format!("Texte : {} caractères", v.chars().count()),
            gen_studio::Value::Array(v) => format!("Liste : {} éléments", v.len()),
            gen_studio::Value::Object(v) => format!("Objet : {} champs", v.len()),
            gen_studio::Value::Null => "Aucune donnée".into(),
            gen_studio::Value::Boolean(_) => "Une valeur logique".into(),
            _ => "Une valeur numérique".into(),
        };
        let review = gen_app_contract::project_review::Review {
            token: self.review_counter,
            epoch: pending.scope.epoch,
            app: pending.scope.application,
            project_revision: pending.scope.revision,
            request_id: u64::from(pending.request.id.0),
            host: pending.connection.host,
            port: pending.connection.port,
            transport,
            tls: pending.connection.tls,
            operation: Text::new(&operation).ok()?,
            input_summary: Text::new(&input_summary).ok()?,
        };
        if review.validate().is_err() {
            return None;
        }
        self.review = Some(PendingReview {
            token: review.token,
            scope: pending.scope,
            ticket: pending.ticket,
        });
        Some(ReviewChange::Show(Box::new(review)))
    }
    pub fn decide_review(
        &mut self,
        token: u64,
        epoch: u64,
        allow: bool,
        runtime: &Runtime,
        shell: &gen_shell::Shell,
    ) -> Result<(), AppError> {
        let pending = self
            .review
            .as_ref()
            .filter(|r| r.token == token && r.scope.epoch == epoch)
            .ok_or(AppError::StaleInstance)?;
        let (scope, ticket) = (pending.scope, pending.ticket);
        if allow {
            if epoch != service::epoch()
                || !service::operation_current()
                || !runtime.unlocked()
                || shell.policy().locked()
            {
                return Err(AppError::Locked);
            }
            let record = shell.applications().validate_instance(scope.instance)?;
            let current = self.sessions.iter().any(|s| {
                s.scope == scope && s.policy_revision == shell.policy().privacy_revision()
            }) || self.studio.as_ref().is_some_and(|s| {
                s.tool.preview_scope() == Some(scope)
                    && s.tool.preview_policy_revision() == Some(shell.policy().privacy_revision())
            });
            if record.id != scope.application
                || !current
                || !self
                    .io
                    .review()
                    .is_some_and(|r| r.scope == scope && r.ticket == ticket)
            {
                return Err(AppError::StaleInstance);
            }
            self.io
                .approve(scope, ticket)
                .map_err(|_| AppError::Denied)?;
        } else {
            self.io
                .deny(scope, ticket)
                .map_err(|_| AppError::StaleInstance)?;
        }
        self.review = None;
        Ok(())
    }
    pub fn closed(&self, id: AppId) -> bool {
        id == AppId::Studio && self.studio.as_ref().is_some_and(|s| s.tool.closed())
    }
    pub fn assistant_project(&self) -> Option<(AppInstanceId, &gen_studio::Project)> {
        self.studio
            .as_ref()
            .and_then(|s| s.tool.assistant_project().map(|p| (s.instance, p)))
    }
    pub fn apply_studio_commands(
        &mut self,
        project: [u8; 32],
        revision: u64,
        commands: &[gen_studio::Command],
        runtime: &mut Runtime,
        shell: &mut gen_shell::Shell,
        now: u64,
    ) -> Result<(Option<Publication>, authoring::ports::ProjectRevision), AppError> {
        let owner = self.studio.as_mut().ok_or(AppError::NotFound)?;
        let (scene, saved) = owner.tool.apply_commands_saved(
            project,
            revision,
            commands,
            studio::EditContext {
                runtime,
                shell,
                io: &mut self.io,
                now,
            },
        )?;
        Ok((
            scene.map(|scene| Publication {
                application: AppId::Studio,
                request: owner.request,
                scene,
                assets: None,
            }),
            authoring::ports::ProjectRevision {
                project: saved.id,
                revision: saved.revision,
                source_digest: saved.digest,
            },
        ))
    }
    pub fn publication_pending(&self) -> bool {
        self.sessions.iter().any(|s| s.publication_waiting)
            || self
                .studio
                .as_ref()
                .is_some_and(|s| s.tool.publication_pending())
    }
    pub fn assistant_authoring(
        &mut self,
        request: authoring::ports::Request,
        runtime: &mut Runtime,
        shell: &mut gen_shell::Shell,
        now: u64,
    ) -> Result<(Option<Publication>, authoring::ports::ResultEvent), AppError> {
        let owner = self.studio.as_mut().ok_or(AppError::NotFound)?;
        let (scene, result) = owner.tool.assistant_authoring(
            request,
            studio::EditContext {
                runtime,
                shell,
                io: &mut self.io,
                now,
            },
        )?;
        Ok((
            scene.map(|scene| Publication {
                application: AppId::Studio,
                request: owner.request,
                scene,
                assets: None,
            }),
            result,
        ))
    }
    pub fn assistant_navigate(
        &mut self,
        project: authoring::ports::ProjectRevision,
        page: gen_studio::Id,
        runtime: &mut Runtime,
        shell: &mut gen_shell::Shell,
        now: u64,
    ) -> Result<Option<Publication>, AppError> {
        let owner = self.studio.as_mut().ok_or(AppError::NotFound)?;
        let scene = owner.tool.assistant_navigate(
            project,
            page,
            studio::EditContext {
                runtime,
                shell,
                io: &mut self.io,
                now,
            },
        )?;
        Ok(scene.map(|scene| Publication {
            application: AppId::Studio,
            request: owner.request,
            scene,
            assets: None,
        }))
    }
    pub fn prepare_credential(
        &mut self,
        runtime: &mut Runtime,
        shell: &gen_shell::Shell,
        token: u64,
    ) -> Result<Option<gen_runtime::project_credentials::Authorization>, AppError> {
        let Some(owner) = self.studio.as_mut() else {
            return Ok(None);
        };
        let Some(request) = owner.tool.take_credential_request() else {
            return Ok(None);
        };
        if request.instance != owner.instance
            || request.epoch != owner.epoch
            || owner.epoch != service::epoch()
            || !service::operation_current()
            || runtime.data_scope() != Some(request.scope)
        {
            return Err(AppError::StaleInstance);
        }
        let source = owner
            .tool
            .assistant_project()
            .ok_or(AppError::StaleInstance)?;
        let canonical = zeroize::Zeroizing::new(gen_studio::codec::encode(source).map_err(map)?);
        if source.id != request.project.project
            || source.revision != request.project.revision
            || gen_crypto::digest(&canonical) != request.project.source_digest
        {
            return Err(AppError::StaleInstance);
        }
        let authorization = runtime.prepare_project_credential(
            shell.applications(),
            request.instance,
            source,
            request.connection,
            request.epoch,
            token,
        )?;
        let kind = match request.kind {
            gen_studio_app::CredentialKind::Basic => project_credentials::Kind::Basic,
            gen_studio_app::CredentialKind::Bearer => project_credentials::Kind::Bearer,
        };
        if authorization.request().kind != kind
            || authorization.request().scope.slot != request.slot
        {
            return Err(AppError::StaleInstance);
        }
        Ok(Some(authorization))
    }
    pub fn credential_project(
        &self,
        authorization: &gen_runtime::project_credentials::Authorization,
    ) -> Result<&gen_studio::Project, AppError> {
        if authorization.request().scope.application != AppId::Studio {
            return self.installed_credential_project(authorization);
        }
        let owner = self.studio.as_ref().ok_or(AppError::StaleInstance)?;
        let request = authorization.request();
        if request.scope.application != AppId::Studio
            || request.scope.instance != owner.instance
            || request.scope.epoch != owner.epoch
            || owner.epoch != service::epoch()
            || !service::operation_current()
        {
            return Err(AppError::StaleInstance);
        }
        let source = owner
            .tool
            .assistant_project()
            .ok_or(AppError::StaleInstance)?;
        if source.id != request.scope.project || source.revision != request.scope.revision {
            return Err(AppError::StaleInstance);
        }
        Ok(source)
    }
}
impl Hosted {
    fn publication(&mut self) -> Result<Publication, AppError> {
        self.session
            .prepare_projection(self.viewport)
            .map_err(map)?;
        let segments = self.session.projection_segments().map_err(map)?;
        self.generation = self.generation.checked_add(1).ok_or(AppError::Capacity)?;
        let begin = Begin {
            generation: self.generation,
            segments: segments as u8,
        };
        let scene = self.pool.publish(begin, |index, scene| {
            self.session
                .compose_segment(scene, self.viewport, usize::from(index))
                .map_err(map)
        });
        if scene.as_ref().is_err_and(|error| *error == AppError::Busy) {
            self.publication_waiting = true;
            return Err(AppError::Busy);
        }
        let scene = scene?;
        self.publication_waiting = false;
        self.dirty = false;
        Ok(Publication {
            application: self.scope.application,
            request: self.request,
            scene,
            assets: Some(self.assets.clone()),
        })
    }
}
fn initial_viewport() -> ViewportMetrics {
    ViewportMetrics {
        revision: 1,
        ..ViewportMetrics::legacy()
    }
}
fn bootstrap(application: AppId, title: Text<48>, request: u64) -> Result<Publication, AppError> {
    // The ordinary legacy scene bootstraps the existing viewport handshake.
    // Canvas and responsive content are emitted only after exact host metrics.
    let mut scene = AppScene {
        title,
        ..AppScene::default()
    };
    scene.nodes[0] = Some(scene::Node {
        id: 1,
        kind: scene::NodeKind::Label,
        x: 24,
        y: 24,
        width: 432,
        height: 56,
        text: Text::literal("Préparation de la vue…"),
        value: 0,
    });
    Ok(Publication {
        application,
        request,
        scene: Arc::new(SceneSet::from_segments(1, core::iter::once(scene))?),
        assets: None,
    })
}
fn map(error: gen_studio::Error) -> AppError {
    match error {
        gen_studio::Error::Capacity => AppError::Capacity,
        gen_studio::Error::Busy => AppError::Busy,
        gen_studio::Error::Denied => AppError::Denied,
        gen_studio::Error::Stale => AppError::StaleInstance,
        _ => AppError::Invalid,
    }
}
