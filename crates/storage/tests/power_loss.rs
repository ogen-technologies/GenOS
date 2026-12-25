use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_storage::{ObjectId, ObjectStore, ReclaimProgress, StoreError, WritePlan};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct Disk(Rc<RefCell<State>>);
#[derive(Clone)]
struct State {
    bytes: Vec<[u8; SECTOR_SIZE]>,
    remaining: Option<usize>,
}
impl Disk {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(State {
            bytes: vec![[0; SECTOR_SIZE]; 512],
            remaining: None,
        })))
    }
    fn fork(&self) -> Self {
        Self(Rc::new(RefCell::new(self.0.borrow().clone())))
    }
    fn fault_after(&self, n: Option<usize>) {
        self.0.borrow_mut().remaining = n;
    }
    fn step(s: &mut State) -> Result<(), DeviceError> {
        if let Some(n) = &mut s.remaining {
            if *n == 0 {
                return Err(DeviceError::Failed);
            }
            *n -= 1;
        }
        Ok(())
    }
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.borrow().bytes.len() as u64
    }
    fn read_sector(&mut self, index: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self
            .0
            .borrow()
            .bytes
            .get(index as usize)
            .ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, index: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        let mut s = self.0.borrow_mut();
        Self::step(&mut s)?;
        *s.bytes.get_mut(index as usize).ok_or(DeviceError::Bounds)? = *data;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Self::step(&mut self.0.borrow_mut())
    }
}
const A: ObjectId = ObjectId([1; 32]);
const B: ObjectId = ObjectId([2; 32]);

#[test]
fn final_barrier_failure_poisoning_prevents_a_later_success_and_preserves_committed_data() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut tx = store.begin(512).unwrap();
    tx.put(A, b"saved before shutdown").unwrap();
    tx.commit().unwrap();
    disk.fault_after(Some(0));
    assert_eq!(store.synchronize(), Err(StoreError::Io));
    disk.fault_after(None);
    assert_eq!(store.synchronize(), Err(StoreError::Poisoned));
    assert_eq!(store.begin(512).err(), Some(StoreError::Poisoned));
    let mut reopened = ObjectStore::mount(disk).unwrap();
    assert_eq!(reopened.read(A).unwrap().bytes, b"saved before shutdown");
}

#[test]
fn interrupted_transactions_never_expose_half_an_installation() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut tx = store.begin(1024).unwrap();
    tx.put(A, b"old").unwrap();
    tx.commit().unwrap();
    for cut in 0..135 {
        let disk = disk.fork();
        disk.fault_after(Some(cut));
        let mut mounted = ObjectStore::mount(disk.clone()).unwrap();
        let result = (|| {
            let mut tx = mounted.begin(1024)?;
            tx.put(A, b"new")?;
            tx.put(B, b"metadata")?;
            tx.commit()
        })();
        if result.is_err() {
            assert_eq!(mounted.begin(1).err(), Some(StoreError::Poisoned));
            assert_eq!(mounted.object_revision(A), Err(StoreError::Poisoned));
        }
        disk.fault_after(None);
        let mut after = ObjectStore::mount(disk).unwrap();
        let a = after.read(A).unwrap();
        match &a.bytes[..] {
            b"old" => assert!(!after.contains(B)),
            b"new" => assert_eq!(after.read(B).unwrap().bytes, b"metadata"),
            _ => panic!("torn data exposed"),
        }
    }
}
#[test]
fn abandoned_writes_compaction_and_payload_corruption() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    for i in 0u8..150 {
        let mut tx = store.begin(512).unwrap();
        tx.put(A, &[i; 512]).unwrap();
        tx.commit().unwrap();
    }
    let revision = store.read(A).unwrap().revision;
    assert_eq!(store.object_revision(A), Ok(revision));
    assert_eq!(store.object_revision(B), Err(StoreError::NotFound));
    store.compact().unwrap();
    assert_eq!(store.read(A).unwrap().revision, revision);
    assert_eq!(store.object_revision(A), Ok(revision));
    {
        let mut tx = store.begin(512).unwrap();
        tx.put(A, b"uncommitted").unwrap();
    }
    let mut store = ObjectStore::mount(disk.clone()).unwrap();
    assert_eq!(store.read(A).unwrap().bytes, vec![149; 512]);
    // Locate the known plaintext payload; corruption must not be returned to callers.
    for sector in &mut disk.0.borrow_mut().bytes {
        if *sector == [149; 512] {
            sector[0] ^= 1;
        }
    }
    assert!(matches!(store.read(A), Err(StoreError::Corrupt)));
}
#[test]
fn corrupt_or_nonempty_devices_are_never_implicitly_formatted() {
    let disk = Disk::new();
    assert!(matches!(
        ObjectStore::mount(disk.clone()),
        Err(StoreError::Unformatted)
    ));
    disk.0.borrow_mut().bytes[0][0] = 9;
    assert!(matches!(
        ObjectStore::mount(disk.clone()),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        ObjectStore::format(disk),
        Err(StoreError::Corrupt)
    ));
}

