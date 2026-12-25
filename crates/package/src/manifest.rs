use alloc::vec::Vec;
use gen_app_contract::*;
use minicbor::{Decoder, Encoder};
pub fn encode_manifest(m: &AppManifest) -> Result<Vec<u8>, AppError> {
    m.validate()?;
    let mut e = Encoder::new(Vec::new());
    let result = (|| {
        let modern = m.abi >= 3;
        e.map(if m.target.is_some() {
            12
        } else if m.integration.is_some() {
            11
        } else {
            10
        })?;
        e.u8(0)?.str(m.bundle.as_str())?;
        e.u8(1)?.str(m.name.as_str())?;
        e.u8(2)?.str(m.description.as_str())?;
        e.u8(3)?.u64(m.version)?;
        e.u8(4)?.u16(m.abi)?;
        e.u8(5)?.u32(m.permissions.bits())?;
        e.u8(6)?.u32(m.data_schema)?;
        e.u8(7)?.u32(m.icon_color)?;
        e.u8(8)?.array(m.fields.iter().flatten().count() as u64)?;
        for field in m.fields.iter().flatten() {
            e.array(4)?
                .str(field.key.as_str())?
                .str(field.label.as_str())?
                .u8(field.kind as u8)?
                .u32(field.ttl_seconds)?;
        }
        e.u8(9)?.u8(if m.abi >= 6 {
            6
        } else if m.abi >= 5 {
            5
        } else if m.abi >= 4 {
            4
        } else if m.integration.is_some() {
            if modern { 3 } else { 2 }
        } else {
            1
        })?;
        if let Some(integration) = &m.integration {
            e.u8(10)?
                .array(if m.abi >= 4 { 3 } else { 2 })?
                .array(integration.actions.len() as u64)?;
            for a in &integration.actions {
                e.array(if modern { 9 } else { 8 })?
                    .u16(a.id)?
                    .str(a.key.as_str())?
                    .str(a.title.as_str())?
                    .u32(a.permissions.bits())?
                    .bool(a.account_required)?
                    .bool(a.assistant_allowed)?
                    .u8(if modern { 2 } else { 1 })?; // ABI 3: user-governed consent.
                e.array(a.parameters.len() as u64)?;
                for p in &a.parameters {
                    e.array(3)?
                        .str(p.key.as_str())?
                        .u8(p.kind as u8)?
                        .bool(p.required)?;
                }
                if modern {
                    e.u8(a.result.map_or(0, |v| v as u8 + 1))?;
                }
            }
            if let Some(icons) = &integration.icons {
                e.array(2)?
                    .str(icons.dark.source())?
                    .str(icons.light.source())?;
            } else {
                e.null()?;
            }
            if m.abi >= 4 {
                e.array(integration.vectors.len() as u64)?;
                for asset in &integration.vectors {
                    e.array(3)?
                        .u16(asset.id.get())?
                        .str(asset.name.as_str())?
                        .bytes(&asset.digest)?;
                }
            }
        } else if m.target.is_some() {
            e.u8(10)?.null()?;
        }
        if let Some(target) = m.target {
            e.u8(11)?
                .array(8)?
                .u8(1)?
                .u16(target.architecture as u16)?
                .u8(target.surfaces)?
                .u16(target.viewport.min_width)?
                .u16(target.viewport.min_height)?
                .u16(target.viewport.max_width)?
                .u16(target.viewport.max_height)?
                .u8(target.required_inputs)?;
        }
        Ok::<(), minicbor::encode::Error<core::convert::Infallible>>(())
    })();
    result.map_err(|_| AppError::Invalid)?;
    let bytes = e.into_writer();
    if bytes.len() > crate::MANIFEST_LIMIT {
        return Err(AppError::Capacity);
    }
    Ok(bytes)
}
pub fn decode_manifest(bytes: &[u8]) -> Result<AppManifest, AppError> {
    if bytes.len() > crate::MANIFEST_LIMIT {
        return Err(AppError::Capacity);
    }
    let mut d = Decoder::new(bytes);
    let result = (|| {
        let entries = d.map()?;
        if !matches!(entries, Some(10..=12)) {
            return Err(minicbor::decode::Error::message("manifest map"));
        }
        fn key(d: &mut Decoder<'_>, n: u8) -> Result<(), minicbor::decode::Error> {
            if d.u8()? == n {
                Ok(())
            } else {
                Err(minicbor::decode::Error::message("manifest order"))
            }
        }
        fn text<const N: usize>(d: &mut Decoder<'_>) -> Result<Text<N>, minicbor::decode::Error> {
            Text::new(d.str()?).map_err(|_| minicbor::decode::Error::message("manifest text"))
        }
        key(&mut d, 0)?;
        let bundle = text(&mut d)?;
        key(&mut d, 1)?;
        let name = text(&mut d)?;
        key(&mut d, 2)?;
        let description = text(&mut d)?;
        key(&mut d, 3)?;
        let version = d.u64()?;
        key(&mut d, 4)?;
        let abi = d.u16()?;
        key(&mut d, 5)?;
        let permissions = Permissions::from_bits(d.u32()?)
            .ok_or_else(|| minicbor::decode::Error::message("capabilities"))?;
        key(&mut d, 6)?;
        let data_schema = d.u32()?;
        key(&mut d, 7)?;
        let icon_color = d.u32()?;
        key(&mut d, 8)?;
        let count = d
            .array()?
            .ok_or_else(|| minicbor::decode::Error::message("field array"))?;
        if count > FIELD_CAPACITY as u64 {
            return Err(minicbor::decode::Error::message("field limit"));
        }
        let mut fields = [None; FIELD_CAPACITY];
        for slot in fields.iter_mut().take(count as usize) {
            if d.array()? != Some(4) {
                return Err(minicbor::decode::Error::message("field"));
            }
            let key = text(&mut d)?;
            let label = text(&mut d)?;
            let kind = match d.u8()? {
                0 => ValueKind::Text,
                1 => ValueKind::Integer,
                2 => ValueKind::Boolean,
                _ => return Err(minicbor::decode::Error::message("field type")),
            };
            *slot = Some(FieldDeclaration {
                key,
                label,
                kind,
                ttl_seconds: d.u32()?,
            });
        }
        key(&mut d, 9)?;
        let format_version = d.u8()?;
        if (entries, format_version) != (Some(10), 1)
            && !matches!(
                (entries, format_version),
                (Some(11), 2 | 3) | (Some(10 | 11), 4) | (Some(12), 5 | 6)
            )
        {
            return Err(minicbor::decode::Error::message("manifest version"));
        }
        if (format_version >= 4) != (abi >= 4)
            || (format_version >= 5) != (abi >= 5)
            || (format_version == 6) != (abi == PROJECT_ABI_VERSION)
        {
            return Err(minicbor::decode::Error::message("manifest ABI"));
        }
        let integration = if matches!(entries, Some(11 | 12)) {
            key(&mut d, 10)?;
            if format_version >= 5 && d.datatype()? == minicbor::data::Type::Null {
                d.null()?;
                None
            } else {
                Some(alloc::sync::Arc::new(decode_integration(
                    &mut d,
                    format_version,
                )?))
            }
        } else {
            None
        };
        let target = if format_version >= 5 {
            key(&mut d, 11)?;
            if d.array()? != Some(8) || d.u8()? != 1 {
                return Err(minicbor::decode::Error::message("executable target"));
            }
            let architecture = match d.u16()? {
                183 => ExecutableArchitecture::Aarch64,
                62 => ExecutableArchitecture::X86_64,
                _ => return Err(minicbor::decode::Error::message("executable architecture")),
            };
            Some(ExecutableTarget {
                architecture,
                surfaces: d.u8()?,
                viewport: ViewportConstraints {
                    min_width: d.u16()?,
                    min_height: d.u16()?,
                    max_width: d.u16()?,
                    max_height: d.u16()?,
                },
                required_inputs: d.u8()?,
            })
        } else {
            None
        };
        Ok(AppManifest {
            bundle,
            name,
            description,
            version,
            abi,
            permissions,
            data_schema,
            icon_color,
            fields,
            target,
            integration,
        })
    })()
    .map_err(|_| AppError::Invalid)?;
    if d.position() != bytes.len() || encode_manifest(&result)?.as_slice() != bytes {
        return Err(AppError::Invalid);
    }
    Ok(result)
}

