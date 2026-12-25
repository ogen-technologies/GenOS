use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use gen_connectivity::{Failure, Phase, bluetooth, usb, wifi};
use gen_hal::connectivity::*;

#[derive(Default)]
struct Queue<T> {
    events: VecDeque<Event<T>>,
    generation: u64,
    submitted: Vec<Operation>,
    revocations: usize,
}
type Shared<T> = Rc<RefCell<Queue<T>>>;
fn queue<T>() -> Shared<T> {
    Rc::new(RefCell::new(Queue {
        events: VecDeque::new(),
        generation: 0,
        submitted: Vec::new(),
        revocations: 0,
    }))
}
fn push<T>(q: &Shared<T>, operation: Operation, value: T) {
    q.borrow_mut().events.push_back(Event { operation, value });
}
fn unsolicited<T>(q: &Shared<T>, value: T) {
    let generation = q.borrow().generation;
    push(q, Operation { id: 0, generation }, value);
}
fn revoke<T>(q: &Shared<T>, generation: u64) {
    let mut q = q.borrow_mut();
    q.generation = generation;
    q.revocations += 1;
}
struct Wifi(Shared<WifiEvent>);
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
    fn submit(&mut self, operation: Operation, _: WifiCommand<'_>) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(operation);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<WifiEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        revoke(&self.0, generation);
    }
}
fn wifi() -> (wifi::Owner<Wifi>, Shared<WifiEvent>) {
    let q = queue();
    let mut owner = wifi::Owner::new(Wifi(q.clone()));
    owner.set_authorized(true);
    (owner, q)
}
fn enable_wifi(owner: &mut wifi::Owner<Wifi>, q: &Shared<WifiEvent>) {
    let op = owner.set_enabled(true, 0, 1_000).unwrap();
    push(q, op, WifiEvent::Enabled(true));
    owner.poll(1, 32);
}
fn ssid() -> Ssid {
    Ssid::new(b"test network").unwrap()
}
fn network(index: u8) -> WifiNetwork {
    WifiNetwork {
        bssid: [2, 0, 0, 0, 0, index],
        ssid: Some(ssid()),
        security: WifiSecurity::Wpa2Personal,
        signal_dbm: -40,
        frequency_mhz: 2412,
    }
}

#[test]
fn wifi_success_requires_matching_completion_and_preserves_real_enabled_state() {
    let (mut owner, q) = wifi();
    let op = owner.set_enabled(true, 0, 1_000).unwrap();
    assert_eq!(owner.snapshot().status.phase, Phase::Starting);
    assert!(!owner.snapshot().status.enabled);
    push(
        &q,
        Operation {
            id: op.id + 1,
            ..op
        },
        WifiEvent::Enabled(true),
    );
    push(&q, op, WifiEvent::Enabled(false));
    owner.poll(1, 32);
    assert!(!owner.snapshot().status.enabled);
    push(&q, op, WifiEvent::Enabled(true));
    owner.poll(2, 32);
    assert!(owner.snapshot().status.enabled);
    assert_eq!(owner.snapshot().status.phase, Phase::Idle);
}

#[test]
fn wifi_scan_is_bounded_updates_identity_and_never_forges_connectivity() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    let op = owner.scan(2, 10_000).unwrap();
    for i in 0..65 {
        push(&q, op, WifiEvent::Network(network(i)));
    }
    assert_eq!(owner.poll(3, usize::MAX), 32);
    assert_eq!(owner.snapshot().networks.iter().flatten().count(), 32);
    assert_eq!(owner.poll(4, usize::MAX), 32);
    owner.poll(5, usize::MAX);
    assert_eq!(owner.snapshot().networks.iter().flatten().count(), 64);
    assert!(owner.snapshot().truncated);
    let mut refreshed = network(2);
    refreshed.signal_dbm = -70;
    push(&q, op, WifiEvent::Network(refreshed));
    push(&q, op, WifiEvent::ScanComplete { truncated: false });
    owner.poll(6, 32);
    assert_eq!(owner.snapshot().networks[2].unwrap().signal_dbm, -70);
    assert!(owner.snapshot().connected.is_none());
    assert_eq!(owner.next_deadline_us(), None);
}

