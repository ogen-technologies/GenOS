use super::*;
use gen_app_contract::local_data::BYTES;
pub(super) use gen_app_contract::local_data::Record as Model;
use zeroize::Zeroizing;
// Retire constructor scratch before the serialized-record loading phase.
#[inline(never)]
pub(super) fn empty_model() -> Model {
    Model::empty()
}
pub(super) trait ModelServices: Sized {
    fn load_into(&mut self, kind: Kind, services: &mut impl Services) -> Result<(), AppError>;
    fn save(&mut self, kind: Kind, services: &mut impl Services) -> Result<(), AppError>;
}
impl ModelServices for Model {
    // EL0 has a guarded 16 KiB stack. Retire the serialized record buffer
    // before composing an AppScene; inlining would keep both frames live.
    #[inline(never)]
    fn load_into(&mut self, kind: Kind, services: &mut impl Services) -> Result<(), AppError> {
        if kind == Kind::Atlas {
            return Ok(());
        }
        let mut bytes = Zeroizing::new([0; BYTES]);
        match services.read(&mut *bytes) {
            Ok(n) if n <= BYTES => self.decode_into(kind as u8, &bytes[..n]),
            Err(AppError::NotFound) => Ok(()),
            Err(e) => Err(e),
            _ => Err(AppError::Invalid),
        }
    }
    #[inline(never)]
    fn save(&mut self, kind: Kind, services: &mut impl Services) -> Result<(), AppError> {
        let mut bytes = Zeroizing::new([0; BYTES]);
        let n = self.encode(kind as u8, &mut bytes)?;
        services.write(&bytes[..n])
    }
}
