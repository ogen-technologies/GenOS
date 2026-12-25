use gen_app_contract::{scene::*, *};
use gen_builtin_apps::{Kind, Services, handle};
#[derive(Default)]
struct Store {
    bytes: Option<Vec<u8>>,
    writes: usize,
    fail: bool,
    requested: Vec<Resource>,
    submitted: usize,
    submit_result: Option<Result<(), AppError>>,
    pending_result: Option<Result<bool, AppError>>,
    issued: u8,
    cancelled: usize,
    intents: Vec<(telephony_request::IntentId, telephony_request::IntentStatus)>,
}
impl Services for Store {
    fn context(&self) -> system::SystemContext {
        system::SystemContext {
            account: true,
            ..Default::default()
        }
    }
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        let bytes = self.bytes.as_ref().ok_or(AppError::NotFound)?;
        out[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        if self.fail {
            return Err(AppError::Storage);
        }
        self.bytes = Some(bytes.to_vec());
        self.writes += 1;
        Ok(())
    }
    fn telephony_intent(&mut self) -> Result<telephony_request::IntentId, AppError> {
        self.issued += 1;
        telephony_request::IntentId::from_bytes([self.issued; 16])
    }
    fn telephony_submit_intent(
        &mut self,
        intent: telephony_request::IntentId,
        request: &telephony_request::Request,
    ) -> Result<u64, AppError> {
        let kind = if matches!(request, telephony_request::Request::Dial { .. }) {
            3
        } else {
            5
        };
        let record = local_data::Record::decode(kind, self.bytes.as_deref().unwrap()).unwrap();
        assert_eq!(
            record.intent,
            Some(intent),
            "intent durable before service submission"
        );
        if self.intents.iter().any(|(id, _)| *id == intent) {
            return Ok(1);
        }
        self.submitted += 1;
        self.requested.push(if kind == 3 {
            Resource::Calls
        } else {
            Resource::MessagesSend
        });
        let result = self.submit_result.unwrap_or(Err(AppError::Denied));
        if result.is_ok() {
            self.intents.push((
                intent,
                telephony_request::IntentStatus {
                    phase: telephony_request::IntentPhase::Queued,
                    journal: None,
                },
            ));
        }
        result.map(|()| 1)
    }
    fn telephony_intent_status(
        &mut self,
        intent: telephony_request::IntentId,
    ) -> Result<Option<telephony_request::IntentStatus>, AppError> {
        if let Some(Err(error)) = self.pending_result {
            return Err(error);
        }
        Ok(self
            .intents
            .iter()
            .find(|(id, _)| *id == intent)
            .map(|(_, status)| *status))
    }
    fn telephony_cancel_intent(&mut self, _: telephony_request::IntentId) -> Result<(), AppError> {
        self.cancelled += 1;
        Ok(())
    }
    fn resource(&mut self, r: Resource) -> Result<(), AppError> {
        self.requested.push(r);
        Err(AppError::Denied)
    }
}
fn text(id: u16, s: &str) -> AppEvent {
    AppEvent::TextChanged(id, Text::new(s).unwrap())
}

