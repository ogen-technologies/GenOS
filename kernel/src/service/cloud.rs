//! Supervisor-owned cloud authentication. Only the existing authenticated vault
//! signs a validated challenge. One bounded HTTPS job progresses on Background;
//! neither a signature nor a session token is published to an application/UI.
use super::*;
use alloc::string::String;
use gen_cloud::{Login, Purpose, Session};
use gen_hal::Platform;
use gen_system::account::{AccountId, DataScope, Intent, Status, VerifiedAccount};

pub(super) mod endpoint {
    include!(concat!(env!("OUT_DIR"), "/cloud_config.rs"));
}
const LOGIN_MICROS: u64 = 30_000_000;
enum Stage {
    Challenge,
    Complete,
    Receiver,
}
struct Pending {
    login: Login,
    scope: DataScope,
    epoch: u64,
    began: u64,
    deadline: u64,
    stage: Stage,
    job: gen_network::json::Job,
    expected_account: Option<AccountId>,
    trusted_signer: Option<Vec<u8>>,
    established: Option<Session>,
}
struct HeldSession {
    session: Session,
    login_epoch: u64,
    authority_epoch: u64,
    scope: DataScope,
    expires_micros: u64,
    issued_micros: u64,
}
pub(super) struct Cloud {
    pending: Option<Pending>,
    staged: Option<(Session, u64, Option<Vec<u8>>)>,
    active: Option<HeldSession>,
}
impl Cloud {
    pub const fn new() -> Self {
        Self {
            pending: None,
            staged: None,
            active: None,
        }
    }
    pub fn configured() -> bool {
        !endpoint::ROOT.is_empty() && !endpoint::HOST.is_empty()
    }
    fn allowed(runtime: &Runtime, shell: &Shell) -> bool {
        operation_current()
            && runtime.unlocked()
            && !shell.policy().locked()
            && !shell.policy().killed(Resource::Internet)
            && runtime.data_scope().is_some_and(|scope| scope.persistent())
    }
    fn utc() -> Result<u64, Status> {
        platform::Active::status()
            .utc_seconds
            .filter(|value| *value >= 1_700_000_000)
            .ok_or(Status::Unavailable)
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.staged = None;
        self.active = None;
    }
    fn cancel_login(&mut self) {
        self.pending = None;
        self.staged = None;
    }
    fn post(
        network: &mut network::Network,
        path: &'static str,
        bytes: Zeroizing<Vec<u8>>,
    ) -> Result<gen_network::json::Job, AppError> {
        Self::post_authorized(network, path, bytes, None)
    }
    fn post_authorized(
        network: &mut network::Network,
        path: &'static str,
        bytes: Zeroizing<Vec<u8>>,
        bearer: Option<&str>,
    ) -> Result<gen_network::json::Job, AppError> {
        let utc = Self::utc().map_err(|_| AppError::Unsupported)?;
        let mut seed = Zeroizing::new([0; 32]);
        gen_crypto::random(&mut *seed)?;
        let stream = network.application_stream(endpoint::IP, endpoint::PORT)?;
        gen_network::json::Job::tls_application(
            stream,
            gen_network::json::Endpoint {
                root: endpoint::ROOT,
                host: endpoint::HOST,
                port: endpoint::PORT,
                path,
                utc,
                method: gen_network::http_stream::Method::Post,
                bearer,
                max_response_bytes: gen_cloud::RESPONSE_BYTES,
            },
            gen_network::http::BrowserContext {
                origin: endpoint::AUDIENCE,
                application: "ogen-os-cloud-v1",
            },
            bytes,
            &mut seed,
        )
        .map_err(|_| AppError::Unsupported)
    }
    pub fn request(
        &mut self,
        intent: Intent,
        address: &str,
        runtime: &mut Runtime,
        shell: &Shell,
        network: &mut network::Network,
    ) -> Result<(), Status> {
        if intent == Intent::Cancel {
            self.cancel_login();
            return Ok(());
        }
        // The v1 gateway authenticates possession of the local profile key.
        // It never pretends that an SMTP/OTP code has been sent.
        if intent == Intent::VerifyCode {
            return Err(Status::Unavailable);
        }
        if !Self::configured() || Self::utc().is_err() {
            return Err(Status::Unavailable);
        }
        if self.pending.is_some() || !Self::allowed(runtime, shell) {
            return Err(Status::Failed);
        }
        let purpose = if intent == Intent::Register {
            Purpose::Register
        } else {
            Purpose::Login
        };
        let scope = runtime.data_scope().ok_or(Status::Failed)?;
        let accepted_epoch = epoch();
        let began = timer::microseconds();
        let deadline = began.checked_add(LOGIN_MICROS).ok_or(Status::Failed)?;
        let identity = runtime.cloud_identity().map_err(status)?;
        let mut operation = [0; 32];
        gen_crypto::random(&mut operation).map_err(status)?;
        let login = Login::new(
            purpose,
            address,
            identity.public_key,
            operation,
            accepted_epoch,
        )
        .map_err(status)?;
        let body = login.challenge_request().map_err(status)?;
        if !Self::allowed(runtime, shell)
            || accepted_epoch != epoch()
            || runtime.data_scope() != Some(scope)
        {
            return Err(Status::Expired);
        }
        self.active = None;
        self.staged = None;
        let job = Self::post(network, "/identity/challenge", body).map_err(status)?;
        self.pending = Some(Pending {
            login,
            scope,
            epoch: accepted_epoch,
            began,
            deadline,
            stage: Stage::Challenge,
            job,
            expected_account: None,
            trusted_signer: None,
            established: None,
        });
        Ok(())
    }
    pub fn poll(
        &mut self,
        runtime: Option<&mut Runtime>,
        shell: &Shell,
        network: &mut network::Network,
    ) -> Option<Result<AccountId, Status>> {
        let Some(runtime) = runtime else {
            self.cancel();
            return None;
        };
        if !Self::allowed(runtime, shell) {
            let had_pending = self.pending.is_some();
            self.cancel();
            return had_pending.then_some(Err(Status::Expired));
        }
        let _ = self.session_current(runtime, shell);
        let mut pending = self.pending.take()?;
        let now = timer::microseconds();
        if now < pending.began
            || now >= pending.deadline
            || pending.epoch != epoch()
            || runtime.data_scope() != Some(pending.scope)
        {
            return Some(Err(Status::Expired));
        }
        let Some(result) = pending.job.poll() else {
            self.pending = Some(pending);
            return None;
        };
        let result = result.map_err(|_| Status::Failed).and_then(|response| {
            if !Self::allowed(runtime, shell)
                || pending.epoch != epoch()
                || runtime.data_scope() != Some(pending.scope)
            {
                return Err(Status::Expired);
            }
            let utc = Self::utc()?;
            match pending.stage {
                Stage::Challenge => {
                    let challenge = pending
                        .login
                        .challenge(&response, endpoint::AUDIENCE, utc, pending.epoch)
                        .map_err(status)?;
                    let message = challenge.message(utc, pending.epoch).map_err(status)?;
                    let mut signature =
                        runtime.sign_cloud_authentication(message).map_err(status)?;
                    if !Self::allowed(runtime, shell)
                        || pending.epoch != epoch()
                        || runtime.data_scope() != Some(pending.scope)
                    {
                        return Err(Status::Expired);
                    }
                    let body = challenge
                        .completion(&mut signature, Self::utc()?, pending.epoch)
                        .map_err(status)?;
                    pending.job =
                        Self::post(network, "/identity/complete", body).map_err(status)?;
                    pending.stage = Stage::Complete;
                    Ok(None)
                }
                Stage::Complete => {
                    let session = pending
                        .login
                        .session(&response, utc, pending.epoch)
                        .map_err(status)?;
                    let account = session.account();
                    if pending
                        .expected_account
                        .is_some_and(|expected| expected != account)
                    {
                        return Err(Status::Failed);
                    }
                    let receiver = runtime.cloud_receiver().map_err(status)?;
                    let mut operation = [0; 32];
                    gen_crypto::random(&mut operation).map_err(status)?;
                    let message = gen_cloud::lifecycle::receiving_message(
                        endpoint::AUDIENCE,
                        account.0,
                        session.device(),
                        session.device_epoch(),
                        operation,
                        &receiver.public,
                    )
                    .map_err(status)?;
                    let mut signature = runtime
                        .sign_cloud_device_approval(&message)
                        .map_err(status)?;
                    let body = gen_cloud::lifecycle::receiving_request(
                        operation,
                        &receiver.public,
                        &message,
                        &mut signature,
                    )
                    .map_err(status)?;
                    let token = session.bearer(utc, pending.epoch).map_err(status)?;
                    pending.job =
                        Self::post_authorized(network, "/identity/receiving", body, Some(&token))
                            .map_err(status)?;
                    pending.established = Some(session);
                    pending.stage = Stage::Receiver;
                    Ok(None)
                }
                Stage::Receiver => {
                    let session = pending.established.take().ok_or(Status::Failed)?;
                    let receiver = runtime.cloud_receiver().map_err(status)?;
                    gen_cloud::lifecycle::receiving_registered(
                        &response,
                        session.device(),
                        session.device_epoch(),
                        gen_crypto::digest(&receiver.public),
                    )
                    .map_err(status)?;
                    let account = session.account();
                    self.staged = Some((session, pending.epoch, pending.trusted_signer.take()));
                    Ok(Some(account))
                }
            }
        });
        match result {
            Ok(Some(account)) => Some(Ok(account)),
            Ok(None) => {
                self.pending = Some(pending);
                None
            }
            Err(error) => Some(Err(error)),
        }
    }
    /// Pairing/recovery never hands a session to a new profile. A fresh login
    /// still proves its key, then pins the exact account approved by that flow.
    pub(super) fn request_enrolled(
        &mut self,
        address: &str,
        account: AccountId,
        signer: &[u8],
        runtime: &mut Runtime,
        shell: &Shell,
        network: &mut network::Network,
    ) -> Result<(), Status> {
        if signer.len() != 1952 {
            return Err(Status::Failed);
        }
        self.request(Intent::RequestCode, address, runtime, shell, network)?;
        let pending = self.pending.as_mut().ok_or(Status::Failed)?;
        pending.expected_account = Some(account);
        pending.trusted_signer = Some(signer.to_vec());
        Ok(())
    }
    fn adopt(&mut self, runtime: &mut Runtime, shell: &Shell) -> Result<(), AppError> {
        let (session, login_epoch, trusted_signer) =
            self.staged.take().ok_or(AppError::StaleInstance)?;
        let scope = DataScope::Account(session.account());
        if !Self::allowed(runtime, shell) || runtime.data_scope() != Some(scope) {
            return Err(AppError::Denied);
        }
        let now = Self::utc().map_err(|_| AppError::Unsupported)?;
        if !session.valid(now, login_epoch) {
            return Err(AppError::StaleInstance);
        }
        let remaining = session
            .expires_at()
            .checked_sub(now)
            .ok_or(AppError::StaleInstance)?;
        let expires_micros = timer::microseconds()
            .checked_add(remaining.saturating_mul(1_000_000))
            .ok_or(AppError::Invalid)?;
        if let Some(signer) = trusted_signer {
            runtime.retain_cloud_signer(&signer)?;
        }
        self.active = Some(HeldSession {
            session,
            login_epoch,
            authority_epoch: epoch(),
            scope,
            expires_micros,
            issued_micros: timer::microseconds(),
        });
        Ok(())
    }
    /// Trusted service-only access. Session itself is never exposed, and its
    /// original login epoch cannot be supplied by an app or a stale caller.
    pub fn bearer(
        &mut self,
        runtime: &Runtime,
        shell: &Shell,
    ) -> Result<Zeroizing<String>, AppError> {
        if !self.session_current(runtime, shell) {
            return Err(AppError::Denied);
        }
        let active = self.active.as_ref().ok_or(AppError::Denied)?;
        active.session.bearer(
            Self::utc().map_err(|_| AppError::Unsupported)?,
            active.login_epoch,
        )
    }
    pub fn session_current(&mut self, runtime: &Runtime, shell: &Shell) -> bool {
        let valid = self.active.as_ref().is_some_and(|active| {
            Self::allowed(runtime, shell)
                && active.authority_epoch == epoch()
                && runtime.data_scope() == Some(active.scope)
                && timer::microseconds() >= active.issued_micros
                && timer::microseconds() < active.expires_micros
                && Self::utc().is_ok_and(|now| active.session.valid(now, active.login_epoch))
        });
        if !valid {
            self.active = None;
        }
        valid
    }
    pub(super) fn device_epoch(&self) -> Result<u64, AppError> {
        self.active
            .as_ref()
            .map(|active| active.session.device_epoch())
            .ok_or(AppError::AccountRequired)
    }
    pub fn delay(&self) -> Option<u64> {
        if self.pending.is_some() {
            Some(5_000)
        } else {
            self.active
                .as_ref()
                .map(|active| active.expires_micros.saturating_sub(timer::microseconds()))
        }
    }
}
fn status(error: AppError) -> Status {
    match error {
        AppError::Invalid => Status::Invalid,
        AppError::Unsupported => Status::Unavailable,
        AppError::StaleInstance => Status::Expired,
        AppError::Denied => Status::Failed,
        _ => Status::Failed,
    }
}

