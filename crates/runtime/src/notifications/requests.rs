//! Memory-only SVC admission. The supervisor drains one request per pass.
use super::*;
use gen_app_contract::{AppInstanceId, Resource, notifications::application::Command};
use gen_apps::ApplicationManager;
use gen_policy::{AuthorizationStamp, Lease};
use gen_system::account::DataScope;
const QUEUED: usize = 8;
struct Pending {
    ticket: u64,
    command: Command,
    owner: AppId,
    instance: AppInstanceId,
    scope: DataScope,
    epoch: u64,
    stamp: AuthorizationStamp,
    lease: Option<Lease>,
}
#[derive(Clone, Copy)]
struct ResultSlot {
    ticket: u64,
    owner: AppId,
    instance: AppInstanceId,
    scope: DataScope,
    result: management::Receipt,
}
#[derive(Clone, Copy)]
struct Rate {
    owner: AppId,
    start: u64,
    count: u8,
}
pub(crate) struct Requests {
    queue: crate::dispatch::Queue<Pending, QUEUED>,
    rates: [Option<Rate>; 16],
    next: u64,
    receipts: [Option<ResultSlot>; QUEUED],
}
const _: () = assert!(core::mem::size_of::<Requests>() <= 8 * 1024);
impl Default for Requests {
    fn default() -> Self {
        Self {
            queue: crate::dispatch::Queue::new(),
            rates: [None; 16],
            next: 1,
            receipts: [None; QUEUED],
        }
    }
}
impl Requests {
    pub(crate) fn clear(&mut self) {
        while self.queue.pop().is_some() {}
        self.rates.fill(None);
        self.receipts.fill(None);
    }
    pub(crate) fn pending(&self) -> bool {
        self.queue.iter().next().is_some()
    }
}
impl<D: gen_hal::services::BlockDevice> crate::Runtime<D> {
    /// Returns local queue admission only. It does not promise durable delivery.
    /// No allocation, cryptography, block I/O or service wait occurs here.
    pub fn submit_notification(
        &mut self,
        manager: &mut ApplicationManager,
        instance: AppInstanceId,
        command: Command,
        now: u64,
    ) -> Result<u64, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        if let Command::Status { ticket } = command {
            return Ok(self
                .notification_status(manager, instance, ticket, now)?
                .encode());
        }
        if !self.setup_complete || command.channel() == 0 {
            return Err(AppError::Denied);
        }
        if self.notification_requests.queue.iter().count() == QUEUED {
            return Err(AppError::Busy);
        }
        let enabled = !matches!(command, Command::Subscribe { enabled: false, .. });
        if enabled
            && !manager
                .validate_instance(instance)?
                .manifest
                .permissions
                .contains(Resource::Notifications)
        {
            return Err(AppError::Denied);
        }
        let slot = self
            .notification_requests
            .rates
            .iter()
            .position(|r| r.is_some_and(|r| r.owner == owner))
            .or_else(|| {
                self.notification_requests
                    .rates
                    .iter()
                    .position(Option::is_none)
            })
            .ok_or(AppError::Capacity)?;
        let mut rate = self.notification_requests.rates[slot].unwrap_or(Rate {
            owner,
            start: now,
            count: 0,
        });
        if now.saturating_sub(rate.start) >= 60 {
            rate.start = now;
            rate.count = 0;
        }
        if rate.count >= 8 {
            return Err(AppError::Busy);
        }
        let next = self
            .notification_requests
            .next
            .checked_add(1)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or(AppError::Capacity)?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        let receipt_slot = self
            .notification_requests
            .receipts
            .iter()
            .position(Option::is_none)
            .or_else(|| {
                self.notification_requests
                    .receipts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| {
                        r.filter(|r| r.result != management::Receipt::Queued)
                            .map(|r| (i, r.ticket))
                    })
                    .min_by_key(|(_, ticket)| *ticket)
                    .map(|(i, _)| i)
            })
            .ok_or(AppError::Busy)?;
        let lease = if enabled {
            Some(
                manager
                    .trusted_policy_mut()
                    .open(instance.subject, Resource::Notifications, now)
                    .map_err(|_| AppError::Denied)?,
            )
        } else {
            None
        };
        let stamp = manager
            .policy()
            .authorization_stamp(instance.subject)
            .ok_or(AppError::StaleInstance)?;
        self.notification_requests
            .queue
            .push(Pending {
                ticket: self.notification_requests.next,
                command,
                owner,
                instance,
                scope,
                epoch: manager.policy().privacy_revision(),
                stamp,
                lease,
            })
            .map_err(|_| AppError::Busy)?;
        let id = self.notification_requests.next;
        self.notification_requests.receipts[receipt_slot] = Some(ResultSlot {
            ticket: id,
            owner,
            instance,
            scope,
            result: management::Receipt::Queued,
        });
        self.notification_requests.next = next;
        rate.count += 1;
        self.notification_requests.rates[slot] = Some(rate);
        Ok(id)
    }
    pub fn notification_requests_pending(&self) -> bool {
        self.notification_requests.pending()
    }
    pub fn notification_status(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        ticket: u64,
        now: u64,
    ) -> Result<management::Receipt, AppError> {
        self.clock(now)?;
        let owner = self.caller(manager, instance)?;
        let scope = self.data_scope().ok_or(AppError::Locked)?;
        self.notification_requests
            .receipts
            .iter()
            .flatten()
            .find(|r| {
                r.ticket == ticket && r.owner == owner && r.instance == instance && r.scope == scope
            })
            .map(|r| r.result)
            .ok_or(AppError::Denied)
    }
    /// Background owns the commit. Invalidated queue entries are discarded and
    /// erased, and an ambiguous write is never automatically replayed.
    pub fn process_notification(
        &mut self,
        manager: &mut ApplicationManager,
        center: &mut Center,
        now: u64,
    ) -> Result<bool, AppError> {
        self.clock(now)?;
        self.key()?;
        let Some(pending) = self.notification_requests.queue.pop() else {
            return Ok(false);
        };
        let result = (|| {
            if self.caller(manager, pending.instance) != Ok(pending.owner)
                || self.data_scope() != Some(pending.scope)
                || manager.policy().privacy_revision() != pending.epoch
                || manager
                    .policy()
                    .authorization_stamp(pending.instance.subject)
                    .as_ref()
                    != Some(&pending.stamp)
            {
                return Err(AppError::StaleInstance);
            }
            if let Some(lease) = &pending.lease {
                manager
                    .trusted_policy_mut()
                    .authorize(pending.instance.subject, lease, now)
                    .map_err(|_| AppError::Denied)?;
            }
            self.checkpoint()?;
            self.reconcile_notification_installations(center)?;
            let installation_epoch = self
                .notification_installation_epoch(pending.owner)
                .ok_or(AppError::StaleInstance)?;
            let mut staged = alloc::boxed::Box::new(center.clone());
            let changed = staged.application_command_installed(
                pending.owner,
                installation_epoch,
                &pending.command,
                now,
            )?;
            if changed {
                self.save_notifications(&staged)?;
                *center = *staged;
            }
            self.checkpoint()?;
            Ok(changed)
        })();
        if let Some(receipt) = self
            .notification_requests
            .receipts
            .iter_mut()
            .flatten()
            .find(|r| r.ticket == pending.ticket)
        {
            let generation = center.channel_generation(pending.owner, pending.command.channel());
            receipt.result = match result {
                Ok(true) => management::Receipt::Committed { generation },
                Ok(false) => management::Receipt::Unchanged { generation },
                Err(error) => management::Receipt::Rejected(error),
            };
        }
        result
    }
}
