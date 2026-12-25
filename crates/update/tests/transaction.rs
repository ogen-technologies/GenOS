mod common;
use common::*;
use gen_hal::{
    services::DeviceError,
    update::{Recovery, Slot, Trial, UpdateStorage},
};
use gen_update::{
    Error,
    transaction::{InstallConsent, Journal, Phase, Staging, Update},
};
#[derive(Clone)]
struct Disk {
    a: Vec<u8>,
    b: Vec<u8>,
    journal: Vec<u8>,
    trial: Option<Trial>,
    calls: usize,
    cut: Option<usize>,
}
#[test]
fn partial_transport_packets_are_not_durable_resume_offsets() {
    let f = Fixture::new(b"new-kernel");
    let mut disk = Disk::new();
    let update = Update::begin(f.target().0, &release(1), "", &mut disk).unwrap();
    let mut staging = Staging::new(disk, update);
    staging.append(b"new-").unwrap();
    assert_eq!(Journal::decode(&staging.store.journal).unwrap().offset, 0);
    // Recreating the worker discards its volatile packet, and resumes at zero.
    let disk = staging.store;
    let update = Update::resume(
        f.target().0,
        &release(1),
        "",
        Journal::decode(&disk.journal).unwrap(),
        &disk,
    )
    .unwrap();
    let mut staging = Staging::new(disk, update);
    staging.append(b"new-kernel").unwrap();
    assert!(staging.append(b"excess").is_err());
    staging.flush_pending().unwrap();
    assert_eq!(staging.update.journal().offset, 10);
    staging
        .update
        .finish(&mut staging.store, &mut [0; 4])
        .unwrap();
    assert_eq!(staging.store.a, b"confirmed");
    assert!(staging.store.trial.is_none());
}
impl Disk {
    fn new() -> Self {
        Self {
            a: b"confirmed".to_vec(),
            b: vec![0; 64],
            journal: vec![],
            trial: None,
            calls: 0,
            cut: None,
        }
    }
    fn step(&mut self) -> Result<(), DeviceError> {
        self.calls += 1;
        if self.cut == Some(self.calls) {
            Err(DeviceError::Timeout)
        } else {
            Ok(())
        }
    }
}
impl UpdateStorage for Disk {
    fn recovery(&self) -> Recovery {
        Recovery::IndependentAb
    }
    fn confirmed_slot(&self) -> Slot {
        Slot::A
    }
    fn capacity(&self, _: Slot) -> u64 {
        64
    }
    fn write_inactive(&mut self, slot: Slot, offset: u64, bytes: &[u8]) -> Result<(), DeviceError> {
        assert_eq!(slot, Slot::B);
        self.step()?;
        self.b[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }
    fn read(&mut self, slot: Slot, offset: u64, bytes: &mut [u8]) -> Result<(), DeviceError> {
        assert_eq!(slot, Slot::B);
        self.step()?;
        bytes.copy_from_slice(&self.b[offset as usize..offset as usize + bytes.len()]);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.step()
    }
    fn save_journal(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        self.step()?;
        self.journal = bytes.to_vec();
        Ok(())
    }
    fn arm_trial(&mut self, trial: Trial) -> Result<(), DeviceError> {
        self.step()?;
        self.trial = Some(trial);
        Ok(())
    }
    fn confirm_trial(&mut self, _: Trial) -> Result<(), DeviceError> {
        unreachable!()
    }
}
#[test]
fn downloads_do_not_activate_and_consent_is_bound_to_exact_target() {
    let f = Fixture::new(b"new-kernel");
    let (target, _) = f.target();
    let hash = target.hash();
    let mut disk = Disk::new();
    let mut update = Update::begin(target, &release(1), "", &mut disk).unwrap();
    update.append(&mut disk, b"new-").unwrap();
    let journal = Journal::decode(&disk.journal).unwrap();
    let mut update = Update::resume(f.target().0, &release(1), "", journal, &disk).unwrap();
    update.append(&mut disk, b"kernel").unwrap();
    update.finish(&mut disk, &mut [0; 4]).unwrap();
    assert_eq!(update.journal().phase, Phase::Downloaded);
    assert!(disk.trial.is_none());
    assert_eq!(
        update
            .activate(
                &mut disk,
                InstallConsent::confirmed_by_user([0; 32]),
                &mut [0; 4]
            )
            .err(),
        Some(Error::Consent)
    );
    update
        .activate(
            &mut disk,
            InstallConsent::confirmed_by_user(hash),
            &mut [0; 4],
        )
        .unwrap();
    assert_eq!(disk.a, b"confirmed");
    assert!(disk.trial.is_some());
}
#[test]
fn every_storage_failure_preserves_confirmed_image_and_resumes_from_durable_cursor() {
    let f = Fixture::new(b"new-kernel");
    let (target, _) = f.target();
    for cut in 1..20 {
        let mut disk = Disk::new();
        disk.cut = Some(cut);
        let _ = (|| -> Result<(), Error> {
            let mut update = Update::begin(target.clone(), &release(1), "", &mut disk)?;
            update.append(&mut disk, b"new-kernel")?;
            update.finish(&mut disk, &mut [0; 4])?;
            update.activate(
                &mut disk,
                InstallConsent::confirmed_by_user(target.hash()),
                &mut [0; 4],
            )?;
            Ok(())
        })();
        assert_eq!(disk.a, b"confirmed");
        disk.cut = None;
        if !disk.journal.is_empty() {
            let journal = Journal::decode(&disk.journal).unwrap();
            let mut update =
                Update::resume(target.clone(), &release(1), "", journal, &disk).unwrap();
            if update.journal().phase == Phase::Downloading {
                let offset = update.journal().offset as usize;
                if offset < 10 {
                    update.append(&mut disk, &b"new-kernel"[offset..]).unwrap();
                }
                update.finish(&mut disk, &mut [0; 4]).unwrap();
            }
            update
                .activate(
                    &mut disk,
                    InstallConsent::confirmed_by_user(target.hash()),
                    &mut [0; 4],
                )
                .unwrap();
        }
    }
}
#[test]
fn corrupted_download_or_staging_never_changes_boot_selection() {
    let f = Fixture::new(b"new-kernel");
    let (target, _) = f.target();
    let mut disk = Disk::new();
    let mut update = Update::begin(target.clone(), &release(1), "", &mut disk).unwrap();
    update.append(&mut disk, b"bad-kernel").unwrap();
    assert!(update.finish(&mut disk, &mut [0; 4]).is_err());
    assert!(disk.trial.is_none());
    assert_eq!(disk.a, b"confirmed");
}
