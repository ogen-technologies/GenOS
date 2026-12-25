use gen_app_contract::{
    Text,
    vector::{ASSET_CAPACITY, AssetId, Declaration},
};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Component, Path},
};
pub fn load(v: &Value, manifest: &Path) -> Result<Vec<(Declaration, Vec<u8>)>, String> {
    let Some(list) = v.get("vectors") else {
        return Ok(Vec::new());
    };
    let list = list.as_array().ok_or("vectors must be an array")?;
    if list.len() > ASSET_CAPACITY {
        return Err("too many vector resources".into());
    }
    let base = manifest
        .parent()
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(super::error)?;
    let mut out = Vec::new();
    let mut total = 4;
    for value in list {
        let obj = value
            .as_object()
            .ok_or("vector declaration must be an object")?;
        if obj
            .keys()
            .any(|k| !matches!(k.as_str(), "id" | "name" | "svg"))
        {
            return Err("unknown vector property".into());
        }
        let id = AssetId::new(
            u16::try_from(value["id"].as_u64().ok_or("vector id")?).map_err(super::error)?,
        )
        .map_err(super::error)?;
        let name = Text::new(value["name"].as_str().ok_or("vector name")?).map_err(super::error)?;
        let relative = Path::new(value["svg"].as_str().ok_or("vector SVG path")?);
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|p| !matches!(p, Component::Normal(_)))
        {
            return Err("vector path must stay inside the application directory".into());
        }
        let path = base.join(relative).canonicalize().map_err(super::error)?;
        if !path.starts_with(&base) || !path.is_file() {
            return Err("vector path leaves application directory".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(super::error)?
            .take((gen_vector::SOURCE_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(super::error)?;
        let source = std::str::from_utf8(&bytes).map_err(super::error)?;
        let document = gen_vector::compiler::compile(source).map_err(super::error)?;
        let bytes = gen_vector::encode(&document).map_err(super::error)?;
        total += 8 + bytes.len();
        if total > gen_vector::RESOURCE_LIMIT {
            return Err("vector resources exceed 1 MiB".into());
        }
        out.push((
            Declaration {
                id,
                name,
                digest: gen_crypto::digest(&bytes),
            },
            bytes,
        ));
    }
    out.sort_by_key(|(d, _)| d.id);
    gen_app_contract::vector::validate(&out.iter().map(|(d, _)| d.clone()).collect::<Vec<_>>())
        .map_err(super::error)?;
    Ok(out)
}
pub fn package_resources(path: &str) -> Result<Vec<(Declaration, Vec<u8>)>, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(super::error)?
        .take((gen_package::MANIFEST_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(super::error)?;
    if bytes.len() > gen_package::MANIFEST_LIMIT {
        return Err("manifest exceeds 4 KiB".into());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(super::error)?;
    load(&value, Path::new(path))
}
