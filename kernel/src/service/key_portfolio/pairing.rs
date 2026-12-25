//! Supervisor-owned, bounded two-device enrollment. Every action uses the same
//! admitted HTTPS context; rendezvous tickets stay in encrypted profile storage.
use super::*;
use gen_runtime::cloud::PairingAttempt;

pub(super) const fn handles(command: model::Command) -> bool {
    matches!(
        command,
        model::Command::BeginEnrollment { .. }
            | model::Command::ReviewEnrollment { .. }
            | model::Command::ApproveEnrollment { .. }
            | model::Command::PollEnrollment
    )
}
enum Stage {
    Challenge,
    Propose,
    Status,
    Complete,
    Review {
        code: gen_app_contract::Text<32>,
        operation: [u8; 32],
    },
    Approve,
}
struct Pending {
    request: Request,
    scope: DataScope,
    epoch: u64,
    began: u64,
    deadline: u64,
    authenticated: bool,
    stage: Stage,
    job: gen_network::json::Job,
    attempt: Option<Box<PairingAttempt>>,
    proposal: Option<Box<gen_cloud::pairing::Proposal>>,
    review: Option<Box<gen_cloud::pairing::Review>>,
}
pub(super) struct Pairing {
    pending: Option<Pending>,
    review: Option<(Request, Box<gen_cloud::pairing::Review>)>,
}
impl Pairing {
    pub const fn new() -> Self {
        Self {
            pending: None,
            review: None,
        }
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
        if self.review.as_ref().is_some_and(|(held, _)| {
            held.generation == request.generation && held.epoch == request.epoch
        }) {
            self.review = None;
        }
    }
}
fn proposal(
    runtime: &mut Runtime,
    attempt: &PairingAttempt,
) -> Result<gen_cloud::pairing::Proposal, AppError> {
    let identity = runtime.cloud_identity()?;
    let receiver = runtime.cloud_receiver()?;
    gen_cloud::pairing::Proposal::new(
        gen_cloud::lifecycle::DeviceProposal::new(
            identity.public_key,
            receiver.public,
            attempt.label.as_str(),
            attempt.operation,
        )?,
        attempt.address.as_str(),
        &attempt.ticket,
    )
}
impl Service {
    fn pairing_job(
        &mut self,
        path: &str,
        body: Zeroizing<Vec<u8>>,
        authenticated: bool,
    ) -> Result<gen_network::json::Job, AppError> {
        if authenticated {
            return self.wallet_job(gen_network::http_stream::Method::Post, path, body);
        }
        if !operation_current()
            || !cloud::Cloud::configured()
            || self.shell.policy().locked()
            || self.shell.policy().killed(Resource::Internet)
        {
            return Err(AppError::Unsupported);
        }
        let utc = platform::Active::status()
            .utc_seconds
            .ok_or(AppError::Unsupported)?;
        let mut seed = Zeroizing::new([0; 32]);
        gen_crypto::random(seed.as_mut())?;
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
                method: gen_network::http_stream::Method::Post,
                bearer: None,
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
    pub(super) fn request_pairing(&mut self, request: Request) {
        let result = (|| {
            if request.generation == 0 || request.epoch == 0 || !operation_current() {
                return Err(AppError::Invalid);
            }
            if self.wallet.pending.is_some()
                || self.wallet.pairing.pending.is_some()
                || self.wallet.transfer.pending()
            {
                return Err(AppError::Busy);
            }
            let utc = platform::Active::status()
                .utc_seconds
                .ok_or(AppError::Unsupported)?;
            let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
            let scope = runtime
                .data_scope()
                .filter(|scope| scope.persistent())
                .ok_or(AppError::Locked)?;
            if !runtime.unlocked() || self.shell.policy().locked() {
                return Err(AppError::Locked);
            }
            let accepted = epoch();
            let began = timer::microseconds();
            let deadline = began.checked_add(REQUEST_MICROS).ok_or(AppError::Invalid)?;
            let mut attempt = None;
            let mut offered = None;
            let mut review = None;
            let (stage, path, body, authenticated) = match request.command {
                model::Command::BeginEnrollment { label, address } => {
                    let stored =
                        runtime.prepare_cloud_pairing(label.as_str(), address.as_str(), utc)?;
                    let candidate = proposal(runtime, &stored)?;
                    let (stage, path, body) = if stored.code.is_empty() {
                        (
                            Stage::Challenge,
                            "/identity/pairing/challenge",
                            candidate.request()?,
                        )
                    } else {
                        (
                            Stage::Status,
                            "/identity/pairing/status",
                            gen_cloud::pairing::status_request(&stored.ticket)?,
                        )
                    };
                    attempt = Some(Box::new(stored));
                    offered = Some(Box::new(candidate));
                    (stage, path, body, false)
                }
                model::Command::PollEnrollment => {
                    let stored = runtime.cloud_pairing_attempt()?.ok_or(AppError::NotFound)?;
                    if utc >= stored.expires_at {
                        return Err(AppError::StaleInstance);
                    }
                    let candidate = proposal(runtime, &stored)?;
                    let body = gen_cloud::pairing::status_request(&stored.ticket)?;
                    attempt = Some(Box::new(stored));
                    offered = Some(Box::new(candidate));
                    (Stage::Status, "/identity/pairing/status", body, false)
                }
                model::Command::ReviewEnrollment { code } => {
                    if !matches!(scope, DataScope::Account(_)) {
                        return Err(AppError::AccountRequired);
                    }
                    let mut operation = [0; 32];
                    gen_crypto::random(&mut operation)?;
                    (
                        Stage::Review { code, operation },
                        "/identity/pairing/review",
                        gen_cloud::pairing::review_request(code, operation)?,
                        true,
                    )
                }
                model::Command::ApproveEnrollment { code, device } => {
                    let (held, checked) = self
                        .wallet
                        .pairing
                        .review
                        .take()
                        .ok_or(AppError::StaleInstance)?;
                    if held.epoch != request.epoch {
                        return Err(AppError::StaleInstance);
                    }
                    let identity = runtime.cloud_identity()?;
                    if scope != DataScope::Account(gen_system::account::AccountId(checked.account))
                        || checked.page.code != code
                        || checked.page.device != device
                        || checked.approver != identity.device
                    {
                        return Err(AppError::StaleInstance);
                    }
                    let mut signature =
                        runtime.sign_cloud_device_approval(checked.message(utc, accepted)?)?;
                    let body = checked.approval_request(&mut signature, utc, accepted)?;
                    review = Some(checked);
                    (Stage::Approve, "/identity/pairing/approve", body, true)
                }
                _ => return Err(AppError::Invalid),
            };
            if runtime.data_scope() != Some(scope) || !operation_current() || accepted != epoch() {
                return Err(AppError::StaleInstance);
            }
            let job = self.pairing_job(path, body, authenticated)?;
            self.wallet.pairing.pending = Some(Pending {
                request,
                scope,
                epoch: accepted,
                began,
                deadline,
                authenticated,
                stage,
                job,
                attempt,
                proposal: offered,
                review,
            });
            Ok(())
        })();
        if let Err(error) = result {
            self.port.send(Event::KeyPortfolio(
                request,
                Box::new(self.wallet.error(request, error)),
            ));
        }
    }
    pub(super) fn poll_pairing(&mut self) {
        let Some(mut pending) = self.wallet.pairing.pending.take() else {
            return;
        };
        let now = timer::microseconds();
        let current = self.runtime.as_deref().is_some_and(|runtime| {
            runtime.unlocked() && runtime.data_scope() == Some(pending.scope)
        });
        if !current
            || self.shell.policy().locked()
            || !operation_current()
            || pending.epoch != epoch()
        {
            self.wallet.pairing.review = None;
            return;
        }
        if now < pending.began || now >= pending.deadline {
            self.finish_pairing_error(pending, AppError::StaleInstance);
            return;
        }
        if pending.authenticated
            && self
                .runtime
                .as_deref()
                .is_none_or(|runtime| !self.cloud.session_current(runtime, &self.shell))
        {
            self.finish_pairing_error(pending, AppError::AccountRequired);
            return;
        }
        let Some(response) = pending.job.poll() else {
            self.wallet.pairing.pending = Some(pending);
            return;
        };
        let result = response
            .map_err(|_| AppError::Unsupported)
            .and_then(|bytes| {
                let utc = platform::Active::status()
                    .utc_seconds
                    .ok_or(AppError::Unsupported)?;
                match pending.stage {
                    Stage::Challenge => {
                        let candidate = pending.proposal.as_ref().ok_or(AppError::Invalid)?;
                        let challenge = candidate.challenge(
                            &bytes,
                            cloud::endpoint::AUDIENCE,
                            utc,
                            pending.epoch,
                        )?;
                        let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                        let mut signature = runtime
                            .sign_cloud_device_approval(challenge.message(utc, pending.epoch)?)?;
                        let attempt = pending.attempt.as_ref().ok_or(AppError::Invalid)?;
                        let body = challenge.completion(
                            &mut signature,
                            &attempt.ticket,
                            utc,
                            pending.epoch,
                        )?;
                        pending.job = self.pairing_job("/identity/pairing/propose", body, false)?;
                        pending.stage = Stage::Propose;
                        Ok(None)
                    }
                    Stage::Propose => {
                        let page = pending
                            .proposal
                            .as_ref()
                            .ok_or(AppError::Invalid)?
                            .proposed(&bytes, utc)?;
                        let attempt = pending.attempt.as_mut().ok_or(AppError::Invalid)?;
                        attempt.code = page.code;
                        attempt.expires_at = page.expires_at;
                        self.runtime
                            .as_deref_mut()
                            .ok_or(AppError::Unsupported)?
                            .save_cloud_pairing(attempt)?;
                        Ok(Some(page))
                    }
                    Stage::Review { code, operation } => {
                        let DataScope::Account(account) = pending.scope else {
                            return Err(AppError::AccountRequired);
                        };
                        let identity = self
                            .runtime
                            .as_deref_mut()
                            .ok_or(AppError::Unsupported)?
                            .cloud_identity()?;
                        let review = gen_cloud::pairing::Review::parse(
                            &bytes,
                            code.as_str(),
                            operation,
                            gen_cloud::lifecycle::EnrollmentTrust {
                                audience: cloud::endpoint::AUDIENCE,
                                account: account.0,
                                approver: identity.device,
                                now: utc,
                                epoch: pending.epoch,
                            },
                        )?;
                        let page = review.page;
                        self.wallet.pairing.review = Some((pending.request, Box::new(review)));
                        Ok(Some(page))
                    }
                    Stage::Approve => {
                        gen_cloud::pairing::approved(&bytes)?;
                        let mut page = pending.review.as_ref().ok_or(AppError::Invalid)?.page;
                        page.state = model::EnrollmentState::Approved;
                        Ok(Some(page))
                    }
                    Stage::Status => {
                        let status = pending.proposal.as_ref().ok_or(AppError::Invalid)?.status(
                            &bytes,
                            cloud::endpoint::AUDIENCE,
                            utc,
                            pending.epoch,
                        )?;
                        match status {
                            gen_cloud::pairing::Status::Waiting(page) => Ok(Some(*page)),
                            gen_cloud::pairing::Status::Approved(review) => {
                                let attempt = pending.attempt.as_mut().ok_or(AppError::Invalid)?;
                                if attempt.approved_account != [0; 32]
                                    && (attempt.approved_account != review.account
                                        || attempt.approved_by != review.approver)
                                {
                                    return Err(AppError::Authentication);
                                }
                                attempt.approved_account = review.account;
                                attempt.approved_by = review.approver;
                                attempt.approving_public = review.approving_public().to_vec();
                                let runtime =
                                    self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
                                runtime.save_cloud_pairing(attempt)?;
                                let mut signature = runtime.sign_cloud_device_approval(
                                    review.message(utc, pending.epoch)?,
                                )?;
                                let body = review.completion(
                                    &attempt.ticket,
                                    &mut signature,
                                    utc,
                                    pending.epoch,
                                )?;
                                pending.job =
                                    self.pairing_job("/identity/pairing/complete", body, false)?;
                                pending.stage = Stage::Complete;
                                Ok(None)
                            }
                            gen_cloud::pairing::Status::Complete(result) => {
                                self.finish_pairing_login(&pending, result)
                            }
                        }
                    }
                    Stage::Complete => {
                        let attempt = pending.attempt.as_ref().ok_or(AppError::Invalid)?;
                        let device = self
                            .runtime
                            .as_deref_mut()
                            .ok_or(AppError::Unsupported)?
                            .cloud_identity()?
                            .device;
                        let result = gen_cloud::pairing::completed(
                            &bytes,
                            device,
                            attempt.address.as_str(),
                            attempt.approved_account,
                        )?;
                        self.finish_pairing_login(&pending, result)
                    }
                }
            });
        if !operation_current()
            || pending.epoch != epoch()
            || self.runtime.as_deref().is_none_or(|runtime| {
                !runtime.unlocked() || runtime.data_scope() != Some(pending.scope)
            })
        {
            self.wallet.pairing.review = None;
            return;
        }
        match result {
            Ok(Some(page)) => self.port.send(Event::KeyPortfolio(
                pending.request,
                Box::new(Projection {
                    available: matches!(pending.scope, DataScope::Account(_)),
                    revision: self.wallet.minimum_revision,
                    page: model::Page::Enrollment(page),
                    ..Projection::default()
                }),
            )),
            Ok(None) => self.wallet.pairing.pending = Some(pending),
            Err(error) => self.finish_pairing_error(pending, error),
        }
    }
    fn finish_pairing_login(
        &mut self,
        pending: &Pending,
        result: gen_cloud::pairing::Completed,
    ) -> Result<Option<model::EnrollmentPage>, AppError> {
        let attempt = pending.attempt.as_ref().ok_or(AppError::Invalid)?;
        if attempt.approved_account == [0; 32]
            || attempt.approved_account != result.account.0
            || attempt.address != result.address
        {
            return Err(AppError::Authentication);
        }
        let runtime = self.runtime.as_deref_mut().ok_or(AppError::Unsupported)?;
        let identity = runtime.cloud_identity()?;
        let receiver = runtime.cloud_receiver()?;
        if attempt.approving_public.len() != 1952
            || gen_crypto::digest(&attempt.approving_public) != attempt.approved_by
        {
            return Err(AppError::Authentication);
        }
        self.cloud
            .request_enrolled(
                result.address.as_str(),
                result.account,
                &attempt.approving_public,
                runtime,
                &self.shell,
                &mut self.network,
            )
            .map_err(|_| AppError::AccountRequired)?;
        // Keep the ticket until the scope changes, so a failed login can resume
        // explicitly from the server's immutable completion receipt.
        Ok(Some(model::EnrollmentPage {
            code: attempt.code,
            label: attempt.label,
            address: attempt.address,
            device: identity.device,
            receiving_fingerprint: gen_crypto::digest(&receiver.public),
            expires_at: attempt.expires_at,
            state: model::EnrollmentState::Complete,
        }))
    }
    fn finish_pairing_error(&mut self, pending: Pending, error: AppError) {
        self.port.send(Event::KeyPortfolio(
            pending.request,
            Box::new(Projection {
                available: matches!(pending.scope, DataScope::Account(_)),
                revision: self.wallet.minimum_revision,
                error: Some(error),
                ..Projection::default()
            }),
        ));
    }
}