#[test]
fn bounded_plan_rounds_each_object_and_rejects_unplanned_or_incomplete_writes() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut plan = WritePlan::new();
    plan.reserve(A, 1).unwrap();
    plan.reserve(B, 1).unwrap();
    assert_eq!(plan.sectors(), 2);
    assert_eq!(plan.reserve(A, 1), Err(StoreError::Capacity));
    let mut tx = store.begin_bounded(plan.clone()).unwrap();
    assert_eq!(tx.put(A, b"too long"), Err(StoreError::Capacity));
    assert_eq!(tx.put(ObjectId([3; 32]), b"x"), Err(StoreError::Capacity));
    tx.put(A, b"a").unwrap();
    assert_eq!(tx.put(A, b"a"), Err(StoreError::Capacity));
    assert_eq!(tx.commit(), Err(StoreError::Capacity));
    assert!(!store.contains(A));
    let mut tx = store.begin_bounded(plan).unwrap();
    tx.put(A, b"a").unwrap();
    tx.put(B, b"b").unwrap();
    tx.commit().unwrap();
    let mut scratch = [0xcc; 4];
    assert_eq!(
        store.read_into(A, &mut []).err(),
        Some(StoreError::Capacity)
    );
    let (revision, length) = store.read_into(A, &mut scratch).unwrap();
    assert_eq!(revision, store.generation());
    assert_eq!(length, 1);
    assert_eq!(scratch, [b'a', 0xcc, 0xcc, 0xcc]);
}

#[test]
fn bounded_transaction_has_no_implicit_compaction_and_can_retry_after_explicit_reclaim() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut plan = WritePlan::new();
    plan.reserve(A, 512).unwrap();
    // Each bank has 128 sectors. Replacing the same value uses all append space.
    for n in 0..128u8 {
        let mut tx = store.begin_bounded(plan.clone()).unwrap();
        tx.put(A, &[n; 512]).unwrap();
        tx.commit().unwrap();
    }
    let before = disk.0.borrow().bytes.clone();
    assert_eq!(
        store.begin_bounded(plan.clone()).err(),
        Some(StoreError::Capacity)
    );
    assert_eq!(disk.0.borrow().bytes, before);
    store.compact().unwrap();
    let mut tx = store.begin_bounded(plan).unwrap();
    tx.put(A, b"reclaimed").unwrap();
    tx.commit().unwrap();
    assert_eq!(store.read(A).unwrap().bytes, b"reclaimed");
}

#[test]
fn exact_plan_commit_retains_power_loss_atomicity() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut tx = store.begin(512).unwrap();
    tx.put(A, b"old").unwrap();
    tx.commit().unwrap();
    let mut plan = WritePlan::new();
    plan.reserve(A, 3).unwrap();
    plan.reserve(B, 8).unwrap();
    for cut in 0..135 {
        let disk = disk.fork();
        disk.fault_after(Some(cut));
        let mut store = ObjectStore::mount(disk.clone()).unwrap();
        let _ = (|| {
            let mut tx = store.begin_bounded(plan.clone())?;
            tx.put(A, b"new")?;
            tx.put(B, b"metadata")?;
            tx.commit()
        })();
        disk.fault_after(None);
        let mut mounted = ObjectStore::mount(disk).unwrap();
        if mounted.read(A).unwrap().bytes == b"old" {
            assert!(!mounted.contains(B));
        } else {
            assert_eq!(mounted.read(A).unwrap().bytes, b"new");
            assert_eq!(mounted.read(B).unwrap().bytes, b"metadata");
        }
    }
}

#[test]
fn cooperative_reclaim_keeps_reads_available_and_limits_each_io_step() {
    let disk = Disk::new();
    let mut store = ObjectStore::format(disk.clone()).unwrap();
    let mut tx = store.begin(2048).unwrap();
    tx.put(A, &[9; 1025]).unwrap();
    tx.put(B, b"small").unwrap();
    tx.commit().unwrap();
    let revision = store.object_revision(A).unwrap();
    store.start_reclaim().unwrap();
    assert_eq!(store.begin(1).err(), Some(StoreError::Busy));
    assert_eq!(
        store.begin_bounded(WritePlan::new()).err(),
        Some(StoreError::Busy)
    );
    assert_eq!(store.reclaim_step(0), Err(StoreError::Capacity));
    assert_eq!(store.read(A).unwrap().bytes, vec![9; 1025]);
    let mut steps = 0;
    loop {
        disk.fault_after(Some(1));
        // A step with budget=1 must never attempt a second write/flush.
        let progress = store.reclaim_step(1).unwrap();
        steps += 1;
        disk.fault_after(None);
        assert_eq!(store.read(B).unwrap().bytes, b"small");
        if progress == ReclaimProgress::Complete {
            break;
        }
    }
    assert_eq!(steps, 4 + 128 + 2);
    assert!(!store.reclaim_pending());
    assert_eq!(store.object_revision(A), Ok(revision));
    let mut mounted = ObjectStore::mount(disk).unwrap();
    assert_eq!(mounted.read(A).unwrap().bytes, vec![9; 1025]);
}

#[test]
fn every_reclaim_cut_keeps_the_previous_or_complete_directory_readable() {
    let baseline = Disk::new();
    let mut store = ObjectStore::format(baseline.clone()).unwrap();
    let mut tx = store.begin(2048).unwrap();
    tx.put(A, &[7; 1025]).unwrap();
    tx.put(B, b"saved").unwrap();
    tx.commit().unwrap();
    let revision = store.object_revision(A).unwrap();
    for cut in 0..136 {
        let disk = baseline.fork();
        let mut store = ObjectStore::mount(disk.clone()).unwrap();
        store.start_reclaim().unwrap();
        disk.fault_after(Some(cut));
        loop {
            match store.reclaim_step(7) {
                Ok(ReclaimProgress::Pending) => {}
                Ok(ReclaimProgress::Complete) => break,
                Err(StoreError::Io) => {
                    assert_eq!(store.reclaim_step(1), Err(StoreError::Poisoned));
                    break;
                }
                other => panic!("unexpected progress {other:?}"),
            }
        }
        disk.fault_after(None);
        let mut mounted = ObjectStore::mount(disk).unwrap();
        assert_eq!(mounted.read(A).unwrap().bytes, vec![7; 1025]);
        assert_eq!(mounted.object_revision(A), Ok(revision));
        assert_eq!(mounted.read(B).unwrap().bytes, b"saved");
    }
}