impl Service {
    pub(super) fn request_cloud(&mut self, intent: Intent, address: &str) {
        if intent == Intent::Cancel {
            self.cloud.cancel_login();
            self.port.send(Event::Account(Status::Idle));
            return;
        }
        let result = self
            .runtime
            .as_deref_mut()
            .ok_or(Status::Unavailable)
            .and_then(|runtime| {
                self.cloud
                    .request(intent, address, runtime, &self.shell, &mut self.network)
            });
        if let Err(status) = result {
            self.port.send(Event::Account(status));
        }
    }
    pub(super) fn poll_cloud(&mut self) {
        let Some(result) =
            self.cloud
                .poll(self.runtime.as_deref_mut(), &self.shell, &mut self.network)
        else {
            return;
        };
        let account = match result {
            Ok(account) => account,
            Err(status) => {
                self.port.send(Event::Account(status));
                return;
            }
        };
        self.connections.lock(true);
        self.esim.lock();
        self.cancel_communication();
        self.clear_notifications();
        self.store.cancel();
        let runtime = self
            .runtime
            .as_deref_mut()
            .expect("Cloud poll requires a Runtime");
        let result = runtime
            .bind_account(
                self.shell.trusted_applications_mut(),
                VerifiedAccount { id: account },
                timer::seconds(),
            )
            .and_then(|_| {
                if runtime.setup_complete() {
                    Ok(())
                } else {
                    runtime.complete_setup(self.shell.trusted_applications_mut(), timer::seconds())
                }
            });
        // The old-scope response is never a new-scope UI/application projection.
        unsafe {
            self.tasks.reset();
        }
        self.shell.clear_private_session();
        if result.is_err() {
            self.cloud.cancel();
            let _ = runtime.lock(self.shell.trusted_applications_mut(), timer::seconds());
        }
        {
            let _guard = InterruptGuard::new();
            if operation_current() {
                advance_epoch();
                self.port.epoch = epoch();
                ACTIVE_EPOCH.store(self.port.epoch, Ordering::Release);
            }
        }
        if result.is_ok() {
            let _ = self.cloud.adopt(runtime, &self.shell);
        }
        self.network.synchronize(epoch());
        self.port.send(Event::ScopeChanged(runtime.unlocked()));
        self.port.system_projection(runtime.projection());
        self.port.changed = true;
    }
}
