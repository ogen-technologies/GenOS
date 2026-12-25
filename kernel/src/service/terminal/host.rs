use super::*;
use gen_hal::InterruptController;
use gen_terminal::{Command as C, Result};
use tty::{Administrative as Admin, FileOp as F, Radio};

#[cfg(all(
    feature = "terminal-maintenance",
    not(any(feature = "platform-qemu", feature = "platform-qemu-x86-64"))
))]
compile_error!("Terminal maintenance requires a QEMU lab target");
fn error(e: AppError) -> Error {
    match e {
        AppError::NotFound => Error::NotFound,
        AppError::Capacity => Error::Capacity,
        AppError::Invalid => Error::Path,
        AppError::Busy => Error::Busy,
        AppError::Storage => Error::Storage,
        _ => Error::Denied,
    }
}
fn toggle(s: &str) -> Result<bool> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(Error::Syntax),
    }
}
fn radio(cmd: C) -> Result<(Radio, Resource)> {
    match cmd {
        C::Wifi => Ok((Radio::Wifi, Resource::Wifi)),
        C::Bluetooth => Ok((Radio::Bluetooth, Resource::Bluetooth)),
        C::Usb => Ok((Radio::Usb, Resource::Usb)),
        _ => Err(Error::Syntax),
    }
}
impl Adapter<'_> {
    fn app(&self, bundle: &str) -> Result<AppId> {
        if bundle == "os.terminal" {
            return Ok(AppId::Terminal);
        }
        self.service
            .shell
            .applications()
            .records()
            .find(|r| r.manifest.bundle.as_str() == bundle && r.available())
            .map(|r| r.id)
            .ok_or(Error::NotFound)
    }
    fn persistent(&self) -> bool {
        self.service
            .runtime
            .as_deref()
            .is_some_and(|r| r.data_scope().is_some_and(|s| s.persistent()))
    }
    pub(super) fn apply_admin(&mut self, admin: Admin) -> Result<Output> {
        if !self.current() {
            return Err(Error::Cancelled);
        }
        let nav = match admin {
            Admin::Energy(value) => Navigation::Energy(value),
            Admin::Shutdown => Navigation::Power(gen_system::power::Action::Shutdown),
            Admin::Restart => Navigation::Power(gen_system::power::Action::Restart),
            Admin::Permission {
                app,
                resource,
                allow,
                seconds,
            } => Navigation::Rule {
                app,
                resource,
                allow,
                seconds,
            },
            Admin::Radio { control, enabled } => Navigation::RadioPolicy(control, enabled),
            Admin::RestartNetwork => {
                self.service.network.restart();
                return Ok(Output::Text(text(
                    "Flux révoqués. Réouverture à la prochaine demande.\n",
                )));
            }
            #[cfg(feature = "terminal-maintenance")]
            Admin::Diagnosis(d) => {
                use tty::Diagnostic::*;
                let cmd = match d {
                    Inventory => C::Hardware,
                    Memory => C::Memory,
                    Graphics => C::Gpu,
                    Storage => C::Status,
                    Drivers => C::Service,
                    Interrupts => return Ok(Output::Text(text(platform::Interrupts::NAME))),
                    SelfTest => {
                        self.file(F::Directory("/home"))?;
                        return Ok(Output::Text(text("Index du dossier personnel lisible.\n")));
                    }
                };
                return self.system(cmd, &[]);
            }
            #[cfg(not(feature = "terminal-maintenance"))]
            Admin::Diagnosis(_) => return Err(Error::Denied),
        };
        Ok(Output::Navigate(nav))
    }
}
impl Host for Adapter<'_> {
    fn current(&self) -> bool {
        operation_current()
            && !self.service.shell.policy().locked()
            && self
                .service
                .runtime
                .as_ref()
                .is_none_or(|r| r.unlocked() && r.setup_complete())
    }
    fn file(&mut self, op: F<'_>) -> Result<Text> {
        if !self.current() {
            return Err(Error::Cancelled);
        }
        let path = match op {
            F::List(p)
            | F::Directory(p)
            | F::Tree(p)
            | F::Read(p)
            | F::Stat(p)
            | F::Mkdir(p)
            | F::Remove(p)
            | F::Touch(p)
            | F::Copy(p, _)
            | F::Move(p, _)
            | F::Write(p, ..) => p,
        };
        if path == "/tmp" || path.starts_with("/tmp/") {
            return self.service.terminal.tmp.apply(op).map_err(error);
        }
        if self.persistent() {
            return self
                .service
                .runtime
                .as_deref_mut()
                .ok_or(Error::Denied)?
                .home(op)
                .map_err(error);
        }
        self.service
            .terminal
            .guest
            .get_or_insert_with(|| Volatile::new(true))
            .apply(op)
            .map_err(error)
    }
    fn review(&mut self, cmd: C, args: &[&str]) -> Result<Admin> {
        if !self.current() || !self.persistent() {
            return Err(Error::Denied);
        }
        Ok(match (cmd, args) {
            (C::Reboot, []) if self.env.power.restart => Admin::Restart,
            (C::Shutdown, []) if self.env.power.shutdown => Admin::Shutdown,
            (C::Energy, [value]) => Admin::Energy(toggle(value)?),
            (C::Wifi | C::Bluetooth | C::Usb, [value]) => Admin::Radio {
                control: radio(cmd)?.0,
                enabled: toggle(value)?,
            },
            (C::Service, ["restart", "network"]) => Admin::RestartNetwork,
            (C::Permissions, ["grant", bundle, key, _] | ["revoke", bundle, key]) => {
                let app = self.app(bundle)?;
                let resource = Resource::parse(key).ok_or(Error::Syntax)?;
                let record = self
                    .service
                    .shell
                    .applications()
                    .get(app)
                    .ok_or(Error::Denied)?;
                if record.subject.is_none() || !record.manifest.permissions.contains(resource) {
                    return Err(Error::Denied);
                }
                let seconds = match args.get(3) {
                    None => 0,
                    Some(s) => s
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1..=3600).contains(n))
                        .ok_or(Error::Syntax)?,
                };
                Admin::Permission {
                    app: app.0,
                    resource: resource.index() as u8,
                    allow: seconds != 0,
                    seconds,
                }
            }
            #[cfg(feature = "terminal-maintenance")]
            (C::Maintenance, [name]) => {
                use tty::Diagnostic::*;
                Admin::Diagnosis(match *name {
                    "inventory" => Inventory,
                    "drivers" => Drivers,
                    "graphics" => Graphics,
                    "memory" => Memory,
                    "interrupts" => Interrupts,
                    "storage" => Storage,
                    "selftest" => SelfTest,
                    _ => return Err(Error::Syntax),
                })
            }
            _ => return Err(Error::Syntax),
        })
    }
    fn system(&mut self, cmd: C, args: &[&str]) -> Result<Output> {
        if !self.current() {
            return Err(Error::Cancelled);
        }
        let apps = self.service.shell.applications();
        let policy = self.service.shell.policy();
        let e = self.env;
        let display = gen_hal::display::ACTIVE;
        let cpu = if cfg!(target_arch = "x86_64") {
            "x86_64"
        } else {
            "aarch64"
        };
        let mut out = empty();
        match cmd {
            C::Share => {
                let [path, bundle] = args else {
                    return Err(Error::Syntax);
                };
                let target = self.app(bundle)?;
                self.service
                    .runtime
                    .as_deref_mut()
                    .ok_or(Error::Unavailable)?
                    .share_document(apps, target, path, timer::seconds())
                    .map_err(error)?;
                out.push_str("Copie partagée · une seule lecture dans les 60 s.\n");
            }
            C::Open | C::Close => {
                let id = self.app(args.first().ok_or(Error::Syntax)?)?.0;
                return Ok(Output::Navigate(if cmd == C::Open {
                    Navigation::Open(id)
                } else {
                    Navigation::Close(id)
                }));
            }
            C::Settings => return Ok(Output::Navigate(Navigation::Open(AppId::Settings.0))),
            C::Apps | C::Ps | C::Top => {
                for r in apps.records() {
                    let state = r.lifecycle;
                    if cmd == C::Apps {
                        writeln!(
                            out,
                            "{}  {}",
                            r.manifest.bundle.as_str(),
                            r.manifest.name.as_str()
                        )
                        .unwrap()
                    } else if state != gen_apps::Lifecycle::Stopped {
                        writeln!(out, "{}  {state:?}", r.manifest.bundle.as_str()).unwrap()
                    }
                }
                if cmd == C::Apps {
                    out.push_str("os.terminal  Terminal\n")
                } else {
                    writeln!(out, "os.terminal  {} onglet(s)", e.open_tabs).unwrap()
                }
                if cmd == C::Top {
                    memory(&mut out)
                }
            }
            C::Status => writeln!(
                out,
                "Session utilisateur · /home {} · /tmp volatile\n{} applications · {} onglet(s)",
                if self.persistent() {
                    "chiffré"
                } else {
                    "temporaire"
                },
                apps.len() + 1,
                e.open_tabs
            )
            .unwrap(),
            C::Version => writeln!(out, "OGEN {}", env!("CARGO_PKG_VERSION")).unwrap(),
            C::Uname => writeln!(out, "OGEN {} {cpu}", platform::Active::NAME).unwrap(),
            C::Cpu => writeln!(out, "{cpu} · {}", platform::Active::NAME).unwrap(),
            C::Uptime => writeln!(out, "{} s", timer::seconds()).unwrap(),
            C::Date => {
                let time = e.utc.ok_or(Error::Unavailable)?;
                let date = gen_hal::status::utc_date(time).ok_or(Error::Unavailable)?;
                writeln!(
                    out,
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
                    date.year,
                    date.month,
                    date.day,
                    date.hour,
                    date.minute,
                    time % 60
                )
                .unwrap()
            }
            C::Hardware => writeln!(
                out,
                "{} · {cpu}\n{} · {} × {}",
                platform::Active::NAME,
                platform::Interrupts::NAME,
                display.width,
                display.height
            )
            .unwrap(),
            C::Gpu => {
                writeln!(out, "Compositeur {}", if e.gpu { "GPU" } else { "CPU" }).unwrap();
                if let Some(us) = e.frame_us {
                    writeln!(out, "Rendu CPU mesuré · {us} µs").unwrap()
                }
            }
            C::Display => writeln!(
                out,
                "{} × {} · logique {} × {}",
                display.width, display.height, display.logical_width, display.logical_height
            )
            .unwrap(),
            C::Memory => memory(&mut out),
            C::Battery => {
                if let Some(percent) = e.battery {
                    writeln!(out, "{percent} %").unwrap()
                }
                if let Some(mv) = e.millivolts {
                    writeln!(out, "{mv} mV").unwrap()
                }
                if let Some(external) = e.external_power {
                    out.push_str(if external {
                        "Alimentation externe\n"
                    } else {
                        "Sur batterie\n"
                    })
                }
                if out.is_empty() {
                    return Err(Error::Unavailable);
                }
            }
            C::Permissions => {
                for r in apps.records() {
                    if let Some(subject) = r.subject {
                        for res in Resource::ALL
                            .into_iter()
                            .filter(|res| r.manifest.permissions.contains(*res))
                        {
                            let rule = policy.rule(subject, res);
                            writeln!(
                                out,
                                "{} {} {}",
                                r.manifest.bundle.as_str(),
                                res.key(),
                                rule.mode.label()
                            )
                            .unwrap();
                            if out.len() > gen_terminal::MAX_OUTPUT {
                                return Err(Error::Capacity);
                            }
                        }
                    }
                }
            }
            C::Audit => {
                for i in 0..policy.audit().len().min(32) {
                    if let Some(a) = policy.audit().newest(i) {
                        writeln!(
                            out,
                            "#{} {}s {:?} {}",
                            a.sequence,
                            a.time,
                            a.kind,
                            a.resource.map_or("-", Resource::key)
                        )
                        .unwrap()
                    }
                }
                if out.is_empty() {
                    out.push_str("Aucune décision enregistrée.\n")
                }
            }
            C::Network | C::Service => writeln!(
                out,
                "Transport réseau · {}\nStockage · {}",
                self.service.network.status(),
                if self.persistent() {
                    "coffre local"
                } else {
                    "mémoire"
                }
            )
            .unwrap(),
            C::Energy => out.push_str(if e.energy {
                "Économie activée\n"
            } else {
                "Économie désactivée\n"
            }),
            C::Power => writeln!(
                out,
                "Arrêt {} · redémarrage {}",
                e.power.shutdown, e.power.restart
            )
            .unwrap(),
            C::Wifi | C::Bluetooth | C::Usb => {
                let (radio, res) = radio(cmd)?;
                if args == ["settings"] {
                    return Ok(Output::Navigate(Navigation::Connectivity(radio)));
                }
                writeln!(
                    out,
                    "{} · accès {}",
                    res.key(),
                    if policy.killed(res) {
                        "bloqué"
                    } else {
                        "autorisé"
                    }
                )
                .unwrap();
            }
            _ => return Err(Error::Syntax),
        }
        Ok(Output::Text(out))
    }
}
fn memory(out: &mut Text) {
    if let Some(heap) = platform::Active::HEAP {
        writeln!(out, "Tas système · {} Kio réservés", heap.size / 1024).unwrap()
    }
    if let Some((used, free)) = crate::heap::presentation_usage() {
        writeln!(
            out,
            "Interface · {} Kio utilisés · {} Kio libres",
            used / 1024,
            free / 1024
        )
        .unwrap()
    }
}
