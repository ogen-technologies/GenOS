//! Wallet recovery rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_recovery_row(&self, index: usize) -> Option<Row> {
        let model::Page::Recovery(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let tr = |fr, en| self.language().choose(fr, en);
        let mut detail = Formatted::default();
        match index {
            0 => {
                return Some(Row::new(
                    tr("Secours personnel", "Personal recovery"),
                    match page.local {
                        Some(local) if local.verified_local => tr(
                            "Kit local relu et vérifié.",
                            "Local kit read back and verified.",
                        ),
                        Some(_) => tr(
                            "Préparé · non vérifié indépendamment.",
                            "Prepared · not independently verified.",
                        ),
                        None => tr("Aucun kit local conservé.", "No local kit retained."),
                    },
                    Icon::Shield,
                    None,
                ));
            }
            1 => {
                let _ = write!(
                    detail,
                    "{} / {} {}",
                    page.covered_keys,
                    page.active_keys,
                    tr("clés actives couvertes", "active keys covered")
                );
                return Some(Row::new(
                    tr("Couverture du secours", "Recovery coverage"),
                    detail.as_str(),
                    Icon::Check,
                    None,
                ));
            }
            2 => {
                let _ = write!(
                    detail,
                    "{} · {} {}",
                    if page.server_active {
                        tr("Actif", "Active")
                    } else {
                        tr("Inactif", "Inactive")
                    },
                    tr("époque", "epoch"),
                    page.server_epoch
                );
                return Some(Row::new(
                    tr("Ancre enregistrée sur le cloud", "Cloud recovery anchor"),
                    detail.as_str(),
                    Icon::Cloud,
                    None,
                ));
            }
            3 => {
                let _ = write!(
                    detail,
                    "{} {}",
                    page.active_keys.saturating_sub(page.covered_keys),
                    tr("clés actives sans secours", "active keys without recovery")
                );
                return Some(Row::new(
                    tr(
                        "Protection restant à compléter",
                        "Protection still to complete",
                    ),
                    detail.as_str(),
                    Icon::Lock,
                    None,
                ));
            }
            _ => {}
        }
        let mut i = index - 4;
        if let Some(local) = page.local {
            if i < 2 {
                return Some(self.portfolio_digest_row(
                    tr("Empreinte du kit local", "Local kit fingerprint"),
                    &local.kit_digest,
                    i,
                ));
            }
            if i < 4 {
                return Some(self.portfolio_digest_row(
                    tr("Ancre du propriétaire", "Owner anchor"),
                    &local.owner_anchor,
                    i - 2,
                ));
            }
            i -= 4;
        }
        if page.server_active {
            if i < 2 {
                return Some(self.portfolio_digest_row(
                    tr("Kit enregistré sur le cloud", "Cloud-registered kit"),
                    &page.server_digest,
                    i,
                ));
            }
            if i < 4 {
                return Some(self.portfolio_digest_row(
                    tr("Ancre enregistrée", "Registered owner anchor"),
                    &page.server_anchor,
                    i - 2,
                ));
            }
            i -= 4;
        }
        if page.pending_epoch > 0 {
            if i == 0 {
                let _ = write!(
                    detail,
                    "{} {} · {} / {}",
                    tr("Époque préparée", "Prepared epoch"),
                    page.pending_epoch,
                    page.pending_covered_keys,
                    page.required_keys
                );
                return Some(Row::new(
                    tr(
                        "Prochain kit · couverture requise",
                        "Next kit · required coverage",
                    ),
                    detail.as_str(),
                    Icon::Shield,
                    None,
                ));
            }
            if i < 3 {
                return Some(self.portfolio_digest_row(
                    tr("Empreinte du prochain kit", "Next kit fingerprint"),
                    &page.pending_digest,
                    i - 1,
                ));
            }
            if i == 3 {
                let admitted = recovery_activatable(page);
                return Some(Row::new(
                    tr("Activer le prochain kit", "Activate next kit"),
                    if admitted {
                        tr(
                            "Toutes les clés requises sont couvertes · confirmer.",
                            "All required keys are covered · confirm activation.",
                        )
                    } else {
                        tr(
                            "Le compagnon doit terminer la couverture requise.",
                            "The companion must complete required coverage.",
                        )
                    },
                    Icon::Check,
                    admitted.then_some(Control::ActivateRecovery),
                ));
            }
            i -= 4;
        }
        if i == 0 {
            return Some(Row::new(
                tr(
                    "Préparer et conserver le secours",
                    "Prepare and keep recovery",
                ),
                match page.media {
                    model::MediaAvailability::Unavailable => tr(
                        "Compagnon PC requis · pas de support d’échange admis.",
                        "PC companion required · no admitted exchange medium.",
                    ),
                    model::MediaAvailability::Ready => tr(
                        "Support admis · consulter la procédure de sauvegarde.",
                        "Admitted medium · review the backup procedure.",
                    ),
                },
                Icon::Share,
                Some(Control::RecoveryHelp),
            ));
        }
        if i == 1 {
            return Some(self.portfolio_refresh_row(Control::Reload));
        }
        i -= 2;
        if page.server_active {
            if i == 0 {
                return Some(
                    Row::new(
                        tr("Révoquer le secours cloud", "Revoke cloud recovery"),
                        tr(
                            "Le kit correspondant perdra son accès aux enveloppes.",
                            "This kit will lose access to cloud envelopes.",
                        ),
                        Icon::Close,
                        Some(Control::RevokeRecovery),
                    )
                    .destructive(),
                );
            }
            i -= 1;
        }
        if recovery_abandonable(page) && i == 0 {
            return Some(
                Row::new(
                    tr("Abandonner le kit préparé", "Abandon prepared kit"),
                    tr(
                        "Seulement ce kit non vérifié et non publié.",
                        "Only this unverified, unpublished kit.",
                    ),
                    Icon::Trash,
                    Some(Control::AbandonRecovery),
                )
                .destructive(),
            );
        }
        None
    }
    pub(super) fn portfolio_recovery_help_row(&self, index: usize) -> Option<Row> {
        let tr = |fr, en| self.language().choose(fr, en);
        match index {
            0 => Some(Row::new(
                tr("Compagnon de secours OGEN", "OGEN recovery companion"),
                tr(
                    "Utilisez un PC de confiance et le même compte.",
                    "Use a trusted PC and the same account.",
                ),
                Icon::Cloud,
                None,
            )),
            1 => Some(Row::new(
                tr("1 · Préparer le kit", "1 · Prepare the kit"),
                tr(
                    "Créer le kit depuis le compagnon natif du PC.",
                    "Create the kit in the native PC companion.",
                ),
                Icon::Plus,
                None,
            )),
            2 => Some(Row::new(
                tr(
                    "2 · Exporter sur votre support",
                    "2 · Export to your medium",
                ),
                tr(
                    "Conserver le fichier scellé hors de cet appareil.",
                    "Keep the sealed file outside this device.",
                ),
                Icon::Share,
                None,
            )),
            3 => Some(Row::new(
                tr("3 · Relire et vérifier", "3 · Read back and verify"),
                tr(
                    "Importer depuis une session indépendante du compagnon.",
                    "Import from an independent companion session.",
                ),
                Icon::Check,
                None,
            )),
            4 => Some(Row::new(
                tr(
                    "Aucune exportation effectuée ici",
                    "No export is performed here",
                ),
                tr(
                    "Cette vue ne simule ni fichier ni validation du support.",
                    "This view does not simulate files or media verification.",
                ),
                Icon::Lock,
                None,
            )),
            _ => None,
        }
    }
}
