//! MM1 composition: protocol progress and private journal commit share one
//! owner. No constructor, restore, notification, or poll starts a download.
use crate::{
    Runtime,
    communication_store::{JournalId, OutgoingContext, State},
};
use gen_app_contract::{AppError, Resource};
use gen_apps::ApplicationManager;
use gen_hal::services::BlockDevice;
use gen_telephony::{
    carrier::{Admission, Profile},
    mms::{
        self, RetrievalMode,
        stream::{Service, Transport},
    },
    private_io::Blob,
};

pub struct Journaled<T: Transport> {
    service: Service<T>,
    id: JournalId,
    scope: gen_system::account::DataScope,
    revision: u64,
    durable: State,
}
fn error(error: gen_telephony::Error) -> AppError {
    use gen_telephony::Error as E;
    match error {
        E::Locked => AppError::Locked,
        E::Forbidden => AppError::Denied,
        E::Stale => AppError::StaleInstance,
        E::Busy => AppError::Busy,
        E::Bounds | E::Exhausted => AppError::Capacity,
        E::Unsupported => AppError::Unsupported,
        E::Unavailable => AppError::Storage,
        _ => AppError::Invalid,
    }
}
fn admit(
    manager: &ApplicationManager,
    outgoing: bool,
    current: &impl Fn() -> bool,
) -> Result<(), AppError> {
    if manager.policy().locked() {
        return Err(AppError::Locked);
    }
    if !current() {
        return Err(AppError::StaleInstance);
    }
    if manager.policy().killed(Resource::Cellular)
        || manager.policy().killed(Resource::Internet)
        || manager.policy().killed(if outgoing {
            Resource::MessagesSend
        } else {
            Resource::MessagesRead
        })
    {
        return Err(AppError::Denied);
    }
    Ok(())
}
impl<T: Transport> Journaled<T> {
    fn retain<D: BlockDevice>(
        runtime: &Runtime<D>,
        service: Service<T>,
        id: JournalId,
        durable: State,
    ) -> Result<Self, AppError> {
        let scope = runtime.data_scope().ok_or(AppError::Locked)?;
        let revision = service.record().revision();
        Ok(Self {
            service,
            id,
            scope,
            revision,
            durable,
        })
    }
    fn scope<D: BlockDevice>(&self, runtime: &Runtime<D>) -> Result<(), AppError> {
        if !runtime.unlocked() {
            return Err(AppError::Locked);
        }
        if runtime.data_scope() != Some(self.scope) {
            return Err(AppError::StaleInstance);
        }
        Ok(())
    }
    fn reconcile<D: BlockDevice>(
        &mut self,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
    ) -> Result<State, AppError> {
        self.scope(runtime)?;
        if self.revision != self.service.record().revision() {
            self.durable = runtime.synchronize_mms(manager, self.id)?;
            self.revision = self.service.record().revision();
        }
        Ok(self.durable)
    }
    pub fn id(&self) -> JournalId {
        self.id
    }
    pub fn state(&self) -> mms::stream::State {
        self.service.record().state()
    }
    #[allow(clippy::too_many_arguments)]
    pub fn incoming<D: BlockDevice>(
        transport: T,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        operation: u64,
        admission: &Admission,
        profile: &Profile,
        notification: &[u8],
        mode: RetrievalMode,
        now: u64,
        current: impl Fn() -> bool,
    ) -> Result<Self, AppError> {
        admit(manager, false, &current)?;
        let message = mms::decode(notification).map_err(error)?;
        let service = Service::incoming(
            transport,
            &mut runtime.private_blob_store(),
            operation,
            admission,
            profile,
            &message,
            mode,
            now,
        )
        .map_err(error)?;
        admit(manager, false, &current)?;
        let id = runtime.save_mms_notification(
            manager,
            operation,
            OutgoingContext {
                subscription: admission.binding().subscription.raw(),
                stable_sim: *admission.stable_sim(),
                modem_identity: *admission.modem_identity(),
                at: now,
            },
            notification,
        )?;
        // A duplicate notification resolves to its existing durable operation.
        // Never start this new checkpoint under the old journal identity.
        if runtime.load_mms_record(manager, id)?.operation() != operation {
            return Err(AppError::Busy);
        }
        Self::retain(runtime, service, id, State::PendingDownload)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn outgoing<D: BlockDevice>(
        transport: T,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        operation: u64,
        admission: &Admission,
        profile: &Profile,
        blob: Blob,
        now: u64,
        current: impl Fn() -> bool,
    ) -> Result<Self, AppError> {
        admit(manager, true, &current)?;
        let service = Service::outgoing(
            transport,
            &mut runtime.private_blob_store(),
            operation,
            admission,
            profile,
            blob,
        )
        .map_err(error)?;
        admit(manager, true, &current)?;
        let id = runtime.save_mms_outgoing(
            manager,
            operation,
            OutgoingContext {
                subscription: admission.binding().subscription.raw(),
                stable_sim: *admission.stable_sim(),
                modem_identity: *admission.modem_identity(),
                at: now,
            },
        )?;
        Self::retain(runtime, service, id, State::Intent)
    }
    /// Loading an uncertain checkpoint never replays Send or Retrieve. A fresh
    /// explicit notification/admission is required before a new GET.
    pub fn restore<D: BlockDevice>(
        transport: T,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        id: JournalId,
    ) -> Result<Self, AppError> {
        let record = runtime.load_mms_record(manager, id)?;
        let service = Service::recover(transport, &mut runtime.private_blob_store(), record)
            .map_err(error)?;
        let state = runtime.synchronize_mms(manager, id)?;
        Self::retain(runtime, service, id, state)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn begin<D: BlockDevice>(
        &mut self,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        admission: &Admission,
        profile: &Profile,
        now: u64,
        deadline: u64,
        current: impl Fn() -> bool,
    ) -> Result<(), AppError> {
        admit(manager, self.service.record().outgoing(), &current)?;
        self.scope(runtime)?;
        if runtime.load_mms_record(manager, self.id)?.operation()
            != self.service.record().operation()
        {
            return Err(AppError::StaleInstance);
        }
        admit(manager, self.service.record().outgoing(), &current)?;
        let result = self
            .service
            .begin(
                &mut runtime.private_blob_store(),
                admission,
                profile,
                now,
                deadline,
            )
            .map_err(error);
        if result.is_err() {
            let _ = self.revoke(runtime, manager);
            return result;
        }
        if let Err(e) = admit(manager, self.service.record().outgoing(), &current) {
            let _ = self.revoke(runtime, manager);
            return Err(e);
        }
        if let Err(e) = self.reconcile(runtime, manager) {
            self.service.cancel();
            return Err(e);
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn progress<D: BlockDevice>(
        &mut self,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        admission: &Admission,
        profile: &Profile,
        now: u64,
        current: impl Fn() -> bool,
    ) -> Result<State, AppError> {
        if let Err(e) = self.scope(runtime) {
            self.service.cancel();
            return Err(e);
        }
        if let Err(e) = admit(manager, self.service.record().outgoing(), &current) {
            let _ = self.revoke(runtime, manager);
            return Err(e);
        }
        let result = self
            .service
            .progress(&mut runtime.private_blob_store(), admission, profile, now)
            .map_err(error);
        if let Err(e) = admit(manager, self.service.record().outgoing(), &current) {
            let _ = self.revoke(runtime, manager);
            return Err(e);
        }
        if let Err(error) = result {
            let _ = self.revoke(runtime, manager);
            return Err(error);
        }
        let durable = self.reconcile(runtime, manager);
        if durable.is_err() {
            self.service.cancel();
        }
        durable
    }
    #[allow(clippy::too_many_arguments)]
    pub fn acknowledge<D: BlockDevice>(
        &mut self,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
        admission: &Admission,
        profile: &Profile,
        report_allowed: bool,
        now: u64,
        deadline: u64,
        current: impl Fn() -> bool,
    ) -> Result<(), AppError> {
        admit(manager, false, &current)?;
        self.scope(runtime)?;
        // Re-read even a warm cached result at the external ACK boundary.
        if runtime.synchronize_mms(manager, self.id)? != State::Received {
            return Err(AppError::Invalid);
        }
        admit(manager, false, &current)?;
        let result = self
            .service
            .acknowledge(
                &mut runtime.private_blob_store(),
                admission,
                profile,
                report_allowed,
                now,
                deadline,
            )
            .map_err(error);
        if result.is_err() {
            let _ = self.revoke(runtime, manager);
        }
        result
    }
    pub fn revoke<D: BlockDevice>(
        &mut self,
        runtime: &mut Runtime<D>,
        manager: &ApplicationManager,
    ) -> Result<(), AppError> {
        // Abort retains the staging identity long enough to reclaim it, while
        // cancelling transport before any storage operation. With a withdrawn
        // scope only transport cancellation remains authorized.
        if let Err(error) = self.scope(runtime) {
            self.service.cancel();
            return Err(error);
        }
        self.service
            .abort(&mut runtime.private_blob_store())
            .map_err(error)?;
        self.reconcile(runtime, manager).map(|_| ())
    }
}
