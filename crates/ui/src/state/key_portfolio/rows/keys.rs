//! Wallet keys rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_list_row(&self, index: usize) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        let p = &self.key_portfolio.projection;
        if !p.available {
            if self.portfolio_can_begin() && index == 1 {
                return Some(Row::new(
                    tr("Configurer cet appareil", "Set up this device"),
                    tr(
                        "Associer ce coffre local à votre compte OGEN.",
                        "Enroll this local vault with your OGEN account.",
                    ),
                    Icon::Plus,
                    Some(Control::AddDevice),
                ));
            }
            let index = index - usize::from(self.portfolio_can_begin() && index > 1);
            return match index {
                0 => Some(Row::new(
                    "OGEN CLOUD",
                    tr(
                        "Connectez votre compte pour gérer vos clés.",
                        "Sign in to manage your keys.",
                    ),
                    Icon::Cloud,
                    Some(Control::Connect),
                )),
                1 => Some(self.portfolio_refresh_row(Control::Refresh)),
                2 => Some(Row::new(
                    tr(
                        "Vos clés restent dans votre coffre",
                        "Your keys stay in your vault",
                    ),
                    tr(
                        "Aucun secret n’est présenté dans cette vue.",
                        "No secret material is presented in this view.",
                    ),
                    Icon::Lock,
                    None,
                )),
                _ => None,
            };
        }
        let model::Page::Keys(page) = &p.page else {
            return None;
        };
        let n = page.items.iter().flatten().count();
        if let Some(key) = page.items.iter().flatten().nth(index) {
            return Some(self.portfolio_key_summary(key, Control::Open(key.id)));
        }
        let mut extra = index - n;
        if page.next.is_some() {
            if extra == 4 {
                return Some(
                    self.portfolio_next_row(Control::Next, tr("Clés suivantes", "More keys")),
                );
            }
            if extra > 4 {
                extra -= 1;
            }
        }
        match extra {
            0 => Some(self.portfolio_refresh_row(Control::Refresh)),
            1..=3 => {
                let algorithm = [
                    model::Algorithm::MlKem768,
                    model::Algorithm::MlDsa65,
                    model::Algorithm::XgenK512,
                ][extra - 1];
                Some(Row::new(
                    tr("Créer une clé", "Create key"),
                    algorithm.label(),
                    Icon::Plus,
                    Some(Control::Create(algorithm)),
                ))
            }
            4 => Some(Row::new(
                tr("Historique du portefeuille", "Portfolio history"),
                tr(
                    "Événements, acteurs et chaîne vérifiée localement.",
                    "Events, actors and locally verified chain.",
                ),
                Icon::Activity,
                Some(Control::History),
            )),
            5 => Some(Row::new(
                tr("Appareils autorisés", "Authorized devices"),
                tr(
                    "Consulter, ajouter ou révoquer un appareil.",
                    "Review, add or revoke a device.",
                ),
                Icon::People,
                Some(Control::Devices),
            )),
            6 => Some(Row::new(
                tr("Secours personnel", "Personal recovery"),
                match p.recovery {
                    Some(r) if r.verified_local => tr(
                        "Kit relu et vérifié sur cet appareil.",
                        "Kit read back and verified on this device.",
                    ),
                    Some(_) => tr(
                        "Kit préparé · vérification encore nécessaire.",
                        "Kit prepared · verification still required.",
                    ),
                    None => tr(
                        "Vérifier la couverture et préparer votre secours.",
                        "Review coverage and prepare personal recovery.",
                    ),
                },
                Icon::Shield,
                Some(Control::Recovery),
            )),
            7 => Some(Row::new(
                tr("Protection de bout en bout", "End-to-end protection"),
                tr(
                    "Matériau privé local · enveloppes scellées sur le cloud.",
                    "Private material stays local · cloud envelopes are sealed.",
                ),
                Icon::Lock,
                None,
            )),
            8 if p.pending_mutation && p.error.is_none() => Some(Row::new(
                tr("Opération à réconcilier", "Operation needs reconciliation"),
                tr(
                    "Confirmer uniquement le renvoi de la demande conservée.",
                    "Confirm only resubmission of the retained operation.",
                ),
                Icon::Refresh,
                Some(Control::Retry),
            )),
            _ => None,
        }
    }
    pub(super) fn portfolio_key_summary(&self, key: &model::Key, control: Control) -> Row {
        let mut detail = Formatted::default();
        let _ = write!(
            detail,
            "{} · v{} · {}",
            key.algorithm.label(),
            key.version,
            self.portfolio_key_state(key.state)
        );
        Row::new(
            key.label.as_str(),
            detail.as_str(),
            Icon::Shield,
            Some(control),
        )
    }
    pub(super) fn portfolio_key_state(&self, state: model::State) -> &'static str {
        match state {
            model::State::Active => self.language().choose("Active", "Active"),
            model::State::Revoked => self.language().choose("Révoquée", "Revoked"),
        }
    }
    pub(super) fn portfolio_key_row(
        &self,
        index: usize,
        id: [u8; 32],
        version: u16,
    ) -> Option<Row> {
        let key = self.portfolio_key(id, version)?;
        let tr = |fr, en| self.language().choose(fr, en);
        let head = version == 0;
        let active = head && key.state == model::State::Active;
        if index == 0 {
            return Some(Row::new(
                key.label.as_str(),
                key.algorithm.label(),
                Icon::Shield,
                None,
            ));
        }
        if index == 1 {
            return Some(match key.local {
                model::LocalKeyState::Available => Row::new(
                    tr("Disponible dans ce profil", "Available in this profile"),
                    tr(
                        "Matériau local vérifié par le service.",
                        "Local key material verified by the service.",
                    ),
                    Icon::Check,
                    None,
                ),
                model::LocalKeyState::Absent => Row::new(
                    tr("Importer dans ce profil", "Import into this profile"),
                    tr(
                        "Absent localement · uniquement les enveloppes autorisées.",
                        "Absent locally · only authorized envelopes can be imported.",
                    ),
                    Icon::Share,
                    (active && key.importable).then_some(Control::ImportKey),
                ),
                model::LocalKeyState::Unknown => Row::new(
                    tr(
                        "Disponibilité locale non vérifiée",
                        "Local availability not verified",
                    ),
                    tr(
                        "Les métadonnées seules ne prouvent pas une clé utilisable.",
                        "Metadata alone does not prove a usable key.",
                    ),
                    Icon::Lock,
                    None,
                ),
            });
        }
        let mut i = index - 2;
        if active {
            if i == 0 {
                return Some(Row::new(
                    tr("Autoriser sur un appareil", "Authorize on a device"),
                    tr(
                        "Choisir un destinataire puis comparer son empreinte.",
                        "Choose a recipient, then compare its fingerprint.",
                    ),
                    Icon::People,
                    Some(Control::Receivers),
                ));
            }
            i -= 1;
        }
        if head {
            if i == 0 {
                return Some(Row::new(
                    tr("Toutes les versions", "All versions"),
                    tr(
                        "Consulter les états et enveloppes antérieurs.",
                        "Review earlier states and envelope revisions.",
                    ),
                    Icon::Activity,
                    Some(Control::Versions(id)),
                ));
            }
            i -= 1;
        }
        let mut text = Formatted::default();
        match i {
            0 | 1 => Some(self.portfolio_digest_row(
                tr("Empreinte de clé", "Key fingerprint"),
                &key.fingerprint,
                i,
            )),
            2 => {
                let _ = write!(
                    text,
                    "v{} · {}",
                    key.version,
                    self.portfolio_key_state(key.state)
                );
                Some(Row::new(
                    tr("Version historique et état", "History version and status"),
                    text.as_str(),
                    Icon::Activity,
                    None,
                ))
            }
            3 => {
                let _ = write!(
                    text,
                    "{} v{} · {} v{}",
                    tr("Matériau", "Material"),
                    key.material_version,
                    tr("enveloppe", "envelope"),
                    key.envelope_revision
                );
                Some(Row::new(
                    tr("Versions cryptographiques", "Cryptographic versions"),
                    text.as_str(),
                    Icon::Lock,
                    None,
                ))
            }
            4 => {
                let _ = write!(text, "{}", key.recipients);
                Some(Row::new(
                    tr("Destinataires autorisés", "Authorized recipients"),
                    text.as_str(),
                    Icon::Share,
                    None,
                ))
            }
            5 => Some(self.portfolio_date_row(
                tr("Début de validité", "Valid from"),
                key.not_before,
                tr("Dès la création", "From creation"),
            )),
            6 => Some(self.portfolio_date_row(
                tr("Expiration", "Expiry"),
                key.expires_at,
                tr("Sans échéance", "No expiry"),
            )),
            7 => Some(Row::new(
                tr("Export privé du matériau", "Private key material export"),
                if key.exportable {
                    tr(
                        "Autorisé par la politique de cette clé.",
                        "Allowed by this key’s policy.",
                    )
                } else {
                    tr(
                        "Interdit · l’autorisation d’enveloppes reste distincte.",
                        "Forbidden · envelope authorization is a separate policy.",
                    )
                },
                Icon::Lock,
                None,
            )),
            8 if active => Some(Row::new(
                tr("Renouveler la clé", "Rotate key"),
                tr(
                    "Créer un nouveau matériau après confirmation.",
                    "Create new key material after confirmation.",
                ),
                Icon::Refresh,
                Some(Control::Rotate),
            )),
            9 if active => Some(
                Row::new(
                    tr("Révoquer la clé", "Revoke key"),
                    tr("Interdire les nouvelles utilisations.", "Prevent new use."),
                    Icon::Close,
                    Some(Control::Revoke),
                )
                .destructive(),
            ),
            _ => None,
        }
    }
}
