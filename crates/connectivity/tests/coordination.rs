use gen_app_contract::connectivity::{
    Command, Failure, Operation, OperationEvent, Progress, Radio, Request, SecretInput, Stage,
};
use gen_connectivity::coordination::{
    Authority, Catalog, Clock, Coordinator, Domain, Operations, ProfileStore,
};
use gen_hal::connectivity::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
#[derive(Default)]
struct Queue<T> {
    events: VecDeque<Event<T>>,
    submitted: Vec<Operation>,
    generation: u64,
}
type Wire<T> = Rc<RefCell<Queue<T>>>;
fn wire<T>() -> Wire<T> {
    Rc::new(RefCell::new(Queue {
        events: VecDeque::new(),
        submitted: Vec::new(),
        generation: 0,
    }))
}
struct Wifi(Wire<WifiEvent>);
impl WifiDevice for Wifi {
    fn capabilities(&self) -> WifiCapabilities {
        WifiCapabilities {
            present: true,
            wpa2_personal: true,
            wpa3_personal: true,
            enterprise_tls: false,
            access_point: false,
        }
    }
    fn submit(&mut self, op: Operation, _: WifiCommand<'_>) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(op);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<WifiEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        self.0.borrow_mut().generation = generation;
    }
}
struct Bluetooth(Wire<BluetoothEvent>);
impl BluetoothDevice for Bluetooth {
    fn export_bond(&mut self, peer: PeerId) -> Result<BluetoothBond, Failure> {
        assert_eq!(peer, PeerId(7));
        BluetoothBond::new([7; 32], "headphones", &[9; 32])
    }

    fn capabilities(&self) -> BluetoothCapabilities {
        BluetoothCapabilities {
            present: true,
            low_energy: true,
            classic: true,
            hid: true,
            audio: false,
        }
    }
    fn submit(&mut self, op: Operation, _: BluetoothCommand) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(op);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<BluetoothEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        self.0.borrow_mut().generation = generation;
    }
}
struct Usb(Wire<UsbEvent>);
impl UsbDevice for Usb {
    fn authorize(&mut self, _: UsbAuthorization) -> Result<(), Failure> {
        Ok(())
    }

    fn capabilities(&self) -> UsbCapabilities {
        UsbCapabilities {
            present: true,
            selected_files: true,
            tethering: false,
            host: false,
            authenticated_developer: true,
        }
    }
    fn submit(&mut self, op: Operation, _: UsbCommand) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(op);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<UsbEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        self.0.borrow_mut().generation = generation;
    }
}
struct Time(Cell<u64>);
impl Clock for Time {
    fn now_us(&self) -> u64 {
        self.0.get()
    }
}
struct Auth {
    current: Rc<Cell<bool>>,
    unlocked: bool,
    allowed: bool,
    epoch: u64,
}
impl Authority for Auth {
    fn epoch(&self) -> u64 {
        self.epoch
    }
    fn unlocked(&self) -> bool {
        self.unlocked
    }
    fn allowed(&self, _: Domain) -> bool {
        self.allowed
    }
    fn current(&self) -> bool {
        self.current.get()
    }
}
#[derive(Clone)]
struct Profiles {
    profiles: [Option<wifi::SavedProfile>; wifi::MAX_PROFILES],
}
impl Catalog for Profiles {
    fn profiles(&self) -> [Option<wifi::SavedProfile>; wifi::MAX_PROFILES] {
        self.profiles
    }
    fn next_id(&self) -> Result<wifi::ProfileId, Failure> {
        Ok(wifi::ProfileId(1))
    }
    fn profile(&self, id: wifi::ProfileId) -> Result<wifi::SavedProfile, Failure> {
        self.profiles
            .iter()
            .flatten()
            .find(|p| p.id == id)
            .copied()
            .ok_or(Failure::Stale)
    }
    fn credential(&self, _: wifi::ProfileId) -> Result<WifiCredential<'_>, Failure> {
        Ok(WifiCredential::Passphrase(b"password"))
    }
}
struct Store {
    profiles: Profiles,
    loads: usize,
    saves: usize,
    fail_save: bool,
    revoke_load: Option<Rc<Cell<bool>>>,
    revoke_save: Option<Rc<Cell<bool>>>,
}
impl ProfileStore for Store {
    type Catalog = Profiles;
    fn load_bonds(&mut self) -> Result<[Option<BluetoothBond>; 16], Failure> {
        Ok(core::array::from_fn(|_| None))
    }
    fn save_bond(&mut self, bond: BluetoothBond) -> Result<(), Failure> {
        self.saves += 1;
        assert_eq!(bond.identity(), &[7; 32]);
        if self.fail_save {
            Err(Failure::Transport)
        } else {
            Ok(())
        }
    }

