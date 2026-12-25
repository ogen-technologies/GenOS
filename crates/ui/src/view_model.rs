//! Read-only presentation of authoritative policy. Never infer sensor activity
//! from permission state: the current prototype has no physical sensor drivers.
use crate::theme::*;
use gen_policy::{App, EventKind, Mode, Reason, Resource};
use gen_shell::Shell;
pub fn resource_name(resource: Resource) -> &'static str {
    match resource {
        Resource::LocationApproximate => "Position approchée",
        Resource::LocationPrecise => "Position précise",
        Resource::CameraFront => "Caméra avant",
        Resource::CameraRear => "Caméra arrière",
        Resource::Microphone => "Microphone",
        Resource::Wifi => "Wi-Fi",
        Resource::Cellular => "Réseau mobile",
        Resource::Bluetooth => "Bluetooth",
        Resource::Contacts => "Contacts",
        Resource::FilesRead => "Lire les fichiers",
        Resource::FilesWrite => "Écrire les fichiers",
        Resource::ClipboardRead => "Lire le presse-papier",
        Resource::ClipboardWrite => "Écrire le presse-papier",
        Resource::DataShare => "Partage de données",
        Resource::Motion => "Mouvement",
        Resource::Usb => "Données USB",
        Resource::Internet => "Internet",
        Resource::Calls => "Passer des appels",
        Resource::CallHistory => "Historique des appels",
        Resource::MessagesRead => "Lire les messages",
        Resource::MessagesSend => "Envoyer des messages",
        Resource::Notifications => "Publier des notifications",
    }
}
pub fn app_status(shell: &Shell, app: App, resource: Resource, now: u64) -> (&'static str, u32) {
    match shell.policy().blocked_reason(app, resource, now) {
        None => (
            match shell.policy().rule(app, resource).mode {
                Mode::Once => "1 usage disponible",
                Mode::Foreground => "Premier plan",
                _ => "Autorisé",
            },
            MINT,
        ),
        Some(Reason::KillSwitch) => ("Coupure globale", RED),
        Some(Reason::Locked) => ("Session fermée", MUTED),
        Some(Reason::Expired) => ("Autorisation expirée", AMBER),
        Some(Reason::Exhausted) => ("Usage consommé", AMBER),
        Some(Reason::Background) => ("En arrière-plan", MUTED),
        Some(Reason::ClockRollback) => ("Horloge invalide", RED),
        _ => ("Accès refusé", SECONDARY),
    }
}
pub fn event(kind: EventKind) -> (&'static str, u32) {
    match kind {
        EventKind::AccessAllowed => ("Accès autorisé", MINT),
        EventKind::AccessDenied(_) => ("Accès refusé", RED),
        EventKind::ShareAllowed => ("Partage autorisé", MINT),
        EventKind::ShareDenied(_) => ("Partage refusé", RED),
        EventKind::RuleChanged(_) => ("Autorisation modifiée", LAVENDER),
        EventKind::EmergencyStop => ("Tous les accès coupés", RED),
        EventKind::Locked => ("Session fermée", SECONDARY),
        EventKind::Unlocked => ("Session ouverte", MINT),
        EventKind::KillEnabled => ("Coupure activée", RED),
        EventKind::KillDisabled => ("Coupure levée", MINT),
        EventKind::ForegroundChanged => ("Application sélectionnée", SECONDARY),
        EventKind::ShareGranted { .. } => ("Règle de partage créée", LAVENDER),
        EventKind::ShareRevoked => ("Partage révoqué", AMBER),
        EventKind::ClockFault => ("Anomalie de l’horloge", RED),
    }
}
pub fn feedback(message: &str) -> &'static str {
    match message {
        "ACCES REFUSE" | "APPLICATION : ACCES REFUSE" => {
            "Accès refusé. Vos règles restent actives."
        }
        "APPLICATION : PILOTE ABSENT" | "REGLE OK / PILOTE ABSENT" => {
            "Ce capteur n’a pas encore de pilote."
        }
        "NOTE ENREGISTREE EN RAM" => "Note enregistrée en mémoire.",
        "APPLICATION EL0 TERMINEE" => "Application exécutée dans son espace isolé.",
        "ARRET GLOBAL ACTIVE" => "Tous les accès ont été coupés.",
        "APPLICATION EL0 INTERROMPUE" => "Application interrompue. Système disponible.",
        "PARTAGE AUTORISE / TEXTE" => "Message transmis au destinataire autorisé.",
        "MESSAGE RECU" => "Message reçu.",
        "COMMANDE INVALIDE" => "Cette commande n’est pas reconnue.",
        "APPLICATION : ERREUR DE SERVICE" => "Le service n’a pas pu terminer l’opération.",
        _ => "Vos préférences ont été appliquées.",
    }
}
