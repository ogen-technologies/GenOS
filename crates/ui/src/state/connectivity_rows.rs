//! A single row model supplies text, layout and identity-based pointer targets.
use super::connectivity::Selection;
use super::*;
use crate::{
    components::Text,
    connectivity::{Command, Control, Radio},
    icons::Icon,
    settings::SettingsPage as P,
};
use core::fmt::Write;
use gen_hal::connectivity::{
    self as model, PairingMethod, PairingResponse, Phase as RadioPhase, Status, UsbMode,
    WifiSecurity,
};

pub(crate) struct Row {
    pub label: Text,
    pub detail: Text,
    pub icon: Icon,
    pub action: Option<Action>,
    pub checked: bool,
    pub destructive: bool,
    pub field: Option<u8>,
}
impl Row {
    pub(super) fn new(label: &str, detail: &str, icon: Icon, control: Option<Control>) -> Self {
        let mut row = Self {
            label: Text::default(),
            detail: Text::default(),
            icon,
            action: control.map(Action::Connectivity),
            checked: false,
            destructive: false,
            field: None,
        };
        let _ = row.label.write_str(label);
        let _ = row.detail.write_str(detail);
        row
    }
}
pub(crate) fn phase_label(
    status: Option<Status>,
    lang: gen_system::locale::Language,
) -> &'static str {
    let tr = |fr, en| lang.choose(fr, en);
    let Some(status) = status else {
        return tr("Matériel indisponible", "Hardware unavailable");
    };
    if status.phase == RadioPhase::Unavailable {
        return tr("Matériel indisponible", "Hardware unavailable");
    }
    if !status.authorized {
        return tr("Bloqué par la confidentialité", "Blocked by privacy policy");
    }
    match status.phase {
        RadioPhase::Unavailable => tr("Matériel indisponible", "Hardware unavailable"),
        RadioPhase::Off => tr("Désactivé", "Off"),
        RadioPhase::Idle => tr("Prêt", "Ready"),
        RadioPhase::Starting => tr("Activation…", "Starting…"),
        RadioPhase::Stopping => tr("Désactivation…", "Stopping…"),
        RadioPhase::Scanning => tr("Recherche en cours…", "Scanning…"),
        RadioPhase::Connecting => tr("Connexion en cours…", "Connecting…"),
        RadioPhase::Connected => tr("Connecté", "Connected"),
        RadioPhase::Disconnecting => tr("Déconnexion…", "Disconnecting…"),
        RadioPhase::Pairing => tr("Appairage…", "Pairing…"),
        RadioPhase::AwaitingConfirmation => tr("Vérification requise", "Confirmation required"),
        RadioPhase::Revoking => tr("Fermeture des accès…", "Revoking access…"),
        RadioPhase::Failed(error) => crate::connectivity::failure_label(error, lang),
    }
}
fn ssid_text(ssid: Option<model::Ssid>) -> Text {
    let mut out = Text::default();
    let Some(ssid) = ssid else {
        let _ = out.write_str("Réseau masqué / Hidden network");
        return out;
    };
    if let Ok(text) = core::str::from_utf8(ssid.as_bytes())
        && gen_app_contract::Text::<32>::new(text).is_ok()
    {
        let _ = out.write_str(text);
    } else {
        for byte in ssid.as_bytes() {
            let _ = write!(out, "\\x{byte:02X}");
        }
    }
    out
}

