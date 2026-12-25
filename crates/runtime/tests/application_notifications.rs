#[path = "support/notification_app.rs"]
mod fixture;
use gen_app_contract::{
    AppError, AppId, AppInstanceId, Mode, Resource, Rule, Text,
    notifications::{Origin, Target, application::Command},
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{Runtime, notifications::Center};
use std::{cell::Cell, rc::Rc};
struct Disk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    io: Rc<Cell<usize>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.sectors.len() as u64
    }
    fn read_sector(&mut self, n: u64, b: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.io.set(self.io.get() + 1);
        *b = *self.sectors.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, b: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.io.set(self.io.get() + 1);
        *self
            .sectors
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *b;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.io.set(self.io.get() + 1);
        Ok(())
    }
}
fn publish(channel: u16, sequence: u64) -> Command {
    Command::Publish {
        channel,
        sequence,
        title: Text::literal("Private title"),
        body: Text::literal("Private body"),
    }
}
#[test]
fn channels_are_source_bound_quota_limited_durable_and_revocable_without_replaying_dismissed_events()
 {
    let mut c = Center::default();
    let a = AppId([11; 32]);
    let b = AppId([12; 32]);
    assert_eq!(
        c.application_command(a, &publish(1, 1), 1),
        Err(AppError::Denied)
    );
    for channel in 1..=4 {
        c.application_command(
            a,
            &Command::Subscribe {
                channel,
                enabled: true,
            },
            1,
        )
        .unwrap();
    }
    assert_eq!(
        c.application_command(
            a,
            &Command::Subscribe {
                channel: 5,
                enabled: true
            },
            1
        ),
        Err(AppError::Capacity)
    );
    assert!(c.application_command(a, &publish(1, 1), 2).unwrap());
    assert_eq!(
        c.application_command(b, &publish(1, 2), 2),
        Err(AppError::Denied)
    );
    let p = c.project(true, 3);
    let e = p.entries[0].as_ref().unwrap();
    assert_eq!(e.source, a);
    assert_eq!(e.origin(), Origin::Application);
    assert!(!e.pinned);
    assert_eq!(
        e.target,
        Target::Application {
            application: a,
            channel: 1
        }
    );
    c.dismiss(e.token, 3).unwrap();
    let mut c = Center::decode(&c.encode().unwrap()).unwrap();
    assert!(!c.application_command(a, &publish(1, 1), 3).unwrap());
    assert!(c.application_command(a, &publish(1, 2), 3).unwrap());
    assert!(
        c.project_filtered(true, 3, true, true, |_| false)
            .entries
            .iter()
            .all(Option::is_none)
    );
    let locked = c.project(false, 3);
    assert!(locked.entries[0].as_ref().unwrap().body.is_empty());
    c.application_command(
        a,
        &Command::Subscribe {
            channel: 1,
            enabled: false,
        },
        4,
    )
    .unwrap();
    assert!(c.project(true, 3).entries.iter().all(Option::is_none));
    assert_eq!(
        c.application_command(a, &publish(1, 3), 4),
        Err(AppError::Denied)
    );
    c.application_command(
        a,
        &Command::Subscribe {
            channel: 1,
            enabled: true,
        },
        4,
    )
    .unwrap();
    assert!(!c.application_command(a, &publish(1, 2), 4).unwrap());
    let v2 = c.encode().unwrap();
    for cut in 0..v2.len() {
        assert!(Center::decode(&v2[..cut]).is_err());
    }
    // Existing OGNC/1 records remain readable, without inventing subscriptions.
    let mut v1 = Center::default().encode().unwrap().to_vec();
    v1[4] = 1;
    v1.truncate(22); // OGNC/1 has neither channel count nor OGNC/3 preferences.
    assert!(Center::decode(&v1).is_ok());
}
#[test]
fn admission_is_memory_only_and_checks_permission_instance_rate_epoch_before_background_commit() {
    let io = Rc::new(Cell::new(0));
    let mut r = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        io: io.clone(),
    })
    .unwrap();
    let mut m = ApplicationManager::new();
    r.provision(&mut m, &mut b"notification test password".to_vec(), 0)
        .unwrap();
    let fixture = fixture::App::new();
    fixture.install(&mut r, &mut m, &fixture.bytes, 0);
    let app = fixture.id;
    let instance = m.launch(app, 1).unwrap();
    let before = io.get();
    assert_eq!(
        r.submit_notification(
            &mut m,
            instance,
            Command::Subscribe {
                channel: 1,
                enabled: true
            },
            1
        ),
        Err(AppError::Denied)
    );
    assert_eq!(io.get(), before);
    m.trusted_policy_mut()
        .set_rule(
            instance.subject,
            Resource::Notifications,
            Rule::new(Mode::Always, None),
            1,
        )
        .unwrap();
    let before = io.get();
    let ticket = r
        .submit_notification(
            &mut m,
            instance,
            Command::Subscribe {
                channel: 1,
                enabled: true,
            },
            1,
        )
        .unwrap();
    assert_eq!(
        r.notification_status(&m, instance, ticket, 1).unwrap(),
        gen_app_contract::notifications::management::Receipt::Queued
    );
    assert_eq!(io.get(), before);
    let mut c = Center::default();
    assert!(r.process_notification(&mut m, &mut c, 1).unwrap());
    let before_status = io.get();
    assert_eq!(
        r.submit_notification(&mut m, instance, Command::Status { ticket }, 1)
            .unwrap(),
        gen_app_contract::notifications::management::Receipt::Committed {
            generation: c.channel_generation(app, 1)
        }
        .encode()
    );
    assert_eq!(
        r.notification_status(&m, instance, ticket + 100, 1),
        Err(AppError::Denied)
    );
    assert_eq!(
        io.get(),
        before_status,
        "durable outcome lookup is memory-only"
    );
    let before = io.get();
    r.submit_notification(&mut m, instance, publish(1, 1), 2)
        .unwrap();
    assert_eq!(io.get(), before);
    m.trusted_policy_mut()
        .set_rule(
            instance.subject,
            Resource::Notifications,
            Rule::new(Mode::Deny, None),
            2,
        )
        .unwrap();
    assert_eq!(
        r.process_notification(&mut m, &mut c, 2),
        Err(AppError::StaleInstance)
    );
    assert!(c.project(true, 1).entries.iter().all(Option::is_none));
    m.trusted_policy_mut()
        .set_rule(
            instance.subject,
            Resource::Notifications,
            Rule::new(Mode::Always, None),
            3,
        )
        .unwrap();
    for sequence in 2..=7 {
        r.submit_notification(&mut m, instance, publish(1, sequence), 3)
            .unwrap();
    }
    assert_eq!(
        r.submit_notification(&mut m, instance, publish(1, 8), 3),
        Err(AppError::Busy)
    );
    let fake = AppInstanceId {
        generation: instance.generation + 1,
        ..instance
    };
    assert_eq!(
        r.submit_notification(&mut m, fake, publish(1, 9), 3),
        Err(AppError::StaleInstance)
    );
    r.lock(&mut m, 4).unwrap();
    assert!(!r.notification_requests_pending());
}