#[test]
fn wifi_cannot_downgrade_association_and_internet_is_a_separate_fact() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    let op = owner
        .connect(
            ssid(),
            None,
            WifiSecurity::Wpa2Personal,
            WifiCredential::Passphrase(b"a password"),
            3,
            1_000,
        )
        .unwrap();
    push(
        &q,
        op,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(4, 32);
    assert!(owner.snapshot().connected.is_none());
    push(
        &q,
        op,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Wpa2Personal,
        },
    );
    owner.poll(5, 32);
    assert_eq!(
        owner.snapshot().connected.unwrap().reachability,
        wifi::Reachability::LinkOnly
    );
    assert_eq!(
        owner.set_reachability(op.generation + 1, [2; 6], wifi::Reachability::Internet),
        Err(Failure::Stale)
    );
    owner
        .set_reachability(op.generation, [2; 6], wifi::Reachability::CaptivePortal)
        .unwrap();
    assert_eq!(
        owner.snapshot().connected.unwrap().reachability,
        wifi::Reachability::CaptivePortal
    );
}

#[test]
fn wifi_expiration_and_revocation_reject_late_successes() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    let op = owner
        .connect(
            ssid(),
            None,
            WifiSecurity::Open,
            WifiCredential::None,
            3,
            100,
        )
        .unwrap();
    push(
        &q,
        op,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(100, 32);
    assert_eq!(owner.snapshot().status.last_error, Some(Failure::Timeout));
    assert!(owner.snapshot().connected.is_none());
    let second = owner
        .connect(
            ssid(),
            None,
            WifiSecurity::Open,
            WifiCredential::None,
            101,
            200,
        )
        .unwrap();
    owner.revoke();
    push(
        &q,
        second,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(102, 32);
    assert!(owner.snapshot().connected.is_none());
    assert!(!owner.snapshot().status.authorized);
    assert!(owner.snapshot().status.enabled); // teardown is not falsely confirmed
    unsolicited(&q, WifiEvent::Enabled(false));
    owner.poll(103, 32);
    assert!(!owner.snapshot().status.enabled);
}

#[test]
fn profiles_are_bounded_and_references_and_static_configuration_are_validated() {
    let (mut owner, _) = wifi();
    let mut profile = wifi::SavedProfile {
        id: wifi::ProfileId(1),
        ssid: ssid(),
        security: WifiSecurity::Wpa2Personal,
        hidden: false,
        auto_connect: true,
        priority: 0,
        credential_id: Some(7),
        ipv4: wifi::Ipv4Config::Automatic,
    };
    for id in 1..=32 {
        profile.id = wifi::ProfileId(id);
        owner.save_profile(profile).unwrap();
    }
    profile.id = wifi::ProfileId(33);
    assert_eq!(owner.save_profile(profile), Err(Failure::Capacity));
    assert_eq!(owner.forget_profile(wifi::ProfileId(2)), Ok(Some(7)));
    owner.save_profile(profile).unwrap();
    profile.credential_id = None;
    assert_eq!(owner.save_profile(profile), Err(Failure::Invalid));
    assert!(
        wifi::Ipv4Config::Static {
            address: [192, 168, 1, 10],
            prefix: 24,
            gateway: Some([192, 168, 2, 1]),
            dns: [[1, 1, 1, 1], [0; 4]]
        }
        .validate()
        .is_err()
    );
}

#[test]
fn reconnect_matches_security_and_stops_automatic_bad_password_retries() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    let profile = wifi::SavedProfile {
        id: wifi::ProfileId(1),
        ssid: ssid(),
        security: WifiSecurity::Wpa2Personal,
        hidden: false,
        auto_connect: true,
        priority: 3,
        credential_id: Some(7),
        ipv4: wifi::Ipv4Config::Automatic,
    };
    owner.save_profile(profile).unwrap();
    let scan = owner.scan(3, 100).unwrap();
    push(
        &q,
        scan,
        WifiEvent::Network(WifiNetwork {
            security: WifiSecurity::Open,
            signal_dbm: -1,
            ..network(1)
        }),
    );
    push(&q, scan, WifiEvent::Network(network(2)));
    push(&q, scan, WifiEvent::ScanComplete { truncated: false });
    owner.poll(4, 32);
    let candidate = owner.reconnect_candidate(5).unwrap();
    assert_eq!(candidate.bssid, Some(network(2).bssid));
    let op = owner
        .connect_profile(candidate, WifiCredential::Passphrase(b"password"), 5, 100)
        .unwrap();
    push(&q, op, WifiEvent::Failed(Failure::Authentication));
    owner.poll(6, 32);
    assert_eq!(owner.reconnect_candidate(1_000_000), None);
    assert_eq!(
        owner.connect_profile(candidate, WifiCredential::Passphrase(b"password"), 7, 100),
        Err(Failure::Stale)
    );
    owner.save_profile(profile).unwrap(); // reloading same metadata cannot bypass retry block
    assert_eq!(owner.reconnect_candidate(2_000_000), None);
}

