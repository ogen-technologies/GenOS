//! Embedded application logic, independent of supervisor, hardware and renderer.
//! The EL0 adapter only receives ordinary SDK services, like installed packages.
#![no_std]
#![forbid(unsafe_code)]
mod model;
mod telephony;
mod views;
use gen_app_contract::{scene::*, *};
use model::{Model, ModelServices};

pub trait Services {
    fn viewport(&self) -> Option<ViewportMetrics> {
        None
    }
    fn scroll_offset(&self) -> u32 {
        0
    }
    fn context(&self) -> gen_app_contract::system::SystemContext {
        Default::default()
    }
    fn read(&mut self, bytes: &mut [u8]) -> Result<usize, AppError>;
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError>;
    fn resource(&mut self, resource: Resource) -> Result<(), AppError>;
    fn telephony_intent(&mut self) -> Result<telephony_request::IntentId, AppError> {
        Err(AppError::Unsupported)
    }
    fn telephony_submit_intent(
        &mut self,
        _intent: telephony_request::IntentId,
        _request: &telephony_request::Request,
    ) -> Result<u64, AppError> {
        Err(AppError::Unsupported)
    }
    fn telephony_cancel_intent(
        &mut self,
        _intent: telephony_request::IntentId,
    ) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
    fn telephony_intent_status(
        &mut self,
        _intent: telephony_request::IntentId,
    ) -> Result<Option<telephony_request::IntentStatus>, AppError> {
        Err(AppError::Unsupported)
    }
    // Legacy implementations remain source-compatible but are never consulted
    // for a production send: absence of intent support fails closed.
    fn telephony_submit(&mut self, _request: &telephony_request::Request) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
    fn telephony_pending(
        &mut self,
        _request: &telephony_request::Request,
    ) -> Result<bool, AppError> {
        Err(AppError::Unsupported)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    Atlas,
    Camera,
    Notes,
    Phone,
    Contacts,
    Messages,
}
impl Kind {
    /// Trusted entry argument is the immutable built-in principal index.
    pub fn from_entry(value: u64) -> Option<Self> {
        Some(match value {
            0 => Self::Atlas,
            1 => Self::Camera,
            2 => Self::Notes,
            3 => Self::Phone,
            4 => Self::Contacts,
            5 => Self::Messages,
            _ => return None,
        })
    }
    pub const fn id(self) -> AppId {
        match self {
            Self::Atlas => AppId::Atlas,
            Self::Camera => AppId::Camera,
            Self::Notes => AppId::Notes,
            Self::Phone => AppId::Phone,
            Self::Contacts => AppId::Contacts,
            Self::Messages => AppId::Messages,
        }
    }
}

/// One owned draft slot survives Back and resident eviction. A saved record
/// is not a pending draft; opening another contact cannot replace unsaved work.
fn contact_draft(model: &Model) -> bool {
    model.selected.map_or_else(
        || model.draft.iter().any(|field| !field.is_empty()),
        |index| model.contacts[index] != model.draft,
    )
}

#[derive(Clone, Copy)]
struct Presentation {
    system: gen_app_contract::system::SystemContext,
    viewport: Option<ViewportMetrics>,
    scroll: u32,
}
impl Presentation {
    fn finish(self, kind: Kind, scene: &mut AppScene) {
        if let Some(viewport) = self.viewport
            && views::reflow::apply(kind, scene, viewport, self.scroll).is_err()
        {
            // A malformed host request never exposes a partially reflowed scene.
            scene.clear();
            scene.viewport = Some(viewport);
        }
    }
}
/// Each invocation reconstructs bounded state through private storage, so
/// resident eviction cannot discard an editor or dial string.
pub fn handle(kind: Kind, event: AppEvent, services: &mut impl Services) -> AppScene {
    let mut scene = AppScene::default();
    handle_into(kind, event, services, &mut scene);
    scene
}
/// The native adapter lends its only scene buffer. Document scratch and view
/// composition never introduce another AppScene-sized stack frame.
pub fn handle_into(
    kind: Kind,
    event: AppEvent,
    services: &mut impl Services,
    scene: &mut AppScene,
) {
    // Carry only public layout metadata through document loading. An outer
    // AppScene-sized return buffer would overlap Model::load's private scratch
    // on EL0's guarded 16 KiB stack. Reflow uses the existing composed scene.
    let context = Presentation {
        system: services.context(),
        viewport: services.viewport(),
        scroll: services.scroll_offset(),
    };
    let mut model = model::empty_model();
    if model.load_into(kind, services).is_err() {
        views::unavailable_into(kind, "Données privées inaccessibles", context, scene);
        return;
    }
    let previous_mode = model.mode;
    let mut status = "";
    let mut changed = false;
    let previous_draft = model.draft;
    match event {
        AppEvent::Back if kind == Kind::Contacts && model.mode != 0 => {
            model.mode = if model.mode == 2 { 1 } else { 0 };
            changed = true;
        }
        AppEvent::TextChanged(id, text) => {
            if kind == Kind::Contacts && model.mode != 1 {
                routed_scene_into(
                    kind,
                    &model,
                    "",
                    context,
                    (previous_mode, event),
                    (false, false),
                    scene,
                );
                return;
            }
            let field = match (kind, id) {
                (Kind::Notes, 1) => Some(0),
                (Kind::Phone, 1) | (Kind::Contacts | Kind::Messages, 2) => Some(1),
                (Kind::Contacts | Kind::Messages, 1) => Some(0),
                _ => None,
            };
            if let Some(field) = field {
                let is_number = (kind == Kind::Phone)
                    || (kind == Kind::Contacts && field == 1)
                    || (kind == Kind::Messages && field == 0);
                if !is_number || number(text.as_str()) {
                    model.draft[field] = text;
                    changed = true;
                } else {
                    status = "Numéro invalide";
                }
            }
        }
        AppEvent::Activate(id) => match kind {
            Kind::Phone => match id {
                10..=21 => {
                    let digit = b"123456789*0#"[(id - 10) as usize];
                    let old = model.draft[1].as_str().as_bytes();
                    if old.len() < 32 {
                        let mut bytes = [0; 96];
                        bytes[..old.len()].copy_from_slice(old);
                        bytes[old.len()] = digit;
                        model.draft[1] =
                            Text::new(core::str::from_utf8(&bytes[..old.len() + 1]).unwrap_or(""))
                                .unwrap_or_default();
                        changed = true;
                    }
                }
                22 => {
                    let s = model.draft[1].as_str();
                    model.draft[1] = Text::new(&s[..s.len().saturating_sub(1)]).unwrap_or_default();
                    changed = true;
                }
                23 if !destination(model.draft[1].as_str()) => {
                    status = "Saisissez un numéro valide"
                }
                23 => {
                    status = match Text::new(model.draft[1].as_str()) {
                        Ok(number) => telephony::submit(
                            kind,
                            &mut model,
                            services,
                            &telephony_request::Request::Dial { number },
                        ),
                        Err(_) => "Saisissez un numéro valide",
                    };
                }
                31 => {
                    status = telephony::new_action(kind, &mut model, services);
                }
                24 => {
                    let s = model.draft[1].as_str();
                    if !s.starts_with('+') && s.len() < 32 {
                        let mut bytes = [0; 96];
                        bytes[0] = b'+';
                        bytes[1..s.len() + 1].copy_from_slice(s.as_bytes());
                        model.draft[1] =
                            Text::new(core::str::from_utf8(&bytes[..s.len() + 1]).unwrap_or(""))
                                .unwrap_or_default();
                        changed = true;
                    }
                }
                _ => {}
            },
            Kind::Contacts => match id {
                30 if !services
                    .context()
                    .allows(gen_app_contract::system::Feature::SaveContact) =>
                {
                    status = "Stockage privé indisponible · profil temporaire";
                }
                30 if model.mode == 1 => {
                    if model.draft[0].as_str().trim().is_empty()
                        || !destination(model.draft[1].as_str())
                    {
                        status = "Nom et numéro requis";
                    } else if let Some(index) = model
                        .selected
                        .or_else(|| model.contacts.iter().position(|c| c[0].is_empty()))
                    {
                        model.contacts[index] = model.draft;
                        model.selected = Some(index);
                        model.mode = 0;
                        changed = true;
                        status = "Contact enregistré";
                    } else {
                        status = "Carnet plein (8 contacts)";
                    }
                }
                31 if model.mode == 0 => {
                    if !contact_draft(&model) {
                        model.selected = None;
                        model.draft = [Text::EMPTY; 2];
                    }
                    model.mode = 1;
                    changed = true;
                }
                32 if model.mode == 1 && model.selected.is_some() => {
                    model.mode = 2;
                    changed = true;
                }
                33 if model.mode == 1 => {
                    model.mode = 0;
                    changed = true;
                }
                34 if model.mode == 2 => {
                    model.mode = 1;
                    changed = true;
                }
                35 if model.mode == 2 => {
                    if let Some(index) = model.selected.take() {
                        model.contacts[index] = [Text::EMPTY; 2];
                        model.draft = [Text::EMPTY; 2];
                        model.mode = 0;
                        changed = true;
                        status = "Contact supprimé";
                    }
                }
                40..=47 if model.mode == 0 => {
                    let i = (id - 40) as usize;
                    if contact_draft(&model) && model.selected != Some(i) {
                        status = "Reprenez le brouillon avant de changer de contact";
                    } else if !model.contacts[i][0].is_empty() {
                        if !contact_draft(&model) {
                            model.draft = model.contacts[i];
                        }
                        model.selected = Some(i);
                        model.mode = 1;
                        changed = true;
                    }
                }
                _ => {}
            },
            Kind::Messages if id == 31 => {
                status = telephony::new_action(kind, &mut model, services);
            }
            Kind::Messages if id == 30 => {
                status = if !destination(model.draft[0].as_str())
                    || model.draft[1].as_str().trim().is_empty()
                {
                    "Destinataire et message requis"
                } else {
                    match (
                        Text::new(model.draft[0].as_str()),
                        Text::new(model.draft[1].as_str()),
                    ) {
                        (Ok(number), Ok(text)) => telephony::submit(
                            kind,
                            &mut model,
                            services,
                            &telephony_request::Request::Sms { number, text },
                        ),
                        _ => "Destinataire et message requis",
                    }
                };
            }
            Kind::Camera if id == 30 => {
                status = access(
                    services,
                    if model.mode == 0 {
                        Resource::CameraRear
                    } else {
                        Resource::CameraFront
                    },
                    "Pilote caméra indisponible",
                )
            }
            Kind::Camera if id == 31 => {
                model.mode = 1 - model.mode;
                changed = true;
            }
            Kind::Atlas if matches!(id, 30 | 31) => {
                status = access(
                    services,
                    if id == 30 {
                        Resource::LocationApproximate
                    } else {
                        Resource::LocationPrecise
                    },
                    "Localisation indisponible",
                )
            }
            _ => {}
        },
        _ => {}
    }
    if changed && previous_draft != model.draft && matches!(kind, Kind::Phone | Kind::Messages) {
        // Editing establishes a new explicit draft, not a retry of the prior action.
        if let Some(intent) = model.intent {
            let _ = services.telephony_cancel_intent(intent);
        }
        model.intent = None;
    }
    if changed && model.save(kind, services).is_err() {
        // Do not display a successful mutation if the private write failed.
        views::unavailable_into(kind, "Enregistrement impossible", context, scene);
        return;
    }
    let mut can_renew = false;
    let message_can_send = if matches!(kind, Kind::Phone | Kind::Messages) {
        let (can_send, renew, fact) = telephony::availability(&model, services);
        can_renew = renew;
        if status.is_empty() {
            status = fact;
        }
        can_send
            && if kind == Kind::Phone {
                destination(model.draft[1].as_str())
            } else {
                destination(model.draft[0].as_str()) && !model.draft[1].as_str().trim().is_empty()
            }
    } else {
        false
    };
    routed_scene_into(
        kind,
        &model,
        status,
        context,
        (previous_mode, event),
        (message_can_send, can_renew),
        scene,
    )
}
fn routed_scene_into(
    kind: Kind,
    model: &Model,
    status: &str,
    context: Presentation,
    route: (u8, AppEvent),
    submission: (bool, bool),
    scene: &mut AppScene,
) {
    let (previous_mode, event) = route;
    views::scene_into(kind, model, status, context, submission, scene);
    if kind == Kind::Contacts {
        use gen_app_contract::scene::{Navigation, NavigationChange as N};
        scene.navigation = Navigation {
            route: u16::from(model.mode) + 1,
            parent: u16::from(model.mode),
            change: if matches!(event, AppEvent::Start) {
                N::Reset
            } else if model.mode > previous_mode {
                N::Push
            } else if model.mode < previous_mode {
                N::Pop
            } else {
                N::Keep
            },
        };
    }
    context.finish(kind, scene);
}
fn number(value: &str) -> bool {
    value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+*# ()-".contains(&b))
}
fn destination(value: &str) -> bool {
    number(value) && value.bytes().any(|b| b.is_ascii_digit())
}
fn access(
    services: &mut impl Services,
    resource: Resource,
    unavailable: &'static str,
) -> &'static str {
    match services.resource(resource) {
        Err(AppError::Denied | AppError::Locked) => "Accès refusé dans Confidentialité",
        _ => unavailable,
    }
}
