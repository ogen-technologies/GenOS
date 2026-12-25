#![no_std]
#![no_main]
use gen_app_sdk::*;
#[cfg(not(feature = "action-caller"))]
struct Counter {
    value: u32,
}
#[cfg(not(feature = "action-caller"))]
impl Application for Counter {
    fn invoke(
        &mut self,
        invocation: actions::Invocation,
        services: &mut Services,
    ) -> actions::ResultValue {
        use actions::{Failure, Value};
        // The smoke fixture grants FilesRead to the app, but not to this action.
        // Without the kernel's action ceiling this returns Unsupported (ENODEV).
        #[cfg(feature = "action-selftest")]
        if services.request_resource(Resource::FilesRead) != Err(AppError::Denied) {
            return Err(Failure::Invalid);
        }
        let Some(Value::Integer(amount)) = invocation.argument(0) else {
            return Err(Failure::Invalid);
        };
        if invocation.action != 1 || !(0..=1000).contains(&amount) {
            return Err(Failure::Invalid);
        }
        let mut saved = [0; 4];
        let value = match services.read_private(0, &mut saved) {
            Ok(4) => u32::from_le_bytes(saved),
            Err(AppError::NotFound) => 0,
            _ => return Err(Failure::Storage),
        };
        let value = value.saturating_add(amount as u32);
        services
            .write_private(0, &value.to_le_bytes())
            .map_err(Failure::from)?;
        Ok(Some(Value::Integer(value as i64)))
    }
    fn on_event(&mut self, event: AppEvent, services: &mut Services) -> AppScene {
        #[cfg(feature = "notification-fixture")]
        let fixture_registered = notification_fixture(&event, services);
        let mut saved = [0; 4];
        if services.read_private(0, &mut saved) == Ok(4) {
            self.value = u32::from_le_bytes(saved);
        }
        if event == AppEvent::Activate(2) {
            let next = self.value.saturating_add(1);
            if services.write_private(0, &next.to_le_bytes()).is_ok() {
                self.value = next;
            }
        }
        let _ = services.publish_integer(0, self.value as i64);
        let mut number = [0u8; 10];
        let mut at = number.len();
        let mut value = self.value;
        loop {
            at -= 1;
            number[at] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        let text = Text::new(core::str::from_utf8(&number[at..]).unwrap_or("0"))
            .unwrap_or(Text::literal("0"));
        let mut scene = AppScene {
            title: Text::literal("Compteur"),
            ..AppScene::default()
        };
        // Optional developer example: both rows are view-local. Native insets,
        // gestures and scene validation still belong to the OS.
        #[cfg(feature = "immersive")]
        {
            scene.chrome = ViewChrome {
                can_go_back: false,
                system_header: Visibility::Hidden,
                titlebar: Visibility::Hidden,
            };
        }
        scene.nodes[0] = Some(Node {
            id: 1,
            kind: NodeKind::Label,
            x: 80,
            y: 140,
            width: 320,
            height: 80,
            text,
            value: 0,
        });
        scene.nodes[1] = Some(Node {
            id: 2,
            kind: NodeKind::Button,
            x: 190,
            y: 270,
            width: 100,
            height: 100,
            text: Text::literal("+"),
            value: 0,
        });
        #[cfg(feature = "notification-fixture")]
        if fixture_registered {
            // A public hit target proves that Status acknowledged the durable
            // channel registration. It contains neither authority nor payload.
            scene.nodes[if cfg!(feature = "vectors") { 3 } else { 2 }] = Some(Node {
                id: 31,
                kind: NodeKind::Row,
                x: 80,
                y: 430,
                width: 320,
                height: 44,
                text: Text::literal("Canal Push prêt"),
                value: style::Symbol::Check as u16,
            });
        }
        #[cfg(feature = "vectors")]
        {
            // ABI 4: geometry comes from the signed package, not scene bytes.
            scene.nodes[2] = Some(Node {
                id: 3,
                kind: NodeKind::Vector,
                x: 208,
                y: 40,
                width: 64,
                height: 64,
                text: Text::literal("Animation de démonstration"),
                value: 1,
            });
            scene.animations[0] = Some(vector::Animation {
                node: 3,
                generation: (self.value % 65534 + 1) as u16,
                control: if self.value.is_multiple_of(2) {
                    vector::Control::Resume
                } else {
                    vector::Control::Pause
                },
            });
        }
        if let Ok(viewport) = services.viewport() {
            #[cfg(not(feature = "notification-fixture"))]
            let minimum_height = 400;
            #[cfg(feature = "notification-fixture")]
            let minimum_height = 480;
            let content_height = u32::from(viewport.height.max(minimum_height));
            scene.viewport = Some(viewport);
            scene.scroll = Some(ScrollWindow {
                offset: services
                    .scroll_offset()
                    .unwrap_or(0)
                    .min(content_height - u32::from(viewport.height)),
                content_height,
                window_start: 0,
            });
            for node in scene.nodes.iter_mut().flatten() {
                node.x = viewport.width.saturating_sub(node.width) / 2;
            }
        }
        scene
    }
}
/// Register only after the host's genuine launch event. The ticket stays in
/// encrypted app-private storage across individual ELF invocations. Status is
/// queried only on app events; no timer, render polling or fabricated publish.
#[cfg(all(feature = "notification-fixture", not(feature = "action-caller")))]
fn notification_fixture(event: &AppEvent, services: &mut Services) -> bool {
    use notifications::management::Receipt;
    if *event == AppEvent::Start
        && let Ok(ticket) = services.notification_register(1, "QEMU Push fixture")
    {
        let _ = services.write_private(1, &ticket.to_le_bytes());
    }
    let mut saved = [0; 8];
    if services.read_private(1, &mut saved) != Ok(saved.len()) {
        return false;
    }
    matches!(
        services.notification_status(u64::from_le_bytes(saved)),
        Ok(Receipt::Committed { .. } | Receipt::Unchanged { .. })
    )
}
#[cfg(not(feature = "action-caller"))]
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    gen_app_sdk::dispatch(&mut Counter { value: 0 })
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    gen_app_sdk::exit(-1)
}

#[cfg(feature = "action-caller")]
mod caller;