#[test]
fn reconnect_uses_delayed_bounded_retries_without_stale_timer_loops() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    owner
        .save_profile(wifi::SavedProfile {
            id: wifi::ProfileId(2),
            ssid: ssid(),
            security: WifiSecurity::Open,
            hidden: true,
            auto_connect: true,
            priority: 0,
            credential_id: None,
            ipv4: wifi::Ipv4Config::Automatic,
        })
        .unwrap();
    let candidate = owner.reconnect_candidate(10).unwrap();
    let op = owner
        .connect_profile(candidate, WifiCredential::None, 10, 100)
        .unwrap();
    push(&q, op, WifiEvent::Failed(Failure::Transport));
    owner.poll(11, 32);
    assert_eq!(owner.reconnect_candidate(12), None);
    assert_eq!(owner.next_reconnect_us(12), Some(2_000_011));
    assert_eq!(owner.next_reconnect_us(2_000_011), None);
    assert!(owner.reconnect_candidate(2_000_011).is_some());
    owner.revoke();
    assert_eq!(owner.reconnect_candidate(3_000_000), None);
    assert_eq!(
        owner.connect_profile(candidate, WifiCredential::None, 3_000_000, 3_000_100),
        Err(Failure::Stale)
    );
}

fn private_profile() -> wifi::SavedProfile {
    wifi::SavedProfile {
        id: wifi::ProfileId(9),
        ssid: ssid(),
        security: WifiSecurity::Open,
        hidden: true,
        auto_connect: true,
        priority: 0,
        credential_id: None,
        ipv4: wifi::Ipv4Config::Automatic,
    }
}

#[test]
fn clearing_private_profiles_keeps_authorized_link_without_new_timer() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    owner.save_profile(private_profile()).unwrap();
    let candidate = owner.reconnect_candidate(2).unwrap();
    let operation = owner
        .connect_profile(candidate, WifiCredential::None, 2, 100)
        .unwrap();
    push(
        &q,
        operation,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(3, 32);
    let connected = owner.snapshot().connected;
    let generation = owner.snapshot().status.generation;
    let revocations = q.borrow().revocations;
    owner.clear_private_profiles().unwrap();
    assert!(owner.snapshot().profiles.iter().all(Option::is_none));
    assert_eq!(owner.snapshot().connected, connected);
    assert_eq!(owner.snapshot().status.generation, generation);
    assert_eq!(owner.snapshot().status.phase, Phase::Connected);
    assert!(owner.snapshot().status.authorized);
    assert_eq!(q.borrow().revocations, revocations);
    assert_eq!(owner.next_deadline_us(), None);
    assert_eq!(owner.next_reconnect_us(4), None);
    let revision = owner.snapshot().status.revision;
    owner.clear_private_profiles().unwrap();
    assert_eq!(owner.snapshot().status.revision, revision);
}

#[test]
fn clearing_private_profiles_fences_pending_join_and_account_candidates() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    owner.save_profile(private_profile()).unwrap();
    let candidate = owner.reconnect_candidate(2).unwrap();
    let operation = owner
        .connect_profile(candidate, WifiCredential::None, 2, 100)
        .unwrap();
    assert_eq!(
        owner.can_forget_profile(private_profile().id),
        Err(Failure::Busy)
    );
    owner.clear_private_profiles().unwrap();
    push(
        &q,
        operation,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(3, 32);
    assert_eq!(owner.snapshot().connected, None);
    assert_eq!(owner.next_deadline_us(), None);
    assert_eq!(owner.reconnect_candidate(4), None);
    owner.save_profile(private_profile()).unwrap();
    assert_eq!(
        owner.connect_profile(candidate, WifiCredential::None, 4, 100),
        Err(Failure::Stale)
    );
    assert!(owner.reconnect_candidate(4).is_some());
    assert_eq!(owner.can_forget_profile(private_profile().id), Ok(()));
}