#[test]
fn immutable_bundled_apps_keep_local_notification_authority_without_an_installable_key() {
    let io = Rc::new(Cell::new(0));
    let mut runtime = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        io: io.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(
            &mut manager,
            &mut b"bundled notification fixture".to_vec(),
            0,
        )
        .unwrap();
    runtime
        .set_permission(
            &mut manager,
            AppId::Notes,
            Resource::Notifications,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    let instance = manager.launch(AppId::Notes, 1).unwrap();
    let mut center = Center::default();
    runtime
        .submit_notification(
            &mut manager,
            instance,
            Command::Register {
                channel: 1,
                label: Text::literal("Notes"),
            },
            1,
        )
        .unwrap();
    assert!(
        runtime
            .process_notification(&mut manager, &mut center, 1)
            .unwrap()
    );
    let before = io.get();
    assert!(runtime.notification_application_current(&center, AppId::Notes));
    assert_eq!(
        io.get(),
        before,
        "projection binding checks never read sectors"
    );
    runtime
        .submit_notification(&mut manager, instance, publish(1, 1), 1)
        .unwrap();
    assert!(
        runtime
            .process_notification(&mut manager, &mut center, 1)
            .unwrap()
    );
    let reopened = runtime.load_notifications().unwrap();
    assert!(runtime.notification_application_current(&reopened, AppId::Notes));
    assert_eq!(
        reopened.project(true, 2).entries[0]
            .as_ref()
            .unwrap()
            .source,
        AppId::Notes
    );
    assert_eq!(
        runtime.uninstall(&mut manager, AppId::Notes, 2),
        Err(AppError::Denied)
    );
}

#[test]
fn native_next_sequence_uses_durable_channel_state_without_resetting_or_granting() {
    let owner = AppId([0x71; 32]);
    let other = AppId([0x72; 32]);
    let mut center = Center::default();
    assert_eq!(
        center.next_application_sequence(owner, 1),
        Err(AppError::NotFound)
    );
    center
        .application_command(
            owner,
            &Command::Register {
                channel: 1,
                label: Text::literal("Project"),
            },
            1,
        )
        .unwrap();
    assert_eq!(center.next_application_sequence(owner, 1), Ok(1));
    center
        .application_command(owner, &publish(1, 37), 2)
        .unwrap();
    let restored = Center::decode(&center.encode().unwrap()).unwrap();
    assert_eq!(restored.next_application_sequence(owner, 1), Ok(38));
    assert_eq!(
        restored.next_application_sequence(other, 1),
        Err(AppError::NotFound)
    );
    assert_eq!(
        restored.next_application_sequence(owner, 0),
        Err(AppError::Invalid)
    );
}
