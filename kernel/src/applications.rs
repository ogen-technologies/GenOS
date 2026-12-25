//! Trusted composition of storage, policy, UI and the native process boundary.
use crate::{
    console::Console,
    interface::SystemRequest,
    platform,
    service::Presentation,
    task::{Outcome, Tasks},
    timer,
};
use core::fmt::Write;
use gen_app_contract::{
    scene::{AppEvent, AppScene},
    *,
};
use gen_shell::Shell;
type Runtime = gen_runtime::Runtime<platform::Block>;

pub fn launch(
    tasks: &mut Tasks,
    projects: &mut crate::projects::Projects,
    shell: &mut Shell,
    mut runtime: Option<&mut Runtime>,
    ui: &mut impl Presentation,
    subject: Subject,
    event: Option<AppEvent>,
) {
    // The supervised hot path only borrows/copies public admission metadata.
    // Cloning an integration manifest here would allocate on every PointerMove.
    let Some((id, builtin, publisher, generation, project)) =
        shell.applications().by_subject(subject).map(|record| {
            (
                record.id,
                record.builtin,
                record.publisher,
                record.instance_generation,
                crate::projects::Projects::handles(record),
            )
        })
    else {
        return;
    };
    if shell.policy().locked() {
        ui.application_failed(id);
        ui.unlock_prompt();
        return;
    }
    if !builtin && runtime.is_none() {
        application_unavailable(ui, id, "Stockage chiffré indisponible.");
        return;
    }
    if runtime
        .as_ref()
        .is_some_and(|r| !r.unlocked() || (!builtin && !r.publisher_trusted(publisher)))
    {
        application_unavailable(ui, id, "Éditeur non autorisé.");
        return;
    }
    let instance = if event.is_some() {
        AppInstanceId {
            subject,
            generation,
        }
    } else {
        match shell
            .trusted_applications_mut()
            .launch(id, timer::seconds())
        {
            Ok(i) => i,
            Err(_) => {
                application_unavailable(ui, id, "Ouverture refusée.");
                return;
            }
        }
    };
    if shell.applications().validate_instance(instance).is_err() {
        return;
    }
    if project {
        let result = runtime
            .as_deref_mut()
            .ok_or(AppError::Unsupported)
            .and_then(|runtime| {
                projects.launch(
                    shell,
                    runtime,
                    instance,
                    event.unwrap_or(AppEvent::Start),
                    ui.request_id(),
                )
            });
        match result {
            Ok(publication) => {
                if projects.closed(id) {
                    projects.close(id);
                    let _ = shell.trusted_applications_mut().close(id, timer::seconds());
                    ui.application_failed(id);
                } else {
                    ui.show_application_shared(
                        publication.application,
                        publication.scene,
                        publication.assets,
                    );
                }
            }
            Err(AppError::Busy) => {}
            Err(error) => {
                projects.close(id);
                let _ = shell
                    .trusted_applications_mut()
                    .stop(instance, true, timer::seconds());
                let _ = writeln!(Console, "PROJECT_APP rejected: {error:?}");
                application_unavailable(ui, id, "Ouverture du projet impossible.");
            }
        }
        return;
    }
    // Legacy ELF loaders keep their owned metadata and existing error path.
    let Some(record) = shell.applications().by_subject(subject).cloned() else {
        return;
    };
    // Decrypt the bounded journal cache in the service context, before EL0.
    // Queries and submissions from SVC then remain memory-only. A temporary
    // profile or unavailable journal closes sending, not unrelated app usage.
    if (record.manifest.permissions.contains(Resource::Calls)
        || record.manifest.permissions.contains(Resource::MessagesSend))
        && let Some(runtime) = runtime.as_deref_mut()
    {
        let _ = runtime.prepare_telephony_intents(record.id);
    }
    let (result, source) = if record.builtin {
        (
            tasks.run_builtin(shell, runtime, instance, event.unwrap_or(AppEvent::Start)),
            "builtin",
        )
    } else {
        let runtime = runtime.expect("persistent runtime checked");
        match tasks.run_native(shell, runtime, instance, event.unwrap_or(AppEvent::Start)) {
            Ok((result, source)) => (
                result,
                match source {
                    crate::task::ImageSource::Verified => "verified",
                    crate::task::ImageSource::Resident => "resident",
                },
            ),
            Err(error) => {
                tasks.evict(subject);
                let _ = shell
                    .trusted_applications_mut()
                    .stop(instance, true, timer::seconds());
                let _ = writeln!(Console, "APPLICATION REJECTED: {error:?}");
                application_unavailable(ui, record.id, "Vérification de l’application échouée.");
                return;
            }
        }
    };
    let _ = writeln!(
        Console,
        "NATIVE_APP {}: {result:?} image={source}",
        record.manifest.bundle.as_str()
    );
    if result == Outcome::Exit(0) {
        if let Some(scene) = tasks.take_scene_set() {
            ui.show_application_set(record.id, scene, tasks.vectors(subject));
        } else if let Some(scene) = tasks.take_scene() {
            ui.show_application_vectors(record.id, scene, tasks.vectors(subject));
        } else if event.is_none() {
            ui.show_application(record.id, AppScene::default());
        }
    } else {
        tasks.evict(subject);
        let _ = shell
            .trusted_applications_mut()
            .stop(instance, true, timer::seconds());
        application_unavailable(ui, record.id, "Application arrêtée.");
    }
}
fn application_unavailable(ui: &mut impl Presentation, id: AppId, message: &'static str) {
    ui.application_failed(id);
    ui.notify(message);
}
pub fn request(
    request: SystemRequest,
    tasks: &mut Tasks,
    projects: &mut crate::projects::Projects,
    shell: &mut Shell,
    runtime: &mut Runtime,
    ui: &mut impl Presentation,
) {
    let now = timer::seconds();
    if matches!(request, SystemRequest::Lock(true)) {
        save_preferences(tasks, shell, runtime, ui, true);
    }
    let result = match request {
        SystemRequest::Action(_)
        | SystemRequest::Power(_)
        | SystemRequest::System(_)
        | SystemRequest::Store(..)
        | SystemRequest::Desktop(_)
        | SystemRequest::Viewport(_)
        | SystemRequest::Scroll(_) => return,
        SystemRequest::FieldGrant(id, index, enabled) => {
            let result = runtime.set_field_consent(
                shell.trusted_applications_mut(),
                id,
                index,
                enabled,
                now,
            );
            shell.clear_publications(id);
            result
        }
        SystemRequest::Unlock => {
            let _ = writeln!(
                Console,
                "SERVICE_JOB begin=unlock at_us={}",
                timer::microseconds()
            );
            let mut password = zeroize::Zeroizing::new([0; 128]);
            let n = ui.take_secret(&mut password);
            let result = runtime
                .unlock(shell.trusted_applications_mut(), &mut password[..n], now)
                .and_then(|()| match runtime.read_preferences() {
                    Ok(bytes) => ui.restore_preferences(&bytes),
                    Err(AppError::NotFound) => Ok(()),
                    Err(error) => Err(error),
                });
            if result.is_ok() {
                ui.preferences_saved();
                ui.system_projection(runtime.projection());
                if runtime.setup_complete() {
                    ui.unlocked();
                } else if let Ok(code) = runtime.pending_recovery() {
                    ui.recovery(&code);
                } else {
                    let _ = runtime.lock(shell.trusted_applications_mut(), now);
                    ui.unlock_prompt();
                }
                let _ = writeln!(Console, "VAULT: unlocked / registry restored");
            } else {
                let _ = runtime.lock(shell.trusted_applications_mut(), now);
            }
            result
        }
        SystemRequest::Lock(false) => {
            ui.unlock_prompt();
            return;
        }
        SystemRequest::Emergency => {
            let result = runtime.emergency_stop(shell.trusted_applications_mut(), now);
            unsafe {
                tasks.reset();
            }
            shell.clear_private_session();
            ui.system_projection(runtime.projection());
            result
        }
        SystemRequest::Lock(true) => {
            let result = runtime.lock(shell.trusted_applications_mut(), now);
            unsafe {
                tasks.reset();
            }
            shell.clear_private_session();
            ui.system_projection(runtime.projection());
            result
        }
        SystemRequest::Permission(id, resource, rule) => {
            if resource == Resource::DataShare {
                shell.clear_publications(id);
            }
            runtime.set_permission(shell.trusted_applications_mut(), id, resource, rule, now)
        }
        SystemRequest::Kill(resource, enabled) => {
            if resource == Resource::DataShare && enabled {
                shell.clear_native_publications();
            }
            runtime.set_kill(shell.trusted_applications_mut(), resource, enabled, now)
        }
        SystemRequest::Control(control) => {
            let enabled = !control
                .resources()
                .iter()
                .all(|r| shell.policy().killed(*r));
            control.resources().iter().try_for_each(|r| {
                runtime.set_kill(shell.trusted_applications_mut(), *r, enabled, now)
            })
        }
        SystemRequest::Uninstall(id) => {
            let result = runtime.uninstall(shell.trusted_applications_mut(), id, now);
            if result.is_ok() {
                unsafe {
                    tasks.reset();
                }
                shell.clear_publications(id);
                ui.unlocked();
            }
            result
        }
        SystemRequest::AppEvent(id, event) => {
            if let Some(subject) = shell.applications().get(id).and_then(|r| r.subject) {
                launch(
                    tasks,
                    projects,
                    shell,
                    Some(runtime),
                    ui,
                    subject,
                    Some(event),
                );
            }
            return;
        }
    };
    if !runtime.unlocked() || result == Err(AppError::Storage) {
        let _ = runtime.lock(shell.trusted_applications_mut(), now);
        unsafe {
            tasks.reset();
        }
        shell.clear_private_session();
        ui.system_projection(runtime.projection());
    }
    if let Err(error) = result {
        let _ = writeln!(Console, "SYSTEM REQUEST refused: {error:?}");
        ui.notify(match error {
            AppError::Busy => "Réessayez dans quelques instants.",
            AppError::Authentication => "Secret incorrect.",
            AppError::Locked => "Déverrouillez cet appareil.",
            _ => "Opération refusée.",
        });
    } else {
        ui.changed(shell, false);
    }
}
pub fn save_preferences(
    tasks: &mut Tasks,
    shell: &mut Shell,
    runtime: &mut Runtime,
    ui: &mut impl Presentation,
    force: bool,
) {
    if !runtime.unlocked() || !ui.preferences_due(force) {
        return;
    }
    let mut bytes = zeroize::Zeroizing::new([0; gen_desktop::preferences::MAX_BYTES]);
    let n = ui.encode_preferences(&mut bytes);
    let result =
        gen_desktop::Desktop::decode_preferences(&bytes[..n]).and_then(|(_, reduced, contrast)| {
            runtime.write_preferences_with_accessibility(&bytes[..n], reduced, contrast)
        });
    match result {
        Ok(()) => ui.preferences_saved(),
        Err(_) => {
            let _ = runtime.lock(shell.trusted_applications_mut(), timer::seconds());
            unsafe {
                tasks.reset();
            }
            shell.clear_private_session();
            ui.unlock_prompt();
            ui.notify("Enregistrement interrompu. Session verrouillée.");
        }
    }
}