#[test]
fn native_back_unwinds_contacts_without_deleting_or_discarding_the_draft() {
    let mut store = Store::default();
    assert!(
        !handle(Kind::Contacts, AppEvent::Start, &mut store)
            .chrome
            .can_go_back
    );
    assert!(
        handle(Kind::Contacts, AppEvent::Activate(31), &mut store)
            .chrome
            .can_go_back
    );
    handle(Kind::Contacts, text(1, "Alice"), &mut store);
    handle(Kind::Contacts, text(2, "0123456789"), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(40), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(32), &mut store);
    let editor = handle(Kind::Contacts, AppEvent::Back, &mut store);
    assert!(editor.chrome.can_go_back);
    assert!(contains(&editor, "Alice"));
    let list = handle(Kind::Contacts, AppEvent::Back, &mut store);
    assert!(!list.chrome.can_go_back);
    assert!(contains(&list, "Alice"));
    assert!(
        !handle(Kind::Contacts, AppEvent::Back, &mut store)
            .chrome
            .can_go_back
    );
}
fn contains(scene: &AppScene, s: &str) -> bool {
    scene.nodes.iter().flatten().any(|n| n.text.as_str() == s)
}
#[test]
fn dialer_restores_after_eviction_and_never_claims_a_call_was_connected() {
    let mut store = Store::default();
    for id in [10, 11, 12] {
        handle(Kind::Phone, AppEvent::Activate(id), &mut store);
    }
    let restored = handle(Kind::Phone, AppEvent::Resume, &mut store);
    assert!(contains(&restored, "123"));
    let call = handle(Kind::Phone, AppEvent::Activate(23), &mut store);
    assert!(contains(&call, "Accès refusé dans Confidentialité"));
    assert_eq!(store.requested, [Resource::Calls]);
    assert_eq!(store.writes, 4, "three edits plus durable action identity");
    let invalid = handle(Kind::Phone, text(1, "é"), &mut store);
    assert!(contains(&invalid, "Numéro invalide"));
    assert_eq!(store.writes, 4, "three edits plus durable action identity");
}
#[test]
fn contacts_create_reopen_edit_delete_and_drafts_survive_restarts() {
    let mut store = Store::default();
    handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    handle(Kind::Contacts, text(1, "Alice"), &mut store);
    handle(Kind::Contacts, text(2, "0123456789"), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Start, &mut store),
        "Alice"
    ));
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Activate(40), &mut store),
        "0123456789"
    ));
    handle(Kind::Contacts, text(1, "Alicia"), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Resume, &mut store),
        "Alicia"
    ));
    handle(Kind::Contacts, AppEvent::Activate(40), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Activate(32), &mut store),
        "Supprimer ce contact ?"
    ));
    handle(Kind::Contacts, AppEvent::Activate(34), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Resume, &mut store),
        "Alicia"
    ));
    handle(Kind::Contacts, AppEvent::Activate(32), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Activate(35), &mut store),
        "Aucun contact"
    ));
    for kind in [Kind::Notes, Kind::Messages] {
        let mut store = Store::default();
        let id = if kind == Kind::Notes { 1 } else { 2 };
        handle(kind, text(id, "Brouillon privé"), &mut store);
        assert!(contains(
            &handle(kind, AppEvent::Resume, &mut store),
            "Brouillon privé"
        ));
    }
}
#[test]
fn malformed_or_wrong_owner_records_are_not_overwritten_and_failed_writes_are_visible() {
    let mut store = Store {
        bytes: Some(b"corrupt".to_vec()),
        ..Store::default()
    };
    assert!(contains(
        &handle(Kind::Notes, text(1, "replacement"), &mut store),
        "Données privées inaccessibles"
    ));
    assert_eq!(store.writes, 0);
    store = Store::default();
    handle(Kind::Notes, text(1, "private"), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Start, &mut store),
        "Données privées inaccessibles"
    ));
    assert_eq!(store.writes, 1);
    store.fail = true;
    assert!(contains(
        &handle(Kind::Notes, text(1, "changed"), &mut store),
        "Enregistrement impossible"
    ));
    assert!(contains(
        &handle(Kind::Notes, AppEvent::Resume, &mut store),
        "private"
    ));
}
#[test]
fn all_builtin_scenes_and_full_contact_book_respect_the_untrusted_scene_contract() {
    for entry in 0..6 {
        let kind = Kind::from_entry(entry).unwrap();
        let mut store = Store::default();
        let scene = handle(kind, AppEvent::Start, &mut store);
        scene.validate().unwrap();
        assert!(!contains(&scene, "Interface indisponible"));
        let mut wire = [0; SCENE_BYTES];
        let n = scene.encode(&mut wire).unwrap();
        assert_eq!(AppScene::decode(&wire[..n]), Ok(scene));
        assert!(
            store.requested.is_empty(),
            "opening an app must not acquire a sensor"
        );
        assert_eq!(kind.id().subject().unwrap().index(), entry as usize);
    }
    let mut store = Store::default();
    for i in 0..8 {
        handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
        handle(Kind::Contacts, text(1, "A contact"), &mut store);
        handle(Kind::Contacts, text(2, "0123"), &mut store);
        let scene = handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
        scene.validate().unwrap();
        assert_eq!(
            scene
                .nodes
                .iter()
                .flatten()
                .filter(|n| n.kind == NodeKind::Row)
                .count(),
            i + 1
        );
    }
    handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    handle(Kind::Contacts, text(1, "Overflow"), &mut store);
    handle(Kind::Contacts, text(2, "0123"), &mut store);
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Activate(30), &mut store),
        "Carnet plein (8 contacts)"
    ));
}

