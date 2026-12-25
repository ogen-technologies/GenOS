//! Durable binary WAP reception owner, composed by Connections.
use gen_hal::services::BlockDevice;
use gen_runtime::{
    Runtime,
    blob_store::PageCursor,
    communication_store::{JournalId, OutgoingContext},
    wap_push_store::{GROUPS, WapCommit, WapScan},
};
use gen_telephony::{Backend, SubscriptionIdentity, inbox::ReceivedWap};

/// Values originate from the trusted supervisor; current() must revalidate its
/// operation/policy generation, not merely return a captured boolean.
pub trait Authority {
    fn current(&self) -> bool;
    fn first_unlock_done(&self) -> bool;
    fn unlocked(&self) -> bool;
    fn allowed(&self) -> bool;
    fn modem_epoch(&self) -> u64;
}
struct Pending {
    receipt: ReceivedWap,
    identity: SubscriptionIdentity,
    scan: Option<WapScan>,
    committed: Option<WapCommit>,
    journal: Option<JournalId>,
    acked: bool,
}
pub struct WapWorker {
    pending: Option<Pending>,
    after: Option<u64>,
    errors: u8,
    recovering: bool,
    cursor: Option<PageCursor>,
    groups: [Option<u64>; GROUPS],
    group_count: usize,
    notification: Option<JournalId>,
}
const _: () = assert!(core::mem::size_of::<WapWorker>() <= 1536);
impl WapWorker {
    pub const fn new() -> Self {
        Self {
            pending: None,
            after: None,
            errors: 0,
            recovering: true,
            cursor: None,
            groups: [None; GROUPS],
            group_count: 0,
            notification: None,
        }
    }
    pub fn lock(&mut self) {
        self.pending = None;
        self.after = None;
        self.errors = 0;
        self.recovering = true;
        self.cursor = None;
        self.groups = [None; GROUPS];
        self.group_count = 0;
        self.notification = None;
    }
    pub fn unlock(&mut self) {
        self.lock();
        self.after = Some(0);
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.after
    }
    /// Wake hint only: the journal retains every pending notification durably.
    pub fn take_notification(&mut self) -> Option<JournalId> {
        self.notification.take()
    }
    fn failed(&mut self, now: u64) {
        self.errors = self.errors.saturating_add(1);
        self.after = (self.errors < 6).then(|| now.saturating_add(1_000_000u64 << self.errors));
    }
    fn more(&mut self, now: u64) {
        self.errors = 0;
        self.after = Some(now.saturating_add(1_000));
    }
    pub fn poll<D: BlockDevice, B: Backend, A: Authority>(
        &mut self,
        runtime: &mut Runtime<D>,
        backend: &mut B,
        authority: &A,
        now: u64,
    ) -> bool {
        if !authority.current()
            || !authority.first_unlock_done()
            || !authority.unlocked()
            || !authority.allowed()
            || !runtime.unlocked()
        {
            backend.set_wap_reception(false);
            self.lock();
            return false;
        }
        backend.set_wap_reception(true);
        if self.errors >= 6 || self.after.is_some_and(|at| at > now) {
            return false;
        }
        if self.recovering {
            match runtime.wap_groups_page(self.cursor) {
                Ok((rows, next)) => {
                    for group in rows.into_iter().flatten() {
                        self.group_count += 1;
                        if self.group_count > GROUPS {
                            self.failed(now);
                            return true;
                        }
                        if group.complete
                            && let Some(slot) = self.groups.iter_mut().find(|v| v.is_none())
                        {
                            *slot = Some(group.operation);
                        }
                    }
                    self.cursor = next;
                    self.recovering = next.is_some();
                    self.more(now);
                }
                Err(_) => {
                    self.cursor = None;
                    self.groups = [None; GROUPS];
                    self.group_count = 0;
                    self.failed(now);
                }
            }
            return true;
        }
        if let Some(slot) = self.groups.iter().position(Option::is_some) {
            let operation = self.groups[slot].expect("occupied");
            match runtime.promote_wap_group(operation) {
                Ok(id) => {
                    if !authority.current() {
                        self.lock();
                        return true;
                    }
                    self.notification = Some(id);
                    match runtime.retire_wap_group(operation, id) {
                        Ok(()) => {
                            self.groups[slot] = None;
                            self.more(now);
                        }
                        Err(_) => self.failed(now),
                    }
                }
                Err(_) => self.failed(now),
            }
            return true;
        }
        if self.pending.is_none() {
            let Some(receipt) = backend.poll_wap_push() else {
                self.after = None;
                return false;
            };
            if receipt.token.modem_epoch() != authority.modem_epoch() {
                return false;
            }
            let Some(identity) = backend.subscription_identity(receipt.token.subscription()) else {
                return false;
            };
            if identity.stable_sim == [0; 32] || identity.modem_identity == [0; 32] {
                return false;
            }
            self.pending = Some(Pending {
                receipt,
                identity,
                scan: Some(WapScan::default()),
                committed: None,
                journal: None,
                acked: false,
            });
        }
        let pending = self.pending.as_mut().expect("current receipt");
        let token = pending.receipt.token;
        if token.modem_epoch() != authority.modem_epoch()
            || !authority.current()
            || backend
                .subscription_identity(token.subscription())
                .is_none_or(|i| {
                    i.stable_sim != pending.identity.stable_sim
                        || i.modem_identity != pending.identity.modem_identity
                })
        {
            self.lock();
            return false;
        }
        let context = OutgoingContext {
            subscription: token.subscription().raw(),
            stable_sim: pending.identity.stable_sim,
            modem_identity: pending.identity.modem_identity,
            at: now,
        };
        if let Some(scan) = &mut pending.scan {
            match runtime.scan_wap_fragment(scan, &context, pending.receipt.raw_tpdu.as_bytes()) {
                Ok(false) => self.more(now),
                Ok(true) => {
                    let scan = pending.scan.take().expect("scan completed");
                    match runtime.commit_wap_fragment(
                        scan,
                        context,
                        pending.receipt.raw_tpdu.as_bytes(),
                    ) {
                        Ok(commit) => {
                            pending.committed = Some(commit);
                            self.more(now);
                        }
                        Err(_) => {
                            pending.scan = Some(WapScan::default());
                            self.failed(now);
                        }
                    }
                }
                Err(_) => {
                    pending.scan = Some(WapScan::default());
                    self.failed(now);
                }
            }
            return true;
        }
        let committed = pending.committed.expect("committed before ACK");
        if committed.complete && pending.journal.is_none() {
            match runtime.promote_wap_group(committed.operation) {
                Ok(id) => {
                    pending.journal = Some(id);
                    self.notification = Some(id);
                    self.more(now);
                }
                Err(_) => self.failed(now),
            }
            return true;
        }
        if !pending.acked {
            if !authority.current() {
                self.lock();
                return false;
            }
            match backend.acknowledge_received(token) {
                Ok(()) | Err(gen_telephony::Error::Stale) => {
                    pending.acked = true;
                    if !committed.complete {
                        self.pending = None;
                    }
                    self.more(now);
                }
                Err(_) => self.failed(now),
            }
            return false;
        }
        let id = pending.journal.expect("complete notification before ACK");
        match runtime.retire_wap_group(committed.operation, id) {
            Ok(()) => {
                self.pending = None;
                self.more(now);
            }
            Err(_) => self.failed(now),
        }
        true
    }
}
