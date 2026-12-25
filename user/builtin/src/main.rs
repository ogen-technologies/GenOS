#![no_std]
#![no_main]
use gen_app_sdk::*;
struct Adapter<'a>(&'a mut Services);
impl gen_builtin_apps::Services for Adapter<'_> {
    fn viewport(&self) -> Option<ViewportMetrics> {
        self.0.viewport().ok()
    }
    fn scroll_offset(&self) -> u32 {
        self.0.scroll_offset().unwrap_or(0)
    }
    fn telephony_intent(&mut self) -> Result<telephony_request::IntentId, AppError> {
        self.0.telephony_intent()
    }
    fn telephony_submit_intent(
        &mut self,
        intent: telephony_request::IntentId,
        request: &telephony_request::Request,
    ) -> Result<u64, AppError> {
        self.0.telephony_submit_intent(intent, request)
    }
    fn telephony_cancel_intent(
        &mut self,
        intent: telephony_request::IntentId,
    ) -> Result<(), AppError> {
        self.0.telephony_cancel_intent(intent)
    }
    fn telephony_intent_status(
        &mut self,
        intent: telephony_request::IntentId,
    ) -> Result<Option<telephony_request::IntentStatus>, AppError> {
        self.0.telephony_intent_status(intent)
    }
    fn context(&self) -> system::SystemContext {
        self.0.system_context().unwrap_or_default()
    }
    fn read(&mut self, bytes: &mut [u8]) -> Result<usize, AppError> {
        self.0.read_private(0, bytes)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), AppError> {
        self.0.write_private(0, bytes)
    }
    fn resource(&mut self, resource: Resource) -> Result<(), AppError> {
        self.0.request_resource(resource)
    }
}
struct Builtin(gen_builtin_apps::Kind);
impl Application for Builtin {
    fn on_event(&mut self, event: AppEvent, services: &mut Services) -> AppScene {
        gen_builtin_apps::handle(self.0, event, &mut Adapter(services))
    }
    fn compose(&mut self, event: AppEvent, services: &mut Services, scene: &mut AppScene) {
        gen_builtin_apps::handle_into(self.0, event, &mut Adapter(services), scene);
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start(kind: u64) -> ! {
    let Some(kind) = gen_builtin_apps::Kind::from_entry(kind) else {
        exit(-1)
    };
    dispatch(&mut Builtin(kind))
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(-1)
}