#[test]
fn alphabetic_order_keeps_stable_contacts_and_stale_deletions_cannot_remove_them() {
    let mut store = Store::default();
    for name in ["Zoe", "alice", "Bob"] {
        handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
        handle(Kind::Contacts, text(1, name), &mut store);
        handle(Kind::Contacts, text(2, "061234"), &mut store);
        handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    }
    let list = handle(Kind::Contacts, AppEvent::Resume, &mut store);
    let rows: Vec<_> = list
        .nodes
        .iter()
        .flatten()
        .filter(|n| n.kind == NodeKind::Row)
        .map(|n| (n.id, n.text.as_str()))
        .collect();
    assert_eq!(rows, [(41, "alice"), (42, "Bob"), (40, "Zoe")]);
    let writes = store.writes;
    handle(Kind::Contacts, AppEvent::Activate(35), &mut store);
    handle(Kind::Contacts, text(1, "stale field"), &mut store);
    assert_eq!(store.writes, writes);
    let editor = handle(Kind::Contacts, AppEvent::Activate(41), &mut store);
    assert!(contains(&editor, "alice"));
    let before = store.writes;
    handle(Kind::Contacts, AppEvent::Activate(35), &mut store);
    assert_eq!(
        store.writes, before,
        "deletion requires its confirmation screen"
    );
}

#[test]
fn legacy_private_records_preserve_saved_contacts_and_unsaved_drafts() {
    for saved in [false, true] {
        let mut store = Store::default();
        handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
        handle(Kind::Contacts, text(1, "Alice"), &mut store);
        handle(Kind::Contacts, text(2, "061234"), &mut store);
        if saved {
            handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
        }
        let old = store.bytes.as_mut().unwrap();
        old.truncate(old.len() - 73); // OGBA/1 had no stable-id/favorite extension.
        old[4] = 1;
        old.remove(7); // OGBA/1 had no screen mode byte.
        let writes = store.writes;
        let scene = handle(Kind::Contacts, AppEvent::Resume, &mut store);
        assert!(contains(&scene, "Alice"));
        assert!(contains(
            &scene,
            if saved {
                "Votre carnet"
            } else {
                "Nouveau contact"
            }
        ));
        assert_eq!(
            store.writes, writes,
            "reading legacy data does not rewrite it"
        );
        if !saved {
            handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
            assert_eq!(&store.bytes.as_ref().unwrap()[..5], b"OGBA\x03");
            assert!(contains(
                &handle(Kind::Contacts, AppEvent::Resume, &mut store),
                "Votre carnet"
            ));
        }
    }
}

