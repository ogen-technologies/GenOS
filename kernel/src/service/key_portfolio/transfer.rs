//! Explicit per-key sharing/import. No raw key, proposed receiver or unknown
//! signer can cross the supervisor boundary. One journaled operation at a time.
use super::*;
use gen_crypto::{PortableEnvelope, RecipientPublic};
pub(super) const fn handles(command: model::Command) -> bool {
    matches!(
        command,
        model::Command::ShareKey { .. } | model::Command::ImportKey { .. }
    )
}
#[derive(Clone, Copy)]
struct Need {
    id: [u8; 32],
    version: u32,
    digest: [u8; 32],
}
#[derive(Clone, Copy)]
struct Target {
    id: [u8; 32],
    epoch: u64,
    digest: [u8; 32],
}
#[derive(Clone, Copy)]
enum Step {
    Receiver,
    Recovery,
    Import,
    Signer,
    Commit,
}
enum Next {
    Post(&'static str, Zeroizing<Vec<u8>>),
    Finish(StoredOperation),
}
struct Flow {
    key: Option<model::Key>,
    id: [u8; 32],
    version: u16,
    account: [u8; 32],
    envelope: Option<PortableEnvelope>,
    target: Option<Target>,
    needs: Vec<Need>,
    receivers: Vec<RecipientPublic>,
    index: usize,
    step: Step,
    operation: Option<StoredOperation>,
    chain: Vec<gen_cloud::signers::SignerPackage>,
    admitting_receiver: Option<RecipientPublic>,
}
struct PendingTransfer {
    request: Request,
    scope: DataScope,
    epoch: u64,
    began: u64,
    deadline: u64,
    job: gen_network::json::Job,
    flow: Flow,
}
pub(super) struct Transfers {
    pending: Option<Box<PendingTransfer>>,
}
impl Transfers {
    pub const fn new() -> Self {
        Self { pending: None }
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn cancel(&mut self, request: Request) {
        if self.pending.as_ref().is_some_and(|p| {
            p.request.generation == request.generation && p.request.epoch == request.epoch
        }) {
            self.pending = None;
        }
    }
}
fn package_request(id: [u8; 32]) -> Result<Zeroizing<Vec<u8>>, AppError> {
    gen_cloud::lifecycle::device_keys_request(id)
}
fn current_operation() -> Result<(), AppError> {
    if operation_current() {
        Ok(())
    } else {
        Err(AppError::StaleInstance)
    }
}
fn package(
    bytes: &[u8],
    id: [u8; 32],
) -> Result<Option<gen_cloud::signers::SignerPackage>, AppError> {
    let mut page = gen_cloud::signers::parse(bytes)?;
    if page.next.is_some() || page.items[1].is_some() {
        return Err(AppError::Invalid);
    }
    let item = page.items[0].take();
    if item.as_ref().is_some_and(|item| item.id != id) {
        return Err(AppError::Authentication);
    }
    Ok(item)
}
impl Flow {
    fn share(
        runtime: &mut Runtime,
        key: model::Key,
        target: Target,
    ) -> Result<(Self, Next), AppError> {
        let gen_system::account::Session::Account(account) = runtime.session() else {
            return Err(AppError::AccountRequired);
        };
        if runtime.cloud_identity()?.device == target.id || target.epoch == 0 {
            return Err(AppError::Denied);
        }
        let envelope = runtime.local_portable_portfolio_key(key.id, key.material_version)?;
        if envelope.descriptor.fingerprint != key.fingerprint
            || envelope.envelope_revision != u32::from(key.envelope_revision)
            || runtime.verify_portable_portfolio_key(key.id, key.material_version, key.algorithm)?
                != key.fingerprint
        {
            return Err(AppError::StaleInstance);
        }
        let mut needs: Vec<Need> = envelope
            .recipients
            .iter()
            .map(|r| Need {
                id: r.id,
                version: r.key_version,
                digest: r.public_digest,
            })
            .collect();
        if let Some(existing) = needs.iter().find(|n| n.id == target.id) {
            if existing.digest != target.digest {
                return Err(AppError::Authentication);
            }
        } else {
            if needs.len() >= 16 {
                return Err(AppError::Capacity);
            }
            needs.push(Need {
                id: target.id,
                version: 1,
                digest: target.digest,
            });
        }
        let first = needs.first().ok_or(AppError::Invalid)?.id;
        let id = key.id;
        let version = key.version;
        Ok((
            Self {
                key: Some(key),
                id,
                version,
                account: account.0,
                envelope: Some(envelope),
                target: Some(target),
                needs,
                receivers: Vec::with_capacity(16),
                index: 0,
                step: Step::Receiver,
                operation: None,
                chain: Vec::new(),
                admitting_receiver: None,
            },
            Next::Post("/identity/devices/keys", package_request(first)?),
        ))
    }
    fn read(
        runtime: &mut Runtime,
        key: Option<model::Key>,
        old: Option<gen_runtime::cloud::journal::PendingMutation>,
        revision: u64,
    ) -> Result<(Self, Next), AppError> {
        let gen_system::account::Session::Account(account) = runtime.session() else {
            return Err(AppError::AccountRequired);
        };
        let (id, version, stored, body) = if let Some(old) = old {
            let (id, version) = gen_cloud::wallet::portable::read_identity(&old.body)?;
            (
                id,
                version,
                StoredOperation {
                    operation: old.operation,
                    body_digest: old.body_digest,
                    expected_revision: old.expected_revision,
                    committed_revision: None,
                },
                old.body,
            )
        } else {
            let key = key.as_ref().ok_or(AppError::StaleInstance)?;
            let mut operation = [0; 32];
            gen_crypto::random(&mut operation)?;
            let body = gen_cloud::wallet::portable::read(operation, revision, key.id, key.version)?;
            current_operation()?;
            runtime.prepare_cloud_mutation(
                operation,
                revision,
                "/wallet/portable-envelope",
                &body,
            )?;
            (
                key.id,
                key.version,
                StoredOperation {
                    operation,
                    body_digest: gen_crypto::digest(&body),
                    expected_revision: revision,
                    committed_revision: None,
                },
                body,
            )
        };
        Ok((
            Self {
                key,
                id,
                version,
                account: account.0,
                envelope: None,
                target: None,
                needs: Vec::new(),
                receivers: Vec::new(),
                index: 0,
                step: Step::Import,
                operation: Some(stored),
                chain: Vec::new(),
                admitting_receiver: None,
            },
            Next::Post("/wallet/portable-envelope", body),
        ))
    }
    fn advance(
        &mut self,
        runtime: &mut Runtime,
        bytes: &[u8],
        revision: u64,
    ) -> Result<Next, AppError> {
        match self.step {
            Step::Receiver => {
                let need = *self.needs.get(self.index).ok_or(AppError::Invalid)?;
                let Some(item) = package(bytes, need.id)? else {
                    self.step = Step::Recovery;
                    return Ok(Next::Post(
                        "/identity/recovery/status",
                        Zeroizing::new(Vec::from(b"{}".as_slice())),
                    ));
                };
                let is_target = self.target.is_some_and(|t| t.id == item.id);
                if !item.active {
                    if is_target {
                        return Err(AppError::Denied);
                    }
                    return self.next_receiver(runtime, revision);
                }
                let recipient = item.recipient().ok_or(AppError::Denied)?;
                if recipient.key_version != need.version
                    || gen_crypto::digest(&recipient.public) != need.digest
                {
                    return Err(AppError::Authentication);
                }
                let recipient = RecipientPublic {
                    id: recipient.id,
                    key_version: recipient.key_version,
                    public: recipient.public.clone(),
                };
                if is_target {
                    let target = self.target.ok_or(AppError::Invalid)?;
                    if item.epoch != target.epoch
                        || gen_crypto::digest(&recipient.public) != target.digest
                    {
                        return Err(AppError::StaleInstance);
                    }
                    if runtime.cloud_signer_known(&item.public)? {
                        item.verify_receiving_binding(self.account, cloud::endpoint::AUDIENCE)?;
                        self.receivers.push(recipient);
                        return self.next_receiver(runtime, revision);
                    }
                    self.admitting_receiver = Some(recipient);
                    self.chain.push(item);
                    self.admit_chain(runtime, revision)
                } else {
                    self.receivers.push(recipient);
                    self.next_receiver(runtime, revision)
                }
            }
            Step::Recovery => {
                let need = *self.needs.get(self.index).ok_or(AppError::Invalid)?;
                self.receivers.push(gen_cloud::recovery::recipient(
                    bytes,
                    need.id,
                    need.version,
                )?);
                self.next_receiver(runtime, revision)
            }
            Step::Import => {
                let stored = self.operation.as_mut().ok_or(AppError::Invalid)?;
                let committed =
                    gen_cloud::wallet::mutation_revision(bytes, stored.expected_revision)?;
                stored.committed_revision = Some(committed);
                let downloaded = gen_cloud::wallet::portable::downloaded(
                    bytes,
                    self.account,
                    self.id,
                    self.version,
                )?;
                if self.key.as_ref().is_some_and(|key| {
                    key.fingerprint != downloaded.key.fingerprint
                        || key.material_version != downloaded.key.material_version
                        || key.envelope_revision != downloaded.key.envelope_revision
                }) {
                    return Err(AppError::StaleInstance);
                }
                if downloaded.envelope.encode()?.len() > gen_crypto::MAX_RECORD {
                    return Err(AppError::Capacity);
                }
                self.key = Some(downloaded.key);
                self.envelope = Some(downloaded.envelope);
                let signer = self
                    .envelope
                    .as_ref()
                    .ok_or(AppError::Invalid)?
                    .signer
                    .as_slice();
                if runtime.cloud_signer_known(signer)? {
                    return self.finish_import(runtime);
                }
                self.step = Step::Signer;
                Ok(Next::Post(
                    "/identity/devices/keys",
                    package_request(gen_crypto::digest(signer))?,
                ))
            }
            Step::Signer => {
                let expected = self
                    .chain
                    .last()
                    .and_then(|package| package.approving_public())
                    .map_or_else(
                        || {
                            self.envelope
                                .as_ref()
                                .map(|e| gen_crypto::digest(&e.signer))
                        },
                        |parent| Some(gen_crypto::digest(parent)),
                    )
                    .ok_or(AppError::Invalid)?;
                let item = package(bytes, expected)?.ok_or(AppError::Authentication)?;
                if self.chain.len() >= 8 || self.chain.iter().any(|known| known.id == item.id) {
                    return Err(AppError::Capacity);
                }
                self.chain.push(item);
                self.admit_chain(runtime, revision)
            }
            Step::Commit => {
                let mut stored = self.operation.ok_or(AppError::Invalid)?;
                stored.committed_revision = Some(gen_cloud::wallet::mutation_revision(
                    bytes,
                    stored.expected_revision,
                )?);
                Ok(Next::Finish(stored))
            }
        }
    }
    fn admit_chain(&mut self, runtime: &mut Runtime, revision: u64) -> Result<Next, AppError> {
        while let Some(item) = self.chain.last() {
            if (self.admitting_receiver.is_none() || self.chain.len() > 1)
                && runtime.cloud_signer_known(&item.public)?
            {
                self.chain.pop();
                continue;
            }
            let parent = if let Some(parent) = item.approving_public() {
                parent.to_vec()
            } else {
                gen_crypto::RecoveryKit::decode(&runtime.export_cloud_recovery_kit()?)?
                    .authentication_public
            };
            if !runtime.cloud_signer_known(&parent)? {
                if self.chain.len() >= 8 || self.chain.iter().any(|known| known.public == parent) {
                    return Err(AppError::Capacity);
                }
                self.step = Step::Signer;
                return Ok(Next::Post(
                    "/identity/devices/keys",
                    package_request(gen_crypto::digest(&parent))?,
                ));
            }
            item.admit(self.account, cloud::endpoint::AUDIENCE, &parent)?;
            if self.admitting_receiver.is_some() && self.chain.len() == 1 {
                item.verify_receiving_binding(self.account, cloud::endpoint::AUDIENCE)?;
            }
            current_operation()?;
            runtime.retain_cloud_signer(&item.public)?;
            self.chain.pop();
        }
        if let Some(receiver) = self.admitting_receiver.take() {
            self.receivers.push(receiver);
            self.next_receiver(runtime, revision)
        } else {
            self.finish_import(runtime)
        }
    }
    fn next_receiver(&mut self, runtime: &mut Runtime, revision: u64) -> Result<Next, AppError> {
        self.index += 1;
        if let Some(need) = self.needs.get(self.index) {
            self.step = Step::Receiver;
            return Ok(Next::Post(
                "/identity/devices/keys",
                package_request(need.id)?,
            ));
        }
        let old = self.envelope.as_ref().ok_or(AppError::Invalid)?;
        let next = runtime.rewrap_portable_portfolio_key(old, &old.signer, &self.receivers)?;
        if next.encode()?.len() > gen_crypto::MAX_RECORD {
            return Err(AppError::Capacity);
        }
        let mut operation = [0; 32];
        gen_crypto::random(&mut operation)?;
        let receiving = runtime.cloud_receiver()?;
        let body = gen_cloud::wallet::portable::rewrap(
            operation,
            revision,
            self.key.as_ref().ok_or(AppError::Invalid)?,
            &next,
            &receiving.public,
        )?;
        current_operation()?;
        runtime.prepare_cloud_mutation(operation, revision, "/wallet/portable", &body)?;
        self.operation = Some(StoredOperation {
            operation,
            body_digest: gen_crypto::digest(&body),
            expected_revision: revision,
            committed_revision: None,
        });
        self.step = Step::Commit;
        Ok(Next::Post("/wallet/portable", body))
    }
    fn finish_import(&mut self, runtime: &mut Runtime) -> Result<Next, AppError> {
        let envelope = self.envelope.as_ref().ok_or(AppError::Invalid)?;
        if !runtime.cloud_signer_known(&envelope.signer)? {
            return Err(AppError::Authentication);
        }
        current_operation()?;
        let fingerprint = runtime.import_portable_portfolio_key(envelope, &envelope.signer)?;
        if fingerprint != self.key.as_ref().ok_or(AppError::Invalid)?.fingerprint {
            return Err(AppError::Authentication);
        }
        Ok(Next::Finish(self.operation.ok_or(AppError::Invalid)?))
    }
}
impl Service {
    pub(super) fn request_key_transfer(&mut self, request: Request) {
        let result = (|| {
            let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
            let scope = self.wallet.ensure(runtime)?;
            if request.generation == 0
                || request.epoch == 0
                || self.wallet.pending.is_some()
                || self.wallet.pairing.pending()
                || self.wallet.transfer.pending()
            {
                return Err(AppError::Busy);
            }
            let _ = self.cloud.bearer(runtime, &self.shell)?;
            let old = runtime.cloud_pending_mutation()?;
            if old.is_some() && request.command != model::Command::RetryPending {
                return Err(AppError::Busy);
            }
            let (flow, next) = match request.command {
                model::Command::ShareKey {
                    id,
                    version,
                    device,
                    device_epoch,
                    receiving_fingerprint,
                } => {
                    if request.revision != self.wallet.minimum_revision {
                        return Err(AppError::StaleInstance);
                    }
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
                    Flow::share(
                        runtime,
                        key,
                        Target {
                            id: device,
                            epoch: device_epoch,
                            digest: receiving_fingerprint,
                        },
                    )?
                }
                model::Command::ImportKey { id, version } => {
                    if request.revision != self.wallet.minimum_revision {
                        return Err(AppError::StaleInstance);
                    }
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
                    if !key.importable {
                        return Err(AppError::Denied);
                    }
                    Flow::read(runtime, Some(key), None, request.revision)?
                }
                model::Command::RetryPending => {
                    let old = old.ok_or(AppError::NotFound)?;
                    if old.path != "/wallet/portable-envelope" {
                        return Err(AppError::Invalid);
                    }
                    Flow::read(runtime, None, Some(old), request.revision)?
                }
                _ => return Err(AppError::Invalid),
            };
            self.wallet.unknown = runtime.cloud_pending_mutation()?.is_some();
            let Next::Post(path, body) = next else {
                return Err(AppError::Invalid);
            };
            let began = timer::microseconds();
            let deadline = began.checked_add(REQUEST_MICROS).ok_or(AppError::Invalid)?;
            let job = self.wallet_job(gen_network::http_stream::Method::Post, path, body)?;
            self.wallet.transfer.pending = Some(Box::new(PendingTransfer {
                request,
                scope,
                epoch: epoch(),
                began,
                deadline,
                job,
                flow,
            }));
            Ok(())
        })();
        if let Err(error) = result {
            self.port.send(Event::KeyPortfolio(
                request,
                Box::new(self.wallet.error(request, error)),
            ));
        }
    }
    pub(super) fn poll_key_transfer(&mut self) {
        let Some(mut pending) = self.wallet.transfer.pending.take() else {
            return;
        };
        let now = timer::microseconds();
        if !operation_current()
            || pending.epoch != epoch()
            || self.shell.policy().locked()
            || self.runtime.as_deref().is_none_or(|runtime| {
                !runtime.unlocked() || runtime.data_scope() != Some(pending.scope)
            })
        {
            return;
        }
        let result = if now < pending.began || now >= pending.deadline {
            Some(Err(AppError::StaleInstance))
        } else if self
            .runtime
            .as_deref()
            .is_none_or(|runtime| !self.cloud.session_current(runtime, &self.shell))
        {
            Some(Err(AppError::AccountRequired))
        } else {
            pending.job.poll().map(|response| {
                response
                    .map_err(|_| AppError::Unsupported)
                    .and_then(|bytes| {
                        pending.flow.advance(
                            self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?,
                            &bytes,
                            self.wallet.minimum_revision,
                        )
                    })
            })
        };
        let Some(result) = result else {
            self.wallet.transfer.pending = Some(pending);
            return;
        };
        if !operation_current() || pending.epoch != epoch() {
            return;
        }
        self.wallet.unknown = self.runtime.as_deref_mut().is_none_or(|runtime| {
            match runtime.cloud_pending_mutation() {
                Ok(pending) => pending.is_some(),
                Err(_) => true,
            }
        });
        let request = pending.request;
        let advanced = (|| match result? {
            Next::Post(path, body) => {
                pending.job =
                    self.wallet_job(gen_network::http_stream::Method::Post, path, body)?;
                Ok(Some(pending))
            }
            Next::Finish(operation) => {
                let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                let pin = runtime.cloud_audit_pin()?;
                self.wallet.minimum_revision = self
                    .wallet
                    .minimum_revision
                    .max(operation.committed_revision.ok_or(AppError::Busy)?);
                let job = self.wallet_audit(pin)?;
                self.wallet.pending = Some(super::Pending {
                    request: pending.request,
                    epoch: pending.epoch,
                    scope: pending.scope,
                    began: pending.began,
                    deadline: pending.deadline,
                    pin,
                    after: self.wallet.page_after,
                    stage: Stage::Audit,
                    job,
                    operation: Some(operation),
                    recovery_publication: None,
                });
                Ok(None)
            }
        })();
        match advanced {
            Ok(Some(pending)) => self.wallet.transfer.pending = Some(pending),
            Ok(None) => {}
            Err(error) => self.port.send(Event::KeyPortfolio(
                request,
                Box::new(self.wallet.error(request, error)),
            )),
        }
    }
}
