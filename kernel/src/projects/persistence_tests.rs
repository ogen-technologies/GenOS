//! Real signed project data, on the existing sentinelled disposable vault.
use super::*;
use core::fmt::Write;
use gen_studio::{Id, Memory, Project, Value, ValueType};
use gen_system::account::DataScope;

fn passed(name: &str) {
    let _ = writeln!(crate::console::Console, "PROJECT_PERSISTENCE {name}: PASS");
}
fn open(
    owners: &mut Projects,
    runtime: &mut Runtime,
    shell: &mut gen_shell::Shell,
    app: AppId,
    request: u64,
) {
    let instance = shell
        .trusted_applications_mut()
        .launch(app, timer::seconds())
        .unwrap();
    owners
        .launch(shell, runtime, instance, AppEvent::Start, request)
        .unwrap();
    owners
        .launch(
            shell,
            runtime,
            instance,
            AppEvent::ViewportChanged(ViewportMetrics {
                revision: 1,
                ..ViewportMetrics::legacy()
            }),
            request,
        )
        .unwrap();
}

pub(crate) fn run(runtime: &mut Runtime, shell: &mut gen_shell::Shell) {
    assert!(runtime.unlocked() && !shell.policy().locked());
    let previous = shell
        .applications()
        .records()
        .find(|record| record.subject == shell.policy().foreground())
        .map(|record| record.id);
    let mut project = Project::new(
        [0xce; 32],
        "org.ogen.test.close-persistence",
        "Close persistence fixture",
    )
    .unwrap();
    project.serial = 4;
    project.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Accepted value"),
        kind: ValueType::Integer,
        initial: Value::Integer(0),
        persistent: true,
    });
    runtime.save_project(&project, None).unwrap();
    let bytes = zeroize::Zeroizing::new(
        runtime
            .build_project(
                project.id,
                project.revision,
                include_bytes!(env!("GEN_OS_PROJECT_ELF")),
            )
            .unwrap(),
    );
    let review = runtime.review(shell.applications(), &bytes).unwrap();
    if !review.trusted {
        runtime
            .approve_publisher(
                shell.trusted_applications_mut(),
                gen_runtime::Publisher {
                    fingerprint: review.publisher,
                    label: Text::literal("Disposable test author"),
                },
            )
            .unwrap();
    }
    let review = runtime.review(shell.applications(), &bytes).unwrap();
    let app = runtime
        .install(
            shell.trusted_applications_mut(),
            &bytes,
            &review,
            timer::seconds(),
        )
        .unwrap();
    let mut owners = Projects::new();
    open(&mut owners, runtime, shell, app, 1);
    assert!(
        owners.sessions[0]
            .session
            .set(Id(4), Value::Integer(17), timer::milliseconds())
            .unwrap()
    );
    // There has been no poll: an event, not a pre-marked dirty flag, owns this edit.
    assert!(!owners.sessions[0].data_dirty);
    owners.flush(runtime, shell, Some(AppId::Notes)).unwrap();
    assert!(
        runtime
            .read_project_values(shell.applications(), app, &project)
            .unwrap()
            .is_empty()
    );
    owners.flush(runtime, shell, Some(app)).unwrap();
    assert!(!owners.sessions[0].data_dirty && owners.sessions[0].save_at.is_none());
    owners.close(app);
    shell
        .trusted_applications_mut()
        .close(app, timer::seconds())
        .unwrap();
    assert_eq!(
        runtime
            .read_project_values(shell.applications(), app, &project)
            .unwrap(),
        [(Id(4), Value::Integer(17))]
    );
    open(&mut owners, runtime, shell, app, 2);
    assert_eq!(
        owners.sessions[0].session.value(Id(4)).unwrap().value,
        Value::Integer(17)
    );
    passed("accepted-before-debounce-close-reopen");

    owners.sessions[0]
        .session
        .set(Id(4), Value::Integer(31), timer::milliseconds())
        .unwrap();
    let scope = owners.sessions[0].data_scope;
    owners.sessions[0].data_scope = DataScope::Temporary;
    assert_eq!(
        owners.flush(runtime, shell, Some(app)),
        Err(AppError::Denied)
    );
    owners.sessions[0].data_scope = scope;
    let epoch = owners.sessions[0].scope.epoch;
    owners.sessions[0].scope.epoch = epoch.checked_add(1).unwrap();
    assert_eq!(
        owners.flush(runtime, shell, Some(app)),
        Err(AppError::StaleInstance)
    );
    assert!(owners.sessions[0].data_dirty);
    owners.sessions[0].scope.epoch = epoch;
    assert_eq!(
        runtime
            .read_project_values(shell.applications(), app, &project)
            .unwrap(),
        [(Id(4), Value::Integer(17))]
    );
    owners
        .flush_retiring(runtime, shell, Retirement::Lock)
        .unwrap();
    owners.close_all();
    shell
        .trusted_applications_mut()
        .close(app, timer::seconds())
        .unwrap();
    assert_eq!(
        runtime
            .read_project_values(shell.applications(), app, &project)
            .unwrap(),
        [(Id(4), Value::Integer(31))]
    );
    passed("scope-epoch-refusal-preserves-last-durable");

    runtime
        .uninstall_project(
            shell.trusted_applications_mut(),
            app,
            true,
            timer::seconds(),
        )
        .unwrap();
    runtime
        .delete_project(project.id, project.revision)
        .unwrap();
    if let Some(previous) = previous {
        shell
            .trusted_applications_mut()
            .resume(previous, timer::seconds())
            .unwrap();
    }
    passed("owned-fixture-cleanup");
}
