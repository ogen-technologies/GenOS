//! ABI 3 example: request, trusted consent, headless result, same visible app.
use super::*;
struct Caller;
impl Application for Caller {
    fn on_event(&mut self, event: AppEvent, services: &mut Services) -> AppScene {
        let mut state = [0u8; 16];
        let mut status = "";
        if !matches!(
            services.read_private(0, &mut state),
            Ok(16) | Err(AppError::NotFound)
        ) {
            status = "Données inaccessibles";
        }
        if let AppEvent::ActionResult(mut completion) = event {
            if completion.request == u32::from_le_bytes(state[..4].try_into().unwrap()) {
                status = match completion.result {
                    Ok(Some(actions::Value::Integer(value))) => {
                        state[4..12].copy_from_slice(&value.to_le_bytes());
                        state[12] = 1;
                        "Action terminée"
                    }
                    Ok(_) => "Réponse invalide",
                    Err(e) => e.label(),
                };
                state[..4].fill(0);
            }
            completion.clear();
        }
        if event == AppEvent::Activate(2)
            || (cfg!(feature = "action-chain-selftest")
                && matches!(
                    event,
                    AppEvent::ActionResult(actions::Completion {
                        result: Ok(Some(actions::Value::Integer(7 | 14))),
                        ..
                    })
                ))
        {
            let action = (0..16).find_map(|i| {
                services
                    .action_at(i)
                    .ok()
                    .flatten()
                    .filter(|d| d.key.as_str() == "increment")
            });
            if let Some(action) = action {
                let request = actions::Request {
                    target: action.target,
                    invocation: actions::Invocation::new(
                        action.action,
                        [Some(actions::Value::Integer(7)), None, None],
                    )
                    .expect("bounded example"),
                };
                match services.propose_action(&request) {
                    Ok(id) => {
                        state[..4].copy_from_slice(&id.to_le_bytes());
                        status = "Autorisation en attente";
                    }
                    Err(_) => status = "Action indisponible",
                }
            } else {
                status = "Autorisez le partage dans Confidentialité";
            }
        }
        if services.write_private(0, &state).is_err() {
            status = "Échec de sauvegarde";
            state[12] = 0;
        }
        let value = i64::from_le_bytes(state[4..12].try_into().unwrap());
        let mut number = [0u8; 20];
        let mut at = number.len();
        let mut n = value.unsigned_abs();
        loop {
            at -= 1;
            number[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let mut scene = AppScene::default();
        let mut view = uix::View::new(&mut scene, "Actions");
        view.text(
            uix::Bounds::new(32, 48, 416, 48),
            "Compteur distant",
            uix::TextStyle::Title,
        );
        view.text(
            uix::Bounds::new(32, 108, 416, 72),
            if state[12] == 1 {
                core::str::from_utf8(&number[at..]).unwrap_or("?")
            } else {
                "—"
            },
            uix::TextStyle::Number,
        );
        view.action(
            2,
            uix::Bounds::new(204, 240, 72, 72),
            uix::Symbol::Plus,
            uix::Tone::Accent,
            "Ajouter 7",
        );
        view.text(
            uix::Bounds::new(32, 350, 416, 80),
            status,
            uix::TextStyle::BodyCenter,
        );
        let _ = view.finish();
        scene
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    gen_app_sdk::dispatch(&mut Caller)
}
