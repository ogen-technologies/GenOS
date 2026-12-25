//! Signed GAPP2 resources, independent of the bounded manifest and executable.
use alloc::vec::Vec;
use gen_app_contract::{
    AppError, AppManifest,
    vector::{ASSET_CAPACITY, AssetId, Declaration},
};
use gen_crypto::digest;
pub const LIMIT: usize = gen_vector::RESOURCE_LIMIT;
#[derive(Clone, Copy)]
pub struct Resource<'a> {
    pub id: AssetId,
    pub bytes: &'a [u8],
}
#[derive(Clone, Copy)]
pub struct Resources<'a> {
    bytes: &'a [u8],
}
impl<'a> Resources<'a> {
    pub const fn empty() -> Self {
        Self { bytes: &[] }
    }
    pub fn iter(self) -> impl Iterator<Item = Resource<'a>> {
        let mut tail = self.bytes.get(4..).unwrap_or_default();
        core::iter::from_fn(move || {
            if tail.is_empty() {
                return None;
            }
            let header = tail.get(..8)?;
            let id = AssetId::new(u16::from_le_bytes([header[0], header[1]])).ok()?;
            let len = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
            let bytes = tail.get(8..8 + len)?;
            tail = tail.get(8 + len..)?;
            Some(Resource { id, bytes })
        })
    }
    pub fn get(self, id: AssetId) -> Option<Resource<'a>> {
        self.iter().find(|r| r.id == id)
    }
    pub fn load(self) -> Result<gen_app_contract::vector::Assets, AppError> {
        let mut assets = Vec::new();
        for r in self.iter() {
            assets.push(gen_app_contract::vector::Asset {
                id: r.id,
                resource: gen_vector::resource::Resource::load(r.bytes).map_err(|e| {
                    if e == gen_vector::Error::Capacity {
                        AppError::Capacity
                    } else {
                        AppError::Invalid
                    }
                })?,
            });
        }
        Ok(assets.into())
    }
    pub fn validate(bytes: &'a [u8], manifest: &AppManifest) -> Result<Self, AppError> {
        let declared = manifest
            .integration
            .as_ref()
            .map_or(&[][..], |i| i.vectors.as_slice());
        if bytes.is_empty() {
            if declared.is_empty() {
                return Ok(Self::empty());
            }
            return Err(AppError::Invalid);
        }
        if manifest.abi < 4 || bytes.len() > LIMIT || bytes.len() < 4 || bytes[2..4] != [0, 0] {
            return Err(AppError::Invalid);
        }
        let count = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
        if count > ASSET_CAPACITY || count != declared.len() {
            return Err(AppError::Capacity);
        }
        let mut at = 4;
        for d in declared {
            let h = bytes.get(at..at + 8).ok_or(AppError::Invalid)?;
            let id = u16::from_le_bytes([h[0], h[1]]);
            let kind = u16::from_le_bytes([h[2], h[3]]);
            let len =
                u32::from_le_bytes(h[4..8].try_into().map_err(|_| AppError::Invalid)?) as usize;
            if id != d.id.get() || kind != 1 || len > gen_vector::COMPILED_LIMIT {
                return Err(AppError::Invalid);
            }
            let end = at
                .checked_add(8)
                .and_then(|v| v.checked_add(len))
                .ok_or(AppError::Invalid)?;
            let data = bytes.get(at + 8..end).ok_or(AppError::Invalid)?;
            if digest(data) != d.digest {
                return Err(AppError::InvalidSignature);
            }
            gen_vector::decode(data).map_err(|_| AppError::Invalid)?;
            at = end;
        }
        if at != bytes.len() {
            return Err(AppError::Invalid);
        }
        Ok(Self { bytes })
    }
}
pub fn encode(
    resources: &[Resource<'_>],
    declarations: &[Declaration],
) -> Result<Vec<u8>, AppError> {
    gen_app_contract::vector::validate(declarations)?;
    if resources.len() != declarations.len() {
        return Err(AppError::Invalid);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&(resources.len() as u16).to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    for (r, d) in resources.iter().zip(declarations) {
        if r.id != d.id || r.bytes.len() > gen_vector::COMPILED_LIMIT || digest(r.bytes) != d.digest
        {
            return Err(AppError::Invalid);
        }
        gen_vector::decode(r.bytes).map_err(|_| AppError::Invalid)?;
        if out.len() + 8 + r.bytes.len() > LIMIT {
            return Err(AppError::Capacity);
        }
        out.extend_from_slice(&r.id.get().to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(r.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(r.bytes);
    }
    Ok(out)
}