#[test]
fn sensor_choice_is_persistent_and_each_action_requests_only_its_resource() {
    let mut camera = Store::default();
    handle(Kind::Camera, AppEvent::Activate(31), &mut camera);
    assert!(camera.requested.is_empty());
    assert!(contains(
        &handle(Kind::Camera, AppEvent::Resume, &mut camera),
        "CAMÉRA AVANT"
    ));
    handle(Kind::Camera, AppEvent::Activate(30), &mut camera);
    assert_eq!(camera.requested, [Resource::CameraFront]);
    handle(Kind::Camera, AppEvent::Activate(31), &mut camera);
    handle(Kind::Camera, AppEvent::Activate(30), &mut camera);
    assert_eq!(
        camera.requested,
        [Resource::CameraFront, Resource::CameraRear]
    );
    let mut atlas = Store::default();
    for id in [30, 31] {
        assert!(contains(
            &handle(Kind::Atlas, AppEvent::Activate(id), &mut atlas),
            "Accès refusé dans Confidentialité"
        ));
    }
    assert_eq!(
        atlas.requested,
        [Resource::LocationApproximate, Resource::LocationPrecise]
    );
    assert_eq!(atlas.writes, 0);
}

#[test]
fn empty_calls_and_messages_do_not_acquire_cellular_and_failed_send_keeps_draft() {
    let mut phone = Store::default();
    handle(Kind::Phone, AppEvent::Activate(24), &mut phone);
    handle(Kind::Phone, AppEvent::Activate(23), &mut phone);
    assert!(phone.requested.is_empty());
    let mut messages = Store::default();
    handle(Kind::Messages, AppEvent::Activate(30), &mut messages);
    handle(Kind::Messages, text(1, "061234"), &mut messages);
    handle(Kind::Messages, AppEvent::Activate(30), &mut messages);
    assert!(messages.requested.is_empty());
    handle(Kind::Messages, text(2, "Bonjour"), &mut messages);
    let before = local_data::Record::decode(5, messages.bytes.as_deref().unwrap())
        .unwrap()
        .draft;
    assert!(contains(
        &handle(Kind::Messages, AppEvent::Activate(30), &mut messages),
        "Accès refusé dans Confidentialité"
    ));
    assert_eq!(messages.requested, [Resource::MessagesSend]);
    assert_eq!(
        before,
        local_data::Record::decode(5, messages.bytes.as_deref().unwrap())
            .unwrap()
            .draft
    );
}

struct GuestEnglish(Store);
impl Services for GuestEnglish {
    fn context(&self) -> system::SystemContext {
        system::SystemContext {
            language: system::Language::English,
            ..Default::default()
        }
    }
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        self.0.read(out)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.0.write(bytes)
    }

    fn resource(&mut self, r: Resource) -> Result<(), AppError> {
        self.0.resource(r)
    }
}
#[test]
fn temporary_profile_cannot_save_contacts_and_translation_never_rewrites_user_content() {
    let mut store = GuestEnglish(Store::default());
    handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    handle(Kind::Contacts, text(1, "Alice"), &mut store);
    handle(Kind::Contacts, text(2, "0123456789"), &mut store);
    let before = store.0.writes;
    let scene = handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    assert_eq!(
        store.0.writes, before,
        "saving a contact is denied before storage"
    );
    assert!(
        !scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.id == system::ACCOUNT_ACTION)
    );
    assert!(contains(
        &scene,
        "Private storage unavailable · temporary profile"
    ));
    let mut store = GuestEnglish(Store::default());
    let scene = handle(Kind::Notes, text(1, "Enregistrer"), &mut store);
    assert!(
        contains(&scene, "Enregistrer"),
        "user text must not be translated"
    );
    assert!(contains(&scene, "Temporary data · no account"));
}

#[test]
fn contacts_resume_an_unsaved_draft_after_back_without_overwriting_it() {
    let mut store = Store::default();
    handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    handle(Kind::Contacts, text(1, "Saved"), &mut store);
    handle(Kind::Contacts, text(2, "0123"), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(30), &mut store);
    handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    handle(Kind::Contacts, text(1, "Draft"), &mut store);
    handle(Kind::Contacts, text(2, "+456"), &mut store);
    let list = handle(Kind::Contacts, AppEvent::Back, &mut store);
    assert!(contains(&list, "Reprendre le brouillon"));
    let rejected = handle(Kind::Contacts, AppEvent::Activate(40), &mut store);
    assert!(!rejected.chrome.can_go_back);
    assert!(contains(
        &rejected,
        "Reprenez le brouillon avant de changer de contact"
    ));
    let editor = handle(Kind::Contacts, AppEvent::Activate(31), &mut store);
    assert!(contains(&editor, "Draft"));
    assert!(contains(&editor, "+456"));
    let resumed = handle(Kind::Contacts, AppEvent::Resume, &mut store);
    assert!(contains(&resumed, "Draft"));
    assert!(store.requested.is_empty());
}

