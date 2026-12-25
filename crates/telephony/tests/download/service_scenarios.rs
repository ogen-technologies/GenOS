use super::*;
use gen_app_contract::connectivity::{self, Request, SecretInput, esim as view};
use gen_telephony::{
    carrier::{
        ApduSession, EuiccAdmission, EuiccIdentity, EuiccPort, ProfilePresence, RouteKey,
        RouteKind, WifiObservation, WifiSelection,
    },
    esim::{
        maintenance,
        service::{self, OwnedRoute, Platform},
    },
};

struct Host {
    card: Apdu,
    http: Http,
    locked: bool,
    sim: SimState,
    empty: bool,
    epoch: u64,
    session: u64,
    route_revision: u64,
}
impl Default for Host {
    fn default() -> Self {
        Self {
            card: Apdu::default(),
            http: Http::default(),
            locked: false,
            sim: SimState::Unknown,
            empty: true,
            epoch: 1,
            session: 1,
            route_revision: 1,
        }
    }
}
impl Host {
    fn selected(&self) -> view::NetworkRoute {
        view::NetworkRoute {
            id: 9,
            generation: 1,
            revision: self.route_revision,
        }
    }
    fn admission_value(&self) -> Result<EuiccAdmission, Error> {
        let id = SubscriptionId::from_raw(1).unwrap();
        let mut s = Snapshot::EMPTY;
        s.first_unlock_done = !self.locked;
        s.locked = self.locked;
        s.allowed = true;
        s.modem_epoch = 2;
        s.subscriptions[0] = Some(Subscription {
            id,
            kind: SimKind::Esim { slot: 0, port: 0 },
            sim: self.sim,
            pin_remaining: None,
            puk_remaining: None,
            registration: Registration::Unknown,
            radio_enabled: false,
            capabilities: Capabilities::default(),
        });
        EuiccAdmission::from_snapshot(
            &s,
            EuiccIdentity {
                binding: Binding::new(id, 2)?,
                session: ApduSession {
                    port: EuiccPort { slot: 0, port: 0 },
                    channel: 0,
                    epoch: self.session,
                },
                eid: [0x89; 16],
                card_identity: [3; 32],
                modem_identity: [2; 32],
                profiles: if self.empty {
                    ProfilePresence::Empty
                } else {
                    ProfilePresence::Present
                },
            },
        )
    }
}
impl Platform for Host {
    type Apdu = Apdu;
    type Remote = Http;
    fn presentation_epoch(&self) -> u64 {
        self.epoch
    }
    fn catalog(&mut self) -> Result<view::Snapshot, Error> {
        let mut s = view::Snapshot {
            generation: 2,
            revision: 1,
            allowed: !self.locked,
            ..Default::default()
        };
        s.cards[0] = Some(view::Card {
            id: 1,
            slot: 0,
            port: 0,
            can_install: !self.locked,
            can_manage: !self.locked,
        });
        s.routes[0] = Some(view::Route {
            identity: self.selected(),
            label: gen_app_contract::Text::new("Chosen Wi-Fi").unwrap(),
        });
        if !self.empty {
            s.profiles[0] = Some(view::Profile {
                id: 2,
                euicc: 1,
                name: gen_app_contract::Text::new("Observed profile").unwrap(),
                state: view::ProfileState::Disabled,
            });
        }
        Ok(s)
    }
    fn admission(&mut self, id: u64) -> Result<EuiccAdmission, Error> {
        if id != 1 {
            return Err(Error::Stale);
        }
        self.admission_value()
    }
    fn route(&mut self, route: view::NetworkRoute) -> Result<OwnedRoute, Error> {
        let chosen = RouteKey {
            kind: RouteKind::Wifi,
            id: route.id,
            generation: route.generation,
            revision: route.revision,
        };
        let observed = WifiObservation {
            key: RouteKey {
                kind: RouteKind::Wifi,
                id: 9,
                generation: 1,
                revision: self.route_revision,
            },
            allowed: !self.locked,
            associated: true,
            addressed: true,
        };
        Ok(OwnedRoute::Wifi(WifiSelection::choose(chosen, &observed)?))
    }
    fn device_info(&mut self, _: u64, out: &mut [u8]) -> Result<usize, Error> {
        let bytes = [
            0xa1, 13, 0x80, 4, 0x12, 0x34, 0x56, 0x78, 0xa1, 5, 0x85, 3, 15, 0, 0,
        ];
        out[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
    fn open_apdu(&mut self, _: &EuiccAdmission) -> Result<Apdu, Error> {
        Ok(self.card.clone())
    }
    fn remote(&mut self) -> Result<Http, Error> {
        Ok(self.http.clone())
    }
    fn profile(&mut self, euicc: u64, id: u64) -> Result<gen_telephony::esim::es10::Iccid, Error> {
        if self.empty || euicc != 1 || id != 2 {
            return Err(Error::Unavailable);
        }
        gen_telephony::esim::es10::Iccid::new([0x89; 10])
    }
}
fn request(id: u64, command: view::Command) -> Request {
    Request {
        id,
        epoch: 1,
        generation: 2,
        command: connectivity::Command::Esim(command),
    }
}
fn begin(s: &mut service::Service<Apdu, Http>, host: &mut Host, store: &mut Disk) -> u64 {
    let input = SecretInput::esim("LPA:1$smdp.example$matching", "").unwrap();
    s.act(
        host,
        store,
        request(
            1,
            view::Command::Start {
                euicc: 1,
                route: host.selected(),
            },
        ),
        Some(&input),
        0,
    )
    .unwrap()
}
fn advance_to_offer(s: &mut service::Service<Apdu, Http>, h: &mut Host, d: &mut Disk) -> u64 {
    for now in 1..100 {
        s.poll(h, d, now).unwrap();
        assert!(s.snapshot().valid());
        if s.snapshot().offer.is_some() {
            return now;
        }
    }
    panic!("offer missing")
}

#[test]
fn empty_euicc_installs_first_profile_over_explicit_wifi_without_ready_sim() {
    let mut host = Host::default();
    let mut store = Disk::default();
    // Four unrelated WAP-push slots coexist with the eight RSP reservations.
    let foreign = store.reserve_operations::<4>().unwrap();
    let mut service = service::Service::default();
    let operation = begin(&mut service, &mut host, &mut store);
    let now = advance_to_offer(&mut service, &mut host, &mut store);
    let pending = service.snapshot().pending.unwrap();
    assert_eq!(pending.operation, operation);
    assert!(pending.can_cancel);
    assert!(
        service
            .snapshot()
            .offer
            .as_ref()
            .unwrap()
            .confirmation_required
    );
    let missing = SecretInput::esim("", "").unwrap();
    assert!(
        service
            .act(
                &mut host,
                &mut store,
                request(
                    2,
                    view::Command::Consent {
                        operation,
                        revision: pending.revision,
                        accepted: true
                    }
                ),
                Some(&missing),
                now
            )
            .is_err()
    );
    assert!(service.snapshot().valid());
    let input = SecretInput::esim("", "123456").unwrap();
    service
        .act(
            &mut host,
            &mut store,
            request(
                3,
                view::Command::Consent {
                    operation,
                    revision: pending.revision,
                    accepted: true,
                },
            ),
            Some(&input),
            now + 1,
        )
        .unwrap();
    for t in now + 2..500 {
        service.poll(&mut host, &mut store, t).unwrap();
        assert!(service.snapshot().valid());
        if service.snapshot().pending.unwrap().phase == view::Phase::Complete {
            break;
        }
    }
    assert_eq!(
        service.snapshot().pending.unwrap().phase,
        view::Phase::Complete
    );
    assert_eq!(host.sim, SimState::Unknown);
    assert!(host.card.0.borrow().sessions.iter().all(|s| s.is_some()));
    assert!(store.max_live <= 4);
    assert_eq!(host.card.0.borrow().mutations, 3);
    assert_eq!(store.records.len(), 5); // four foreign + terminal coordinator
    assert!(foreign.iter().all(|id| store.records[id].0 == 0));
    assert!(store.objects.is_empty());
}
#[test]
fn absence_proof_never_bypasses_os_lock_or_an_actual_pin_request() {
    let mut h = Host {
        locked: true,
        ..Host::default()
    };
    assert!(matches!(h.admission_value(), Err(Error::Locked)));
    h.locked = false;
    h.sim = SimState::PinRequired;
    assert!(matches!(h.admission_value(), Err(Error::SimLocked)));
    h.sim = SimState::Unknown;
    h.empty = false;
    assert!(matches!(h.admission_value(), Err(Error::Unavailable)));
    h.empty = true;
    assert!(h.admission_value().is_ok());
}
#[test]
fn decline_offer_runs_signed_cancel_and_does_not_prepare_or_install() {
    let mut h = Host::default();
    let mut d = Disk::default();
    let mut s = service::Service::default();
    let operation = begin(&mut s, &mut h, &mut d);
    let now = advance_to_offer(&mut s, &mut h, &mut d);
    let p = s.snapshot().pending.unwrap();
    s.act(
        &mut h,
        &mut d,
        request(
            2,
            view::Command::Consent {
                operation,
                revision: p.revision,
                accepted: false,
            },
        ),
        None,
        now,
    )
    .unwrap();
    for t in now + 1..200 {
        s.poll(&mut h, &mut d, t).unwrap();
        if s.snapshot().pending.unwrap().phase.terminal() {
            break;
        }
    }
    assert_eq!(s.snapshot().pending.unwrap().phase, view::Phase::Rejected);
    assert_eq!(d.records.len(), 1);
    assert!(d.objects.is_empty());
    assert_eq!(h.card.0.borrow().mutations, 1);
    assert_eq!(
        h.http.0.borrow().paths.last().map(String::as_str),
        Some(gen_telephony::esim::es9::CANCEL)
    );
    // Terminal records can be retired for a new operation without exhausting the
    // 16-slot journal or leaking the abandoned offer/cancellation response blobs.
    let old = operation;
    let new = begin(&mut s, &mut h, &mut d);
    assert!(new > old);
    assert!(d.objects.len() <= 1);
}
#[test]
fn restart_reconciles_signed_receipt_and_pending_notification_without_reinstall() {
    let mut h = Host::default();
    h.http.0.borrow_mut().fail_notify = true;
    let mut d = Disk::default();
    let mut s = service::Service::default();
    let op = begin(&mut s, &mut h, &mut d);
    let now = advance_to_offer(&mut s, &mut h, &mut d);
    let p = s.snapshot().pending.unwrap();
    let input = SecretInput::esim("", "123456").unwrap();
    s.act(
        &mut h,
        &mut d,
        request(
            2,
            view::Command::Consent {
                operation: op,
                revision: p.revision,
                accepted: true,
            },
        ),
        Some(&input),
        now,
    )
    .unwrap();
    for t in now + 1..500 {
        if s.poll(&mut h, &mut d, t).is_err() {
            break;
        }
    }
    assert_eq!(s.snapshot().pending.unwrap().phase, view::Phase::Unknown);
    assert_eq!(h.card.0.borrow().mutations, 3);
    assert!(h.card.0.borrow().notification);
    drop(s);
    let mut restored = service::Service::<Apdu, Http>::default();
    restored.restore(&mut d, op).unwrap();
    restored.poll(&mut h, &mut d, 600).unwrap();
    let pending = restored.snapshot().pending.unwrap();
    assert!(pending.can_recover);
    h.http.0.borrow_mut().fail_notify = false;
    h.session = 2;
    let selected = h.selected();
    restored
        .act(
            &mut h,
            &mut d,
            request(
                3,
                view::Command::Recover {
                    operation: op,
                    revision: pending.revision,
                    route: selected,
                },
            ),
            None,
            601,
        )
        .unwrap();
    // A second loss occurs with a maintenance child APDU already armed. Its
    // journal must remain reachable through the parent, including its blobs.
    drop(restored);
    let mut restored = service::Service::<Apdu, Http>::default();
    restored.restore(&mut d, op).unwrap();
    restored.poll(&mut h, &mut d, 602).unwrap();
    let pending = restored.snapshot().pending.unwrap();
    h.session = 3;
    restored
        .act(
            &mut h,
            &mut d,
            request(
                4,
                view::Command::Recover {
                    operation: op,
                    revision: pending.revision,
                    route: selected,
                },
            ),
            None,
            603,
        )
        .unwrap();
    for t in 604..800 {
        restored.poll(&mut h, &mut d, t).unwrap();
        if restored.snapshot().pending.unwrap().phase.terminal() {
            break;
        }
    }
    assert_eq!(
        restored.snapshot().pending.unwrap().phase,
        view::Phase::Complete
    );
    assert_eq!(h.card.0.borrow().mutations, 3);
    assert_eq!(d.records.len(), 1);
    assert!(d.objects.is_empty());
    assert!(!h.card.0.borrow().notification);
    assert!(d.max_live <= 4);
}
#[test]
fn stale_consent_and_apdu_session_changes_revoke_without_private_projection_after_lock() {
    let mut h = Host::default();
    let mut d = Disk::default();
    let mut s = service::Service::default();
    let op = begin(&mut s, &mut h, &mut d);
    let now = advance_to_offer(&mut s, &mut h, &mut d);
    let pending = s.snapshot().pending.unwrap();
    assert_eq!(
        s.act(
            &mut h,
            &mut d,
            request(
                2,
                view::Command::Consent {
                    operation: op,
                    revision: pending.revision + 1,
                    accepted: true
                }
            ),
            None,
            now
        ),
        Err(Error::Stale)
    );
    h.session = 2;
    let input = SecretInput::esim("", "123456").unwrap();
    assert!(
        s.act(
            &mut h,
            &mut d,
            request(
                3,
                view::Command::Consent {
                    operation: op,
                    revision: pending.revision,
                    accepted: true
                }
            ),
            Some(&input),
            now + 1
        )
        .is_err()
    );
    s.revoke_local();
    assert!(s.snapshot().pending.is_none());
    assert!(s.snapshot().offer.is_none());
    assert!(s.snapshot().profiles.iter().all(Option::is_none));
}
#[test]
fn notification_and_cancellation_vectors_reject_wrong_sequence_reason_and_truncation() {
    let r = include_bytes!("../fixtures/esim/retrieve.der");
    assert!(maintenance::retrieved(r, 1).is_ok());
    assert!(matches!(maintenance::retrieved(r, 2), Err(Error::Stale)));
    let c = include_bytes!("../fixtures/esim/cancel.der");
    maintenance::cancel_response(c, &[1], Some(maintenance::CancelReason::UserRejected)).unwrap();
    assert_eq!(
        maintenance::cancel_response(c, &[1], Some(maintenance::CancelReason::Timeout)),
        Err(Error::Stale)
    );
    for n in 0..c.len() {
        assert!(maintenance::cancel_response(&c[..n], &[1], None).is_err());
    }
}

#[test]
fn completed_native_management_survives_coordinator_commit_failure_without_replay() {
    let mut h = Host {
        empty: false,
        sim: SimState::Ready,
        ..Host::default()
    };
    let mut d = Disk::default();
    let mut service = service::Service::default();
    let route = h.selected();
    let op = service
        .act(
            &mut h,
            &mut d,
            request(
                1,
                view::Command::Manage {
                    euicc: 1,
                    profile: 2,
                    action: view::Management::Enable,
                    route,
                },
            ),
            None,
            1,
        )
        .unwrap();
    d.fail_operation = Some(op);
    for now in 2..100 {
        if service.poll(&mut h, &mut d, now).is_err() {
            break;
        }
    }
    assert_eq!(h.card.0.borrow().mutations, 1);
    assert_eq!(
        service.snapshot().pending.unwrap().phase,
        view::Phase::Unknown
    );
    drop(service);
    d.fail_operation = None;
    let mut recovered = service::Service::<Apdu, Http>::default();
    recovered.restore(&mut d, op).unwrap();
    recovered.poll(&mut h, &mut d, 100).unwrap();
    let revision = recovered.snapshot().pending.unwrap().revision;
    recovered
        .act(
            &mut h,
            &mut d,
            request(
                2,
                view::Command::Recover {
                    operation: op,
                    revision,
                    route,
                },
            ),
            None,
            101,
        )
        .unwrap();
    for now in 102..200 {
        recovered.poll(&mut h, &mut d, now).unwrap();
        if recovered.snapshot().pending.unwrap().phase.terminal() {
            break;
        }
    }
    assert_eq!(
        recovered.snapshot().pending.unwrap().phase,
        view::Phase::Complete
    );
    assert_eq!(h.card.0.borrow().mutations, 1);
    assert_eq!(d.records.len(), 1);
    assert!(d.objects.is_empty());
}
