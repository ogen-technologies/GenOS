//! One explicit user action owns one durable service-issued identity.
use super::*;
use gen_app_contract::telephony_request::{IntentPhase as P, IntentStatus, Request};

fn renewable(phase: P) -> bool {
    matches!(
        phase,
        P::Submitted | P::Delivered | P::Failed | P::Ended | P::Missed
    )
}
fn status(value: Result<Option<IntentStatus>, AppError>) -> &'static str {
    match value {
        Ok(None) => "Demande préparée · prête à transmettre",
        Ok(Some(value)) => match value.phase {
            P::Queued | P::Intent => "Demande enregistrée · en attente",
            P::InFlight => "Transmission en cours · brouillon conservé",
            P::Submitted => "Transmis à l’opérateur · livraison non confirmée",
            P::Delivered => "Livraison confirmée",
            P::Failed => "Échec confirmé · aucune relance automatique",
            P::Unknown => "Résultat inconnu · vérifier l’historique avant toute nouvelle action",
            P::Ringing => "Appel en sonnerie",
            P::Active => "Appel actif",
            P::Ended => "Appel terminé",
            P::Missed => "Appel manqué",
        },
        Err(AppError::Denied | AppError::Locked) => "Accès refusé dans Confidentialité",
        Err(AppError::StaleInstance) => "Réservation expirée · préparez une nouvelle demande",
        Err(AppError::Busy) => "Vérification de la demande · brouillon conservé",
        Err(_) => "État indisponible · aucune nouvelle transmission",
    }
}
pub(super) fn availability(
    model: &Model,
    services: &mut impl Services,
) -> (bool, bool, &'static str) {
    let Some(intent) = model.intent else {
        return (true, false, "");
    };
    let fact = services.telephony_intent_status(intent);
    (
        matches!(fact, Ok(None)),
        fact.as_ref()
            .is_ok_and(|v| v.is_some_and(|v| renewable(v.phase)))
            || matches!(fact, Err(AppError::StaleInstance)),
        status(fact),
    )
}
pub(super) fn submit(
    kind: Kind,
    model: &mut Model,
    services: &mut impl Services,
    request: &Request,
) -> &'static str {
    if let Some(intent) = model.intent {
        let fact = services.telephony_intent_status(intent);
        if !matches!(fact, Ok(None)) {
            return status(fact);
        }
    } else {
        let intent = match services.telephony_intent() {
            Ok(id) => id,
            Err(error) => return status(Err(error)),
        };
        model.intent = Some(intent);
    }
    // Persist even on retry of a reserved token: the preceding write may have
    // failed. No admission is allowed merely because the token exists in RAM.
    if model.save(kind, services).is_err() {
        return "Enregistrement impossible · demande non transmise";
    }
    let Some(intent) = model.intent else {
        return "Demande indisponible";
    };
    match services.telephony_submit_intent(intent, request) {
        Ok(_) => "Demande transmise au service",
        Err(error) => status(Err(error)),
    }
}
pub(super) fn new_action(
    kind: Kind,
    model: &mut Model,
    services: &mut impl Services,
) -> &'static str {
    let Some(intent) = model.intent else {
        return "";
    };
    let fact = services.telephony_intent_status(intent);
    if !(fact
        .as_ref()
        .is_ok_and(|v| v.is_some_and(|v| renewable(v.phase)))
        || matches!(fact, Err(AppError::StaleInstance)))
    {
        return status(fact);
    }
    let _ = services.telephony_cancel_intent(intent);
    model.intent = None;
    if model.save(kind, services).is_err() {
        return "Enregistrement impossible";
    }
    "Nouvelle demande préparée · confirmez pour transmettre"
}
