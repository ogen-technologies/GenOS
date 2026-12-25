//! Authenticated key metadata and explicit mutations. Local staging precedes
//! submission; audit continuity is persisted before a page reaches the UI.
use super::*;
use gen_app_contract::key_portfolio::{self as model, AuditPin, Projection, Request, State};
use gen_hal::Platform;
use gen_system::account::DataScope;
mod pairing;
mod transfer;

const REQUEST_MICROS: u64 = 30_000_000;
type Metadata = model::Key;
enum Stage {
    Devices,
    DeviceRevoke,
    RecoverySetup,
    ReceiverSetup,
    RecoveryStatus,
    RecoveryRevoke,
    RecoveryActivate,
    History,
    Versions,
    Receivers,
    Operation,
    Audit,
    Keys,
    Mutation,
}
#[derive(Clone, Copy)]
struct StoredOperation {
    operation: [u8; 32],
    body_digest: [u8; 32],
    expected_revision: u64,
    committed_revision: Option<u64>,
}
struct Pending {
    request: Request,
    epoch: u64,
    scope: DataScope,
    began: u64,
    deadline: u64,
    pin: AuditPin,
    after: Option<[u8; 32]>,
    stage: Stage,
    job: gen_network::json::Job,
    operation: Option<StoredOperation>,
    recovery_publication: Option<[u8; 32]>,
}
pub(super) struct Wallet {
    pending: Option<Pending>,
    minimum_revision: u64,
    next: Option<[u8; 32]>,
    page_after: Option<[u8; 32]>,
    metadata: [Option<Metadata>; model::PAGE],
    scope: Option<DataScope>,
    epoch: u64,
    unknown: bool,
    history_cursor: AuditPin,
    history_next: Option<u64>,
    pairing: pairing::Pairing,
    transfer: transfer::Transfers,
}
impl Wallet {
    pub const fn new() -> Self {
        Self {
            pending: None,
            minimum_revision: 0,
            next: None,
            page_after: None,
            metadata: [const { None }; model::PAGE],
            scope: None,
            epoch: 0,
            unknown: false,
            history_cursor: AuditPin {
                sequence: 0,
                revision: 0,
                hash: [0; 32],
            },
            history_next: None,
            pairing: pairing::Pairing::new(),
            transfer: transfer::Transfers::new(),
        }
    }
    pub fn clear(&mut self) {
        *self = Self::new();
    }
    pub fn delay(&self) -> Option<u64> {
        (self.pending.is_some() || self.pairing.pending() || self.transfer.pending())
            .then_some(5_000)
    }
    fn cancel(&mut self, request: Request) {
        self.pairing.cancel(request);
        self.transfer.cancel(request);
        if self.pending.as_ref().is_some_and(|pending| {
            pending.request.generation == request.generation
                && pending.request.epoch == request.epoch
        }) {
            if self
                .pending
                .as_ref()
                .is_some_and(|pending| matches!(pending.stage, Stage::Mutation))
            {
                self.unknown = true;
            }
            self.pending = None;
        }
    }
    fn ensure(&mut self, runtime: &Runtime) -> Result<DataScope, AppError> {
        let scope = runtime.data_scope().ok_or(AppError::Locked)?;
        if !runtime.unlocked() || !matches!(scope, DataScope::Account(_)) || !operation_current() {
            self.clear();
            return Err(AppError::AccountRequired);
        }
        if self.scope != Some(scope) || self.epoch != epoch() {
            self.clear();
            self.scope = Some(scope);
            self.epoch = epoch();
        }
        Ok(scope)
    }
    fn remember(&mut self, projection: &Projection) {
        let model::Page::Keys(ref page) = projection.page else {
            return;
        };
        self.minimum_revision = projection.revision;
        self.next = page.next;
        self.metadata = core::array::from_fn(|index| page.items[index].clone());
        self.unknown = false;
    }
    fn error(&self, request: Request, error: AppError) -> Projection {
        Projection {
            revision: request.revision.max(self.minimum_revision),
            available: self.scope.is_some(),
            error: Some(error),
            pending_mutation: self.unknown,
            ..Projection::default()
        }
    }
}
impl Service {
    fn wallet_job(
        &mut self,
        method: gen_network::http_stream::Method,
        path: &str,
        body: Zeroizing<Vec<u8>>,
    ) -> Result<gen_network::json::Job, AppError> {
        let runtime = self.runtime.as_deref().ok_or(AppError::Unsupported)?;
        let token = self.cloud.bearer(runtime, &self.shell)?;
        let utc = platform::Active::status()
            .utc_seconds
            .ok_or(AppError::Unsupported)?;
        let mut seed = Zeroizing::new([0; 32]);
        gen_crypto::random(&mut *seed)?;
        let stream = self
            .network
            .application_stream(cloud::endpoint::IP, cloud::endpoint::PORT)?;
        gen_network::json::Job::tls_application(
            stream,
            gen_network::json::Endpoint {
                host: cloud::endpoint::HOST,
                port: cloud::endpoint::PORT,
                path,
                root: cloud::endpoint::ROOT,
                utc,
                method,
                bearer: Some(&token),
                max_response_bytes: gen_cloud::wallet::RESPONSE_BYTES,
            },
            gen_network::http::BrowserContext {
                origin: cloud::endpoint::AUDIENCE,
                application: "ogen-os-cloud-v1",
            },
            body,
            &mut seed,
        )
        .map_err(|_| AppError::Unsupported)
    }
    fn wallet_audit(&mut self, pin: AuditPin) -> Result<gen_network::json::Job, AppError> {
        self.wallet_job(
            gen_network::http_stream::Method::Get,
            &alloc::format!("/wallet/audit?after={}&limit=32", pin.sequence),
            Zeroizing::new(Vec::new()),
        )
    }
    pub(super) fn request_key_portfolio(&mut self, request: Request) {
        if request.command == model::Command::Cancel {
            self.wallet.cancel(request);
            return;
        }
        if pairing::handles(request.command) {
            self.request_pairing(request);
            return;
        }
        if transfer::handles(request.command)
            || request.command == model::Command::RetryPending
                && self.runtime.as_deref_mut().is_some_and(|runtime| {
                    runtime
                        .cloud_pending_mutation()
                        .ok()
                        .flatten()
                        .is_some_and(|operation| operation.path == "/wallet/portable-envelope")
                })
        {
            self.request_key_transfer(request);
            return;
        }
        let result = (|| {
            if request.generation == 0 || request.epoch == 0 {
                return Err(AppError::Invalid);
            }
            let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
            let scope = self.wallet.ensure(runtime)?;
            if self.wallet.pending.is_some()
                || self.wallet.pairing.pending()
                || self.wallet.transfer.pending()
            {
                return Err(AppError::Busy);
            }
            let _ = self.cloud.bearer(runtime, &self.shell)?;
            let began = timer::microseconds();
            let deadline = began.checked_add(REQUEST_MICROS).ok_or(AppError::Invalid)?;
            let pin = runtime.cloud_audit_pin()?;
            self.wallet.minimum_revision = self.wallet.minimum_revision.max(pin.revision);
            let after = match request.command {
                model::Command::Next(after) if self.wallet.next == Some(after) => Some(after),
                model::Command::Next(_) => return Err(AppError::StaleInstance),
                model::Command::Rotate { .. } | model::Command::Revoke { .. } => {
                    self.wallet.page_after
                }
                _ => None,
            };
            let mut stage = Stage::Audit;
            let retained = runtime.cloud_pending_mutation()?;
            let publication = if request.command == model::Command::Refresh && retained.is_none() {
                runtime.cloud_recovery_publication()?
            } else {
                None
            };
            let recovery_publication = publication.as_ref().map(|p| p.kit_digest);
            self.wallet.unknown = retained.is_some();
            let mut stored_operation = retained.as_ref().map(|p| StoredOperation {
                operation: p.operation,
                body_digest: p.body_digest,
                expected_revision: p.expected_revision,
                committed_revision: None,
            });
            let mutation = !matches!(
                request.command,
                model::Command::Refresh
                    | model::Command::Next(_)
                    | model::Command::Devices { .. }
                    | model::Command::History { .. }
                    | model::Command::Versions { .. }
                    | model::Command::RecoveryStatus
                    | model::Command::Receivers { .. }
            );
            let job = if let model::Command::History { after } = request.command {
                if after != 0 && self.wallet.history_next != Some(after) {
                    return Err(AppError::StaleInstance);
                }
                stage = Stage::History;
                let start = if after == 0 {
                    pin
                } else {
                    self.wallet.history_cursor
                };
                if start.sequence != after && after != 0 {
                    return Err(AppError::StaleInstance);
                }
                self.wallet_job(
                    gen_network::http_stream::Method::Get,
                    &gen_cloud::wallet::history::backward_path(start)?,
                    Zeroizing::new(Vec::new()),
                )?
            } else if let model::Command::Receivers { id, version, after } = request.command {
                self.wallet
                    .metadata
                    .iter()
                    .flatten()
                    .find(|key| {
                        key.id == id && key.version == version && key.state == State::Active
                    })
                    .ok_or(AppError::StaleInstance)?;
                stage = Stage::Receivers;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/devices/page",
                    gen_cloud::lifecycle::devices_request(after)?,
                )?
            } else if let model::Command::Versions { id, after } = request.command {
                stage = Stage::Versions;
                self.wallet_job(
                    gen_network::http_stream::Method::Get,
                    &gen_cloud::wallet::history::versions_path(id, after)?,
                    Zeroizing::new(Vec::new()),
                )?
            } else if matches!(
                request.command,
                model::Command::RecoveryStatus | model::Command::AbandonRecovery { .. }
            ) {
                if let model::Command::AbandonRecovery { digest } = request.command {
                    runtime.abandon_unverified_cloud_recovery(digest)?;
                }
                stage = Stage::RecoveryStatus;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/recovery/status",
                    Zeroizing::new(Vec::from(b"{}".as_slice())),
                )?
            } else if let model::Command::RevokeRecovery { epoch, digest } = request.command {
                stage = Stage::RecoveryRevoke;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/recovery/revoke",
                    gen_cloud::recovery::revoke(epoch, digest)?,
                )?
            } else if let model::Command::ActivateRecovery { epoch, digest } = request.command {
                stage = Stage::RecoveryActivate;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/recovery/activate",
                    gen_cloud::recovery::revoke(epoch, digest)?,
                )?
            } else if let model::Command::Devices { after } = request.command {
                stage = Stage::Devices;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/devices/page",
                    gen_cloud::lifecycle::devices_request(after)?,
                )?
            } else if let model::Command::RevokeDevice { id, epoch } = request.command {
                stage = Stage::DeviceRevoke;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/revoke",
                    gen_cloud::lifecycle::revoke_device(id, epoch)?,
                )?
            } else if request.command == model::Command::RetryPending {
                let old = retained.ok_or(AppError::NotFound)?;
                stage = Stage::Mutation;
                self.wallet_job(gen_network::http_stream::Method::Post, &old.path, old.body)?
            } else if mutation {
                if self.wallet.unknown || request.revision != self.wallet.minimum_revision {
                    return Err(AppError::StaleInstance);
                }
                let mut operation = [0; 32];
                gen_crypto::random(&mut operation)?;
                let (path, body) = match request.command {
                    model::Command::Revoke { id, version } => {
                        let key = self
                            .wallet
                            .metadata
                            .iter()
                            .flatten()
                            .find(|key| {
                                key.id == id && key.version == version && key.state == State::Active
                            })
                            .ok_or(AppError::StaleInstance)?;
                        (
                            "/wallet/revoke",
                            gen_cloud::wallet::revoke(operation, request.revision, key.id)?,
                        )
                    }
                    model::Command::Create(algorithm) => {
                        let mut id = [0; 32];
                        gen_crypto::random(&mut id)?;
                        let key = runtime.create_portable_portfolio_key(id, 1, algorithm)?;
                        let receiver = runtime.cloud_receiver()?;
                        (
                            "/wallet/portable",
                            gen_cloud::wallet::portable_put(
                                operation,
                                request.revision,
                                "create",
                                &key,
                                &receiver.public,
                            )?,
                        )
                    }
                    model::Command::Rotate { id, version } => {
                        let key = self
                            .wallet
                            .metadata
                            .iter()
                            .flatten()
                            .find(|key| {
                                key.id == id && key.version == version && key.state == State::Active
                            })
                            .ok_or(AppError::StaleInstance)?
                            .clone();
                        let version = key
                            .material_version
                            .checked_add(1)
                            .filter(|version| *version <= 256)
                            .ok_or(AppError::Capacity)?;
                        let replacement =
                            runtime.create_portable_portfolio_key(id, version, key.algorithm)?;
                        let receiver = runtime.cloud_receiver()?;
                        (
                            "/wallet/portable",
                            gen_cloud::wallet::portable_put(
                                operation,
                                request.revision,
                                "rotate",
                                &replacement,
                                &receiver.public,
                            )?,
                        )
                    }
                    _ => return Err(AppError::Invalid),
                };
                if !runtime.unlocked()
                    || runtime.data_scope() != Some(scope)
                    || !operation_current()
                {
                    return Err(AppError::StaleInstance);
                }
                runtime.prepare_cloud_mutation(operation, request.revision, path, &body)?;
                self.wallet.unknown = true;
                stored_operation = Some(StoredOperation {
                    operation,
                    body_digest: gen_crypto::digest(&body),
                    expected_revision: request.revision,
                    committed_revision: None,
                });
                stage = Stage::Mutation;
                self.wallet_job(gen_network::http_stream::Method::Post, path, body)?
            } else if let Some(old) = retained {
                stage = Stage::Operation;
                self.wallet_job(
                    gen_network::http_stream::Method::Get,
                    &gen_cloud::wallet::operation_path(old.operation),
                    Zeroizing::new(Vec::new()),
                )?
            } else if request.command == model::Command::Refresh {
                let DataScope::Account(account) = scope else {
                    return Err(AppError::AccountRequired);
                };
                let identity = runtime.cloud_identity()?;
                let receiver = runtime.cloud_receiver()?;
                let mut operation = [0; 32];
                gen_crypto::random(&mut operation)?;
                let message = gen_cloud::lifecycle::receiving_message(
                    cloud::endpoint::AUDIENCE,
                    account.0,
                    identity.device,
                    self.cloud.device_epoch()?,
                    operation,
                    &receiver.public,
                )?;
                let mut signature = runtime.sign_cloud_device_approval(&message)?;
                let body = gen_cloud::lifecycle::receiving_request(
                    operation,
                    &receiver.public,
                    &message,
                    &mut signature,
                )?;
                stage = Stage::ReceiverSetup;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/receiving",
                    body,
                )?
            } else if let Some(publication) = publication {
                stage = Stage::RecoverySetup;
                self.wallet_job(
                    gen_network::http_stream::Method::Post,
                    "/identity/recovery/install",
                    gen_cloud::recovery::publication(
                        &publication.kit,
                        &publication.message,
                        &publication.signature,
                    )?,
                )?
            } else {
                self.wallet_audit(pin)?
            };
            self.wallet.pending = Some(Pending {
                request,
                epoch: epoch(),
                scope,
                began,
                deadline,
                pin,
                after,
                stage,
                job,
                operation: stored_operation,
                recovery_publication,
            });
            Ok::<(), AppError>(())
        })();
        if let Err(error) = result {
            self.port.send(Event::KeyPortfolio(
                request,
                Box::new(self.wallet.error(request, error)),
            ));
        }
    }
    pub(super) fn poll_key_portfolio(&mut self) {
        self.poll_pairing();
        self.poll_key_transfer();
        let Some(mut pending) = self.wallet.pending.take() else {
            return;
        };
        let now = timer::microseconds();
        let valid = self.runtime.as_deref().is_some_and(|runtime| {
            runtime.unlocked() && runtime.data_scope() == Some(pending.scope)
        });
        if !valid
            || self.shell.policy().locked()
            || pending.epoch != epoch()
            || !operation_current()
        {
            self.wallet.clear();
            return;
        }
        if now < pending.began || now >= pending.deadline {
            self.finish_wallet_error(pending, AppError::StaleInstance);
            return;
        }
        if self
            .runtime
            .as_deref()
            .is_none_or(|runtime| !self.cloud.session_current(runtime, &self.shell))
        {
            self.finish_wallet_error(pending, AppError::AccountRequired);
            return;
        }
        let Some(result) = pending.job.poll() else {
            self.wallet.pending = Some(pending);
            return;
        };
        let result = result.map_err(|_| AppError::Unsupported).and_then(|bytes| {
            if pending.epoch != epoch() || !operation_current() {
                return Err(AppError::StaleInstance);
            }
            match pending.stage {
                Stage::ReceiverSetup => {
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    let identity = runtime.cloud_identity()?;
                    let receiver = runtime.cloud_receiver()?;
                    gen_cloud::lifecycle::receiving_registered(
                        &bytes,
                        identity.device,
                        self.cloud.device_epoch()?,
                        gen_crypto::digest(&receiver.public),
                    )?;
                    if let Some(publication) = runtime.cloud_recovery_publication()? {
                        pending.recovery_publication = Some(publication.kit_digest);
                        pending.job = self.wallet_job(
                            gen_network::http_stream::Method::Post,
                            "/identity/recovery/install",
                            gen_cloud::recovery::publication(
                                &publication.kit,
                                &publication.message,
                                &publication.signature,
                            )?,
                        )?;
                        pending.stage = Stage::RecoverySetup;
                    } else {
                        pending.job = self.wallet_audit(pending.pin)?;
                        pending.stage = Stage::Audit;
                    }
                    Ok(None)
                }
                Stage::History => {
                    let model::Command::History { after } = pending.request.command else {
                        return Err(AppError::Invalid);
                    };
                    let start = if after == 0 {
                        pending.pin
                    } else {
                        self.wallet.history_cursor
                    };
                    let (history, cursor) =
                        gen_cloud::wallet::history::backward_page(&bytes, start)?;
                    self.wallet.history_cursor = cursor;
                    self.wallet.history_next = history.next;
                    Ok(Some(Projection {
                        available: true,
                        revision: self.wallet.minimum_revision,
                        audit_head: pending.pin.hash,
                        page: model::Page::History(history),
                        pending_mutation: self.wallet.unknown,
                        ..Projection::default()
                    }))
                }
                Stage::Versions => {
                    let model::Command::Versions { id, after } = pending.request.command else {
                        return Err(AppError::Invalid);
                    };
                    let versions = gen_cloud::wallet::history::versions(&bytes, id, after)?;
                    Ok(Some(Projection {
                        available: true,
                        revision: self.wallet.minimum_revision,
                        audit_head: pending.pin.hash,
                        page: model::Page::Versions(versions),
                        pending_mutation: self.wallet.unknown,
                        ..Projection::default()
                    }))
                }
                Stage::Receivers => {
                    let model::Command::Receivers { id, version, .. } = pending.request.command
                    else {
                        return Err(AppError::Invalid);
                    };
                    let devices = gen_cloud::lifecycle::devices_page(&bytes)?;
                    Ok(Some(Projection {
                        available: true,
                        revision: self.wallet.minimum_revision,
                        audit_head: pending.pin.hash,
                        page: model::Page::Receivers(model::ReceiverPage {
                            key: id,
                            version,
                            devices,
                        }),
                        pending_mutation: self.wallet.unknown,
                        ..Projection::default()
                    }))
                }
                Stage::RecoveryRevoke => {
                    let model::Command::RevokeRecovery { epoch, digest } = pending.request.command
                    else {
                        return Err(AppError::Invalid);
                    };
                    gen_cloud::recovery::revoked(&bytes, epoch, digest)?;
                    self.runtime
                        .as_deref_mut()
                        .ok_or(AppError::Unsupported)?
                        .mark_cloud_recovery_revoked(digest)?;
                    pending.stage = Stage::RecoveryStatus;
                    pending.job = self.wallet_job(
                        gen_network::http_stream::Method::Post,
                        "/identity/recovery/status",
                        Zeroizing::new(Vec::from(b"{}".as_slice())),
                    )?;
                    Ok(None)
                }
                Stage::RecoveryActivate => {
                    let model::Command::ActivateRecovery { epoch, digest } =
                        pending.request.command
                    else {
                        return Err(AppError::Invalid);
                    };
                    gen_cloud::recovery::activated(&bytes, epoch, digest)?;
                    pending.stage = Stage::RecoveryStatus;
                    pending.job = self.wallet_job(
                        gen_network::http_stream::Method::Post,
                        "/identity/recovery/status",
                        Zeroizing::new(Vec::from(b"{}".as_slice())),
                    )?;
                    Ok(None)
                }
                Stage::RecoveryStatus => {
                    let mut recovery = gen_cloud::recovery::status(&bytes)?;
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    if !recovery.server_active && recovery.server_epoch > 0 {
                        runtime.mark_cloud_recovery_revoked(recovery.server_digest)?;
                    }
                    recovery.local =
                        runtime
                            .cloud_recovery_status()?
                            .map(|r| model::RecoveryMetadata {
                                epoch: r.epoch,
                                kit_digest: r.kit_digest,
                                owner_anchor: r.owner_anchor,
                                verified_local: r.verified,
                            });
                    Ok(Some(Projection {
                        available: true,
                        revision: self.wallet.minimum_revision,
                        audit_head: pending.pin.hash,
                        recovery: recovery.local,
                        page: model::Page::Recovery(recovery),
                        pending_mutation: self.wallet.unknown,
                        ..Projection::default()
                    }))
                }
                Stage::DeviceRevoke => {
                    gen_cloud::lifecycle::revoked(&bytes)?;
                    pending.job = self.wallet_job(
                        gen_network::http_stream::Method::Post,
                        "/identity/devices/page",
                        gen_cloud::lifecycle::devices_request(None)?,
                    )?;
                    pending.stage = Stage::Devices;
                    Ok(None)
                }
                Stage::Devices => {
                    let devices = gen_cloud::lifecycle::devices_page(&bytes)?;
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    Ok(Some(Projection {
                        available: true,
                        revision: self.wallet.minimum_revision.max(pending.pin.revision),
                        audit_head: pending.pin.hash,
                        page: model::Page::Devices(devices),
                        pending_mutation: runtime.cloud_pending_mutation()?.is_some(),
                        recovery: runtime.cloud_recovery_status()?.map(|r| {
                            model::RecoveryMetadata {
                                epoch: r.epoch,
                                kit_digest: r.kit_digest,
                                owner_anchor: r.owner_anchor,
                                verified_local: r.verified,
                            }
                        }),
                        ..Projection::default()
                    }))
                }
                Stage::RecoverySetup => {
                    let digest = pending.recovery_publication.ok_or(AppError::Storage)?;
                    if gen_cloud::recovery::publication_result(&bytes, digest)? {
                        self.runtime
                            .as_deref_mut()
                            .ok_or(AppError::Unsupported)?
                            .mark_cloud_recovery_published(digest)?;
                    }
                    pending.job = self.wallet_audit(pending.pin)?;
                    pending.stage = Stage::Audit;
                    Ok(None)
                }
                Stage::Operation => {
                    let operation = pending.operation.as_mut().ok_or(AppError::Storage)?;
                    let revision = gen_cloud::wallet::operation_result(
                        &bytes,
                        operation.operation,
                        operation.body_digest,
                        operation.expected_revision,
                    )?
                    .ok_or(AppError::Busy)?;
                    operation.committed_revision = Some(revision);
                    self.wallet.minimum_revision = self.wallet.minimum_revision.max(revision);
                    pending.job = self.wallet_audit(pending.pin)?;
                    pending.stage = Stage::Audit;
                    Ok(None)
                }
                Stage::Mutation => {
                    let operation = pending.operation.as_mut().ok_or(AppError::Storage)?;
                    let revision =
                        gen_cloud::wallet::mutation_revision(&bytes, operation.expected_revision)?;
                    operation.committed_revision = Some(revision);
                    self.wallet.minimum_revision = self.wallet.minimum_revision.max(revision);
                    // A failed audit/page refresh must not make Confirm look
                    // like permission to create another key after this write.
                    self.wallet.unknown = true;
                    pending.job = self.wallet_audit(pending.pin)?;
                    pending.stage = Stage::Audit;
                    Ok(None)
                }
                Stage::Audit => {
                    let pin = gen_cloud::wallet::audit(&bytes, pending.pin)?;
                    let next = gen_cloud::wallet::audit_next(&bytes)?;
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    runtime.save_cloud_audit_pin(pin)?;
                    pending.pin = pin;
                    if next.is_some() {
                        pending.job = self.wallet_audit(pin)?;
                    } else {
                        pending.job = self.wallet_job(
                            gen_network::http_stream::Method::Get,
                            &gen_cloud::wallet::list_path(pending.after),
                            Zeroizing::new(Vec::new()),
                        )?;
                        pending.stage = Stage::Keys;
                    }
                    Ok(None)
                }
                Stage::Keys => {
                    let mut projection = gen_cloud::wallet::page(
                        &bytes,
                        self.wallet.minimum_revision.max(pending.pin.revision),
                    )?;
                    if projection.revision > pending.pin.revision {
                        pending.job = self.wallet_audit(pending.pin)?;
                        pending.stage = Stage::Audit;
                        return Ok(None);
                    }
                    if projection.audit_head != pending.pin.hash {
                        return Err(AppError::Authentication);
                    }
                    let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                    if pending.operation.is_some()
                        && let Some(journal) = runtime.cloud_pending_mutation()?
                        && journal.path == "/wallet/portable"
                    {
                        let envelope = gen_cloud::wallet::portable::staged(&journal.body)?;
                        let identity = runtime.cloud_identity()?;
                        if envelope.signer != identity.public_key {
                            return Err(AppError::Authentication);
                        }
                        runtime.import_portable_portfolio_key(&envelope, &identity.public_key)?;
                    }
                    if let model::Page::Keys(ref mut page) = projection.page {
                        for key in page.items.iter_mut().flatten() {
                            key.local = match runtime.verify_portable_portfolio_key(
                                key.id,
                                key.material_version,
                                key.algorithm,
                            ) {
                                Ok(fingerprint) if fingerprint == key.fingerprint => {
                                    model::LocalKeyState::Available
                                }
                                Ok(_) => return Err(AppError::Authentication),
                                Err(AppError::NotFound) => model::LocalKeyState::Absent,
                                Err(error) => return Err(error),
                            };
                        }
                    }
                    if let Some(operation) = pending.operation {
                        runtime.confirm_cloud_mutation(
                            operation.operation,
                            operation.body_digest,
                            operation.committed_revision.ok_or(AppError::Busy)?,
                        )?;
                    }
                    projection.pending_mutation = runtime.cloud_pending_mutation()?.is_some();
                    projection.recovery =
                        runtime
                            .cloud_recovery_status()?
                            .map(|r| model::RecoveryMetadata {
                                epoch: r.epoch,
                                kit_digest: r.kit_digest,
                                owner_anchor: r.owner_anchor,
                                verified_local: r.verified,
                            });
                    self.wallet.remember(&projection);
                    self.wallet.page_after = pending.after;
                    Ok(Some(projection))
                }
            }
        });
        match result {
            Ok(Some(projection)) => self
                .port
                .send(Event::KeyPortfolio(pending.request, Box::new(projection))),
            Ok(None) => self.wallet.pending = Some(pending),
            Err(error) => self.finish_wallet_error(pending, error),
        }
    }
    fn finish_wallet_error(&mut self, pending: Pending, error: AppError) {
        if matches!(pending.stage, Stage::Mutation) {
            self.wallet.unknown = true;
        }
        self.port.send(Event::KeyPortfolio(
            pending.request,
            Box::new(self.wallet.error(pending.request, error)),
        ));
    }
}
