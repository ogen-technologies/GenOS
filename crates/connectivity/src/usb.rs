//! Explicit per-attachment USB data authority. An attach never restores a
//! previous transfer/debug mode, even when the same host is plugged back in.
use crate::{Control, Failure, MAX_POLL_EVENTS, Operation, Phase};
pub use gen_hal::connectivity::usb::Snapshot;
use gen_hal::connectivity::{UsbCommand, UsbDataRole, UsbDevice, UsbEvent, UsbMode};

pub struct Owner<B: UsbDevice> {
    backend: B,
    control: Control,
    snapshot: Snapshot,
    requested: Option<UsbMode>,
    last_attachment: u64,
    developer_attachment: Option<u64>,
    selected_attachment: Option<u64>,
    security_epoch: u64,
}
impl<B: UsbDevice> Owner<B> {
    pub fn new(mut backend: B) -> Self {
        let capabilities = backend.capabilities();
        let control = Control::new(capabilities.present);
        backend.revoke(control.status.generation);
        Self {
            backend,
            snapshot: Snapshot {
                status: control.status,
                capabilities,
                connection: None,
                mode: UsbMode::ChargeOnly,
                unlocked: false,
            },
            control,
            requested: None,
            last_attachment: 0,
            developer_attachment: None,
            selected_attachment: None,
            security_epoch: 0,
        }
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    fn publish(&mut self) {
        self.snapshot.status = self.control.status;
    }
    pub fn next_deadline_us(&self) -> Option<u64> {
        self.control.status.pending.map(|p| p.deadline_us)
    }
    pub fn set_authorized(&mut self, value: bool) {
        if !value && self.control.status.authorized {
            self.fence_data();
        }
        self.control.set_authorized(value);
        self.publish();
    }
    /// The trusted lock owner calls this before publishing a locked snapshot.
    /// Data endpoints and developer authority are fenced even if the transport
    /// completion queue is saturated or the next poll is delayed.
    pub fn set_unlocked(&mut self, value: bool) {
        if !value && self.snapshot.unlocked {
            self.fence_data();
        }
        if self.snapshot.unlocked != value {
            self.snapshot.unlocked = value;
            self.control.status.changed();
        }
        self.publish();
    }
    fn fence_data(&mut self) {
        let generation = self.control.revoke();
        self.backend.revoke(generation);
        self.requested = None;
        self.developer_attachment = None;
        self.selected_attachment = None;
        self.snapshot.mode = UsbMode::ChargeOnly;
        self.control.status.phase = if !self.snapshot.capabilities.present {
            Phase::Unavailable
        } else if self.snapshot.connection.is_some() {
            Phase::Idle
        } else {
            Phase::Off
        };
        self.publish();
    }
    pub fn revoke(&mut self) {
        self.fence_data();
        self.control.set_authorized(false);
        self.publish();
    }
    pub fn reset(&mut self) {
        self.revoke();
        self.snapshot.connection = None;
        self.snapshot.unlocked = false;
        self.snapshot.capabilities = self.backend.capabilities();
        self.control.status.enabled = false;
        self.control.status.phase = if self.snapshot.capabilities.present {
            Phase::Off
        } else {
            Phase::Unavailable
        };
        self.control.status.changed();
        self.publish();
    }
    /// Security scope is independent of USB driver generation. Any change
    /// revokes old grants before a new unlocked projection is published.
    pub fn set_security_epoch(&mut self, epoch: u64) {
        if self.security_epoch != epoch {
            self.fence_data();
            self.security_epoch = epoch;
        }
    }
    pub fn authorize(
        &mut self,
        grant: gen_hal::connectivity::UsbAuthorization,
    ) -> Result<(), Failure> {
        use gen_hal::connectivity::UsbAuthorization;
        let (attachment, epoch, mode) = match grant {
            UsbAuthorization::SelectedFiles {
                attachment,
                unlock_epoch,
                selection,
            } => {
                if selection == 0 {
                    return Err(Failure::Invalid);
                }
                (attachment, unlock_epoch, UsbMode::SelectedFiles)
            }
            UsbAuthorization::AuthenticatedHost {
                attachment,
                unlock_epoch,
                key_digest,
            } => {
                if key_digest == [0; 32] {
                    return Err(Failure::Invalid);
                }
                (attachment, unlock_epoch, UsbMode::Developer)
            }
        };
        if !self.snapshot.capabilities.supports(mode) {
            return Err(Failure::Unsupported);
        }
        if !self.snapshot.unlocked || !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        if epoch == 0
            || epoch != self.security_epoch
            || self
                .snapshot
                .connection
                .is_none_or(|c| c.attachment != attachment || c.data_role != UsbDataRole::Device)
        {
            return Err(Failure::Stale);
        }
        self.backend.authorize(grant)?;
        match mode {
            UsbMode::SelectedFiles => self.selected_attachment = Some(attachment),
            UsbMode::Developer => self.developer_attachment = Some(attachment),
            _ => unreachable!(),
        }
        Ok(())
    }
    pub fn set_mode(
        &mut self,
        mode: UsbMode,
        now_us: u64,
        deadline_us: u64,
    ) -> Result<Operation, Failure> {
        if !self.snapshot.capabilities.supports(mode) {
            return Err(if self.snapshot.capabilities.present {
                Failure::Unsupported
            } else {
                Failure::Unavailable
            });
        }
        let connection = self.snapshot.connection.ok_or(Failure::Disconnected)?;
        if !self.snapshot.unlocked || !self.control.status.authorized {
            return Err(Failure::Denied);
        }
        if (mode == UsbMode::Accessories) != (connection.data_role == UsbDataRole::Host)
            && mode != UsbMode::ChargeOnly
        {
            return Err(Failure::Unsupported);
        }
        if mode == UsbMode::Developer && self.developer_attachment != Some(connection.attachment) {
            return Err(Failure::Authentication);
        }
        if mode == UsbMode::SelectedFiles && self.selected_attachment != Some(connection.attachment)
        {
            return Err(Failure::Authentication);
        }
        let pending = self.control.prepare(now_us, deadline_us)?;
        self.backend.submit(
            pending.operation,
            UsbCommand::SetMode {
                attachment: connection.attachment,
                mode,
            },
        )?;
        self.requested = Some(mode);
        self.control.accepted(pending, Phase::Starting);
        self.publish();
        Ok(pending.operation)
    }
    /// Safe cancellation does not leave an uncertain transfer mode active.
    pub fn cancel(&mut self) {
        self.fence_data();
        self.control.status.last_error = Some(Failure::Cancelled);
        self.publish();
    }
    pub fn poll(&mut self, now_us: u64, budget: usize) -> usize {
        if self.control.expired(now_us) {
            self.fence_data();
            self.control.fail(Failure::Timeout);
            self.publish();
        }
        let mut count = 0;
        for _ in 0..budget.min(MAX_POLL_EVENTS) {
            let event = match self.backend.poll() {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(error) => {
                    self.fence_data();
                    self.control.fail(error);
                    self.publish();
                    break;
                }
            };
            count += 1;
            let pending = self.control.accepts(event.operation, now_us);
            let unsolicited = self.control.unsolicited(event.operation);
            if !pending && !unsolicited {
                continue;
            }
            match event.value {
                UsbEvent::Attached(connection)
                    if unsolicited && connection.attachment > self.last_attachment =>
                {
                    self.fence_data();
                    self.last_attachment = connection.attachment;
                    self.snapshot.connection = Some(connection);
                    self.control.status.enabled = true;
                    self.control.complete(Phase::Idle);
                }
                UsbEvent::Detached { attachment }
                    if unsolicited
                        && self
                            .snapshot
                            .connection
                            .is_some_and(|c| c.attachment == attachment) =>
                {
                    self.fence_data();
                    self.snapshot.connection = None;
                    self.control.status.enabled = false;
                    self.control.complete(Phase::Off);
                }
                UsbEvent::ModeChanged { attachment, mode }
                    if pending
                        && self.requested == Some(mode)
                        && self
                            .snapshot
                            .connection
                            .is_some_and(|c| c.attachment == attachment)
                        && self.snapshot.unlocked
                        && self.control.status.authorized =>
                {
                    self.snapshot.mode = mode;
                    self.requested = None;
                    self.control.complete(if mode == UsbMode::ChargeOnly {
                        Phase::Idle
                    } else {
                        Phase::Connected
                    });
                }
                UsbEvent::Failed(error) if pending => {
                    self.fence_data();
                    self.control.fail(error);
                }
                _ => {}
            }
            self.publish();
        }
        count
    }
}