#[test]
fn telephony_queue_acknowledgement_and_ambiguous_failure_preserve_drafts() {
    for kind in [Kind::Phone, Kind::Messages] {
        for result in [Ok(()), Err(AppError::Unsupported), Err(AppError::Busy)] {
            let mut store = Store {
                submit_result: Some(result),
                ..Store::default()
            };
            handle(kind, text(1, "0612345678"), &mut store);
            if kind == Kind::Messages {
                handle(kind, text(2, "Brouillon privé"), &mut store);
            }
            let before = local_data::Record::decode(kind as u8, store.bytes.as_deref().unwrap())
                .unwrap()
                .draft;
            let scene = handle(
                kind,
                AppEvent::Activate(if kind == Kind::Phone { 23 } else { 30 }),
                &mut store,
            );
            assert_eq!(store.submitted, 1);
            assert_eq!(
                local_data::Record::decode(kind as u8, store.bytes.as_deref().unwrap())
                    .unwrap()
                    .draft,
                before,
                "submission cannot erase the durable draft"
            );
            assert!(contains(
                &scene,
                if result.is_ok() {
                    "Demande transmise au service"
                } else if result == Err(AppError::Busy) {
                    "Vérification de la demande · brouillon conservé"
                } else {
                    "État indisponible · aucune nouvelle transmission"
                }
            ));
            let resumed = handle(kind, AppEvent::Resume, &mut store);
            assert!(contains(&resumed, "0612345678"));
            if kind == Kind::Messages {
                assert!(contains(&resumed, "Brouillon privé"));
            }
        }
    }
}

struct LocalStore(Store);
impl Services for LocalStore {
    fn context(&self) -> system::SystemContext {
        system::SystemContext {
            persistent_data: true,
            account: false,
            ..Default::default()
        }
    }
    fn read(&mut self, out: &mut [u8]) -> Result<usize, AppError> {
        self.0.read(out)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.0.write(bytes)
    }

    fn resource(&mut self, r: Resource) -> Result<(), AppError> {
        self.0.resource(r)
    }
}
#[test]
fn local_private_storage_can_save_contacts_without_a_cloud_account() {
    let mut local = LocalStore(Store::default());
    handle(Kind::Contacts, AppEvent::Activate(31), &mut local);
    handle(Kind::Contacts, text(1, "Local contact"), &mut local);
    handle(Kind::Contacts, text(2, "0612345678"), &mut local);
    let scene = handle(Kind::Contacts, AppEvent::Activate(30), &mut local);
    assert!(contains(&scene, "Contact enregistré"));
    assert!(contains(
        &handle(Kind::Contacts, AppEvent::Resume, &mut local),
        "Local contact"
    ));
    assert!(!local.context().account);
}