impl UiState {
    pub(crate) fn connectivity_page(screen: Screen) -> bool {
        matches!(
            screen.settings_page(),
            Some(P::Wifi | P::Bluetooth | P::Usb | P::Cellular)
        )
    }
    fn operation_row(&self) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        if let Some(error) = self.connections.failure {
            return Some(Row::new(
                crate::connectivity::failure_label(error, self.language()),
                tr(
                    "Vos choix sont conservés · saisissez à nouveau le secret si nécessaire",
                    "Choices retained · re-enter the secret if needed",
                ),
                Icon::Lock,
                None,
            ));
        }
        self.connections.pending?;
        use crate::connectivity::Progress;
        let label = match self.connectivity_progress() {
            None => tr("Demande en attente…", "Request queued…"),
            Some(Progress::Working) => tr("Opération en cours…", "Operation in progress…"),
            Some(Progress::AwaitingConfirmation) => {
                tr("Confirmation requise", "Confirmation required")
            }
            Some(Progress::WaitingForAddress) => tr(
                "Obtention de l’adresse réseau…",
                "Obtaining network address…",
            ),
            Some(Progress::Persisting) => tr("Enregistrement sécurisé…", "Saving securely…"),
        };
        Some(Row::new(
            label,
            tr(
                "Le résultat sera confirmé par le périphérique",
                "Waiting for the device to confirm the result",
            ),
            Icon::Refresh,
            None,
        ))
    }
    pub(crate) fn connectivity_row_count(&self, screen: Screen) -> usize {
        self.connection_content_count(screen, self.connections.selection)
            + usize::from(Self::connectivity_page(screen) && self.operation_row().is_some())
    }
    pub(crate) fn connection_content_count(&self, screen: Screen, selection: Selection) -> usize {
        if !Self::connectivity_page(screen) {
            return 0;
        }
        match selection {
            Selection::Esim(view) => return self.esim_row_count(view),
            Selection::Passkey { .. } => return 3,
            Selection::Subscription(_) => return 7,
            Selection::SimUnlock { puk, .. } => return if puk { 4 } else { 3 },
            Selection::Confirm(_) => return 3,
            Selection::Join { .. } => return 4,
            Selection::Wifi(_) => return 4,
            Selection::Profile(_) => return 5,
            Selection::Bluetooth(_) => return 4,
            Selection::List => {}
        }
        match screen.settings_page() {
            Some(P::Wifi) => self.connections.wifi.as_ref().map_or(1, |s| {
                if !s.capabilities.present {
                    return 1;
                }
                3 + s.networks.iter().flatten().count()
                    + s.profiles.iter().flatten().count()
                    + usize::from(s.networks.iter().all(Option::is_none))
                    + usize::from(s.truncated)
            }),
            Some(P::Bluetooth) => self.connections.bluetooth.as_ref().map_or(1, |s| {
                if !s.capabilities.present {
                    return 1;
                }
                2 + s.peers.iter().flatten().count()
                    + usize::from(s.peers.iter().all(Option::is_none))
                    + usize::from(s.truncated)
            }),
            Some(P::Cellular) => self.cellular_base_count() + self.esim_root_count(),
            Some(P::Usb) => self
                .connections
                .usb
                .as_ref()
                .map_or(1, |s| if s.connection.is_some() { 7 } else { 1 }),
            _ => 0,
        }
    }
    pub(crate) fn connectivity_row(&self, screen: Screen, mut index: usize) -> Option<Row> {
        if let Some(row) = self.operation_row() {
            if index == 0 {
                return Some(row);
            }
            index -= 1;
        }
        self.connection_content_row(screen, index, self.connections.selection)
    }
    pub(crate) fn connection_content_row(
        &self,
        screen: Screen,
        mut index: usize,
        selection: Selection,
    ) -> Option<Row> {
        if index >= self.connection_content_count(screen, selection) {
            return None;
        }
        let tr = |fr, en| self.language().choose(fr, en);
        let ready = self.connectivity_ready();
        match selection {
            Selection::Esim(view) => return self.esim_row(view, index),
            Selection::Passkey { .. } => {
                return Some(match index {
                    0 => Row::new(
                        tr("Code Bluetooth", "Bluetooth passkey"),
                        tr(
                            "Saisissez les six chiffres indiqués par l’appareil",
                            "Enter the six digits shown by the device",
                        ),
                        Icon::Bluetooth,
                        None,
                    ),
                    1 => {
                        let mut row = Row::new(
                            tr("Code à six chiffres", "Six-digit passkey"),
                            "",
                            Icon::Lock,
                            Some(Control::Focus(1)),
                        );
                        row.field = Some(1);
                        row
                    }
                    _ => Row::new(
                        tr("Appairer", "Pair"),
                        "",
                        Icon::Check,
                        (self.connections.pending.is_none() && self.connectivity_submit_enabled())
                            .then_some(Control::Submit),
                    ),
                });
            }
            Selection::Subscription(id) => return self.cellular_detail(id, index),
            Selection::SimUnlock { id, puk } => {
                return Some(match index {
                    0 => {
                        let mut row = Row::new(
                            if puk {
                                tr("Débloquer la SIM", "Unblock SIM")
                            } else {
                                tr("Déverrouiller la SIM", "Unlock SIM")
                            },
                            tr(
                                "Les tentatives sont limitées par votre carte",
                                "Your SIM limits the number of attempts",
                            ),
                            Icon::Shield,
                            None,
                        );
                        if let Some(s) = self
                            .connections
                            .cellular
                            .as_ref()
                            .and_then(|s| s.subscriptions.iter().flatten().find(|s| s.id == id))
                            && let Some(remaining) = if puk {
                                s.puk_remaining
                            } else {
                                s.pin_remaining
                            }
                        {
                            row.detail = Text::default();
                            let _ = write!(
                                row.detail,
                                "{} {}",
                                remaining,
                                tr("tentative(s) restante(s)", "attempt(s) remaining")
                            );
                        }
                        row
                    }
                    1 => {
                        let mut row = Row::new(
                            if puk { "PUK" } else { "PIN" },
                            "",
                            Icon::Lock,
                            Some(Control::Focus(1)),
                        );
                        row.field = Some(1);
                        row
                    }
                    2 if puk => {
                        let mut row = Row::new(
                            tr("Nouveau PIN", "New PIN"),
                            "",
                            Icon::Lock,
                            Some(Control::Focus(2)),
                        );
                        row.field = Some(2);
                        row
                    }
                    _ => Row::new(
                        tr("Valider", "Submit"),
                        "",
                        Icon::Check,
                        (ready && self.connectivity_submit_enabled()).then_some(Control::Submit),
                    ),
                });
            }
            Selection::Confirm(command) => {
                return Some(match index {
                    0 => Row::new(
                        tr("Confirmer cette action", "Confirm this action"),
                        match command {
                            Command::SetUsbMode {
                                mode: UsbMode::SelectedFiles,
                                ..
                            } => tr(
                                "Seuls les fichiers choisis seront accessibles",
                                "Only selected files will be accessible",
                            ),
                            Command::SetUsbMode {
                                mode: UsbMode::Developer,
                                ..
                            } => tr(
                                "Un ordinateur authentifié sera requis",
                                "An authenticated computer is required",
                            ),
                            Command::SetUsbMode { .. } => tr(
                                "Le verrouillage fermera cet accès",
                                "Locking will close this access",
                            ),
                            Command::ForgetBluetooth(_) | Command::ForgetWifi(_) => tr(
                                "La reconnexion demandera une nouvelle configuration",
                                "Reconnecting will require setup again",
                            ),
                            Command::Esim(
                                gen_app_contract::connectivity::esim::Command::Manage {
                                    action,
                                    ..
                                },
                            ) => match action {
                                gen_app_contract::connectivity::esim::Management::Enable => tr(
                                    "Ce profil pourra utiliser le réseau opérateur",
                                    "This profile may use the carrier network",
                                ),
                                gen_app_contract::connectivity::esim::Management::Disable => tr(
                                    "Ce profil ne pourra plus utiliser le réseau",
                                    "This profile will stop using the network",
                                ),
                                gen_app_contract::connectivity::esim::Management::Delete => tr(
                                    "Un nouveau code pourra être requis pour le réinstaller",
                                    "Reinstalling may require a new activation code",
                                ),
                            },
                            _ => tr("Vérifiez avant de continuer", "Review before continuing"),
                        },
                        Icon::Shield,
                        None,
                    ),
                    1 => {
                        let mut row = Row::new(
                            tr("Confirmer", "Confirm"),
                            "",
                            Icon::Check,
                            (ready
                                || matches!(command, Command::Esim(_))
                                    && self.esim_command_valid_if_confirmed(command))
                            .then_some(Control::Request(command)),
                        );
                        row.destructive = matches!(
                            command,
                            Command::ForgetBluetooth(_) | Command::ForgetWifi(_)
                        );
                        row
                    }
                    _ => Row::new(
                        tr("Annuler", "Cancel"),
                        "",
                        Icon::Close,
                        Some(Control::Cancel),
                    ),
                });
            }
            Selection::Join { bssid, security } => {
                return Some(match index {
                    0 => {
                        let mut row = Row::new(
                            tr("Nom du réseau", "Network name"),
                            self.connections.input.name.as_str(),
                            Icon::Wifi,
                            (bssid.is_none() || self.connections.input.name.as_str().is_empty())
                                .then_some(Control::Focus(0)),
                        );
                        row.field = Some(0);
                        row
                    }
                    1 => Row::new(
                        tr("Sécurité", "Security"),
                        crate::connectivity::wifi_security_label(security),
                        Icon::Shield,
                        bssid.is_none().then_some(Control::Security),
                    ),
                    2 => {
                        let mut row = Row::new(
                            tr("Mot de passe", "Password"),
                            if security == WifiSecurity::Open {
                                tr("Aucun mot de passe", "No password")
                            } else if security == WifiSecurity::EnterpriseTls {
                                tr(
                                    "Un certificat configuré est nécessaire",
                                    "A configured certificate is required",
                                )
                            } else {
                                ""
                            },
                            Icon::Lock,
                            (!matches!(security, WifiSecurity::Open | WifiSecurity::EnterpriseTls))
                                .then_some(Control::Focus(1)),
                        );
                        if !matches!(security, WifiSecurity::Open | WifiSecurity::EnterpriseTls) {
                            row.field = Some(1);
                        }
                        row
                    }
                    _ => Row::new(
                        tr("Se connecter", "Connect"),
                        tr(
                            "La connexion sera confirmée par le service",
                            "The service will confirm the connection",
                        ),
                        Icon::Check,
                        (ready && self.connectivity_submit_enabled()).then_some(Control::Submit),
                    ),
                });
            }
            Selection::Wifi(id) => {
                let Some(snapshot) = self.connections.wifi.as_ref() else {
                    return Some(self.connection_missing());
                };
                let Some(network) = snapshot.networks.iter().flatten().find(|n| n.bssid == id)
                else {
                    return Some(self.connection_missing());
                };
                let connected = snapshot.connected.is_some_and(|a| a.bssid == id);
                return Some(match index {
                    0 => Row::new(
                        ssid_text(network.ssid).as_str(),
                        crate::connectivity::wifi_security_label(network.security),
                        Icon::Wifi,
                        None,
                    ),
                    1 => {
                        let mut row = Row::new(
                            tr("Qualité du signal", "Signal quality"),
                            "",
                            Icon::Activity,
                            None,
                        );
                        let _ = write!(
                            row.detail,
                            "{} dBm · {} MHz",
                            network.signal_dbm, network.frequency_mhz
                        );
                        row
                    }
                    2 => Row::new(
                        tr("État", "State"),
                        if connected {
                            phase_label(Some(snapshot.status), self.language())
                        } else {
                            tr("Non connecté", "Not connected")
                        },
                        Icon::Shield,
                        None,
                    ),
                    _ => Row::new(
                        if connected {
                            tr("Se déconnecter", "Disconnect")
                        } else {
                            tr("Se connecter", "Connect")
                        },
                        "",
                        Icon::Wifi,
                        (ready
                            && snapshot.status.enabled
                            && snapshot.capabilities.supports(network.security))
                        .then_some(if connected {
                            Control::Request(Command::DisconnectWifi)
                        } else {
                            Control::JoinNetwork
                        }),
                    ),
                });
            }
            Selection::Profile(id) => {
                let Some(snapshot) = self.connections.wifi.as_ref() else {
                    return Some(self.connection_missing());
                };
                let Some(profile) = snapshot.profiles.iter().flatten().find(|p| p.id == id) else {
                    return Some(self.connection_missing());
                };
                let connected = snapshot
                    .connected
                    .is_some_and(|a| a.ssid == profile.ssid && a.security == profile.security);
                return Some(match index {
                    0 => Row::new(
                        ssid_text(Some(profile.ssid)).as_str(),
                        tr("Réseau enregistré", "Saved network"),
                        Icon::Wifi,
                        None,
                    ),
                    1 => {
                        let mut row = Row::new(
                            tr("Connexion automatique", "Auto-connect"),
                            "",
                            Icon::Refresh,
                            ready.then_some(Control::Request(Command::WifiAutoConnect(
                                id,
                                !profile.auto_connect,
                            ))),
                        );
                        row.checked = profile.auto_connect;
                        row
                    }
                    2 => Row::new(
                        tr("Adresse IP", "IP address"),
                        if profile.ipv4 == model::wifi::Ipv4Config::Automatic {
                            "DHCP"
                        } else {
                            tr("Configuration manuelle", "Manual configuration")
                        },
                        Icon::Settings,
                        None,
                    ),
                    3 => Row::new(
                        if connected {
                            tr("Se déconnecter", "Disconnect")
                        } else {
                            tr("Se connecter", "Connect")
                        },
                        "",
                        Icon::Wifi,
                        (ready && snapshot.status.enabled).then_some(Control::Request(
                            if connected {
                                Command::DisconnectWifi
                            } else {
                                Command::JoinSavedWifi(id)
                            },
                        )),
                    ),
                    _ => {
                        let mut row = Row::new(
                            tr("Oublier ce réseau", "Forget network"),
                            "",
                            Icon::Trash,
                            (ready && !connected)
                                .then_some(Control::Confirm(Command::ForgetWifi(id))),
                        );
                        row.destructive = true;
                        row
                    }
                });
            }
            Selection::Bluetooth(id) => return self.bluetooth_detail(id, index),
            Selection::List => {}
        }
        match screen.settings_page()? {
            P::Wifi => {
                let Some(s) = self
                    .connections
                    .wifi
                    .as_ref()
                    .filter(|s| s.capabilities.present)
                else {
                    return Some(self.connection_missing());
                };
                if index == 0 {
                    return Some(Row::new(
                        tr("Radio Wi-Fi", "Wi-Fi radio"),
                        phase_label(Some(s.status), self.language()),
                        Icon::Wifi,
                        ready.then_some(Control::Request(Command::SetEnabled(
                            Radio::Wifi,
                            !s.status.enabled,
                        ))),
                    ));
                }
                if index == 1 {
                    return Some(Row::new(
                        tr("Rechercher des réseaux", "Scan for networks"),
                        "",
                        Icon::Refresh,
                        (ready && s.status.enabled)
                            .then_some(Control::Request(Command::Scan(Radio::Wifi))),
                    ));
                }
                if index == 2 {
                    return Some(Row::new(
                        tr("Ajouter un réseau masqué", "Add hidden network"),
                        "",
                        Icon::Plus,
                        (ready && s.status.enabled).then_some(Control::AddNetwork),
                    ));
                }
                let offset = index - 3;
                let profiles = s.profiles.iter().flatten().count();
                if let Some(p) = s.profiles.iter().flatten().nth(offset) {
                    return Some(Row::new(
                        ssid_text(Some(p.ssid)).as_str(),
                        tr("Enregistré", "Saved"),
                        Icon::Star,
                        Some(Control::WifiProfile(p.id)),
                    ));
                }
                let offset = offset - profiles;
                if let Some(n) = s.networks.iter().flatten().nth(offset) {
                    let mut row = Row::new(
                        ssid_text(n.ssid).as_str(),
                        crate::connectivity::wifi_security_label(n.security),
                        Icon::Wifi,
                        Some(Control::Wifi(n.bssid)),
                    );
                    row.checked = s.connected.is_some_and(|a| a.bssid == n.bssid);
                    return Some(row);
                }
                Some(Row::new(
                    if s.truncated && offset >= s.networks.iter().flatten().count().max(1) {
                        tr("Résultats partiels", "Partial results")
                    } else {
                        tr("Aucun réseau détecté", "No networks found")
                    },
                    tr("Lancez une recherche pour actualiser", "Scan to refresh"),
                    Icon::Search,
                    None,
                ))
            }
            P::Bluetooth => {
                let Some(s) = self
                    .connections
                    .bluetooth
                    .as_ref()
                    .filter(|s| s.capabilities.present)
                else {
                    return Some(self.connection_missing());
                };
                if index == 0 {
                    return Some(Row::new(
                        tr("Radio Bluetooth", "Bluetooth radio"),
                        phase_label(Some(s.status), self.language()),
                        Icon::Bluetooth,
                        ready.then_some(Control::Request(Command::SetEnabled(
                            Radio::Bluetooth,
                            !s.status.enabled,
                        ))),
                    ));
                }
                if index == 1 {
                    return Some(Row::new(
                        tr("Rechercher des appareils", "Find devices"),
                        "",
                        Icon::Refresh,
                        (ready && s.status.enabled)
                            .then_some(Control::Request(Command::Scan(Radio::Bluetooth))),
                    ));
                }
                if let Some(peer) = s.peers.iter().flatten().nth(index - 2) {
                    let name = if gen_app_contract::Text::<64>::new(peer.name()).is_ok()
                        && !peer.name().is_empty()
                    {
                        peer.name()
                    } else {
                        tr("Appareil Bluetooth", "Bluetooth device")
                    };
                    let connected = s.connected.contains(&Some(peer.id));
                    let mut row = Row::new(
                        name,
                        if connected {
                            tr("Connecté", "Connected")
                        } else if peer.bonded {
                            tr("Appairé", "Paired")
                        } else {
                            tr("À proximité", "Nearby")
                        },
                        Icon::Bluetooth,
                        Some(Control::Bluetooth(peer.id)),
                    );
                    row.checked = connected;
                    return Some(row);
                }
                Some(Row::new(
                    if s.truncated {
                        tr("Résultats partiels", "Partial results")
                    } else {
                        tr("Aucun appareil détecté", "No devices found")
                    },
                    tr(
                        "Rendez l’appareil détectable puis relancez",
                        "Make the device discoverable, then scan",
                    ),
                    Icon::Search,
                    None,
                ))
            }
            P::Cellular => {
                let base = self.cellular_base_count();
                if index >= base {
                    return self.esim_root_row(index - base);
                }
                let Some(s) = self.connections.cellular.as_ref() else {
                    return Some(self.connection_missing());
                };
                if s.reconciliation_required {
                    if index == 0 {
                        return Some(Row::new(
                            tr("Reprise du modem requise", "Modem recovery required"),
                            tr(
                                "Réconcilier les opérations interrompues · aucun renvoi automatique",
                                "Reconcile interrupted operations · no automatic resend",
                            ),
                            Icon::Refresh,
                            self.connections
                                .pending
                                .is_none()
                                .then_some(Control::Request(Command::RecoverCellular)),
                        ));
                    }
                    index -= 1;
                }
                let Some(subscription) = s.subscriptions.iter().flatten().nth(index) else {
                    return Some(Row::new(
                        tr("Aucune SIM disponible", "No SIM available"),
                        tr(
                            "Un modem et une SIM configurés sont nécessaires",
                            "A configured modem and SIM are required",
                        ),
                        Icon::Wifi,
                        None,
                    ));
                };
                let mut row = Row::new(
                    "",
                    cellular_registration(subscription.registration, self.language()),
                    Icon::Wifi,
                    Some(Control::Subscription(subscription.id)),
                );
                match subscription.kind {
                    gen_app_contract::telephony::SimKind::Physical { slot } => {
                        let _ = write!(row.label, "SIM {}", u16::from(slot) + 1);
                    }
                    gen_app_contract::telephony::SimKind::Esim { slot, port } => {
                        let _ = write!(
                            row.label,
                            "eSIM {} · {}",
                            u16::from(slot) + 1,
                            u16::from(port) + 1
                        );
                    }
                }
                row.checked = subscription.registration.ordinary_service();
                Some(row)
            }
            P::Usb => {
                let Some(s) = self.connections.usb.as_ref() else {
                    return Some(self.connection_missing());
                };
                let Some(connection) = s.connection else {
                    return Some(Row::new(
                        tr("Aucun câble de données", "No data cable"),
                        tr(
                            "La prochaine connexion commencera en charge seule",
                            "The next connection starts in charge-only mode",
                        ),
                        Icon::Usb,
                        None,
                    ));
                };
                if index == 0 {
                    return Some(Row::new(
                        tr("Fonction active", "Active function"),
                        crate::connectivity::usb_mode_label(s.mode, self.language()),
                        Icon::Usb,
                        None,
                    ));
                }
                if index == 1 {
                    return Some(Row::new(
                        tr("Rôle USB", "USB role"),
                        match connection.data_role {
                            model::UsbDataRole::Device => tr("Périphérique", "Device"),
                            model::UsbDataRole::Host => {
                                tr("Hôte · accessoires", "Host · accessories")
                            }
                        },
                        Icon::Settings,
                        None,
                    ));
                }
                let mode = [
                    UsbMode::ChargeOnly,
                    UsbMode::SelectedFiles,
                    UsbMode::Tethering,
                    UsbMode::Accessories,
                    UsbMode::Developer,
                ][index - 2];
                let supported = s.capabilities.supports(mode);
                let command = Command::SetUsbMode {
                    attachment: connection.attachment,
                    mode,
                };
                let mut row = Row::new(
                    crate::connectivity::usb_mode_label(mode, self.language()),
                    if supported {
                        ""
                    } else {
                        tr("Non pris en charge", "Unsupported")
                    },
                    if mode == UsbMode::ChargeOnly {
                        Icon::Sun
                    } else {
                        Icon::Usb
                    },
                    (ready
                        && supported
                        && (s.unlocked || mode == UsbMode::ChargeOnly)
                        && s.mode != mode)
                        .then_some(if mode == UsbMode::ChargeOnly {
                            Control::Request(command)
                        } else {
                            Control::Confirm(command)
                        }),
                );
                row.checked = s.mode == mode;
                Some(row)
            }
            _ => None,
        }
    }
    fn cellular_detail(
        &self,
        id: gen_app_contract::telephony::SubscriptionId,
        index: usize,
    ) -> Option<Row> {
        use crate::connectivity::DefaultService;
        use gen_app_contract::telephony::SimState;
        let tr = |fr, en| self.language().choose(fr, en);
        let snapshot = self.connections.cellular.as_ref()?;
        let s = snapshot
            .subscriptions
            .iter()
            .flatten()
            .find(|s| s.id == id)?;
        let ready = self.connectivity_ready() && !snapshot.reconciliation_required;
        Some(match index {
            0 => Row::new(
                tr("Réseau opérateur", "Carrier network"),
                cellular_registration(s.registration, self.language()),
                Icon::Wifi,
                None,
            ),
            1 => {
                let mut row = Row::new(
                    tr("Activer cette ligne", "Enable this line"),
                    "",
                    Icon::Wifi,
                    ready.then_some(Control::Request(Command::SetCellularRadio {
                        id,
                        enabled: !s.radio_enabled,
                    })),
                );
                row.checked = s.radio_enabled;
                row
            }
            2 => Row::new(
                tr("État de la SIM", "SIM state"),
                match s.sim {
                    SimState::Unknown => tr("Lecture en cours", "Reading"),
                    SimState::PinRequired => tr("Code PIN requis", "PIN required"),
                    SimState::PukRequired => tr(
                        "Code PUK requis · contactez votre opérateur",
                        "PUK required · contact your carrier",
                    ),
                    SimState::Ready => tr("Prête", "Ready"),
                    SimState::PermanentlyBlocked => tr(
                        "Carte bloquée · contactez votre opérateur",
                        "Card blocked · contact your carrier",
                    ),
                },
                Icon::Lock,
                (ready && matches!(s.sim, SimState::PinRequired | SimState::PukRequired))
                    .then_some(Control::UnlockSim(id)),
            ),
            3..=5 => {
                let (kind, selected, title, supported) = match index {
                    3 => (
                        DefaultService::Voice,
                        snapshot.default_voice,
                        tr("Ligne pour les appels", "Voice line"),
                        s.capabilities.voice,
                    ),
                    4 => (
                        DefaultService::Sms,
                        snapshot.default_sms,
                        tr("Ligne pour les SMS", "SMS line"),
                        s.capabilities.sms,
                    ),
                    _ => (
                        DefaultService::Data,
                        snapshot.default_data,
                        tr("Ligne pour les données", "Data line"),
                        true,
                    ),
                };
                let mut row = Row::new(
                    title,
                    if supported {
                        ""
                    } else {
                        tr("Non pris en charge", "Unsupported")
                    },
                    Icon::Check,
                    (ready && supported && selected != Some(id))
                        .then_some(Control::Request(Command::SetCellularDefault { id, kind })),
                );
                row.checked = selected == Some(id);
                row
            }
            _ => Row::new(
                tr("Services opérateur", "Carrier services"),
                if s.capabilities.ims {
                    tr(
                        "Profil IMS disponible · activation selon opérateur",
                        "IMS profile available · carrier activation required",
                    )
                } else {
                    tr(
                        "IMS indisponible sur ce périphérique",
                        "IMS unavailable on this device",
                    )
                },
                Icon::Shield,
                None,
            ),
        })
    }
    fn connection_missing(&self) -> Row {
        Row::new(
            self.language()
                .choose("Service indisponible", "Service unavailable"),
            self.language().choose(
                "Le périphérique ne fournit pas encore ce service",
                "This device does not provide this service yet",
            ),
            Icon::Shield,
            None,
        )
    }
    fn bluetooth_detail(&self, id: model::PeerId, index: usize) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        let s = self.connections.bluetooth.as_ref()?;
        let peer = s.peers.iter().flatten().find(|p| p.id == id)?;
        let name =
            if gen_app_contract::Text::<64>::new(peer.name()).is_ok() && !peer.name().is_empty() {
                peer.name()
            } else {
                tr("Appareil Bluetooth", "Bluetooth device")
            };
        if let Some(challenge) = s.pairing.filter(|p| p.peer == id && !p.answered) {
            let confirm = |response| {
                Control::Request(Command::ConfirmBluetooth {
                    peer: id,
                    challenge: challenge.challenge,
                    response,
                })
            };
            return Some(match index {
                0 => Row::new(
                    tr("Vérifier l’appareil", "Verify device"),
                    name,
                    Icon::Shield,
                    None,
                ),
                1 => {
                    let mut row =
                        Row::new(tr("Code d’appairage", "Pairing code"), "", Icon::Lock, None);
                    match challenge.method {
                        PairingMethod::NumericComparison(code)
                        | PairingMethod::PasskeyDisplay(code) => {
                            let _ = write!(row.detail, "{code:06}");
                        }
                        PairingMethod::PasskeyEntry => {
                            let _ = row
                                .detail
                                .write_str(tr("Saisie du code requise", "Passkey entry required"));
                            row.action = Some(Action::Connectivity(Control::EnterPasskey(id)));
                        }
                        PairingMethod::Consent => {
                            let _ = row.detail.write_str(tr(
                                "Vérifiez l’identité de l’appareil",
                                "Verify the device identity",
                            ));
                        }
                    }
                    row
                }
                2 => Row::new(
                    tr("Les codes correspondent", "Codes match"),
                    "",
                    Icon::Check,
                    (self.connections.pending.is_none()
                        && matches!(
                            challenge.method,
                            PairingMethod::NumericComparison(_) | PairingMethod::Consent
                        ))
                    .then_some(confirm(PairingResponse::Accept)),
                ),
                _ => Row::new(
                    tr("Refuser l’appairage", "Reject pairing"),
                    "",
                    Icon::Close,
                    self.connections
                        .pending
                        .is_none()
                        .then_some(confirm(PairingResponse::Reject)),
                ),
            });
        }
        let connected = s.connected.contains(&Some(id));
        let ready = self.connectivity_ready() && s.status.enabled;
        Some(match index {
            0 => Row::new(
                name,
                if peer.bonded {
                    tr("Appareil enregistré", "Saved device")
                } else {
                    tr("Nouvel appareil", "New device")
                },
                Icon::Bluetooth,
                None,
            ),
            1 => Row::new(
                tr("Connexion", "Connection"),
                if connected {
                    tr("Connecté", "Connected")
                } else {
                    tr("Non connecté", "Not connected")
                },
                Icon::Activity,
                None,
            ),
            2 => Row::new(
                if connected {
                    tr("Déconnecter", "Disconnect")
                } else if peer.bonded {
                    tr("Connecter", "Connect")
                } else {
                    tr("Appairer", "Pair")
                },
                "",
                Icon::Bluetooth,
                ready.then_some(Control::Request(if connected {
                    Command::DisconnectBluetooth(id)
                } else if peer.bonded {
                    Command::ConnectBluetooth(id)
                } else {
                    Command::PairBluetooth(id)
                })),
            ),
            _ => {
                let mut row = Row::new(
                    tr("Oublier cet appareil", "Forget device"),
                    "",
                    Icon::Trash,
                    (ready && peer.bonded && !connected)
                        .then_some(Control::Confirm(Command::ForgetBluetooth(id))),
                );
                row.destructive = true;
                row
            }
        })
    }
}

fn cellular_registration(
    registration: gen_app_contract::telephony::Registration,
    lang: gen_system::locale::Language,
) -> &'static str {
    use gen_app_contract::telephony::Registration as R;
    let (fr, en) = match registration {
        R::Unknown => ("État inconnu", "Unknown state"),
        R::Offline => ("Hors réseau", "Offline"),
        R::Searching => ("Recherche du réseau…", "Searching for network…"),
        R::Denied => ("Inscription refusée", "Registration denied"),
        R::Home => ("Connecté au réseau", "Registered on network"),
        R::Roaming => ("Itinérance", "Roaming"),
        R::EmergencyOnly => ("Appels d’urgence uniquement", "Emergency calls only"),
    };
    lang.choose(fr, en)
}