#[test]
fn same_ssid_existing_link_is_not_proof_a_new_password_join_succeeded() {
    let (mut owner, q) = wifi();
    enable_wifi(&mut owner, &q);
    let operation = owner
        .connect(
            ssid(),
            None,
            WifiSecurity::Open,
            WifiCredential::None,
            2,
            100,
        )
        .unwrap();
    push(
        &q,
        operation,
        WifiEvent::Associated {
            ssid: ssid(),
            bssid: [2; 6],
            security: WifiSecurity::Open,
        },
    );
    owner.poll(3, 32);
    assert!(owner.associated_by(operation));
    let failed = owner
        .connect(
            ssid(),
            None,
            WifiSecurity::Open,
            WifiCredential::None,
            4,
            100,
        )
        .unwrap();
    push(&q, failed, WifiEvent::Failed(Failure::Transport));
    owner.poll(5, 32);
    let scan = owner.scan(6, 100).unwrap();
    push(&q, scan, WifiEvent::ScanComplete { truncated: false });
    owner.poll(7, 32);
    assert_eq!(owner.snapshot().status.last_error, None);
    assert!(owner.associated_by(operation));
    assert!(!owner.associated_by(failed));
    unsolicited(&q, WifiEvent::Disconnected);
    owner.poll(8, 32);
    assert!(!owner.associated_by(operation));
}

struct Bluetooth(Shared<BluetoothEvent>);
impl BluetoothDevice for Bluetooth {
    fn capabilities(&self) -> BluetoothCapabilities {
        BluetoothCapabilities {
            present: true,
            low_energy: true,
            classic: true,
            hid: true,
            audio: true,
        }
    }
    fn submit(&mut self, operation: Operation, _: BluetoothCommand) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(operation);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<BluetoothEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        revoke(&self.0, generation);
    }
}
fn peer() -> BluetoothPeer {
    let mut name = [0; 64];
    name[..4].copy_from_slice(b"Keys");
    BluetoothPeer {
        id: PeerId(7),
        name,
        name_len: 4,
        signal_dbm: -50,
        bonded: false,
    }
}
fn bluetooth() -> (bluetooth::Owner<Bluetooth>, Shared<BluetoothEvent>) {
    let q = queue();
    let mut owner = bluetooth::Owner::new(Bluetooth(q.clone()));
    owner.set_authorized(true);
    let op = owner.set_enabled(true, 0, 100).unwrap();
    push(&q, op, BluetoothEvent::Enabled(true));
    owner.poll(1, 32);
    let op = owner.discover(2, 100).unwrap();
    push(&q, op, BluetoothEvent::Peer(peer()));
    push(
        &q,
        op,
        BluetoothEvent::DiscoveryComplete { truncated: false },
    );
    owner.poll(3, 32);
    (owner, q)
}

#[test]
fn bluetooth_account_exit_prevents_reconnecting_an_old_bond() {
    let (mut owner, q) = bluetooth();
    owner
        .restore_bond(BluetoothPeer {
            bonded: true,
            ..peer()
        })
        .unwrap();
    owner.clear_private_peers();
    assert!(!owner.snapshot().status.authorized);
    assert!(owner.snapshot().peers.iter().all(Option::is_none));
    owner.set_authorized(true);
    unsolicited(&q, BluetoothEvent::Connected(peer().id));
    owner.poll(4, 32);
    assert!(owner.snapshot().connected.iter().all(Option::is_none));
    assert_eq!(owner.connect(peer().id, 5, 100), Err(Failure::Denied));
}

