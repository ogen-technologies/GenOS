//! Typed references into the current application's signed vector resource table.
use crate::AppError;
pub const ASSET_CAPACITY: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct AssetId(u16);
impl AssetId {
    pub const fn new(value: u16) -> Result<Self, AppError> {
        if value == 0 || value > 4095 {
            Err(AppError::Invalid)
        } else {
            Ok(Self(value))
        }
    }
    pub const fn get(self) -> u16 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Play,
    Pause,
    Resume,
    Seek(u32),
    Stop,
}
pub const ANIMATION_CAPACITY: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Animation {
    pub node: u16,
    pub generation: u16,
    pub control: Control,
}
#[cfg(feature = "metadata")]
#[derive(Clone)]
pub struct Asset {
    pub id: AssetId,
    pub resource: alloc::sync::Arc<gen_vector::resource::Resource>,
}
#[cfg(feature = "metadata")]
pub type Assets = alloc::sync::Arc<[Asset]>;
#[cfg(feature = "metadata")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Declaration {
    pub id: AssetId,
    pub name: crate::Text<32>,
    pub digest: [u8; 32],
}
#[cfg(feature = "metadata")]
pub fn validate(declarations: &[Declaration]) -> Result<(), AppError> {
    if declarations.len() > ASSET_CAPACITY {
        return Err(AppError::Capacity);
    }
    for (i, d) in declarations.iter().enumerate() {
        if !crate::actions::valid_key(d.name.as_str())
            || declarations[..i]
                .iter()
                .any(|p| p.id == d.id || p.name == d.name)
            || i > 0 && declarations[i - 1].id >= d.id
        {
            return Err(AppError::Invalid);
        }
    }
    Ok(())
}
