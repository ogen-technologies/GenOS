#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::{actions::*, *};
use gen_apps::{ApplicationManager, Lifecycle};
use gen_crypto::{Usage, Vault};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{Publisher, Runtime};
use std::sync::Arc;

struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn fixture() -> (Runtime<Disk>, ApplicationManager, AppId) {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"automation test password".to_vec(), 0)
        .unwrap();
    let actions = (1..=5)
        .map(|id| Declaration {
            id,
            key: Text::new(&format!("action_{id}")).unwrap(),
            title: Text::literal("Ajouter"),
            parameters: vec![Parameter {
                key: Text::literal("amount"),
                kind: ValueKind::Integer,
                required: true,
            }],
            permissions: if id == 2 {
                Permissions::NONE.with(Resource::Microphone)
            } else if id == 5 {
                Permissions::NONE.with(Resource::DataShare)
            } else {
                Permissions::NONE
            },
            account_required: id == 3,
            assistant_allowed: id != 4,
            result: (id == 5).then_some(ValueKind::Integer),
        })
        .collect();
    let manifest = AppManifest {
        target: None,
        bundle: Text::literal("org.example.actions"),
        name: Text::literal("Actions"),
        description: Text::EMPTY,
        version: 1,
        abi: 4,
        permissions: Permissions::NONE
            .with(Resource::Microphone)
            .with(Resource::DataShare),
        data_schema: 1,
        icon_color: 0x85cbb5,
        fields: [None; FIELD_CAPACITY],
        integration: Some(Arc::new(Integration {
            vectors: Vec::new(),
            actions,
            icons: None,
        })),
    };
    let mut signer = Vault::default();
    let key = signer.generate(Usage::MlDsa65Private).unwrap();
    let package = gen_package::sign(&manifest, &elf::valid(), &signer, key).unwrap();
    let review = runtime.review(&manager, &package).unwrap();
    runtime
        .approve_publisher(
            &manager,
            Publisher {
                fingerprint: review.publisher,
                label: Text::literal("Test"),
            },
        )
        .unwrap();
    let review = runtime.review(&manager, &package).unwrap();
    let id = runtime.install(&mut manager, &package, &review, 0).unwrap();
    (runtime, manager, id)
}
fn request(target: AppId, action: u16) -> Request {
    Request {
        target,
        invocation: Invocation::new(action, [Some(Value::Integer(7)), None, None]).unwrap(),
    }
}
fn sender(r: &mut Runtime<Disk>, m: &mut ApplicationManager) -> AppInstanceId {
    r.set_permission(
        m,
        AppId::Notes,
        Resource::DataShare,
        Rule::new(Mode::Always, None),
        0,
    )
    .unwrap();
    m.launch(AppId::Notes, 0).unwrap()
}
#[test]
fn headless_execution_preserves_foreground_has_a_ceiling_and_consumes_its_ticket() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    assert_eq!(
        r.action_descriptor(&m, caller, 0, 0)
            .unwrap()
            .unwrap()
            .target,
        id
    );
    let review = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(!review.remembered);
    assert!(!m.get(id).unwrap().running());
    let e = r
        .authorize_action(&mut m, review.id, false, false, 0)
        .unwrap();
    assert_eq!(m.policy().foreground(), Some(caller.subject));
    assert_eq!(m.get(id).unwrap().lifecycle, Lifecycle::Background);
    assert!(!m.get(id).unwrap().running());
    assert!(!e.permits(Resource::Microphone));
    r.validate_action_execution(&m, &e, 0).unwrap();
    assert!(
        r.authorize_action(&mut m, review.id, false, false, 0)
            .is_err()
    );
    let result = r.finish_action_execution(&mut m, e, Ok(None), 0);
    assert_eq!(result.result, Ok(None));
    assert_eq!(m.get(id).unwrap().lifecycle, Lifecycle::Stopped);
    assert_eq!(m.policy().foreground(), Some(caller.subject));
}
#[test]
fn consent_survives_encrypted_remount_but_not_revocation_or_package_change() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, true, false, 0).unwrap();
    r.finish_action_execution(&mut m, e, Ok(None), 0);
    r.lock(&mut m, 0).unwrap();
    let mut r = Runtime::mount(r.into_device()).unwrap();
    let mut m = ApplicationManager::new();
    r.unlock(&mut m, &mut b"automation test password".to_vec(), 0)
        .unwrap();
    let caller = m.launch(AppId::Notes, 0).unwrap();
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(v.remembered);
    let e = r.authorize_action(&mut m, v.id, false, true, 0).unwrap();
    r.finish_action_execution(&mut m, e, Ok(None), 0);
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    let g = GrantSummary {
        caller: AppId::Notes,
        target: id,
        action: 1,
    };
    r.revoke_action_grant(g).unwrap();
    assert!(r.authorize_action(&mut m, v.id, false, false, 0).is_err());
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(!v.remembered);
    let e = r.authorize_action(&mut m, v.id, true, false, 0).unwrap();
    r.finish_action_execution(&mut m, e, Ok(None), 0);
    let record = m.get(id).unwrap().clone();
    let mut manifest = record.manifest;
    manifest.version += 1;
    m.activate_verified(id, record.publisher, manifest, [8; 32], 0)
        .unwrap();
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(!v.remembered);
}
#[test]
fn refusal_cancellation_revocation_and_account_requirements_do_not_launch_the_target() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    let invalid = Request {
        target: id,
        invocation: Invocation::new(1, [Some(Value::Boolean(true)), None, None]).unwrap(),
    };
    assert!(r.propose_action(&m, caller, invalid, 0).is_err());
    assert_eq!(
        r.propose_action(&m, caller, request(id, 3), 0).unwrap_err(),
        AppError::AccountRequired
    );
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(r.cancel_owned_action(caller, v.id));
    assert!(r.authorize_action(&mut m, v.id, false, false, 0).is_err());
    r.set_permission(
        &mut m,
        id,
        Resource::Microphone,
        Rule::new(Mode::Foreground, None),
        0,
    )
    .unwrap();
    let v = r.propose_action(&m, caller, request(id, 2), 0).unwrap();
    assert!(matches!(
        r.authorize_action(&mut m, v.id, false, false, 0),
        Err(Failure::ForegroundRequired)
    ));
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    r.set_permission(&mut m, AppId::Notes, Resource::DataShare, Rule::DENY, 0)
        .unwrap();
    r.set_permission(
        &mut m,
        AppId::Notes,
        Resource::DataShare,
        Rule::new(Mode::Always, None),
        0,
    )
    .unwrap();
    assert!(matches!(
        r.authorize_action(&mut m, v.id, false, false, 0),
        Err(Failure::Stale)
    ));
    assert_eq!(m.get(id).unwrap().lifecycle, Lifecycle::Stopped);
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    r.lock(&mut m, 0).unwrap();
    assert!(r.validate_action_execution(&m, &e, 0).is_err());
    assert!(
        r.finish_action_execution(&mut m, e, Ok(None), 0)
            .result
            .is_err()
    );
}
#[test]
fn unrelated_catalogue_updates_do_not_cancel_review_and_unconfirmed_remembered_calls_fail() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    m.revoke_field_consents(AppId::Camera).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    r.finish_action_execution(&mut m, e, Ok(None), 0);
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    assert!(matches!(
        r.authorize_action(&mut m, v.id, false, true, 0),
        Err(Failure::Denied)
    ));
}
#[test]
fn typed_results_one_shot_transfers_deadlines_and_inactive_callers_are_checked() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    r.set_permission(
        &mut m,
        AppId::Notes,
        Resource::DataShare,
        Rule::new(Mode::Once, None),
        0,
    )
    .unwrap();
    r.set_permission(
        &mut m,
        id,
        Resource::DataShare,
        Rule::new(Mode::Once, None),
        0,
    )
    .unwrap();
    let v = r.propose_action(&m, caller, request(id, 5), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    r.validate_action_execution(&m, &e, 0).unwrap();
    assert_eq!(
        r.finish_action_execution(&mut m, e, Ok(Some(Value::Integer(7))), 0)
            .result,
        Ok(Some(Value::Integer(7)))
    );
    assert_eq!(
        r.propose_action(&m, caller, request(id, 5), 0).unwrap_err(),
        AppError::Denied
    );
    r.set_permission(
        &mut m,
        AppId::Notes,
        Resource::DataShare,
        Rule::new(Mode::Always, None),
        0,
    )
    .unwrap();
    r.set_permission(
        &mut m,
        id,
        Resource::DataShare,
        Rule::new(Mode::Always, None),
        0,
    )
    .unwrap();
    let v = r.propose_action(&m, caller, request(id, 5), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    assert_eq!(
        r.finish_action_execution(&mut m, e, Ok(Some(Value::Text(Text::literal("secret")))), 0)
            .result,
        Err(Failure::Invalid)
    );
    let v = r.propose_action(&m, caller, request(id, 5), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    assert_eq!(
        r.finish_action_execution(&mut m, e, Ok(Some(Value::Integer(9))), 5)
            .result,
        Err(Failure::Stale)
    );
    let v = r.propose_action(&m, caller, request(id, 5), 5).unwrap();
    m.leave_foreground(5).unwrap();
    assert_eq!(r.cancel_obsolete_action(&m).unwrap().1.request, v.id);
    assert!(r.pending_action().is_none());
    assert_eq!(m.get(id).unwrap().lifecycle, Lifecycle::Stopped);
}

#[test]
fn revoking_result_access_cancels_the_inflight_return_and_scrubs_a_stale_proposal() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    r.set_permission(
        &mut m,
        id,
        Resource::DataShare,
        Rule::new(Mode::Always, None),
        0,
    )
    .unwrap();
    let v = r.propose_action(&m, caller, request(id, 5), 0).unwrap();
    let e = r.authorize_action(&mut m, v.id, false, false, 0).unwrap();
    r.set_permission(&mut m, id, Resource::DataShare, Rule::DENY, 0)
        .unwrap();
    assert_eq!(
        r.finish_action_execution(&mut m, e, Ok(Some(Value::Integer(9))), 0)
            .result,
        Err(Failure::Stale)
    );
    let v = r.propose_action(&m, caller, request(id, 1), 0).unwrap();
    r.set_permission(&mut m, AppId::Notes, Resource::DataShare, Rule::DENY, 0)
        .unwrap();
    assert_eq!(r.cancel_obsolete_action(&m).unwrap().1.request, v.id);
    assert!(r.pending_action().is_none());
}

#[test]
fn assistant_proposals_obey_the_target_opt_in_and_cannot_remember_authority() {
    let (mut r, mut m, id) = fixture();
    let caller = sender(&mut r, &mut m);
    assert_eq!(
        r.propose_assistant_action(&m, caller, request(id, 4), 0)
            .unwrap_err(),
        AppError::Denied
    );
    let review = r
        .propose_assistant_action(&m, caller, request(id, 1), 0)
        .unwrap();
    assert!(!review.remembered);
    assert!(matches!(
        r.authorize_action(&mut m, review.id, true, false, 0),
        Err(Failure::Denied)
    ));
    let review = r
        .propose_assistant_action(&m, caller, request(id, 1), 0)
        .unwrap();
    let execution = r
        .authorize_action(&mut m, review.id, false, false, 0)
        .unwrap();
    assert_eq!(
        r.finish_action_execution(&mut m, execution, Ok(None), 0)
            .result,
        Ok(None)
    );
    let review = r
        .propose_assistant_action(&m, caller, request(id, 1), 0)
        .unwrap();
    r.lock(&mut m, 1).unwrap();
    assert!(
        r.authorize_action(&mut m, review.id, false, false, 1)
            .is_err()
    );
}

#[path = "actions/scoped.rs"]
mod scoped;