#[test]
fn private_projection_cleanup_clears_values_without_changing_hardware_facts() {
    let mut profile = private_profile();
    profile.clear_private();
    assert!(profile.ssid.as_bytes().is_empty());
    assert_eq!(profile.id.0, 0);
    assert_eq!(profile.credential_id, None);
    let (mut owner, _) = wifi();
    owner.save_profile(private_profile()).unwrap();
    let mut projection = *owner.snapshot();
    let status = projection.status;
    projection.clear_private();
    assert_eq!(projection.status, status);
    assert!(projection.profiles.iter().all(Option::is_none));
    assert!(owner.snapshot().profiles.iter().any(Option::is_some));
    let (owner, _) = bluetooth();
    let mut projection = *owner.snapshot();
    let status = projection.status;
    projection.clear_private();
    assert_eq!(projection.status, status);
    assert!(projection.peers.iter().all(Option::is_none));
    let mut p = peer();
    p.clear_private();
    assert_eq!(p.name, [0; 64]);
    assert_eq!(p.name_len, 0);
    assert_eq!(p.id, PeerId(0));
}

#[test]
fn bluetooth_pairing_binds_consent_to_peer_challenge_and_generation() {
    let (mut owner, q) = bluetooth();
    let peer = peer().id;
    let op = owner.pair(peer, 4, 1_000).unwrap();
    push(&q, op, BluetoothEvent::Bonded(peer));
    owner.poll(5, 32);
    assert!(!owner.snapshot().peers[0].unwrap().bonded);
    push(
        &q,
        op,
        BluetoothEvent::Pairing {
            peer,
            challenge: 99,
            method: PairingMethod::NumericComparison(123456),
        },
    );
    owner.poll(6, 32);
    assert_eq!(
        owner.confirm_pairing(PeerId(8), 99, PairingResponse::Accept, 7),
        Err(Failure::Stale)
    );
    assert_eq!(
        owner.confirm_pairing(peer, 100, PairingResponse::Accept, 7),
        Err(Failure::Stale)
    );
    assert_eq!(
        owner.confirm_pairing(peer, 99, PairingResponse::Passkey(123456), 7),
        Err(Failure::Invalid)
    );
    owner
        .confirm_pairing(peer, 99, PairingResponse::Accept, 7)
        .unwrap();
    assert_eq!(
        owner.confirm_pairing(peer, 99, PairingResponse::Accept, 8),
        Err(Failure::Stale)
    );
    assert!(!owner.snapshot().peers[0].unwrap().bonded);
    push(&q, op, BluetoothEvent::Bonded(peer));
    owner.poll(9, 32);
    assert!(owner.snapshot().peers[0].unwrap().bonded);
    assert!(owner.snapshot().connected.iter().all(Option::is_none));
}

#[test]
fn bluetooth_discovery_does_not_turn_advertisements_into_bonds() {
    let (mut owner, q) = bluetooth();
    let op = owner.discover(4, 100).unwrap();
    let mut forged = peer();
    forged.bonded = true;
    push(&q, op, BluetoothEvent::Peer(forged));
    owner.poll(5, 32);
    assert!(!owner.snapshot().peers[0].unwrap().bonded);
}

#[test]
fn bluetooth_lock_cancels_pending_pairing_but_preserves_authorized_links() {
    let (mut owner, q) = bluetooth();
    let mut record = peer();
    record.bonded = true;
    owner.restore_bond(record).unwrap();
    let connect = owner.connect(record.id, 4, 100).unwrap();
    push(&q, connect, BluetoothEvent::Connected(record.id));
    owner.poll(5, 32);
    let scan = owner.discover(6, 100).unwrap();
    owner.lock_interactive();
    push(
        &q,
        scan,
        BluetoothEvent::Peer(BluetoothPeer {
            id: PeerId(9),
            ..peer()
        }),
    );
    owner.poll(7, 32);
    assert_eq!(owner.snapshot().connected[0], Some(record.id));
    assert!(
        owner
            .snapshot()
            .peers
            .iter()
            .flatten()
            .all(|p| p.id != PeerId(9))
    );
    assert_eq!(owner.snapshot().status.phase, Phase::Connected);
}

