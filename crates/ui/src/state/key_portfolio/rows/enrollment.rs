//! Wallet enrollment rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_enrollment_row(&self, index: usize) -> Option<Row> {
        let model::Page::Enrollment(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let tr = |fr, en| self.language().choose(fr, en);
        match index {
            0 => Some(Row::new(
                page.label.as_str(),
                match page.state {
                    model::EnrollmentState::AwaitingApproval => tr(
                        "En attente d’un appareil de confiance.",
                        "Waiting for a trusted device.",
                    ),
                    model::EnrollmentState::Review => tr(
                        "Comparer les empreintes avant d’approuver.",
                        "Compare fingerprints before approval.",
                    ),
                    model::EnrollmentState::Approved => tr(
                        "Approuvé · terminer sur le nouvel appareil.",
                        "Approved · finish on the new device.",
                    ),
                    model::EnrollmentState::Complete => {
                        tr("Appareil ajouté au compte.", "Device added to the account.")
                    }
                },
                Icon::People,
                None,
            )),
            1 | 2 => {
                let address = page.address.as_str();
                let mut split = address.len().min(43);
                while !address.is_char_boundary(split) {
                    split -= 1;
                }
                let part = if index == 1 {
                    &address[..split]
                } else {
                    &address[split..]
                };
                Some(Row::new(
                    tr("Compte destinataire", "Target account"),
                    part,
                    Icon::Cloud,
                    None,
                ))
            }
            3 => Some(Row::new(
                tr("Code de la demande", "Request code"),
                page.code.as_str(),
                Icon::Check,
                None,
            )),
            4 | 5 => Some(self.portfolio_digest_row(
                tr("Identité du nouvel appareil", "New device identity"),
                &page.device,
                index - 4,
            )),
            6 | 7 => Some(self.portfolio_digest_row(
                tr("Clé de réception", "Receiving key"),
                &page.receiving_fingerprint,
                index - 6,
            )),
            8 => Some(self.portfolio_date_row(
                tr("Expiration de la demande", "Request expiry"),
                page.expires_at,
                tr("Échéance indisponible", "Expiry unavailable"),
            )),
            9 => Some(match page.state {
                model::EnrollmentState::Review => Row::new(
                    tr(
                        "Empreintes comparées · approuver",
                        "Fingerprints compared · approve",
                    ),
                    tr(
                        "Vous confirmerez le code et l’appareil exacts.",
                        "Confirm this exact code and device.",
                    ),
                    Icon::Check,
                    Some(Control::ApproveEnrollment),
                ),
                model::EnrollmentState::Complete => Row::new(
                    tr("Voir les appareils", "Review devices"),
                    "",
                    Icon::People,
                    Some(Control::Devices),
                ),
                _ => Row::new(
                    tr("Vérifier l’approbation", "Check approval"),
                    tr(
                        "Actualisation manuelle · aucune attente en arrière-plan UI.",
                        "Manual refresh · no UI background polling.",
                    ),
                    Icon::Refresh,
                    Some(Control::PollEnrollment),
                ),
            }),
            _ => None,
        }
    }
    pub(super) fn portfolio_form_row(&self, index: usize, form: Form) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        let begin = form == Form::Begin;
        if index == 0 {
            return Some(Row::new(
                if begin {
                    tr("Configurer cet appareil", "Set up this device")
                } else {
                    tr("Approuver un appareil", "Approve a device")
                },
                if begin {
                    tr(
                        "Indiquez votre compte et un nom reconnaissable.",
                        "Enter your account and a recognizable device name.",
                    )
                } else {
                    tr(
                        "Recopiez le code du nouvel appareil.",
                        "Enter the code shown on the new device.",
                    )
                },
                Icon::People,
                None,
            ));
        }
        if index == 1 || begin && index == 2 {
            let field = if index == 1 { 0 } else { 1 };
            let mut row = Row::new(
                if field == 1 {
                    tr("Adresse du compte OGEN", "OGEN account address")
                } else if begin {
                    tr("Nom de cet appareil", "Device name")
                } else {
                    tr(
                        "Code de 32 caractères hexadécimaux",
                        "32-character hexadecimal code",
                    )
                },
                "",
                if field == 1 { Icon::Cloud } else { Icon::Note },
                Some(Control::Focus(field)),
            );
            row.input = Some(field);
            return Some(row);
        }
        match index - if begin { 3 } else { 2 } {
            0 => Some(Row::new(
                if begin {
                    tr("Créer la demande", "Create request")
                } else {
                    tr("Examiner la demande", "Review request")
                },
                tr(
                    "Aucun appareil n’est approuvé sans comparaison.",
                    "No device is approved without comparison.",
                ),
                Icon::Check,
                self.portfolio_form_valid()
                    .then_some(Control::SubmitEnrollment),
            )),
            1 => Some(Row::new(
                tr(
                    "Appareil de confiance nécessaire",
                    "Trusted device required",
                ),
                tr(
                    "Le code seul ne donne aucun accès à vos clés.",
                    "The code alone grants no access to your keys.",
                ),
                Icon::Lock,
                None,
            )),
            _ => None,
        }
    }
}
