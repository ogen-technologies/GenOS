use gen_app_contract::{
    AppError, AppId, Text,
    communication::{Command, HistoryFilter, HistoryPage},
    telephony_request::Request,
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    communication_store::{JournalId, OutgoingContext, State},
};
use std::{cell::Cell, rc::Rc};

struct Disk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    writes: Rc<Cell<usize>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.sectors.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.sectors.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self
            .sectors
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *bytes;
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn append(runtime: &mut Runtime<Disk>, sim: u8, number: &str) -> JournalId {
    runtime
        .save_outgoing_intent_for(
            AppId::Messages,
            &Request::Sms {
                number: Text::new(number).unwrap(),
                text: Text::literal("Private index fixture"),
            },
            OutgoingContext {
                subscription: u64::from(sim),
                stable_sim: [sim; 32],
                modem_identity: [3; 32],
                at: 10,
            },
        )
        .unwrap()
}
fn command() -> Command {
    Command::History {
        filter: HistoryFilter::Messages,
        cursor: None,
    }
}
fn complete(runtime: &mut Runtime<Disk>, manager: &ApplicationManager) -> (HistoryPage, usize) {
    for count in 0..32 {
        match runtime.communication(manager, command()) {
            Ok(mut projection) => {
                assert_eq!(runtime.communication_pending(), None);
                let page = projection.history.take().unwrap();
                assert!(page.valid());
                return (page, count);
            }
            Err(AppError::Busy) => assert!(runtime.communication_pending().is_some()),
            other => panic!("index completion failed: {other:?}"),
        }
    }
    panic!("bounded fixture failed to converge")
}
fn heads(page: &HistoryPage) -> Vec<u64> {
    page.entries.iter().flatten().map(|e| e.id.value).collect()
}
#[test]
fn paged_index_resumes_cancels_reloads_and_updates_without_a_fixed_directory() {
    let writes = Rc::new(Cell::new(0));
    let disk = Disk {
        sectors: vec![[0; SECTOR_SIZE]; 32768],
        writes: writes.clone(),
    };
    let store = gen_storage::ObjectStore::format_v2(disk).unwrap();
    let mut runtime = Runtime::mount(store.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"paged conversation fixture".to_vec(), 0)
        .unwrap();
    let first = append(&mut runtime, 1, "+12345");
    let second = append(&mut runtime, 1, "+12345");
    let other_sim = append(&mut runtime, 2, "+12345");
    let manifest = runtime.communication_scan_manifest().unwrap();
    let scan = runtime.scan_communication_pages(&manifest, None).unwrap();
    assert!(scan.pages.iter().flatten().count() <= 8);
    let p = scan.pages[0].unwrap();
    assert!(
        runtime
            .read_communication_scan_page(&manifest, p)
            .unwrap()
            .len()
            <= 8
    );
    let mut wrong = manifest;
    wrong.scope[0] ^= 1;
    assert!(matches!(
        runtime.scan_communication_pages(&wrong, None),
        Err(AppError::StaleInstance)
    ));

    assert!(matches!(
        runtime.communication(&manager, command()),
        Err(AppError::Busy)
    ));
    let pending = runtime.communication_pending().unwrap();
    assert_ne!(pending.id, 0);
    let before = writes.get();
    runtime
        .communication(&manager, Command::CancelPending { generation: 1 })
        .unwrap();
    assert_eq!(
        writes.get(),
        before,
        "cancellation has no storage side effect"
    );
    assert_eq!(runtime.communication_pending(), None);
    let (page, quanta) = complete(&mut runtime, &manager);
    assert!(quanta > 0);
    assert_eq!(heads(&page), vec![other_sim.value(), second.value()]);
    assert!(
        !heads(&page).contains(&first.value()),
        "same SIM and peer deduplicate"
    );
    let before = writes.get();
    assert_eq!(complete(&mut runtime, &manager).0, page);
    assert_eq!(
        writes.get(),
        before,
        "warm index does not rewrite its derived state"
    );

    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"paged conversation fixture".to_vec(), 1)
        .unwrap();
    let before = writes.get();
    let (reloaded, quanta) = complete(&mut runtime, &manager);
    assert_eq!(quanta, 0);
    assert_eq!(reloaded, page);
    assert_eq!(writes.get(), before);
    let latest = append(&mut runtime, 1, "+12345");
    assert!(matches!(
        runtime.scan_communication_pages(&manifest, None),
        Err(AppError::StaleInstance)
    ));
    let (updated, _) = complete(&mut runtime, &manager);
    assert_eq!(heads(&updated), vec![latest.value(), other_sim.value()]);
    runtime
        .update_communication_status(latest, State::Failed)
        .unwrap();
    let (updated, _) = complete(&mut runtime, &manager);
    assert_eq!(heads(&updated), vec![latest.value(), other_sim.value()]);
    assert_eq!(
        updated.entries[0].as_ref().unwrap().state,
        gen_app_contract::communication::HistoryState::Failed
    );
    append(&mut runtime, 3, "999");
    assert!(matches!(
        runtime.communication(&manager, command()),
        Err(AppError::Busy)
    ));
    runtime.lock(&mut manager, 2).unwrap();
    assert_eq!(runtime.communication_pending(), None);
    assert_eq!(
        runtime.communication(&manager, command()),
        Err(AppError::Locked)
    );
}
