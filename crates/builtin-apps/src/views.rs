//! App composition stays in EL0; Gen-UIX materials and input belong to the OS.
use super::*;
use gen_app_contract::system::Language;
use gen_uix::{Bounds as B, Surface, Symbol, TextStyle as T, Tone, View};
mod atlas;
mod camera;
mod contacts;
mod messages;
mod notes;
mod phone;
pub(super) mod reflow;

pub(super) fn unavailable_into(
    kind: Kind,
    message: &str,
    context: Presentation,
    scene: &mut AppScene,
) {
    let language = context.system.language;
    let mut v = View::new(scene, language.app(kind.id().name()));
    v.surface(B::new(24, 96, 432, 304), Surface::Glass);
    v.symbol(B::new(208, 144, 64, 64), Symbol::Lock, Tone::Quiet);
    v.text(
        B::new(48, 240, 384, 72),
        language.app(message),
        T::BodyCenter,
    );
    let _ = v.finish();
    context.finish(kind, scene);
}
pub(super) fn scene_into(
    kind: Kind,
    model: &Model,
    status: &str,
    context: Presentation,
    submission: (bool, bool),
    scene: &mut AppScene,
) {
    let (message_can_send, can_renew) = submission;
    let language = context.system.language;
    let mut v = View::new(scene, language.app(kind.id().name()));
    match kind {
        Kind::Phone => phone::view(&mut v, model, language, message_can_send, can_renew),
        Kind::Contacts => contacts::view(
            &mut v,
            model,
            language,
            context
                .system
                .allows(gen_app_contract::system::Feature::SaveContact),
        ),
        Kind::Notes => notes::view(&mut v, model, language, context.system.account),
        Kind::Messages => messages::view(
            &mut v,
            model,
            language,
            context
                .system
                .allows(gen_app_contract::system::Feature::PersistentData),
            message_can_send,
            can_renew,
        ),
        Kind::Camera => camera::view(&mut v, model, language, context.system.account),
        Kind::Atlas => atlas::view(&mut v, language, context.system.account),
    }
    if !status.is_empty() {
        v.text_id(
            60000,
            B::new(24, 606, 432, 30).bottom(),
            language.app(status),
            T::Status,
        );
    }
    if v.finish().is_err() {
        unavailable_into(kind, "Interface indisponible", context, scene);
    }
}
