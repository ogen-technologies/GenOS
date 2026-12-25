use super::*;
use gen_hal::Platform;
use gen_system::{
    credential::Secret,
    setup::{BootPhase, Command, Projection},
};

impl Service {
    pub(super) fn bootstrap(&mut self) {
        if gen_crypto::random(&mut [0; 16]).is_err() {
            self.boot_failed = true;
            self.port.system_projection(Projection {
                phase: BootPhase::EntropyError,
                ..Projection::LOADING
            });
            return;
        }
        self.boot_failed = false;
        let phase = match unsafe { platform::Active::init_block() } {
            Ok(mut device) => match gen_storage::ObjectStore::probe(&mut device) {
                Ok(gen_storage::VolumeState::Blank) if platform::Active::OWNS_SYSTEM_VOLUME => {
                    self.blank_disk = Some(device);
                    BootPhase::FirstRun
                }
                Ok(gen_storage::VolumeState::Installed) => {
                    match Runtime::mount_for(device, execution_target()) {
                        Ok(mut runtime) => {
                            runtime.set_operation_probe(operation_current);
                            let p = runtime.projection();
                            self.runtime = Some(Box::new(runtime));
                            self.port.system_projection(p);
                            self.publish();
                            return;
                        }
                        Err(gen_app_contract::AppError::Unsupported) => {
                            BootPhase::IncompatibleStorage
                        }
                        Err(error) => {
                            let _ = writeln!(Console, "SYSTEM_BOOT: mount failed: {error:?}");
                            BootPhase::StorageError
                        }
                    }
                }
                result => {
                    let _ = writeln!(Console, "SYSTEM_BOOT: volume probe failed: {result:?}");
                    BootPhase::StorageError
                }
            },
            Err(gen_hal::services::DeviceError::Unavailable) => BootPhase::Temporary,
            Err(error) => {
                let _ = writeln!(Console, "SYSTEM_BOOT: block init failed: {error:?}");
                BootPhase::StorageError
            }
        };
        self.boot_failed = matches!(
            phase,
            BootPhase::StorageError | BootPhase::IncompatibleStorage
        );
        self.port.system_projection(Projection {
            phase,
            ..Projection::LOADING
        });
        let _ = writeln!(Console, "SYSTEM_BOOT: {phase:?}");
        self.publish();
    }
    pub(super) fn project_locked(&mut self) {
        if let Some(runtime) = self.runtime.as_deref() {
            self.port.system_projection(runtime.projection());
        } else if self.blank_disk.is_some() {
            self.port.system_projection(Projection {
                phase: BootPhase::FirstRun,
                ..Projection::LOADING
            });
        } else if !self.boot_failed {
            self.port.unlock_prompt();
        }
    }
    pub(super) fn system_command(
        &mut self,
        command: Command,
        secret: &mut Secret,
        previous: &mut Secret,
    ) {
        let now = timer::seconds();
        if self.boot_failed {
            return;
        }
        if let Command::Account(intent) = command {
            self.assistant.retire(self.runtime.as_deref_mut());
            if intent != gen_system::account::Intent::Cancel {
                self.push.refresh();
            }
            let address = core::str::from_utf8(previous.as_bytes()).unwrap_or("");
            self.request_cloud(intent, address);
            secret.as_mut_bytes().zeroize();
            previous.as_mut_bytes().zeroize();
            return;
        }
        if matches!(command, Command::Provision(..)) && self.runtime.is_none() {
            let Some(disk) = self.blank_disk.take() else {
                self.port.send(Event::SystemFailed);
                return;
            };
            match Runtime::format_for(disk, execution_target()) {
                Ok(mut runtime) => {
                    runtime.set_operation_probe(operation_current);
                    self.runtime = Some(Box::new(runtime));
                }
                Err(_) => {
                    self.boot_failed = true;
                    self.port.system_projection(Projection {
                        phase: BootPhase::StorageError,
                        ..Projection::LOADING
                    });
                    return;
                }
            }
        }
        if matches!(command, Command::SignOut | Command::EndGuestSession) {
            self.assistant.retire(self.runtime.as_deref_mut());
            self.retire_push();
            self.network.revoke_all();
            self.cloud.cancel();
            self.wallet.clear();
            self.clear_notifications();
        }
        let Some(runtime) = self.runtime.as_deref_mut() else {
            self.port.send(Event::SystemFailed);
            return;
        };
        let energy_changed = match command {
            Command::Save(settings)
                if settings.energy_saver != runtime.system_settings().energy_saver =>
            {
                Some(settings.energy_saver)
            }
            _ => None,
        };
        let result = match command {
            Command::Account(_) => unreachable!("handled above"),
            Command::Save(settings) | Command::Provision(_, settings)
                if settings.energy_saver && scheduler::energy_admission().is_err() =>
            {
                Err(AppError::Unsupported)
            }
            Command::Provision(method, settings) => runtime.provision_device(
                self.shell.trusted_applications_mut(),
                method,
                secret.as_mut_bytes(),
                settings,
                now,
            ),
            Command::Complete => runtime.complete_setup(self.shell.trusted_applications_mut(), now),
            Command::Save(settings) => runtime.save_system_settings(settings),
            Command::Change(method) => runtime.change_credential(
                method,
                previous.as_mut_bytes(),
                secret.as_mut_bytes(),
                now,
            ),
            Command::Recover(method) => runtime.recover_credential(
                self.shell.trusted_applications_mut(),
                previous.as_mut_bytes(),
                method,
                secret.as_mut_bytes(),
                now,
            ),
            Command::SignOut => runtime.sign_out(self.shell.trusted_applications_mut(), now),
            Command::EndGuestSession => {
                runtime.end_guest_session();
                Ok(())
            }
        };
        let saved_energy = if result.is_ok() { energy_changed } else { None };
        if result.is_ok() {
            if matches!(command, Command::SignOut | Command::EndGuestSession) {
                self.connections.lock(true);
                unsafe {
                    self.tasks.reset();
                }
                self.shell.clear_private_session();
                let _ = runtime.lock(self.shell.trusted_applications_mut(), now);
            }
            self.port.system_projection(runtime.projection());
            if !runtime.setup_complete() && runtime.unlocked() {
                match runtime.pending_recovery() {
                    Ok(code) => self.port.recovery(&code),
                    Err(_) => {
                        let _ = runtime.lock(self.shell.trusted_applications_mut(), now);
                        self.port.system_projection(runtime.projection());
                    }
                }
            }
        } else {
            let _ = writeln!(Console, "SYSTEM_CONFIGURATION: refused {:?}", result.err());
            if result == Err(AppError::Storage) {
                let _ = runtime.lock(self.shell.trusted_applications_mut(), now);
                self.port.system_projection(Projection {
                    phase: BootPhase::StorageError,
                    ..runtime.projection()
                });
            } else {
                self.port.send(Event::SystemFailed);
            }
        }
        if let Some(enabled) = saved_energy {
            self.system_notification(
                1,
                "Économie d’énergie",
                if enabled {
                    "Le mode économie d’énergie est activé."
                } else {
                    "Les performances habituelles sont rétablies."
                },
            );
        }
    }
}