fn decode_integration(
    d: &mut Decoder<'_>,
    version: u8,
) -> Result<actions::Integration, minicbor::decode::Error> {
    use actions::*;
    let invalid = || minicbor::decode::Error::message("application integration");
    let modern = version >= 3;
    if d.array()? != Some(if version >= 4 { 3 } else { 2 }) {
        return Err(invalid());
    }
    let n = d.array()?.ok_or_else(invalid)? as usize;
    if n > ACTION_CAPACITY {
        return Err(invalid());
    }
    let mut actions = Vec::with_capacity(n);
    for _ in 0..n {
        if d.array()? != Some(if modern { 9 } else { 8 }) {
            return Err(invalid());
        }
        let id = d.u16()?;
        let key = Text::new(d.str()?).map_err(|_| invalid())?;
        let title = Text::new(d.str()?).map_err(|_| invalid())?;
        let permissions = Permissions::from_bits(d.u32()?).ok_or_else(invalid)?;
        let account_required = d.bool()?;
        let assistant_allowed = d.bool()?;
        if d.u8()? != if modern { 2 } else { 1 } {
            return Err(invalid());
        }
        let count = d.array()?.ok_or_else(invalid)? as usize;
        if count > PARAMETER_CAPACITY {
            return Err(invalid());
        }
        let mut parameters = Vec::with_capacity(count);
        for _ in 0..count {
            if d.array()? != Some(3) {
                return Err(invalid());
            }
            let key = Text::new(d.str()?).map_err(|_| invalid())?;
            let kind = match d.u8()? {
                0 => ValueKind::Text,
                1 => ValueKind::Integer,
                2 => ValueKind::Boolean,
                _ => return Err(invalid()),
            };
            parameters.push(Parameter {
                key,
                kind,
                required: d.bool()?,
            });
        }
        let result = if modern {
            match d.u8()? {
                0 => None,
                1 => Some(ValueKind::Text),
                2 => Some(ValueKind::Integer),
                3 => Some(ValueKind::Boolean),
                _ => return Err(invalid()),
            }
        } else {
            None
        };
        actions.push(Declaration {
            id,
            key,
            title,
            parameters,
            permissions,
            account_required,
            assistant_allowed,
            result,
        });
    }
    let icons = if d.datatype()? == minicbor::data::Type::Null {
        d.null()?;
        None
    } else {
        if d.array()? != Some(2) {
            return Err(invalid());
        }
        Some(icons::IconVariants {
            dark: icons::SvgIcon::parse(d.str()?).map_err(|_| invalid())?,
            light: icons::SvgIcon::parse(d.str()?).map_err(|_| invalid())?,
        })
    };
    let mut vectors = Vec::new();
    if version >= 4 {
        let count = d.array()?.ok_or_else(invalid)? as usize;
        if count > vector::ASSET_CAPACITY {
            return Err(invalid());
        }
        for _ in 0..count {
            if d.array()? != Some(3) {
                return Err(invalid());
            }
            let id = vector::AssetId::new(d.u16()?).map_err(|_| invalid())?;
            let name = Text::new(d.str()?).map_err(|_| invalid())?;
            let digest = d.bytes()?.try_into().map_err(|_| invalid())?;
            vectors.push(vector::Declaration { id, name, digest });
        }
    }
    Ok(Integration {
        actions,
        icons,
        vectors,
    })
}