#[test]
fn sms_durable_intent_survives_resume_and_explicit_action_allows_identical_content() {
    let mut store = Store {
        submit_result: Some(Ok(())),
        ..Store::default()
    };
    handle(Kind::Messages, text(1, "0612345678"), &mut store);
    handle(Kind::Messages, text(2, "Même brouillon"), &mut store);
    let can_send = |scene: &AppScene| {
        scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.id == 30 && n.kind == NodeKind::Action)
    };
    assert!(can_send(&handle(
        Kind::Messages,
        AppEvent::Resume,
        &mut store
    )));
    let scene = handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.submitted, 1);
    assert!(!can_send(&scene));
    assert!(contains(&scene, "Demande transmise au service"));
    let persisted = store.bytes.clone();
    assert!(!can_send(&handle(
        Kind::Messages,
        AppEvent::Resume,
        &mut store
    )));
    assert!(contains(
        &handle(Kind::Messages, AppEvent::Activate(30), &mut store),
        "Demande enregistrée · en attente"
    ));
    assert_eq!(store.submitted, 1);
    assert_eq!(store.bytes, persisted);
    assert!(can_send(&handle(
        Kind::Messages,
        text(2, "Nouveau contenu"),
        &mut store
    )));
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.submitted, 2);
    store.intents.last_mut().unwrap().1.phase = telephony_request::IntentPhase::Delivered;
    // Delivery does not re-enable a duplicate gesture. A fresh explicit action does.
    assert!(!can_send(&handle(
        Kind::Messages,
        AppEvent::Resume,
        &mut store
    )));
    handle(Kind::Messages, AppEvent::Activate(31), &mut store);
    assert!(can_send(&handle(
        Kind::Messages,
        AppEvent::Resume,
        &mut store
    )));
}
#[test]
fn sms_unknown_or_unavailable_intent_state_never_requeues() {
    for error in [
        AppError::Busy,
        AppError::Denied,
        AppError::Storage,
        AppError::Unsupported,
    ] {
        let mut store = Store {
            submit_result: Some(Ok(())),
            ..Store::default()
        };
        handle(Kind::Messages, text(1, "0612345678"), &mut store);
        handle(Kind::Messages, text(2, "Conserver"), &mut store);
        handle(Kind::Messages, AppEvent::Activate(30), &mut store);
        store.pending_result = Some(Err(error));
        let persisted = store.bytes.clone();
        let scene = handle(Kind::Messages, AppEvent::Activate(30), &mut store);
        assert_eq!(store.submitted, 1);
        assert_eq!(store.bytes, persisted);
        assert!(
            !scene
                .nodes
                .iter()
                .flatten()
                .any(|n| n.id == 30 && n.kind == NodeKind::Action)
        );
        assert!(contains(&scene, "Conserver"));
    }
}
#[test]
fn failed_intent_persistence_never_crosses_submission_boundary() {
    let mut store = Store {
        submit_result: Some(Ok(())),
        ..Store::default()
    };
    handle(Kind::Messages, text(1, "0612345678"), &mut store);
    handle(Kind::Messages, text(2, "Conserver"), &mut store);
    store.fail = true;
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.submitted, 0);
}

#[test]
fn expired_intent_requires_explicit_new_action_and_unknown_never_reissues() {
    let mut store = Store {
        submit_result: Some(Ok(())),
        ..Store::default()
    };
    handle(Kind::Messages, text(1, "0612345678"), &mut store);
    handle(Kind::Messages, text(2, "Conserver"), &mut store);
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    store.intents[0].1.phase = telephony_request::IntentPhase::Unknown;
    let previous = store.bytes.clone();
    handle(Kind::Messages, AppEvent::Activate(31), &mut store);
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.bytes, previous);
    assert_eq!(store.submitted, 1);
    assert_eq!(store.issued, 1);
    store.pending_result = Some(Err(AppError::StaleInstance));
    let scene = handle(Kind::Messages, AppEvent::Resume, &mut store);
    assert!(contains(
        &scene,
        "Réservation expirée · préparez une nouvelle demande"
    ));
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.submitted, 1);
    assert_eq!(store.issued, 1);
    handle(Kind::Messages, AppEvent::Activate(31), &mut store);
    assert_eq!(store.cancelled, 1);
    assert!(
        local_data::Record::decode(5, store.bytes.as_deref().unwrap())
            .unwrap()
            .intent
            .is_none()
    );
    store.pending_result = None;
    handle(Kind::Messages, AppEvent::Activate(30), &mut store);
    assert_eq!(store.submitted, 2);
    assert_eq!(store.issued, 2);
}
