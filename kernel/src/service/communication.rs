//! Resumable local projection, one journal quantum per service pass. A pending
//! query belongs to one presentation generation and one authenticated epoch.
use super::{AppError, Event, Presentation, Resource, Service, epoch, operation_current};
use alloc::boxed::Box;
use gen_app_contract::communication::{Command, Projection, Request};
use gen_runtime::CommunicationWork;

pub(super) struct Pending {
    request: Request,
    epoch: u64,
    work: CommunicationWork,
}
const _: () = assert!(core::mem::size_of::<Pending>() <= 128);
fn resumable(command: Command) -> bool {
    matches!(
        command,
        Command::History { .. }
            | Command::OpenConversation { .. }
            | Command::OpenHistory { .. }
            | Command::OpenNotification(_)
    )
}
impl Service {
    pub(super) fn cancel_communication(&mut self) {
        self.communication = None;
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.cancel_communication_pending();
        }
    }
    pub(super) fn request_communication(&mut self, request: Request) {
        if let Command::CancelPending { generation } = request.command {
            if self
                .communication
                .as_ref()
                .is_some_and(|p| p.request.generation == generation)
            {
                self.cancel_communication();
            }
            // An old cancellation cannot hide the projection of a newer view.
            return;
        }
        self.cancel_communication();
        self.note_system_reads(&[
            Resource::Contacts,
            Resource::MessagesRead,
            Resource::CallHistory,
        ]);
        let result = match self.runtime.as_mut() {
            Some(runtime) => runtime.communication(self.shell.applications(), request.command),
            None => self.tasks.communication(&self.shell, request.command),
        };
        self.finish_communication(request, result);
    }
    fn finish_communication(&mut self, request: Request, result: Result<Projection, AppError>) {
        if !operation_current() {
            self.cancel_communication();
            return;
        }
        if matches!(result, Err(AppError::Busy))
            && resumable(request.command)
            && let Some(work) = self
                .runtime
                .as_ref()
                .and_then(|r| r.communication_pending())
        {
            self.communication = Some(Pending {
                request,
                epoch: self.port.epoch,
                work,
            });
            return;
        }
        if result.is_err() {
            self.port.notify("Données de communication indisponibles.");
        }
        self.port.send(Event::Communication(
            request.generation,
            Box::new(result.unwrap_or_else(Projection::failed)),
        ));
    }
    pub(super) fn poll_communication(&mut self) {
        let Some(pending) = self.communication.take() else {
            return;
        };
        if pending.epoch != epoch()
            || !operation_current()
            || self.shell.policy().locked()
            || self
                .runtime
                .as_ref()
                .is_none_or(|r| !r.unlocked() || r.communication_pending() != Some(pending.work))
        {
            self.cancel_communication();
            return;
        }
        let result = self
            .runtime
            .as_mut()
            .ok_or(AppError::Locked)
            .and_then(|r| r.communication(self.shell.applications(), pending.request.command));
        self.finish_communication(pending.request, result);
    }
}
