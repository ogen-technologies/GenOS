//! Wallet devices rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_devices_row(&self, index: usize) -> Option<Row> {
        let model::Page::Devices(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let tr = |fr, en| self.language().choose(fr, en);
        let n = page.items.iter().flatten().count();
        if n == 0 && index == 0 {
            return Some(Row::new(
                tr("Aucun appareil autorisé", "No authorized device"),
                tr(
                    "Ajoutez un appareil ou actualisez la liste.",
                    "Add a device or refresh this list.",
                ),
                Icon::People,
                None,
            ));
        }
        if let Some(device) = page.items.iter().flatten().nth(index) {
            return Some(Row::new(
                device.label.as_str(),
                self.portfolio_device_state(device),
                Icon::Shield,
                Some(Control::OpenDevice(device.id)),
            ));
        }
        match index - n.max(1) {
            0 => Some(Row::new(
                tr("Configurer cet appareil", "Set up this device"),
                tr(
                    "Créer une demande liée à votre compte.",
                    "Create a request bound to your account.",
                ),
                Icon::Plus,
                Some(Control::AddDevice),
            )),
            1 => Some(Row::new(
                tr("Approuver un autre appareil", "Approve another device"),
                tr(
                    "Saisir son code puis comparer les empreintes.",
                    "Enter its code, then compare fingerprints.",
                ),
                Icon::Check,
                Some(Control::ReviewDevice),
            )),
            2 => Some(self.portfolio_refresh_row(Control::Reload)),
            3 if page.next.is_some() => Some(self.portfolio_next_row(
                Control::NextDevices,
                tr("Appareils suivants", "More devices"),
            )),
            _ => None,
        }
    }
    pub(super) fn portfolio_device_state(&self, device: &model::Device) -> &'static str {
        let tr = |fr, en| self.language().choose(fr, en);
        if !device.active {
            tr("Révoqué", "Revoked")
        } else if device.current {
            tr("Cet appareil · autorisé", "This device · authorized")
        } else {
            tr("Autorisé", "Authorized")
        }
    }
    pub(super) fn portfolio_device_row(&self, index: usize, id: [u8; 32]) -> Option<Row> {
        let device = self.portfolio_device(id)?;
        let tr = |fr, en| self.language().choose(fr, en);
        match index {
            0 => Some(Row::new(
                device.label.as_str(),
                self.portfolio_device_state(device),
                Icon::People,
                None,
            )),
            1 | 2 => Some(self.portfolio_digest_row(
                tr("Identité de l’appareil", "Device identity"),
                &device.id,
                index - 1,
            )),
            3 => Some(Row::new(
                tr("Preuve d’identité", "Identity proof"),
                match device.strength {
                    model::IdentityStrength::DeviceKey => tr(
                        "Possession vérifiée de la clé d’appareil.",
                        "Verified possession of the device key.",
                    ),
                    model::IdentityStrength::Preprovisioned => tr(
                        "Identité préconfigurée · preuve distincte.",
                        "Preprovisioned identity · distinct trust proof.",
                    ),
                },
                Icon::Shield,
                None,
            )),
            4 => {
                let mut detail = Formatted::default();
                let _ = write!(detail, "{}", device.epoch);
                Some(Row::new(
                    tr("Époque d’autorisation", "Authorization epoch"),
                    detail.as_str(),
                    Icon::Activity,
                    None,
                ))
            }
            5 => Some(Row::new(
                tr("Accès de cet appareil", "Device access"),
                if device.current {
                    tr(
                        "La révocation du périphérique courant est protégée.",
                        "Revocation of the current device is protected.",
                    )
                } else {
                    tr(
                        "La révocation invalide ses autorisations et sessions.",
                        "Revocation invalidates its permissions and sessions.",
                    )
                },
                Icon::Lock,
                None,
            )),
            6 if device.active && !device.current => Some(
                Row::new(
                    tr("Révoquer cet appareil", "Revoke this device"),
                    tr(
                        "Confirmation liée à l’époque affichée.",
                        "Confirmation is bound to the observed epoch.",
                    ),
                    Icon::Close,
                    Some(Control::RevokeDevice(id)),
                )
                .destructive(),
            ),
            6 => Some(self.portfolio_refresh_row(Control::Reload)),
            _ => None,
        }
    }
    pub(super) fn portfolio_receivers_row(&self, index: usize) -> Option<Row> {
        let model::Page::Receivers(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let tr = |fr, en| self.language().choose(fr, en);
        if index == 0 {
            let mut detail = Formatted::default();
            let _ = write!(
                detail,
                "v{} · {}",
                page.version,
                tr(
                    "Choisissez un appareil de confiance.",
                    "Choose a trusted device."
                )
            );
            return Some(Row::new(
                tr("Destinataires de cette clé", "Recipients for this key"),
                detail.as_str(),
                Icon::People,
                None,
            ));
        }
        let n = page.devices.items.iter().flatten().count();
        if let Some(device) = page.devices.items.iter().flatten().nth(index - 1) {
            return Some(Row::new(
                device.label.as_str(),
                self.portfolio_device_state(device),
                Icon::Shield,
                Some(Control::OpenReceiver(device.id)),
            ));
        }
        if n == 0 && index == 1 {
            return Some(Row::new(
                tr(
                    "Aucun destinataire sur cette page",
                    "No recipient on this page",
                ),
                tr(
                    "Ajoutez d’abord un appareil au même compte.",
                    "First add a device to the same account.",
                ),
                Icon::People,
                None,
            ));
        }
        match index - n.max(1) - 1 {
            0 => Some(self.portfolio_refresh_row(Control::Reload)),
            1 if page.devices.next.is_some() => Some(self.portfolio_next_row(
                Control::NextReceivers,
                tr("Destinataires suivants", "More recipients"),
            )),
            _ => None,
        }
    }
    pub(super) fn portfolio_receiver_row(&self, index: usize, id: [u8; 32]) -> Option<Row> {
        let model::Page::Receivers(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let device = page
            .devices
            .items
            .iter()
            .flatten()
            .find(|device| device.id == id)?;
        let tr = |fr, en| self.language().choose(fr, en);
        match index {
            0 => Some(Row::new(
                device.label.as_str(),
                self.portfolio_device_state(device),
                Icon::People,
                None,
            )),
            1 | 2 => Some(self.portfolio_digest_row(
                tr("Identité du destinataire", "Recipient identity"),
                &device.id,
                index - 1,
            )),
            3 | 4 => Some(device.receiving_fingerprint.map_or_else(
                || {
                    Row::new(
                        tr("Clé de réception indisponible", "Receiving key unavailable"),
                        tr(
                            "Aucun partage autorisé sans empreinte vérifiée.",
                            "Sharing requires a verified receiving fingerprint.",
                        ),
                        Icon::Lock,
                        None,
                    )
                },
                |fp| {
                    self.portfolio_digest_row(
                        tr("Clé de réception", "Receiving key"),
                        &fp,
                        index - 3,
                    )
                },
            )),
            5 => {
                let mut detail = Formatted::default();
                let _ = write!(
                    detail,
                    "{} v{} · {} {}",
                    tr("Clé", "Key"),
                    page.version,
                    tr("époque appareil", "device epoch"),
                    device.epoch
                );
                Some(Row::new(
                    tr("Autorisation observée", "Observed authorization"),
                    detail.as_str(),
                    Icon::Activity,
                    None,
                ))
            }
            6 | 7 => Some(self.portfolio_digest_row(
                tr("Clé à autoriser", "Key to authorize"),
                &page.key,
                index - 6,
            )),
            8 if device.active && !device.current && device.receiving_fingerprint.is_some() => {
                Some(Row::new(
                    tr("Autoriser cette clé", "Authorize this key"),
                    tr(
                        "Confirmer l’identité et l’empreinte de réception.",
                        "Confirm identity and receiving fingerprint.",
                    ),
                    Icon::Share,
                    Some(Control::ShareKey),
                ))
            }
            8 => Some(Row::new(
                tr("Autorisation indisponible", "Authorization unavailable"),
                if device.current {
                    tr(
                        "Le profil courant utilise l’import explicite de la fiche.",
                        "Use the key’s explicit import for the current profile.",
                    )
                } else {
                    tr(
                        "L’appareil doit être actif et sa clé vérifiée.",
                        "The device must be active with a verified receiving key.",
                    )
                },
                Icon::Lock,
                None,
            )),
            _ => None,
        }
    }
}
