//! Durable SMS execution-to-delivery handoff. This privileged store is not an
//! app ABI and never treats a modem MR, epoch, or missing report as delivery.
use super::*;
use communication_store::{JournalId, Kind, State};
use gen_storage::WritePlan;
use gen_telephony::{
    SegmentAccepted,
    sms::{self, DeliveryStatus, StatusReport, Timestamp},
};

pub const MAX_TRACKED_MESSAGES: usize = 64;
pub const MAX_REPORTS: usize = 16;
pub const RETENTION_SECONDS: u64 = 7 * 24 * 60 * 60;
const ROWS_PER_PAGE: usize = 8;
const TRACKING_PAGES: usize = MAX_TRACKED_MESSAGES / ROWS_PER_PAGE;
const PAGES: usize = TRACKING_PAGES + 2;
const OWNER: AppId = {
    let mut id = [0; 32];
    id[31] = 249;
    AppId(id)
};
const MAGIC: &[u8; 6] = b"OGDL\x01\0";
const PAGE_MAGIC: &[u8; 4] = b"DLP1";
const MAX_PAGE: usize = 8192;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryCorrelation {
    Unmatched,
    Ambiguous,
    Matched { journal: JournalId, state: State },
}
#[derive(Clone, Copy, Default)]
struct Meta {
    revision: u64,
    hash: [u8; 32],
}
// 0 = never used, 1 = used without reliable UTC (permanently ambiguous).
struct Ledger {
    sim: Zeroizing<[u8; 32]>,
    last_utc: [u64; 256],
}
impl Drop for Ledger {
    fn drop(&mut self) {
        self.last_utc.zeroize();
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Part {
    operation: u64,
    epoch: u64,
    reference: u8,
    status: u8,
    report_hash: [u8; 32],
}
struct Tracking {
    id: JournalId,
    sim: Zeroizing<[u8; 32]>,
    number: gen_telephony::Text<32>,
    subscription: u64,
    message: u64,
    total: u8,
    reused: u8,
    accepted_utc: Option<u64>,
    desired: Option<State>,
    published: Option<State>,
    parts: [Option<Part>; 8],
}
impl Drop for Tracking {
    fn drop(&mut self) {
        for part in self.parts.iter_mut().flatten() {
            part.operation.zeroize();
            part.epoch.zeroize();
            part.reference.zeroize();
            part.status.zeroize();
            part.report_hash.zeroize();
        }
        self.subscription.zeroize();
        self.message.zeroize();
        self.total.zeroize();
        self.reused.zeroize();
        self.accepted_utc.zeroize();
    }
}
struct Report {
    sim: Zeroizing<[u8; 32]>,
    raw: Zeroizing<Vec<u8>>,
    received_utc: Option<u64>,
}
impl Drop for Report {
    fn drop(&mut self) {
        self.received_utc.zeroize();
    }
}
pub(crate) struct Store {
    revision: u64,
    reference: u32,
    utc_watermark: u64,
    ledgers: Vec<Ledger>,
    rows: Vec<Tracking>,
    reports: Vec<Report>,
    pages: [Meta; PAGES],
}
fn blank_tracking() -> Tracking {
    let mut id = [1; 40];
    id[32..].copy_from_slice(&1u64.to_le_bytes());
    Tracking {
        id: JournalId::from_bytes(&id).expect("constant ID"),
        sim: Zeroizing::new([0; 32]),
        number: gen_telephony::Text::empty(),
        subscription: 0,
        message: 0,
        total: 0,
        reused: 0,
        accepted_utc: None,
        desired: None,
        published: None,
        parts: [None; 8],
    }
}
impl Store {
    fn clear_spare(&mut self) {
        self.rows.resize_with(self.rows.capacity(), blank_tracking);
        self.reports
            .resize_with(self.reports.capacity(), || Report {
                sim: Zeroizing::new([0; 32]),
                raw: Zeroizing::new(Vec::new()),
                received_utc: None,
            });
        self.reference.zeroize();
        self.utc_watermark.zeroize();
        self.revision.zeroize();
        for page in &mut self.pages {
            page.hash.zeroize();
            page.revision.zeroize();
        }
    }
}
impl Default for Store {
    fn default() -> Self {
        Self {
            revision: 0,
            reference: 1,
            utc_watermark: 0,
            ledgers: Vec::with_capacity(4),
            rows: Vec::with_capacity(MAX_TRACKED_MESSAGES),
            reports: Vec::with_capacity(MAX_REPORTS),
            pages: [Meta::default(); PAGES],
        }
    }
}
pub(crate) struct Cache {
    scope: Zeroizing<[u8; 32]>,
    revision: u64,
    store: Store,
}
impl core::ops::Deref for Cache {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.store
    }
}
impl core::ops::DerefMut for Cache {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}
const MAX_CACHE_BYTES: usize = core::mem::size_of::<Cache>()
    + 4 * core::mem::size_of::<Ledger>()
    + MAX_TRACKED_MESSAGES * core::mem::size_of::<Tracking>()
    + MAX_REPORTS * (core::mem::size_of::<Report>() + sms::MAX_TPDU);
const _: () = assert!(MAX_CACHE_BYTES <= 64 * 1024);
impl Drop for Cache {
    fn drop(&mut self) {
        self.store.clear_spare();
        self.revision.zeroize();
    }
}
fn fail<T>() -> Result<T, AppError> {
    Err(AppError::Invalid)
}
fn utc(value: Option<u64>) -> Result<Option<u64>, AppError> {
    if value.is_some_and(|v| !(946_684_800..4_102_444_800).contains(&v)) {
        return fail();
    }
    Ok(value)
}
fn state_byte(s: Option<State>) -> u8 {
    match s {
        None => 0,
        Some(State::Delivered) => 1,
        Some(State::Failed) => 2,
        _ => 3,
    }
}
fn read_state(b: u8) -> Result<Option<State>, AppError> {
    match b {
        0 => Ok(None),
        1 => Ok(Some(State::Delivered)),
        2 => Ok(Some(State::Failed)),
        _ => fail(),
    }
}
fn number(value: &str) -> Result<gen_telephony::Text<32>, AppError> {
    let digits = value.strip_prefix('+').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return fail();
    }
    gen_telephony::Text::new(value).map_err(|_| AppError::Invalid)
}
pub(crate) fn timestamp_utc(t: Timestamp) -> u64 {
    let year = 2000 + t.year as u64;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut days = 0;
    for y in 1970..year {
        days += if leap(y) { 366 } else { 365 };
    }
    for m in 1..t.month {
        days += match m {
            2 => {
                if leap(year) {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
    }
    days += t.day as u64 - 1;
    (days * 86400 + t.hour as u64 * 3600 + t.minute as u64 * 60 + t.second as u64)
        .saturating_add_signed(-(t.offset_quarters as i64) * 900)
}
impl Store {
    fn observe_time(&mut self, now: Option<u64>) -> Result<(), AppError> {
        if let Some(now) = utc(now)? {
            if now < self.utc_watermark {
                return Err(AppError::StaleInstance);
            }
            self.utc_watermark = now;
        }
        Ok(())
    }
    fn ledger(&mut self, sim: [u8; 32]) -> Result<&mut Ledger, AppError> {
        if sim == [0; 32] {
            return fail();
        }
        if let Some(i) = self.ledgers.iter().position(|l| *l.sim == sim) {
            return Ok(&mut self.ledgers[i]);
        }
        if self.ledgers.len() == 4 {
            return Err(AppError::Capacity);
        }
        self.ledgers.push(Ledger {
            sim: Zeroizing::new(sim),
            last_utc: [0; 256],
        });
        Ok(self.ledgers.last_mut().expect("inserted"))
    }
    fn record_reference(
        &mut self,
        sim: [u8; 32],
        reference: u8,
        at: Option<u64>,
    ) -> Result<bool, AppError> {
        let ledger = self.ledger(sim)?;
        let previous = ledger.last_utc[reference as usize];
        let reused = previous != 0
            && (previous == 1 || at.is_none_or(|at| at.saturating_sub(previous) <= 600));
        ledger.last_utc[reference as usize] = if previous == 1 || at.is_some_and(|at| previous > at)
        {
            1
        } else {
            at.unwrap_or(1)
        };
        Ok(reused)
    }
    fn retire_submitted(&mut self, index: usize) -> Result<(), AppError> {
        let row = self.rows.get(index).ok_or(AppError::Invalid)?;
        if row.desired.is_some()
            || row.published.is_some()
            || row.parts[..row.total as usize].iter().any(Option::is_none)
        {
            return Err(AppError::Capacity);
        }
        let sim = *row.sim;
        let parts = row.parts;
        let ledger = self.ledger(sim)?;
        for part in parts.iter().flatten() {
            ledger.last_utc[part.reference as usize] = 1;
        }
        self.rows.remove(index);
        Ok(())
    }
    fn match_report(&self, sim: [u8; 32], report: &StatusReport) -> DeliveryCorrelation {
        let mut found = None;
        for row in &self.rows {
            if *row.sim != sim || row.number.as_str() != report.recipient.as_str() {
                continue;
            }
            for (index, part) in row.parts.iter().enumerate() {
                let Some(part) = part.filter(|p| p.reference == report.reference) else {
                    continue;
                };
                let _ = part;
                // A trusted UTC acceptance bounds SMSC clock skew. Uptime is
                // never substituted. Overlapping reference windows remain
                // ambiguous, including after old tracking pages expire.
                let Some(at) = row.accepted_utc else {
                    return DeliveryCorrelation::Ambiguous;
                };
                if timestamp_utc(report.submitted).abs_diff(at) > 300 {
                    continue;
                }
                if row.reused & (1 << index) != 0 {
                    return DeliveryCorrelation::Ambiguous;
                }
                if found.is_some() {
                    return DeliveryCorrelation::Ambiguous;
                }
                found = Some(row.id);
            }
        }
        match found {
            Some(journal) => DeliveryCorrelation::Matched {
                journal,
                state: State::Submitted,
            },
            None => DeliveryCorrelation::Unmatched,
        }
    }
    fn reconcile(&mut self) -> Result<(), AppError> {
        for report in &self.reports {
            if report.received_utc.is_none() {
                continue;
            }
            let decoded = sms::decode_status_report(&report.raw).map_err(|_| AppError::Invalid)?;
            let DeliveryCorrelation::Matched { journal, .. } =
                self.match_report(*report.sim, &decoded)
            else {
                continue;
            };
            let row = self
                .rows
                .iter_mut()
                .find(|r| r.id == journal)
                .expect("matched");
            let part = row
                .parts
                .iter_mut()
                .flatten()
                .find(|p| p.reference == decoded.reference)
                .expect("matched part");
            part.report_hash = gen_crypto::digest(&report.raw);
            let next = match decoded.category {
                DeliveryStatus::Delivered => 1,
                DeliveryStatus::PermanentFailure | DeliveryStatus::TemporaryNoRetry => 2,
                _ => 0,
            };
            if next != 0 {
                part.status = if part.status == 0 || part.status == next {
                    next
                } else {
                    3 // conflicting terminal reports require reconciliation
                };
            }
            // Conflicting terminal reports never turn a previous failure into
            // delivered or overwrite an already durable delivered outcome.
        }
        for row in &mut self.rows {
            row.desired = if row.parts.iter().flatten().any(|p| p.status == 3) {
                None
            } else if row.parts.iter().flatten().any(|p| p.status == 2) {
                Some(State::Failed)
            } else if row.parts[..row.total as usize]
                .iter()
                .all(|p| p.is_some_and(|p| p.status == 1))
            {
                Some(State::Delivered)
            } else {
                None
            };
            if row.published.is_some() {
                row.desired = row.published;
            }
        }
        // The authenticated per-segment result and report digest have now
        // absorbed matched reports. Keep only unresolved raw reports; otherwise
        // sixteen partial multipart messages could deadlock the report queue.
        let matched: Vec<bool> = self
            .reports
            .iter()
            .map(|report| {
                report.received_utc.is_some()
                    && sms::decode_status_report(&report.raw).is_ok_and(|decoded| {
                        matches!(
                            self.match_report(*report.sim, &decoded),
                            DeliveryCorrelation::Matched { .. }
                        )
                    })
            })
            .collect();
        let mut index = 0;
        self.reports.retain(|_| {
            let keep = !matched[index];
            index += 1;
            keep
        });
        Ok(())
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        if n > self.0.len() {
            return fail();
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    fn u64(&mut self) -> Result<u64, AppError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn end(self) -> Result<(), AppError> {
        if self.0.is_empty() { Ok(()) } else { fail() }
    }
}
fn put64(out: &mut Vec<u8>, n: u64) {
    out.extend_from_slice(&n.to_le_bytes());
}
fn index_bytes(store: &Store) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(
        19 + store.ledgers.len() * 2080 + PAGES * 40,
    ));
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&store.reference.to_le_bytes());
    put64(&mut out, store.utc_watermark);
    out.push(store.ledgers.len() as u8);
    for ledger in &store.ledgers {
        out.extend_from_slice(&*ledger.sim);
        for at in ledger.last_utc {
            put64(&mut out, at);
        }
    }
    for page in store.pages {
        put64(&mut out, page.revision);
        out.extend_from_slice(&page.hash);
    }
    out
}
fn decode_index(bytes: &[u8]) -> Result<Store, AppError> {
    let mut r = Reader(bytes);
    if r.take(6)? != MAGIC {
        return fail();
    }
    let reference = u32::from_le_bytes(r.array()?);
    if !(1..=65536).contains(&reference) {
        return fail();
    }
    let watermark = r.u64()?;
    if watermark != 0 {
        utc(Some(watermark))?;
    }
    let mut store = Store {
        reference,
        utc_watermark: watermark,
        ..Store::default()
    };
    let count = r.byte()?;
    if count > 4 {
        return fail();
    }
    for _ in 0..count {
        let sim = r.array()?;
        if sim == [0; 32] || store.ledgers.iter().any(|l| *l.sim == sim) {
            return fail();
        }
        let mut last_utc = [0; 256];
        for at in &mut last_utc {
            *at = r.u64()?;
            if *at > 1 {
                utc(Some(*at))?;
            }
        }
        store.ledgers.push(Ledger {
            sim: Zeroizing::new(sim),
            last_utc,
        });
    }
    for page in &mut store.pages {
        page.revision = r.u64()?;
        page.hash = r.array()?;
        if (page.revision == 0) != (page.hash == [0; 32]) {
            return fail();
        }
    }
    r.end()?;
    Ok(store)
}
fn page_bytes(store: &Store, page: usize) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(MAX_PAGE));
    out.extend_from_slice(PAGE_MAGIC);
    if page < TRACKING_PAGES {
        let begin = (page * ROWS_PER_PAGE).min(store.rows.len());
        let end = ((page + 1) * ROWS_PER_PAGE).min(store.rows.len());
        out.push((end - begin) as u8);
        for row in &store.rows[begin..end] {
            out.extend_from_slice(&row.id.to_bytes());
            out.extend_from_slice(&*row.sim);
            out.push(row.number.len() as u8);
            out.extend_from_slice(row.number.as_str().as_bytes());
            put64(&mut out, row.subscription);
            put64(&mut out, row.message);
            out.push(row.total);
            out.push(row.reused);
            put64(&mut out, row.accepted_utc.unwrap_or(0));
            out.push(state_byte(row.desired));
            out.push(state_byte(row.published));
            for part in row.parts {
                match part {
                    None => out.push(0),
                    Some(p) => {
                        out.push(1);
                        put64(&mut out, p.operation);
                        put64(&mut out, p.epoch);
                        out.push(p.reference);
                        out.push(p.status);
                        out.extend_from_slice(&p.report_hash);
                    }
                }
            }
        }
    } else {
        let begin = ((page - TRACKING_PAGES) * 8).min(store.reports.len());
        let end = ((page - TRACKING_PAGES + 1) * 8).min(store.reports.len());
        out.push((end - begin) as u8);
        for report in &store.reports[begin..end] {
            out.extend_from_slice(&*report.sim);
            put64(&mut out, report.received_utc.unwrap_or(0));
            out.extend_from_slice(&(report.raw.len() as u16).to_le_bytes());
            out.extend_from_slice(&report.raw);
        }
    }
    out
}
fn decode_page(store: &mut Store, page: usize, bytes: &[u8]) -> Result<(), AppError> {
    if bytes.len() > MAX_PAGE {
        return fail();
    }
    let mut r = Reader(bytes);
    if r.take(4)? != PAGE_MAGIC {
        return fail();
    }
    let count = r.byte()? as usize;
    if count > ROWS_PER_PAGE {
        return fail();
    }
    for _ in 0..count {
        if page < TRACKING_PAGES {
            let id = JournalId::from_bytes(r.take(40)?)?;
            let sim = r.array()?;
            let length = r.byte()? as usize;
            let number =
                number(core::str::from_utf8(r.take(length)?).map_err(|_| AppError::Invalid)?)?;
            let subscription = r.u64()?;
            let message = r.u64()?;
            let total = r.byte()?;
            let reused = r.byte()?;
            let at = r.u64()?;
            let accepted_utc = utc((at != 0).then_some(at))?;
            let desired = read_state(r.byte()?)?;
            let published = read_state(r.byte()?)?;
            if sim == [0; 32]
                || subscription == 0
                || message == 0
                || !(1..=8).contains(&total)
                || u16::from(reused) >= (1u16 << total)
                || (published.is_some() && desired != published)
                || store.rows.iter().any(|row| row.id == id)
            {
                return fail();
            }
            let mut parts = [None; 8];
            for (i, part) in parts.iter_mut().enumerate() {
                match r.byte()? {
                    0 => {}
                    1 => {
                        let p = Part {
                            operation: r.u64()?,
                            epoch: r.u64()?,
                            reference: r.byte()?,
                            status: r.byte()?,
                            report_hash: r.array()?,
                        };
                        if i >= total as usize
                            || p.operation == 0
                            || p.epoch == 0
                            || p.status > 3
                            || (p.status != 0 && p.report_hash == [0; 32])
                        {
                            return fail();
                        }
                        *part = Some(p);
                    }
                    _ => return fail(),
                }
            }
            store.rows.push(Tracking {
                id,
                sim: Zeroizing::new(sim),
                number,
                subscription,
                message,
                total,
                reused,
                accepted_utc,
                desired,
                published,
                parts,
            });
        } else {
            let sim = r.array()?;
            let at = r.u64()?;
            let received_utc = utc((at != 0).then_some(at))?;
            let length = u16::from_le_bytes(r.array()?) as usize;
            if sim == [0; 32] || length > sms::MAX_TPDU {
                return fail();
            }
            let raw = Zeroizing::new(r.take(length)?.to_vec());
            sms::decode_status_report(&raw).map_err(|_| AppError::Invalid)?;
            if store
                .reports
                .iter()
                .any(|p| *p.sim == sim && *p.raw == *raw)
            {
                return fail();
            }
            store.reports.push(Report {
                sim: Zeroizing::new(sim),
                raw,
                received_utc,
            });
        }
    }
    r.end()
}
impl<D: BlockDevice> Runtime<D> {
    /// Conservative retention guard for explicit journal purge. A tracked row,
    /// including unresolved or ambiguous delivery, retains its journal payload.
    /// Recycled rows have already moved their MR ambiguity into the stable SIM
    /// ledger and no longer need that payload. Unmatched reports refer to no ID.
    pub fn communication_delivery_reference_pending(
        &mut self,
        id: JournalId,
    ) -> Result<bool, AppError> {
        if id.to_bytes()[..32] != self.communication_scope_id()? {
            return Err(AppError::Denied);
        }
        let store = self.load_delivery_store()?;
        let pending = store.rows.iter().any(|row| row.id == id);
        self.checkpoint()?;
        self.delivery = Some(store);
        Ok(pending)
    }
    fn delivery_scope(&mut self) -> Result<([u8; 32], gen_storage::ObjectId), AppError> {
        self.checkpoint()?;
        if self.temporary_data() {
            return Err(AppError::Denied);
        }
        self.private_scope(OWNER, 0)
    }
    fn load_delivery_store(&mut self) -> Result<Box<Cache>, AppError> {
        let (scope, id) = self.delivery_scope()?;
        if let Some(cache) = self
            .delivery
            .take()
            .filter(|cache| *cache.scope == scope && cache.revision == cache.store.revision)
        {
            return Ok(cache);
        }
        let mut index_revision = 0;
        let mut state = match self.store.read(id).map_err(storage) {
            Ok(record) => {
                index_revision = record.revision;
                decode_index(
                    &self
                        .vault
                        .as_mut()
                        .ok_or(AppError::Locked)?
                        .decrypt_scoped(&scope, &id.0, record.revision, &record.bytes)?,
                )?
            }
            Err(AppError::NotFound) => Store::default(),
            Err(error) => return Err(error),
        };
        for page in 0..PAGES {
            self.checkpoint()?;
            let (_, id) = self.private_scope(OWNER, page as u32 + 1)?;
            match self.store.read(id).map_err(storage) {
                Ok(record) => {
                    let meta = state.pages[page];
                    if meta.revision == 0 || record.revision != meta.revision {
                        return fail();
                    }
                    let clear = self
                        .vault
                        .as_mut()
                        .ok_or(AppError::Locked)?
                        .decrypt_scoped(&scope, &id.0, record.revision, &record.bytes)?;
                    if gen_crypto::digest(&clear) != meta.hash {
                        return fail();
                    }
                    decode_page(&mut state, page, &clear)?;
                }
                Err(AppError::NotFound) if state.pages[page].revision == 0 => {}
                Err(error) => return Err(error),
            }
        }
        self.checkpoint()?;
        let journal_scope = self.communication_scope_id()?;
        if state.rows.iter().any(|row| {
            row.id.to_bytes()[..32] != journal_scope
                || !state.ledgers.iter().any(|ledger| *ledger.sim == *row.sim)
        }) {
            return fail();
        }
        state.revision = index_revision;
        Ok(Box::new(Cache {
            scope: Zeroizing::new(scope),
            revision: index_revision,
            store: state,
        }))
    }
    fn publish_delivery_cache(&mut self, mut cache: Box<Cache>) -> Result<(), AppError> {
        self.commit_delivery_store(&mut cache.store)?;
        cache.revision = cache.store.revision;
        self.delivery = Some(cache);
        Ok(())
    }
    fn commit_delivery_store(&mut self, state: &mut Store) -> Result<(), AppError> {
        let (scope, id) = self.delivery_scope()?;
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let mut writes = Vec::with_capacity(PAGES + 1);
        for page in 0..PAGES {
            let clear = page_bytes(state, page);
            if clear.len() > MAX_PAGE {
                return Err(AppError::Capacity);
            }
            let hash = gen_crypto::digest(&clear);
            if hash == state.pages[page].hash || (state.pages[page].revision == 0 && clear[4] == 0)
            {
                continue;
            }
            let (_, page_id) = self.private_scope(OWNER, page as u32 + 1)?;
            let cipher = self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .encrypt_scoped(&scope, &page_id.0, revision, &clear)?;
            state.pages[page] = Meta { revision, hash };
            writes.push((page_id, cipher));
        }
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &index_bytes(state))?;
        writes.push((id, cipher));
        self.checkpoint()?;
        let mut plan = WritePlan::new();
        for (id, bytes) in &writes {
            plan.reserve(*id, bytes.len()).map_err(storage)?;
        }
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            for (id, bytes) in &writes {
                tx.put(*id, bytes).map_err(storage)?;
            }
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        self.checkpoint()?;
        state.revision = revision;
        Ok(())
    }
    fn make_delivery_room(&mut self, store: &mut Store) -> Result<(), AppError> {
        if store.rows.len() < MAX_TRACKED_MESSAGES {
            return Ok(());
        }
        let mut checked = 0u64;
        for _ in 0..MAX_TRACKED_MESSAGES {
            let candidate = store
                .rows
                .iter()
                .enumerate()
                .filter(|(index, row)| {
                    checked & (1u64 << index) == 0
                        && row.desired.is_none()
                        && row.published.is_none()
                        && row.parts[..row.total as usize].iter().all(Option::is_some)
                })
                .min_by_key(|(_, row)| row.id.value())
                .map(|(index, _)| index);
            let Some(index) = candidate else {
                return Err(AppError::Capacity);
            };
            checked |= 1u64 << index;
            if self.read_communication_record(store.rows[index].id)?.state == State::Submitted {
                return store.retire_submitted(index);
            }
        }
        Err(AppError::Capacity)
    }

    pub fn reserve_sms_reference(&mut self, stable_sim: [u8; 32]) -> Result<u16, AppError> {
        self.reserve_sms_reference_at_least(stable_sim, 1)
    }
    /// The supervisor supplies the still-live outbox cursor after a vault
    /// switch. Never reset a cursor or consume another vault's reservation.
    pub fn reserve_sms_reference_at_least(
        &mut self,
        stable_sim: [u8; 32],
        minimum: u16,
    ) -> Result<u16, AppError> {
        if minimum == 0 {
            return fail();
        }
        let mut store = self.load_delivery_store()?;
        store.ledger(stable_sim)?;
        store.reference = store.reference.max(u32::from(minimum));
        let reference = u16::try_from(store.reference).map_err(|_| AppError::Capacity)?;
        store.reference += 1;
        self.publish_delivery_cache(store)?;
        Ok(reference)
    }
    pub fn save_segment_acceptance(
        &mut self,
        id: JournalId,
        accepted: SegmentAccepted,
        accepted_at_utc: Option<u64>,
    ) -> Result<(), AppError> {
        utc(accepted_at_utc)?;
        let record = self.read_communication_record(id)?;
        if record.kind != Kind::OutgoingSms
            || record.subscription != accepted.ticket.subscription.raw()
            || record.stable_sim == [0; 32]
            || accepted.part == 0
            || accepted.part > accepted.total
            || accepted.total > 8
            || accepted.ticket.modem_epoch == 0
        {
            return fail();
        }
        let mut store = self.load_delivery_store()?;
        let slot = if let Some(slot) = store.rows.iter().position(|row| row.id == id) {
            slot
        } else {
            self.make_delivery_room(&mut store)?;
            let slot = store.rows.len();
            store.rows.push(Tracking {
                id,
                sim: Zeroizing::new(record.stable_sim),
                number: number(record.number.as_str())?,
                subscription: record.subscription,
                message: accepted.message.raw(),
                total: accepted.total,
                reused: 0,
                accepted_utc: accepted_at_utc,
                desired: None,
                published: None,
                parts: [None; 8],
            });
            slot
        };
        let row = &store.rows[slot];
        let index = accepted.part as usize - 1;
        let part = Part {
            operation: accepted.ticket.operation.raw(),
            epoch: accepted.ticket.modem_epoch,
            reference: accepted.reference,
            status: 0,
            report_hash: [0; 32],
        };
        if row.total != accepted.total
            || row.message != accepted.message.raw()
            || *row.sim != record.stable_sim
            || row.subscription != record.subscription
        {
            return fail();
        }
        if let Some(old) = row.parts[index] {
            let same = (old.operation, old.epoch, old.reference)
                == (part.operation, part.epoch, part.reference);
            self.delivery = Some(store);
            return if same { Ok(()) } else { fail() };
        }
        let reused =
            store.record_reference(record.stable_sim, accepted.reference, accepted_at_utc)?;
        let row = &mut store.rows[slot];
        row.accepted_utc = if row.parts.iter().all(Option::is_none) {
            accepted_at_utc
        } else {
            row.accepted_utc
                .zip(accepted_at_utc)
                .filter(|(first, at)| first.abs_diff(*at) <= 300)
                .map(|(first, _)| first)
        };
        row.parts[index] = Some(part);
        if reused {
            row.reused |= 1 << index;
        }
        store.reconcile()?;
        self.publish_delivery_cache(store)
    }
    /// Reserve bounded durable tracking before the first modem I/O. The
    /// outbox has assigned its ID and segment count but has not started yet.
    pub fn prepare_sms_delivery(
        &mut self,
        id: JournalId,
        message: gen_telephony::MessageId,
        parts: u8,
        accepted_at_utc: Option<u64>,
    ) -> Result<(), AppError> {
        utc(accepted_at_utc)?;
        let record = self.read_communication_record(id)?;
        if record.kind != Kind::OutgoingSms
            || record.subscription == 0
            || record.stable_sim == [0; 32]
            || !(1..=8).contains(&parts)
        {
            return fail();
        }
        let mut store = self.load_delivery_store()?;
        if let Some(row) = store.rows.iter().find(|r| r.id == id) {
            let same = row.message == message.raw() && row.total == parts;
            self.delivery = Some(store);
            return if same { Ok(()) } else { fail() };
        }
        self.make_delivery_room(&mut store)?;
        store.ledger(record.stable_sim)?;
        store.rows.push(Tracking {
            id,
            sim: Zeroizing::new(record.stable_sim),
            number: number(record.number.as_str())?,
            subscription: record.subscription,
            message: message.raw(),
            total: parts,
            reused: 0,
            accepted_utc: accepted_at_utc,
            desired: None,
            published: None,
            parts: [None; 8],
        });
        self.publish_delivery_cache(store)
    }
    pub fn save_delivery_report(
        &mut self,
        stable_sim: [u8; 32],
        raw_tpdu: &[u8],
        now_utc: Option<u64>,
    ) -> Result<DeliveryCorrelation, AppError> {
        let report = sms::decode_status_report(raw_tpdu).map_err(|_| AppError::Invalid)?;
        if stable_sim == [0; 32] {
            return fail();
        }
        let mut store = self.load_delivery_store()?;
        store.observe_time(now_utc)?;
        if let Some(existing) = store
            .reports
            .iter_mut()
            .find(|r| *r.sim == stable_sim && r.raw.as_slice() == raw_tpdu)
        {
            if existing.received_utc.is_none() {
                existing.received_utc = now_utc;
            }
            store.reconcile()?;
        } else {
            if store.reports.len() == MAX_REPORTS {
                return Err(AppError::Capacity);
            }
            store.reports.push(Report {
                sim: Zeroizing::new(stable_sim),
                raw: Zeroizing::new(raw_tpdu.to_vec()),
                received_utc: now_utc,
            });
            store.reconcile()?;
        }
        let result = match now_utc.map_or(DeliveryCorrelation::Ambiguous, |_| {
            store.match_report(stable_sim, &report)
        }) {
            DeliveryCorrelation::Matched { journal, .. } => DeliveryCorrelation::Matched {
                journal,
                state: store
                    .rows
                    .iter()
                    .find(|r| r.id == journal)
                    .and_then(|r| r.desired)
                    .unwrap_or(State::Submitted),
            },
            other => other,
        };
        self.publish_delivery_cache(store)?;
        Ok(result)
    }
    pub fn pending_delivery_update(&mut self) -> Result<Option<(JournalId, State)>, AppError> {
        let store = self.load_delivery_store()?;
        let result = store
            .rows
            .iter()
            .find(|r| r.desired.is_some() && r.desired != r.published)
            .and_then(|r| r.desired.map(|s| (r.id, s)));
        self.delivery = Some(store);
        Ok(result)
    }
    pub fn acknowledge_delivery_update(
        &mut self,
        id: JournalId,
        state: State,
    ) -> Result<(), AppError> {
        if self.read_communication_record(id)?.state != state {
            return Err(AppError::StaleInstance);
        }
        let mut store = self.load_delivery_store()?;
        let row = store
            .rows
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(AppError::NotFound)?;
        if row.desired != Some(state) {
            return Err(AppError::StaleInstance);
        }
        row.published = Some(state);
        self.publish_delivery_cache(store)
    }
    /// UTC-only retention. Unknown/no-report messages remain Submitted in the
    /// journal. The MR-reuse ledger and exhausted concat cursor never expire.
    pub fn expire_delivery_tracking(&mut self, now_utc: u64) -> Result<usize, AppError> {
        let mut store = self.load_delivery_store()?;
        store.observe_time(Some(now_utc))?;
        let before = store.rows.len() + store.reports.len();
        store.rows.retain(|r| {
            r.desired != r.published
                || r.accepted_utc
                    .is_none_or(|at| now_utc.saturating_sub(at) < RETENTION_SECONDS)
        });
        store.reports.retain(|r| {
            r.received_utc
                .is_none_or(|at| now_utc.saturating_sub(at) < RETENTION_SECONDS)
        });
        let removed = before - store.rows.len() - store.reports.len();
        self.publish_delivery_cache(store)?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const UTC: u64 = 1_794_746_096;
    fn row(n: u64, total: u8) -> Tracking {
        let mut id = [7; 40];
        id[32..].copy_from_slice(&n.to_le_bytes());
        Tracking {
            id: JournalId::from_bytes(&id).unwrap(),
            sim: Zeroizing::new([1; 32]),
            number: number("+1234567890").unwrap(),
            subscription: 1,
            message: n,
            total,
            reused: 0,
            accepted_utc: Some(UTC),
            desired: None,
            published: None,
            parts: [None; 8],
        }
    }
    fn report(mr: u8, status: u8) -> Report {
        let mut raw = Zeroizing::new(alloc::vec![0;176]);
        let len = sms::decode_hex(
            b"02040A912143658709621151214365006211512153650000",
            &mut raw,
        )
        .unwrap();
        raw.truncate(len);
        raw[1] = mr;
        *raw.last_mut().unwrap() = status;
        Report {
            sim: Zeroizing::new([1; 32]),
            raw,
            received_utc: Some(UTC + 60),
        }
    }
    #[test]
    fn index_roundtrip_exhaustion_and_every_truncation_rejected() {
        let mut store = Store {
            reference: 65536,
            ..Store::default()
        };
        for sim in 1..=4 {
            store.ledger([sim; 32]).unwrap().last_utc[254] = UTC;
        }
        let bytes = index_bytes(&store);
        assert!(bytes.len() < 9000);
        let decoded = decode_index(&bytes).unwrap();
        assert_eq!(decoded.reference, 65536);
        assert_eq!(decoded.ledgers.len(), 4);
        for end in 0..bytes.len() {
            assert!(decode_index(&bytes[..end]).is_err());
        }
        let mut malformed = bytes.to_vec();
        malformed.extend_from_slice(&[0]);
        assert!(decode_index(&malformed).is_err());
        assert!(store.ledger([5; 32]).is_err());
    }
    #[test]
    fn maximal_pages_roundtrip_without_increasing_page_limit() {
        let mut store = Store::default();
        store.ledger([1; 32]).unwrap();
        for n in 1..=64 {
            let mut r = row(n, 8);
            r.parts = core::array::from_fn(|i| {
                Some(Part {
                    operation: n * 8 + i as u64,
                    epoch: 1,
                    reference: i as u8,
                    status: 1,
                    report_hash: [9; 32],
                })
            });
            store.rows.push(r);
        }
        let mut decoded = Store::default();
        for page in 0..TRACKING_PAGES {
            let bytes = page_bytes(&store, page);
            assert!(bytes.len() <= MAX_PAGE);
            decode_page(&mut decoded, page, &bytes).unwrap();
        }
        assert_eq!(decoded.rows.len(), 64);
        assert!(decode_page(&mut decoded, 0, &page_bytes(&store, 0)).is_err());
    }
    #[test]
    fn matched_reports_compact_into_durable_segment_results_without_queue_deadlock() {
        let mut store = Store::default();
        store.ledger([1; 32]).unwrap();
        for n in 1..=32 {
            let mut r = row(n, 2);
            r.parts[0] = Some(Part {
                operation: n * 2,
                epoch: 1,
                reference: n as u8,
                status: 0,
                report_hash: [0; 32],
            });
            r.parts[1] = Some(Part {
                operation: n * 2 + 1,
                epoch: 1,
                reference: n as u8 + 64,
                status: 0,
                report_hash: [0; 32],
            });
            store.rows.push(r);
        }
        for n in 1..=32 {
            store.reports.push(report(n, 0));
            store.reconcile().unwrap();
            assert!(store.reports.is_empty());
            assert!(store.rows.iter().all(|r| r.desired.is_none()));
        }
        for n in 1..=32 {
            store.reports.push(report(n + 64, 0));
            store.reconcile().unwrap();
            assert!(store.reports.is_empty());
        }
        assert!(
            store
                .rows
                .iter()
                .all(|r| r.desired == Some(State::Delivered))
        );
        store.reports.push(report(1, 0x40));
        store.reconcile().unwrap();
        assert_eq!(store.rows[0].desired, None);
        assert_eq!(store.rows[0].parts[0].unwrap().status, 3);
    }
    #[test]
    fn timestamp_window_and_unknown_reference_reuse_never_guess_a_match() {
        let mut store = Store::default();
        let mut r = row(1, 1);
        r.parts[0] = Some(Part {
            operation: 1,
            epoch: 1,
            reference: 4,
            status: 0,
            report_hash: [0; 32],
        });
        let report = report(4, 0);
        let decoded = sms::decode_status_report(&report.raw).unwrap();
        assert_eq!(timestamp_utc(decoded.submitted), UTC);
        store.rows.push(r);
        assert!(matches!(
            store.match_report([1; 32], &decoded),
            DeliveryCorrelation::Matched { .. }
        ));
        store.rows[0].reused = 1;
        assert_eq!(
            store.match_report([1; 32], &decoded),
            DeliveryCorrelation::Ambiguous
        );
        store.rows[0].accepted_utc = Some(UTC + 601);
        assert_eq!(
            store.match_report([1; 32], &decoded),
            DeliveryCorrelation::Unmatched
        );
        store.rows[0].accepted_utc = None;
        assert_eq!(
            store.match_report([1; 32], &decoded),
            DeliveryCorrelation::Ambiguous
        );
    }
    #[test]
    fn more_than_sixty_four_submitted_without_utc_rotate_without_false_late_delivery() {
        let mut store = Store::default();
        for n in 1..=160 {
            if store.rows.len() == MAX_TRACKED_MESSAGES {
                store.retire_submitted(0).unwrap();
            }
            let mr = ((n - 1) % 64) as u8;
            let reused = store.record_reference([1; 32], mr, None).unwrap();
            let mut r = row(n, 1);
            r.accepted_utc = None;
            r.reused = u8::from(reused);
            r.parts[0] = Some(Part {
                operation: n,
                epoch: 1,
                reference: mr,
                status: 0,
                report_hash: [0; 32],
            });
            store.rows.push(r);
            assert!(store.rows.len() <= 64);
        }
        let decoded = sms::decode_status_report(&report(4, 0).raw).unwrap();
        assert_eq!(
            store.match_report([1; 32], &decoded),
            DeliveryCorrelation::Ambiguous
        );
        assert!(store.record_reference([1; 32], 4, Some(UTC)).unwrap());
        let pending = &mut store.rows[0];
        pending.parts[0] = None;
        assert_eq!(store.retire_submitted(0), Err(AppError::Capacity));
        store.rows[0].parts[0] = Some(Part {
            operation: 1,
            epoch: 1,
            reference: 0,
            status: 1,
            report_hash: [1; 32],
        });
        store.rows[0].desired = Some(State::Delivered);
        assert_eq!(store.retire_submitted(0), Err(AppError::Capacity));
    }
    #[test]
    fn lost_clock_qualification_keeps_report_unknown_until_a_qualified_receipt() {
        let mut store = Store::default();
        store.ledger([1; 32]).unwrap();
        let mut r = row(1, 1);
        r.parts[0] = Some(Part {
            operation: 1,
            epoch: 1,
            reference: 4,
            status: 0,
            report_hash: [0; 32],
        });
        store.rows.push(r);
        let mut unknown = report(4, 0);
        unknown.received_utc = None;
        store.reports.push(unknown);
        store.reconcile().unwrap();
        assert_eq!(store.rows[0].desired, None);
        assert_eq!(store.reports.len(), 1);
        store.reports[0].received_utc = Some(UTC + 60);
        store.reconcile().unwrap();
        assert_eq!(store.rows[0].desired, Some(State::Delivered));
        assert!(store.reports.is_empty());
    }
}
