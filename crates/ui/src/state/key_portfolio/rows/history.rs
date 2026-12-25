//! Wallet history rows; private metadata only.
use super::*;
impl UiState {
    pub(super) fn portfolio_history_row(&self, index: usize) -> Option<Row> {
        let model::Page::History(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let tr = |fr, en| self.language().choose(fr, en);
        if index == 0 {
            let mut detail = Formatted::default();
            let _ = write!(
                detail,
                "{} {} · {} {}",
                tr("Séquence", "Sequence"),
                page.verified_to.sequence,
                tr("révision", "revision"),
                page.verified_to.revision
            );
            return Some(Row::new(
                tr(
                    "Journal relié au témoin local",
                    "Journal linked to the local pin",
                ),
                detail.as_str(),
                Icon::Check,
                None,
            ));
        }
        let n = page.items.iter().flatten().count();
        if let Some(entry) = page.items.iter().flatten().nth(index - 1) {
            let mut detail = Formatted::default();
            let _ = write!(detail, "#{} · ", entry.sequence);
            date(&mut detail, entry.at);
            return Some(Row::new(
                self.portfolio_audit_event(entry.event),
                detail.as_str(),
                Icon::Activity,
                Some(Control::OpenAudit(entry.sequence)),
            ));
        }
        if n == 0 && index == 1 {
            return Some(Row::new(
                tr("Aucun événement", "No event"),
                tr(
                    "Ce portefeuille ne contient pas encore d’historique.",
                    "This portfolio has no history yet.",
                ),
                Icon::Activity,
                None,
            ));
        }
        match index - n.max(1) - 1 {
            0 => Some(Row::new(
                tr("Vérification locale", "Local verification"),
                tr(
                    "Chaîne vérifiée · aucune attestation externe implicite.",
                    "Verified chain · no implied external attestation.",
                ),
                Icon::Shield,
                None,
            )),
            1 => Some(self.portfolio_refresh_row(Control::Reload)),
            2 if page.next.is_some() => Some(self.portfolio_next_row(
                Control::NextHistory,
                tr("Événements suivants", "More events"),
            )),
            _ => None,
        }
    }
    pub(super) fn portfolio_audit_event(&self, event: model::AuditEvent) -> &'static str {
        let tr = |fr, en| self.language().choose(fr, en);
        match event {
            model::AuditEvent::Created => tr("Clé créée", "Key created"),
            model::AuditEvent::Rotated => tr("Matériau renouvelé", "Key material rotated"),
            model::AuditEvent::Revoked => tr("Clé révoquée", "Key revoked"),
            model::AuditEvent::Rewrapped => tr("Enveloppe renouvelée", "Envelope rewrapped"),
            model::AuditEvent::Migrated => tr("Clé migrée", "Key migrated"),
            model::AuditEvent::EnvelopeRead => tr("Enveloppe consultée", "Envelope read"),
        }
    }
    pub(super) fn portfolio_audit_row(&self, index: usize, sequence: u64) -> Option<Row> {
        let model::Page::History(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        let entry = page
            .items
            .iter()
            .flatten()
            .find(|e| e.sequence == sequence)?;
        let tr = |fr, en| self.language().choose(fr, en);
        match index {
            0 => Some(self.portfolio_date_row(
                self.portfolio_audit_event(entry.event),
                entry.at,
                tr("Date non fournie", "Date unavailable"),
            )),
            1 => {
                let mut detail = Formatted::default();
                let _ = write!(
                    detail,
                    "#{} · {} {}",
                    entry.sequence,
                    tr("révision", "revision"),
                    entry.revision
                );
                Some(Row::new(
                    tr("Position dans le journal", "Position in the journal"),
                    detail.as_str(),
                    Icon::Activity,
                    None,
                ))
            }
            2 | 3 => Some(entry.key.map_or_else(
                || {
                    Row::new(
                        tr("Portée", "Scope"),
                        tr("Opération du portefeuille", "Portfolio operation"),
                        Icon::Shield,
                        None,
                    )
                },
                |id| {
                    self.portfolio_digest_row(
                        tr("Identifiant de la clé", "Key identifier"),
                        &id,
                        index - 2,
                    )
                },
            )),
            4 | 5 => Some(self.portfolio_digest_row(
                tr("Acteur de l’opération", "Operation actor"),
                &entry.actor,
                index - 4,
            )),
            6 | 7 => Some(self.portfolio_digest_row(
                tr("Empreinte de l’événement", "Event hash"),
                &entry.hash,
                index - 6,
            )),
            8 => Some(Row::new(
                tr("Journal vérifié localement", "Locally verified journal"),
                tr(
                    "Vérifiez les empreintes depuis un appareil de confiance.",
                    "Compare fingerprints on a trusted device.",
                ),
                Icon::Check,
                None,
            )),
            _ => None,
        }
    }
    pub(super) fn portfolio_versions_row(&self, index: usize, id: [u8; 32]) -> Option<Row> {
        let model::Page::Versions(page) = &self.key_portfolio.projection.page else {
            return None;
        };
        if page.key != id {
            return None;
        }
        let tr = |fr, en| self.language().choose(fr, en);
        if index == 0 {
            return Some(Row::new(
                tr("Versions de la clé", "Key versions"),
                tr(
                    "Matériau, enveloppe et état de chaque version.",
                    "Material, envelope and status for each version.",
                ),
                Icon::Activity,
                None,
            ));
        }
        let n = page.items.iter().flatten().count();
        if let Some(key) = page.items.iter().flatten().nth(index - 1) {
            return Some(self.portfolio_key_summary(
                key,
                Control::OpenVersion {
                    id,
                    version: key.version,
                },
            ));
        }
        if n == 0 && index == 1 {
            return Some(Row::new(
                tr("Aucune version disponible", "No version available"),
                tr(
                    "Actualisez pour relire le journal de cette clé.",
                    "Refresh to read this key’s history again.",
                ),
                Icon::Activity,
                None,
            ));
        }
        match index - n.max(1) - 1 {
            0 => Some(self.portfolio_refresh_row(Control::Reload)),
            1 if page.next.is_some() => Some(self.portfolio_next_row(
                Control::NextVersions,
                tr("Versions suivantes", "More versions"),
            )),
            _ => None,
        }
    }
}