#[test]
fn bluetooth_pairing_confirmation_expires_without_retry() {
    let (mut owner, q) = bluetooth();
    let peer = peer().id;
    let op = owner.pair(peer, 4, 100_000_000).unwrap();
    push(
        &q,
        op,
        BluetoothEvent::Pairing {
            peer,
            challenge: 9,
            method: PairingMethod::PasskeyEntry,
        },
    );
    owner.poll(5, 32);
    assert_eq!(owner.next_deadline_us(), Some(30_000_005));
    assert_eq!(
        owner.confirm_pairing(peer, 9, PairingResponse::Passkey(7), 30_000_005),
        Err(Failure::Stale)
    );
    owner.poll(30_000_005, 32);
    assert!(owner.snapshot().pairing.is_none());
    assert_eq!(owner.next_deadline_us(), None);
    assert_eq!(owner.snapshot().status.last_error, Some(Failure::Timeout));
}

struct Usb(Shared<UsbEvent>);
impl UsbDevice for Usb {
    fn authorize(&mut self, _: UsbAuthorization) -> Result<(), Failure> {
        Ok(())
    }

    fn capabilities(&self) -> UsbCapabilities {
        UsbCapabilities {
            present: true,
            selected_files: true,
            tethering: true,
            host: true,
            authenticated_developer: true,
        }
    }
    fn submit(&mut self, operation: Operation, _: UsbCommand) -> Result<(), Failure> {
        self.0.borrow_mut().submitted.push(operation);
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<Event<UsbEvent>>, Failure> {
        Ok(self.0.borrow_mut().events.pop_front())
    }
    fn revoke(&mut self, generation: u64) {
        revoke(&self.0, generation);
    }
}
fn usb() -> (usb::Owner<Usb>, Shared<UsbEvent>) {
    let q = queue();
    let mut owner = usb::Owner::new(Usb(q.clone()));
    owner.set_security_epoch(9);
    owner.set_authorized(true);
    owner.set_unlocked(true);
    unsolicited(
        &q,
        UsbEvent::Attached(UsbConnection {
            attachment: 1,
            data_role: UsbDataRole::Device,
            power_role: UsbPowerRole::Sink,
        }),
    );
    owner.poll(0, 32);
    (owner, q)
}

#[test]
fn usb_charge_only_attach_and_explicit_developer_admission() {
    let (mut owner, q) = usb();
    assert_eq!(owner.snapshot().mode, UsbMode::ChargeOnly);
    assert_eq!(
        owner.set_mode(UsbMode::Developer, 1, 100),
        Err(Failure::Authentication)
    );
    assert_eq!(
        owner.authorize(UsbAuthorization::AuthenticatedHost {
            attachment: 2,
            unlock_epoch: 9,
            key_digest: [3; 32]
        }),
        Err(Failure::Stale)
    );
    owner
        .authorize(UsbAuthorization::AuthenticatedHost {
            attachment: 1,
            unlock_epoch: 9,
            key_digest: [3; 32],
        })
        .unwrap();
    let op = owner.set_mode(UsbMode::Developer, 1, 100).unwrap();
    assert_eq!(owner.snapshot().mode, UsbMode::ChargeOnly);
    push(
        &q,
        op,
        UsbEvent::ModeChanged {
            attachment: 1,
            mode: UsbMode::Developer,
        },
    );
    owner.poll(2, 32);
    assert_eq!(owner.snapshot().mode, UsbMode::Developer);
}

#[test]
fn repeated_locked_policy_does_not_revoke_or_republish() {
    let q = queue();
    let mut owner = usb::Owner::new(Usb(q.clone()));
    let initial = *owner.snapshot();
    let initial_revocations = q.borrow().revocations;
    for _ in 0..4 {
        owner.set_unlocked(false);
    }
    assert_eq!(*owner.snapshot(), initial);
    assert_eq!(q.borrow().revocations, initial_revocations);
    owner.set_unlocked(true);
    owner.set_unlocked(false);
    let locked = *owner.snapshot();
    assert_eq!(q.borrow().revocations, initial_revocations + 1);
    owner.set_unlocked(false);
    assert_eq!(*owner.snapshot(), locked);
    assert_eq!(q.borrow().revocations, initial_revocations + 1);
}

#[test]
fn usb_lock_fences_data_before_poll_and_cannot_restore_late_mode() {
    let (mut owner, q) = usb();
    owner
        .authorize(UsbAuthorization::SelectedFiles {
            attachment: 1,
            unlock_epoch: 9,
            selection: 7,
        })
        .unwrap();
    let op = owner.set_mode(UsbMode::SelectedFiles, 1, 100).unwrap();
    let before = q.borrow().revocations;
    owner.set_unlocked(false);
    assert!(q.borrow().revocations > before);
    push(
        &q,
        op,
        UsbEvent::ModeChanged {
            attachment: 1,
            mode: UsbMode::SelectedFiles,
        },
    );
    owner.poll(2, 32);
    assert_eq!(owner.snapshot().mode, UsbMode::ChargeOnly);
    assert_eq!(
        owner.set_mode(UsbMode::Tethering, 3, 100),
        Err(Failure::Denied)
    );
}

#[test]
fn usb_replug_cannot_reuse_debug_authority_or_attachment() {
    let (mut owner, q) = usb();
    owner
        .authorize(UsbAuthorization::AuthenticatedHost {
            attachment: 1,
            unlock_epoch: 9,
            key_digest: [3; 32],
        })
        .unwrap();
    unsolicited(&q, UsbEvent::Detached { attachment: 1 });
    owner.poll(1, 32);
    assert!(owner.snapshot().connection.is_none());
    unsolicited(
        &q,
        UsbEvent::Attached(UsbConnection {
            attachment: 2,
            data_role: UsbDataRole::Device,
            power_role: UsbPowerRole::Sink,
        }),
    );
    owner.poll(2, 32);
    assert_eq!(
        owner.set_mode(UsbMode::Developer, 3, 100),
        Err(Failure::Authentication)
    );
    unsolicited(&q, UsbEvent::Detached { attachment: 1 });
    owner.poll(4, 32);
    assert_eq!(owner.snapshot().connection.unwrap().attachment, 2);
}

#[test]
fn absent_devices_do_not_accept_operations_or_report_hardware() {
    let mut wifi = wifi::Owner::new(gen_hal::services::Unavailable);
    wifi.set_authorized(true);
    assert_eq!(wifi.set_enabled(true, 0, 100), Err(Failure::Unavailable));
    assert_eq!(wifi.snapshot().status.phase, Phase::Unavailable);
    let mut bt = bluetooth::Owner::new(gen_hal::services::Unavailable);
    bt.set_authorized(true);
    assert_eq!(bt.set_enabled(true, 0, 100), Err(Failure::Unavailable));
    let mut usb = usb::Owner::new(gen_hal::services::Unavailable);
    usb.set_unlocked(true);
    usb.set_authorized(true);
    assert_eq!(
        usb.set_mode(UsbMode::SelectedFiles, 0, 100),
        Err(Failure::Unavailable)
    );
}

#[test]
fn usb_selected_files_need_real_epoch_bound_authority_and_revoke_on_scope_change() {
    let (mut owner, q) = usb();
    assert_eq!(
        owner.set_mode(UsbMode::SelectedFiles, 1, 100),
        Err(Failure::Authentication)
    );
    assert_eq!(
        owner.authorize(UsbAuthorization::SelectedFiles {
            attachment: 1,
            unlock_epoch: 8,
            selection: 7
        }),
        Err(Failure::Stale)
    );
    assert_eq!(
        owner.authorize(UsbAuthorization::SelectedFiles {
            attachment: 1,
            unlock_epoch: 9,
            selection: 0
        }),
        Err(Failure::Invalid)
    );
    owner
        .authorize(UsbAuthorization::SelectedFiles {
            attachment: 1,
            unlock_epoch: 9,
            selection: 7,
        })
        .unwrap();
    let op = owner.set_mode(UsbMode::SelectedFiles, 1, 100).unwrap();
    owner.set_security_epoch(10);
    push(
        &q,
        op,
        UsbEvent::ModeChanged {
            attachment: 1,
            mode: UsbMode::SelectedFiles,
        },
    );
    owner.poll(2, 16);
    assert_eq!(owner.snapshot().mode, UsbMode::ChargeOnly);
    assert_eq!(
        owner.set_mode(UsbMode::SelectedFiles, 3, 100),
        Err(Failure::Authentication)
    );
}
