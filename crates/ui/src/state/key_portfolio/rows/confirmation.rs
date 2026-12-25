//! Wallet confirmation rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_confirmation_row(&self, index: usize) -> Option<Row> {
        use model::Command;
        let command = self.key_portfolio.confirmation?;
        let tr = |fr, en| self.language().choose(fr, en);
        if let Command::ShareKey {
            id,
            version,
            device,
            device_epoch,
            receiving_fingerprint,
        } = command
        {
            return match index {
                0 => Some(Row::new(
                    tr("Autoriser une seule clé", "Authorize one key"),
                    tr(
                        "Comparer le destinataire et sa clé avant de confirmer.",
                        "Compare the recipient and its key before confirming.",
                    ),
                    Icon::Shield,
                    None,
                )),
                1 | 2 => Some(self.portfolio_digest_row(
                    tr("Appareil destinataire", "Recipient device"),
                    &device,
                    index - 1,
                )),
                3 | 4 => Some(self.portfolio_digest_row(
                    tr("Clé de réception", "Receiving key"),
                    &receiving_fingerprint,
                    index - 3,
                )),
                5 | 6 => Some(self.portfolio_digest_row(
                    tr("Clé à autoriser", "Key to authorize"),
                    &id,
                    index - 5,
                )),
                7 => {
                    let mut detail = Formatted::default();
                    let _ = write!(
                        detail,
                        "v{version} · {} {device_epoch}",
                        tr("époque appareil", "device epoch")
                    );
                    Some(Row::new(
                        tr("Consentement strictement lié", "Strictly bound consent"),
                        detail.as_str(),
                        Icon::Lock,
                        None,
                    ))
                }
                8 => Some(Row::new(
                    tr("Confirmer l’autorisation", "Confirm authorization"),
                    tr(
                        "La clé conserve son empreinte et son matériau.",
                        "The key retains its fingerprint and material.",
                    ),
                    Icon::Check,
                    Some(Control::Confirm),
                )),
                9 => Some(Row::new(
                    tr("Annuler", "Cancel"),
                    "",
                    Icon::Close,
                    Some(Control::Back),
                )),
                _ => None,
            };
        }
        let approval = matches!(command, Command::ApproveEnrollment { .. });
        if index == 0 {
            let reason = match command {
                Command::Rotate { .. } => tr(
                    "Créer une nouvelle version de matériau.",
                    "Create a new key-material version.",
                ),
                Command::ImportKey { .. } => tr(
                    "Importer uniquement une enveloppe déjà autorisée.",
                    "Import only an already authorized envelope.",
                ),
                Command::Revoke { .. } => tr(
                    "Interdire les nouvelles utilisations de cette clé.",
                    "Prevent new use of this key.",
                ),
                Command::RevokeDevice { .. } => tr(
                    "Invalider les autorisations de cet appareil.",
                    "Invalidate this device’s permissions.",
                ),
                Command::RevokeRecovery { .. } => tr(
                    "Retirer l’accès cloud de ce kit de secours.",
                    "Remove this recovery kit’s cloud access.",
                ),
                Command::ActivateRecovery { .. } => tr(
                    "Activer le kit dont les clés requises sont couvertes.",
                    "Activate the kit covering all required keys.",
                ),
                Command::AbandonRecovery { .. } => tr(
                    "Effacer uniquement ce kit local non vérifié.",
                    "Erase only this unverified local kit.",
                ),
                Command::ApproveEnrollment { .. } => tr(
                    "Autoriser l’identité et le code examinés.",
                    "Authorize the reviewed identity and code.",
                ),
                Command::RetryPending => tr(
                    "Renvoyer uniquement la demande exacte conservée.",
                    "Resubmit only the exact retained request.",
                ),
                _ => tr(
                    "Générer une nouvelle clé dans votre coffre.",
                    "Generate a new key in your vault.",
                ),
            };
            return Some(Row::new(
                tr("Confirmation requise", "Confirmation required"),
                reason,
                Icon::Shield,
                None,
            ));
        }
        if index < 3 + usize::from(approval) {
            if let Command::ApproveEnrollment { code, device } = command {
                return Some(if index == 1 {
                    Row::new(
                        tr("Code de la demande", "Request code"),
                        code.as_str(),
                        Icon::Check,
                        None,
                    )
                } else {
                    self.portfolio_digest_row(
                        tr("Appareil à autoriser", "Device to authorize"),
                        &device,
                        index - 2,
                    )
                });
            }
            let identity = match command {
                Command::Rotate { id, .. }
                | Command::Revoke { id, .. }
                | Command::ImportKey { id, .. }
                | Command::RevokeDevice { id, .. } => Some(id),
                Command::RevokeRecovery { digest, .. }
                | Command::ActivateRecovery { digest, .. }
                | Command::AbandonRecovery { digest } => Some(digest),
                _ => None,
            };
            if let Some(id) = identity {
                return Some(self.portfolio_digest_row(
                    tr("Identité de la cible", "Target identity"),
                    &id,
                    index - 1,
                ));
            }
            return Some(match (index, command) {
                (1, Command::Create(algorithm)) => Row::new(
                    tr("Algorithme", "Algorithm"),
                    algorithm.label(),
                    Icon::Lock,
                    None,
                ),
                (1, Command::RetryPending) => Row::new(
                    tr("Aucune nouvelle clé générée", "No new key generated"),
                    tr(
                        "Identifiant et octets de l’opération restent inchangés.",
                        "The operation ID and bytes remain unchanged.",
                    ),
                    Icon::Refresh,
                    None,
                ),
                _ => Row::new(
                    tr("Révision observée", "Observed revision"),
                    tr(
                        "Le service refuse toute cible devenue obsolète.",
                        "The service rejects a target that became stale.",
                    ),
                    Icon::Activity,
                    None,
                ),
            });
        }
        match index - usize::from(approval) {
            3 => {
                let mut detail = Formatted::default();
                match command {
                    Command::Rotate { version, .. }
                    | Command::Revoke { version, .. }
                    | Command::ImportKey { version, .. } => {
                        let _ = write!(
                            detail,
                            "{} v{}",
                            tr("Version actuelle", "Current version"),
                            version
                        );
                    }
                    Command::RevokeDevice { epoch, .. } => {
                        let _ = write!(
                            detail,
                            "{} {}",
                            tr("Époque d’autorisation", "Authorization epoch"),
                            epoch
                        );
                    }
                    Command::RevokeRecovery { epoch, .. }
                    | Command::ActivateRecovery { epoch, .. } => {
                        let _ = write!(
                            detail,
                            "{} {}",
                            tr("Époque du secours", "Recovery epoch"),
                            epoch
                        );
                    }
                    _ => {
                        let _ = write!(
                            detail,
                            "{}",
                            tr(
                                "Aucune modification avant validation du service.",
                                "No change before service confirmation."
                            )
                        );
                    }
                }
                Some(Row::new(
                    tr(
                        "Validation liée à votre choix",
                        "Validation bound to your choice",
                    ),
                    detail.as_str(),
                    Icon::Lock,
                    None,
                ))
            }
            4 => {
                let row = Row::new(
                    tr("Confirmer", "Confirm"),
                    "",
                    Icon::Check,
                    Some(Control::Confirm),
                );
                Some(
                    if matches!(
                        command,
                        Command::Revoke { .. }
                            | Command::RevokeDevice { .. }
                            | Command::RevokeRecovery { .. }
                            | Command::AbandonRecovery { .. }
                    ) {
                        row.destructive()
                    } else {
                        row
                    },
                )
            }
            5 => Some(Row::new(
                tr("Annuler", "Cancel"),
                "",
                Icon::Close,
                Some(Control::Back),
            )),
            _ => None,
        }
    }
}