    fn load(&mut self) -> Result<Profiles, Failure> {
        self.loads += 1;
        if let Some(flag) = &self.revoke_load {
            flag.set(false);
        }
        Ok(self.profiles.clone())
    }
    fn save(&mut self, p: wifi::SavedProfile, c: WifiCredential<'_>) -> Result<(), Failure> {
        self.saves += 1;
        c.validate_for(p.security)?;
        if let Some(flag) = &self.revoke_save {
            flag.set(false);
        }
        if self.fail_save {
            return Err(Failure::Transport);
        }
        self.profiles.profiles[0] = Some(p);
        Ok(())
    }
    fn forget(&mut self, id: wifi::ProfileId) -> Result<(), Failure> {
        for p in &mut self.profiles.profiles {
            if p.is_some_and(|p| p.id == id) {
                *p = None;
            }
        }
        Ok(())
    }
    fn auto_connect(&mut self, id: wifi::ProfileId, value: bool) -> Result<(), Failure> {
        let p = self
            .profiles
            .profiles
            .iter_mut()
            .flatten()
            .find(|p| p.id == id)
            .ok_or(Failure::Stale)?;
        p.auto_connect = value;
        Ok(())
    }
}
struct Rig {
    owner: Coordinator<Wifi, Bluetooth, Usb>,
    wifi: Wire<WifiEvent>,
    bt: Wire<BluetoothEvent>,
    usb: Wire<UsbEvent>,
    store: Store,
    clock: Time,
    auth: Auth,
    next: u64,
}
impl Rig {
    fn new() -> Self {
        let wifi = wire();
        let bt = wire();
        let usb = wire();
        let auth = Auth {
            current: Rc::new(Cell::new(true)),
            unlocked: true,
            allowed: true,
            epoch: 10,
        };
        let mut owner = Coordinator::new(
            Some(Wifi(wifi.clone())),
            Some(Bluetooth(bt.clone())),
            Some(Usb(usb.clone())),
        );
        owner.synchronize(&auth);
        Self {
            owner,
            wifi,
            bt,
            usb,
            auth,
            store: Store {
                profiles: Profiles {
                    profiles: [None; wifi::MAX_PROFILES],
                },
                loads: 0,
                saves: 0,
                fail_save: false,
                revoke_load: None,
                revoke_save: None,
            },
            clock: Time(Cell::new(0)),
            next: 0,
        }
    }
    fn request(&mut self, command: Command) -> Request {
        self.next += 1;
        Request {
            id: self.next,
            epoch: 1,
            generation: match Domain::command(command) {
                Domain::Wifi => self.owner.wifi().unwrap().status.generation,
                Domain::Bluetooth => self.owner.bluetooth().unwrap().status.generation,
                Domain::Usb => self.owner.usb().unwrap().status.generation,
                _ => 0,
            },
            command,
        }
    }
    fn submit(&mut self, request: Request) -> Result<(), Failure> {
        self.owner.request(
            request,
            SecretInput::new("network", "password", "").unwrap(),
            &mut self.store,
            &self.clock,
            &self.auth,
        )
    }
    fn events(&mut self) -> Vec<OperationEvent> {
        let mut out = Vec::new();
        while let Some(event) = self.owner.operations().take_event() {
            out.push(event);
        }
        out
    }
    fn poll(&mut self) {
        self.clock.0.set(self.clock.0.get() + 1);
        self.owner.poll(&mut self.store, &self.clock, &self.auth);
    }
    fn enabled(&mut self) {
        let req = self.request(Command::SetEnabled(Radio::Wifi, true));
        self.submit(req).unwrap();
        self.events();
        let op = *self.wifi.borrow().submitted.last().unwrap();
        self.wifi.borrow_mut().events.push_back(Event {
            operation: op,
            value: WifiEvent::Enabled(true),
        });
        self.poll();
        self.events();
    }
}
#[test]
fn accepted_is_not_success_and_wrong_hardware_operation_cannot_complete() {
    let mut r = Rig::new();
    let req = r.request(Command::SetEnabled(Radio::Wifi, true));
    r.submit(req).unwrap();
    let accepted = r.events();
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].stage, Stage::Accepted);
    assert!(!r.owner.wifi().unwrap().status.enabled);
    let op = accepted[0].operation;
    r.wifi.borrow_mut().events.push_back(Event {
        operation: Operation {
            id: op.id + 1,
            ..op
        },
        value: WifiEvent::Enabled(true),
    });
    r.poll();
    assert!(
        r.events()
            .iter()
            .all(|e| !matches!(e.stage, Stage::Completed(_)))
    );
    assert!(!r.owner.wifi().unwrap().status.enabled);
    r.wifi.borrow_mut().events.push_back(Event {
        operation: op,
        value: WifiEvent::Enabled(true),
    });
    r.poll();
    assert!(
        r.events()
            .iter()
            .any(|e| e.request == req && e.operation == op && e.stage == Stage::Completed(Ok(())))
    );
}
#[test]
fn saved_join_completes_only_after_association_and_credential_commit() {
    let mut r = Rig::new();
    r.enabled();
    let req = r.request(Command::JoinWifi {
        bssid: None,
        security: WifiSecurity::Wpa2Personal,
    });
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.poll();
    assert_eq!(r.store.saves, 0);
    assert!(
        r.events()
            .iter()
            .all(|e| !matches!(e.stage, Stage::Completed(_)))
    );
    r.wifi.borrow_mut().events.push_back(Event {
        operation: op,
        value: WifiEvent::Associated {
            ssid: Ssid::new(b"network").unwrap(),
            bssid: [2; 6],
            security: WifiSecurity::Wpa2Personal,
        },
    });
    r.poll();
    assert_eq!(r.store.saves, 1);
    let events = r.events();
    assert!(
        events
            .iter()
            .any(|e| e.stage == Stage::Progress(Progress::Persisting))
    );
    assert_eq!(events.last().unwrap().stage, Stage::Completed(Ok(())));
    assert_eq!(r.owner.wifi().unwrap().profiles.iter().flatten().count(), 1);
}
#[test]
fn failed_store_does_not_claim_saved_join_and_retains_real_link_state() {
    let mut r = Rig::new();
    r.enabled();
    r.store.fail_save = true;
    let req = r.request(Command::JoinWifi {
        bssid: None,
        security: WifiSecurity::Wpa2Personal,
    });
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.wifi.borrow_mut().events.push_back(Event {
        operation: op,
        value: WifiEvent::Associated {
            ssid: Ssid::new(b"network").unwrap(),
            bssid: [2; 6],
            security: WifiSecurity::Wpa2Personal,
        },
    });
    r.poll();
    assert_eq!(
        r.events().last().unwrap().stage,
        Stage::Completed(Err(Failure::Transport))
    );
    assert!(r.owner.wifi().unwrap().connected.is_some());
    assert!(r.owner.wifi().unwrap().profiles.iter().all(Option::is_none));
}
#[test]
fn revocation_during_profile_read_prevents_any_radio_submission() {
    let mut r = Rig::new();
    r.enabled();
    let before = r.wifi.borrow().submitted.len();
    r.store.revoke_load = Some(r.auth.current.clone());
    let req = r.request(Command::JoinWifi {
        bssid: None,
        security: WifiSecurity::Wpa2Personal,
    });
    assert_eq!(r.submit(req), Err(Failure::Denied));
    assert_eq!(r.wifi.borrow().submitted.len(), before);
    assert!(r.events().is_empty());
}
#[test]
fn revocation_during_commit_cannot_publish_success_or_new_private_metadata() {
    let mut r = Rig::new();
    r.enabled();
    r.store.revoke_save = Some(r.auth.current.clone());
    let req = r.request(Command::JoinWifi {
        bssid: None,
        security: WifiSecurity::Wpa2Personal,
    });
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.wifi.borrow_mut().events.push_back(Event {
        operation: op,
        value: WifiEvent::Associated {
            ssid: Ssid::new(b"network").unwrap(),
            bssid: [2; 6],
            security: WifiSecurity::Wpa2Personal,
        },
    });
    r.poll();
    assert_eq!(
        r.events().last().unwrap().stage,
        Stage::Completed(Err(Failure::Denied))
    );
    assert!(r.owner.wifi().unwrap().profiles.iter().all(Option::is_none));
}
#[test]
fn timeout_is_terminal_and_late_hardware_success_is_ignored() {
    let mut r = Rig::new();
    let req = r.request(Command::SetEnabled(Radio::Wifi, true));
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.clock.0.set(30_000_000);
    r.poll();
    assert_eq!(
        r.events().last().unwrap().stage,
        Stage::Completed(Err(Failure::Timeout))
    );
    r.wifi.borrow_mut().events.push_back(Event {
        operation: op,
        value: WifiEvent::Enabled(true),
    });
    r.poll();
    assert!(r.events().is_empty());
    assert!(!r.owner.wifi().unwrap().status.enabled);
}
#[test]
fn lock_fences_usb_and_wipes_pending_private_join() {
    let mut r = Rig::new();
    let generation = r.usb.borrow().generation;
    r.usb.borrow_mut().events.push_back(Event {
        operation: Operation { id: 0, generation },
        value: UsbEvent::Attached(UsbConnection {
            attachment: 1,
            data_role: UsbDataRole::Device,
            power_role: UsbPowerRole::Sink,
        }),
    });
    r.poll();
    r.owner
        .authorize_usb(
            UsbAuthorization::SelectedFiles {
                attachment: 1,
                unlock_epoch: r.auth.epoch,
                selection: 1,
            },
            &r.auth,
        )
        .unwrap();
    let req = r.request(Command::SetUsbMode {
        attachment: 1,
        mode: UsbMode::SelectedFiles,
    });
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.auth.unlocked = false;
    r.owner.lock(false);
    r.usb.borrow_mut().events.push_back(Event {
        operation: op,
        value: UsbEvent::ModeChanged {
            attachment: 1,
            mode: UsbMode::SelectedFiles,
        },
    });
    r.poll();
    assert_eq!(r.owner.usb().unwrap().mode, UsbMode::ChargeOnly);
    assert!(r.events().is_empty());
}
#[test]
fn bluetooth_confirmation_does_not_report_bond_until_driver_event() {
    let mut r = Rig::new();
    let req = r.request(Command::SetEnabled(Radio::Bluetooth, true));
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.bt.borrow_mut().events.push_back(Event {
        operation: op,
        value: BluetoothEvent::Enabled(true),
    });
    r.poll();
    r.events();
    let scan = r.request(Command::Scan(Radio::Bluetooth));
    r.submit(scan).unwrap();
    let scan_op = r.events()[0].operation;
    let peer = BluetoothPeer {
        id: PeerId(7),
        name: [0; 64],
        name_len: 0,
        signal_dbm: -30,
        bonded: false,
    };
    r.bt.borrow_mut().events.push_back(Event {
        operation: scan_op,
        value: BluetoothEvent::Peer(peer),
    });
    r.bt.borrow_mut().events.push_back(Event {
        operation: scan_op,
        value: BluetoothEvent::DiscoveryComplete { truncated: false },
    });
    r.poll();
    r.events();
    let req = r.request(Command::PairBluetooth(peer.id));
    r.submit(req).unwrap();
    let op = r.events()[0].operation;
    r.bt.borrow_mut().events.push_back(Event {
        operation: op,
        value: BluetoothEvent::Pairing {
            peer: peer.id,
            challenge: 8,
            method: PairingMethod::Consent,
        },
    });
    r.poll();
    assert!(
        r.events()
            .iter()
            .any(|e| e.stage == Stage::Progress(Progress::AwaitingConfirmation))
    );
    let confirm = r.request(Command::ConfirmBluetooth {
        peer: peer.id,
        challenge: 8,
        response: PairingResponse::Accept,
    });
    r.submit(confirm).unwrap();
    assert_eq!(r.events()[0].stage, Stage::Accepted);
    r.poll();
    assert!(
        r.events()
            .iter()
            .all(|e| !matches!(e.stage, Stage::Completed(_)))
    );
    r.bt.borrow_mut().events.push_back(Event {
        operation: op,
        value: BluetoothEvent::Bonded(peer.id),
    });
    r.poll();
    assert_eq!(r.store.saves, 1);
    let events = r.events();
    assert!(
        events
            .iter()
            .any(|e| e.request == confirm && e.stage == Stage::Completed(Ok(())))
    );
}
#[test]
fn bounded_events_reserve_terminal_outcomes_under_progress_pressure() {
    let mut operations = Operations::new();
    for id in 1..=8 {
        let request = Request {
            id,
            epoch: 1,
            generation: 1,
            command: Command::Scan(Radio::Wifi),
        };
        operations.can_accept(request).unwrap();
        operations.accepted(request, Operation { id, generation: 1 }, 1, 100);
        operations.progress(request, Progress::Working);
        operations.progress(request, Progress::Persisting);
    }
    assert_eq!(
        operations.can_accept(Request {
            id: 9,
            epoch: 1,
            generation: 1,
            command: Command::Refresh
        }),
        Err(Failure::Busy)
    );
    for id in 1..=8 {
        operations.complete(
            Request {
                id,
                epoch: 1,
                generation: 1,
                command: Command::Scan(Radio::Wifi),
            },
            Ok(()),
        );
    }
    let mut count = 0;
    while let Some(event) = operations.take_event() {
        if matches!(event.stage, Stage::Completed(Ok(()))) {
            count += 1;
        }
    }
    assert_eq!(count, 8);
}
