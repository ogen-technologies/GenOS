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
        Self::sized(65536)
    }
    fn sized(sectors: usize) -> Self {
        Self(Rc::new(RefCell::new(State {
            bytes: vec![[0; SECTOR_SIZE]; sectors],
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

use gen_storage::collection::{CollectionId, RecordInfo, RecordKey};
use gen_storage::{ReservationId, Version};
const COLLECTION: CollectionId = CollectionId(ObjectId([3; 32]));
fn key(n: u64) -> RecordKey {
    let mut bytes = [0; 16];
    bytes[8..].copy_from_slice(&n.to_be_bytes());
    RecordKey(bytes)
}
fn put(store: &mut ObjectStore<Disk>, id: u64, value: &[u8]) -> Result<(), StoreError> {
    let mut plan = WritePlan::new();
    plan.reserve_member(COLLECTION, key(id), value.len())?;
    let mut tx = store.begin_bounded(plan)?;
    tx.put_member(COLLECTION, key(id), value)?;
    tx.commit()
}
#[test]
fn collection_exceeds_directory_capacity_and_cursor_is_revision_bound() {
    let disk = Disk::new();
    let mut store = ObjectStore::format_v2(disk.clone()).unwrap();
    assert_eq!(store.version(), Version::V2);
    for base in (0u64..600).step_by(8) {
        let mut plan = WritePlan::new();
        for n in base..(base + 8).min(600) {
            plan.reserve_member(COLLECTION, key(n), 8).unwrap();
        }
        assert_eq!(plan.object_count(), 1);
        let mut tx = store.begin_bounded(plan).unwrap();
        for n in base..(base + 8).min(600) {
            tx.put_member(COLLECTION, key(n), &n.to_le_bytes()).unwrap();
        }
        tx.commit().unwrap();
    }
    assert_eq!(store.keys().count(), 1);
    assert_eq!(store.collection_info(COLLECTION).unwrap().records, 600);
    let mut store = ObjectStore::mount(disk).unwrap();
    let mut buffer = [0; 8];
    for n in [0u64, 47, 48, 95, 96, 511, 512, 599] {
        assert_eq!(
            store
                .read_member_into(COLLECTION, key(n), &mut buffer)
                .unwrap()
                .1,
            8
        );
        assert_eq!(buffer, n.to_le_bytes());
    }
    let mut page = [RecordInfo {
        key: key(0),
        revision: 0,
        length: 0,
    }; 17];
    let mut cursor = None;
    let mut n = 0u64;
    loop {
        let (count, next) = store
            .scan_collection(COLLECTION, cursor, &mut page)
            .unwrap();
        for entry in &page[..count] {
            assert_eq!(entry.key, key(n));
            n += 1;
        }
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(n, 600);
    let (_, old) = store.scan_collection(COLLECTION, None, &mut page).unwrap();
    put(&mut store, 22, b"changed").unwrap();
    assert_eq!(
        store.scan_collection(COLLECTION, old, &mut page),
        Err(StoreError::Busy)
    );
    let mut plan = WritePlan::new();
    plan.remove_member(COLLECTION, key(22)).unwrap();
    let mut tx = store.begin_bounded(plan).unwrap();
    tx.remove_member(COLLECTION, key(22)).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        store.read_member_into(COLLECTION, key(22), &mut buffer),
        Err(StoreError::NotFound)
    );
    assert_eq!(store.collection_info(COLLECTION).unwrap().records, 599);
}
#[test]
fn collection_commit_cuts_preserve_old_or_complete_new_root() {
    let disk = Disk::sized(4096);
    let mut store = ObjectStore::format_v2(disk.clone()).unwrap();
    put(&mut store, 1, b"old").unwrap();
    drop(store);
    for cut in 0..150 {
        let copy = disk.fork();
        let mut store = ObjectStore::mount(copy.clone()).unwrap();
        copy.fault_after(Some(cut));
        let result = put(&mut store, 1, b"new");
        copy.fault_after(None);
        let mut reopened = ObjectStore::mount(copy).unwrap();
        let mut value = [0; 3];
        reopened
            .read_member_into(COLLECTION, key(1), &mut value)
            .unwrap();
        assert!(value == *b"old" || value == *b"new");
        if result.is_ok() {
            assert_eq!(value, *b"new")
        }
    }
}
#[test]
fn quota_is_durable_shared_and_consumed_in_the_data_commit() {
    let disk = Disk::sized(512);
    let mut store = ObjectStore::format_v2(disk.clone()).unwrap();
    let id = ReservationId {
        owner: A,
        operation: 7,
    };
    store.reserve_quota(id, 100 * 512).unwrap();
    let mut store = ObjectStore::mount(disk.clone()).unwrap();
    assert_eq!(store.quota_remaining(id).unwrap(), Some(100 * 512));
    let mut plan = WritePlan::new();
    plan.reserve(B, 29 * 512).unwrap();
    assert_eq!(store.begin_bounded(plan).err(), Some(StoreError::Capacity));
    let mut tx = store.begin(29 * 512).unwrap();
    assert_eq!(tx.put(B, &vec![0; 29 * 512]), Err(StoreError::Capacity));
    drop(tx);
    for cut in [0, 20, 100, 101, 160, 229, 230] {
        let fork = disk.fork();
        let mut trial = ObjectStore::mount(fork.clone()).unwrap();
        fork.fault_after(Some(cut));
        let mut plan = WritePlan::new();
        plan.reserve(A, 100 * 512).unwrap();
        let result = (|| {
            let mut tx = trial.begin_reserved(plan, id)?;
            tx.put(A, &vec![8; 100 * 512])?;
            tx.commit()
        })();
        fork.fault_after(None);
        let after = ObjectStore::mount(fork).unwrap();
        let remain = after.quota_remaining(id).unwrap().unwrap();
        assert_eq!(remain, if after.contains(A) { 0 } else { 100 * 512 });
        if result.is_ok() {
            assert!(after.contains(A));
        }
    }
    let mut plan = WritePlan::new();
    plan.reserve(A, 100 * 512).unwrap();
    let mut tx = store.begin_reserved(plan, id).unwrap();
    tx.put(A, &vec![8; 100 * 512]).unwrap();
    tx.commit().unwrap();
    assert_eq!(store.quota_remaining(id).unwrap(), Some(0));
    store.release_quota(id).unwrap();
    assert_eq!(
        ObjectStore::mount(disk)
            .unwrap()
            .quota_remaining(id)
            .unwrap(),
        None
    );
}

#[test]
fn collections_reclaim_preserves_values_revisions_and_reservations() {
    let disk = Disk::new();
    let mut store = ObjectStore::format_v2(disk.clone()).unwrap();
    for n in 0..130 {
        put(&mut store, n, &n.to_le_bytes()).unwrap();
    }
    let id = ReservationId {
        owner: A,
        operation: 9,
    };
    store.reserve_quota(id, 4096).unwrap();
    let before = store.collection_info(COLLECTION).unwrap();
    let mut bytes = [0; 8];
    let revision = store
        .read_member_into(COLLECTION, key(70), &mut bytes)
        .unwrap()
        .0;
    store.start_reclaim().unwrap();
    let mut steps = 0;
    while store.reclaim_step(7).unwrap() != ReclaimProgress::Complete {
        steps += 1;
        if steps % 17 == 0 {
            store
                .read_member_into(COLLECTION, key(70), &mut bytes)
                .unwrap();
            assert_eq!(bytes, 70u64.to_le_bytes());
        }
    }
    assert!(steps > 20);
    assert_eq!(store.collection_info(COLLECTION).unwrap(), before);
    assert_eq!(store.quota_remaining(id).unwrap(), Some(4096));
    let mut store = ObjectStore::mount(disk).unwrap();
    assert_eq!(
        store
            .read_member_into(COLLECTION, key(70), &mut bytes)
            .unwrap()
            .0,
        revision
    );
    for n in 0u64..130 {
        store
            .read_member_into(COLLECTION, key(n), &mut bytes)
            .unwrap();
        assert_eq!(bytes, n.to_le_bytes());
    }
    put(&mut store, 131, b"after GC").unwrap();
}
#[test]
fn collection_gc_cuts_and_corruption_never_publish_a_partial_tree() {
    let disk = Disk::sized(4096);
    let mut store = ObjectStore::format_v2(disk.clone()).unwrap();
    put(&mut store, 1, b"old").unwrap();
    let generation = store.generation();
    drop(store);
    for cut in 0..150 {
        let fork = disk.fork();
        let mut store = ObjectStore::mount(fork.clone()).unwrap();
        fork.fault_after(Some(cut));
        let result = store.compact();
        fork.fault_after(None);
        let mut after = ObjectStore::mount(fork).unwrap();
        assert!(after.generation() == generation || after.generation() == generation + 1);
        let mut bytes = [0; 3];
        after
            .read_member_into(COLLECTION, key(1), &mut bytes)
            .unwrap();
        assert_eq!(bytes, *b"old");
        if result.is_ok() {
            assert_eq!(after.generation(), generation + 1)
        }
    }
    let mut bad = ObjectStore::mount(disk.clone()).unwrap();
    disk.0.borrow_mut().bytes[256][0] ^= 1;
    assert_eq!(bad.compact(), Err(StoreError::Corrupt));
    assert_eq!(ObjectStore::mount(disk).unwrap().generation(), generation);
}
#[test]
fn offline_migration_preserves_source_and_aead_revisions_and_requires_blank_destination() {
    let disk = Disk::sized(1024);
    let mut source = ObjectStore::format(disk.clone()).unwrap();
    let mut tx = source.begin(700).unwrap();
    tx.put(A, &vec![4; 700]).unwrap();
    tx.commit().unwrap();
    let revision = source.object_revision(A).unwrap();
    let target = Disk::sized(1024);
    let mut copy = source.copy_v1_to_v2(target.clone(), || true).unwrap();
    assert_eq!(source.version(), Version::V1);
    assert_eq!(copy.version(), Version::V2);
    assert_eq!(copy.read(A).unwrap().revision, revision);
    assert_eq!(copy.read(A).unwrap().bytes, vec![4; 700]);
    assert_eq!(
        source.copy_v1_to_v2(target, || true).err(),
        Some(StoreError::Corrupt)
    );
    for cut in 0..135 {
        let target = Disk::sized(1024);
        target.fault_after(Some(cut));
        let result = source.copy_v1_to_v2(target.clone(), || true);
        target.fault_after(None);
        match ObjectStore::mount(target) {
            Ok(mut after) => {
                assert_eq!(after.version(), Version::V2);
                assert_eq!(after.read(A).unwrap().revision, revision);
                assert_eq!(after.read(A).unwrap().bytes, vec![4; 700]);
            }
            Err(e) => {
                assert!(result.is_err());
                assert!(matches!(e, StoreError::Corrupt | StoreError::Unformatted));
            }
        }
        assert_eq!(source.read(A).unwrap().bytes, vec![4; 700]);
    }
    let target = Disk::sized(1024);
    let mut calls = 0;
    assert_eq!(
        source
            .copy_v1_to_v2(target.clone(), || {
                calls += 1;
                calls < 2
            })
            .err(),
        Some(StoreError::Busy)
    );
    assert_eq!(
        ObjectStore::mount(target).err().unwrap(),
        StoreError::Unformatted
    );
    assert_eq!(ObjectStore::mount(disk).unwrap().version(), Version::V1);
}
