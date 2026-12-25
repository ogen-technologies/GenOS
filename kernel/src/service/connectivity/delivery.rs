//! Bounded handoff from live SMS execution to durable delivery correlation.
//! No uptime is interpreted as UTC, and no report is ACKed before its commit.
use super::journal::Journal;
use gen_app_contract::AppError;
use gen_hal::services::BlockDevice;
use gen_runtime::{
    Runtime,
    communication_store::{JournalId, State},
};
use gen_telephony::{Backend, SegmentAccepted, Telephony, inbox::ReceivedReport};

pub trait Store {
    fn segment(&mut self, id: JournalId, accepted: SegmentAccepted) -> Result<(), AppError>;
    fn report(&mut self, sim: [u8; 32], tpdu: &[u8]) -> Result<(), AppError>;
    fn segment_at_utc(
        &mut self,
        id: JournalId,
        accepted: SegmentAccepted,
        _utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.segment(id, accepted)
    }
    fn report_at_utc(
        &mut self,
        sim: [u8; 32],
        tpdu: &[u8],
        _utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.report(sim, tpdu)
    }
    fn pending(&mut self) -> Result<Option<(JournalId, State)>, AppError>;
    fn commit(&mut self, id: JournalId, state: State) -> Result<(), AppError>;
    fn acknowledged(&mut self, id: JournalId, state: State) -> Result<(), AppError>;
}
impl<D: BlockDevice> Store for Runtime<D> {
    fn segment(&mut self, id: JournalId, accepted: SegmentAccepted) -> Result<(), AppError> {
        self.save_segment_acceptance(id, accepted, None)
    }
    fn report(&mut self, sim: [u8; 32], tpdu: &[u8]) -> Result<(), AppError> {
        self.save_delivery_report(sim, tpdu, None).map(|_| ())
    }
    fn segment_at_utc(
        &mut self,
        id: JournalId,
        accepted: SegmentAccepted,
        utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.save_segment_acceptance(id, accepted, utc)
    }
    fn report_at_utc(
        &mut self,
        sim: [u8; 32],
        tpdu: &[u8],
        utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.save_delivery_report(sim, tpdu, utc).map(|_| ())
    }
    fn pending(&mut self) -> Result<Option<(JournalId, State)>, AppError> {
        self.pending_delivery_update()
    }
    fn commit(&mut self, id: JournalId, state: State) -> Result<(), AppError> {
        self.update_communication_status(id, state)
    }
    fn acknowledged(&mut self, id: JournalId, state: State) -> Result<(), AppError> {
        self.acknowledge_delivery_update(id, state)
    }
}
struct Report {
    value: ReceivedReport,
    committed: bool,
}
pub struct Worker {
    report: Option<Report>,
    scan: bool,
    after: Option<u64>,
    errors: u8,
    clock: gen_hal::status::UtcTracker,
}
impl Worker {
    pub const fn new() -> Self {
        Self {
            report: None,
            scan: false,
            after: None,
            errors: 0,
            clock: gen_hal::status::UtcTracker::new(),
        }
    }
    pub fn unlock(&mut self) {
        self.scan = true;
        self.after = Some(0);
        self.errors = 0;
    }
    pub fn lock(&mut self) {
        self.report = None;
        self.scan = false;
        self.after = None;
        self.errors = 0;
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.after
    }
    fn success(&mut self, now: u64) {
        self.errors = 0;
        self.after = Some(now.saturating_add(1_000));
    }
    fn failed(&mut self, now: u64) {
        self.errors = self.errors.saturating_add(1);
        self.after = (self.errors < 6).then(|| now.saturating_add(1_000_000u64 << self.errors));
    }
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn poll<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &mut B,
        owner: &mut Telephony,
        journal: &mut Journal,
        now: u64,
        current: impl Fn() -> bool,
    ) -> bool {
        self.poll_qualified(store, backend, owner, journal, now, None, current)
    }
    pub fn qualified_utc(
        &mut self,
        reading: Option<gen_hal::status::QualifiedUtc>,
        now: u64,
    ) -> Option<u64> {
        self.clock.observe(reading, now)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn poll_qualified<S: Store, B: Backend>(
        &mut self,
        store: &mut S,
        backend: &mut B,
        owner: &mut Telephony,
        journal: &mut Journal,
        now: u64,
        reading: Option<gen_hal::status::QualifiedUtc>,
        current: impl Fn() -> bool,
    ) -> bool {
        let utc = self.qualified_utc(reading, now);
        if !current() {
            self.lock();
            return false;
        }
        if self.errors >= 6 || self.after.is_some_and(|at| at > now) {
            return false;
        }
        if let Some(accepted) = owner.segment_acceptance() {
            let Some(id) = journal.message_record(accepted.message) else {
                self.failed(now);
                return false;
            };
            if store.segment_at_utc(id, accepted, utc).is_err() {
                self.failed(now);
                return true;
            }
            if !current() {
                self.lock();
                return true;
            }
            if owner.acknowledge_segment_acceptance(accepted).is_ok() {
                journal.segment_committed(accepted);
            }
            self.scan = true;
            self.success(now);
            return true;
        }
        if self.report.is_none() {
            self.report = backend.poll_delivery_report().map(|value| Report {
                value,
                committed: false,
            });
        }
        if let Some(report) = &mut self.report {
            if report.value.token.modem_epoch() != owner.snapshot().modem_epoch {
                self.report = None;
                return false;
            }
            let mut wrote = false;
            if !report.committed {
                let Some(identity) =
                    backend.subscription_identity(report.value.token.subscription())
                else {
                    self.failed(now);
                    return false;
                };
                if identity.stable_sim == [0; 32] || identity.modem_identity == [0; 32] {
                    self.failed(now);
                    return false;
                }
                if store
                    .report_at_utc(identity.stable_sim, report.value.raw_tpdu.as_bytes(), utc)
                    .is_err()
                {
                    self.failed(now);
                    return true;
                }
                report.committed = true;
                wrote = true;
            }
            if !current() {
                self.lock();
                return wrote;
            }
            let token = self.report.as_ref().expect("current report").value.token;
            match backend.acknowledge_received(token) {
                Ok(()) | Err(gen_telephony::Error::Stale) => {
                    self.report = None;
                    self.scan = true;
                    self.success(now);
                }
                Err(_) => self.failed(now),
            }
            return wrote;
        }
        if self.scan {
            match store.pending() {
                Ok(Some((id, state))) => {
                    if !current() {
                        self.lock();
                        return false;
                    }
                    if store.commit(id, state).is_err() {
                        self.failed(now);
                        return true;
                    }
                    if !current() {
                        self.lock();
                        return true;
                    }
                    journal.delivery_committed(id, state);
                    if store.acknowledged(id, state).is_err() {
                        self.failed(now);
                        return true;
                    }
                    self.success(now);
                    return true;
                }
                Ok(None) => {
                    self.scan = false;
                    self.after = None;
                }
                Err(_) => {
                    self.failed(now);
                    return false;
                }
            }
        }
        self.after = None;
        false
    }
}
