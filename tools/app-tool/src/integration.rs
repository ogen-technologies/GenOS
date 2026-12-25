use gen_app_contract::{actions::*, icons::*, *};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Component, Path},
    sync::Arc,
};
fn keys(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("expected an object")?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("unknown integration property: {key}"));
    }
    Ok(())
}
pub fn parse(v: &Value, manifest: &Path) -> Result<Option<Arc<Integration>>, String> {
    if v.get("actions").is_none()
        && v.get("icons").is_none()
        && v.get("vectors").is_none()
        && v.get("vectorIcons").is_none()
    {
        return Ok(None);
    }
    let mut integration = Integration {
        vectors: super::vectors::load(v, manifest)?
            .into_iter()
            .map(|(d, _)| d)
            .collect(),
        ..Integration::default()
    };
    if v.get("vectorIcons").is_some() {
        return Err(
            "launcher icons use the SVG1 icons contract; use vectors for ABI4 scene artwork".into(),
        );
    }
    if let Some(actions) = v.get("actions") {
        let actions = actions.as_array().ok_or("actions must be an array")?;
        if actions.len() > ACTION_CAPACITY {
            return Err("too many actions".into());
        }
        for a in actions {
            keys(
                a,
                &[
                    "id",
                    "key",
                    "title",
                    "permissions",
                    "parameters",
                    "accountRequired",
                    "assistantAllowed",
                    "result",
                ],
            )?;
            let text = |key: &str| {
                a[key]
                    .as_str()
                    .ok_or_else(|| format!("missing action {key}"))
            };
            let mut permissions = Permissions::NONE;
            for r in a["permissions"]
                .as_array()
                .ok_or("action permissions must be an array")?
            {
                permissions = permissions.with(
                    Resource::parse(r.as_str().ok_or("permission")?)
                        .ok_or("unknown action permission")?,
                );
            }
            let parameters = a["parameters"]
                .as_array()
                .ok_or("action parameters must be an array")?;
            if parameters.len() > PARAMETER_CAPACITY {
                return Err("too many parameters".into());
            }
            let mut parsed = Vec::new();
            for p in parameters {
                keys(p, &["key", "kind", "required"])?;
                parsed.push(Parameter {
                    key: Text::new(p["key"].as_str().ok_or("parameter key")?)
                        .map_err(super::error)?,
                    kind: match p["kind"].as_str() {
                        Some("text") => ValueKind::Text,
                        Some("integer") => ValueKind::Integer,
                        Some("boolean") => ValueKind::Boolean,
                        _ => return Err("parameter kind".into()),
                    },
                    required: p["required"].as_bool().ok_or("parameter required")?,
                });
            }
            let flag = |key: &str| match a.get(key) {
                None => Ok(false),
                Some(v) => v.as_bool().ok_or_else(|| format!("invalid {key}")),
            };
            integration.actions.push(Declaration {
                id: u16::try_from(a["id"].as_u64().ok_or("action id")?).map_err(super::error)?,
                key: Text::new(text("key")?).map_err(super::error)?,
                title: Text::new(text("title")?).map_err(super::error)?,
                parameters: parsed,
                permissions,
                account_required: flag("accountRequired")?,
                assistant_allowed: flag("assistantAllowed")?,
                result: match a.get("result") {
                    None => None,
                    Some(Value::String(v)) if v == "text" => Some(ValueKind::Text),
                    Some(Value::String(v)) if v == "integer" => Some(ValueKind::Integer),
                    Some(Value::String(v)) if v == "boolean" => Some(ValueKind::Boolean),
                    _ => return Err("invalid result type".into()),
                },
            });
        }
    }
    if let Some(icons) = v.get("icons") {
        keys(icons, &["dark", "light"])?;
        let load = |theme: &str| -> Result<SvgIcon, String> {
            let relative = Path::new(icons[theme].as_str().ok_or("icon variant path")?);
            if relative.as_os_str().is_empty()
                || relative
                    .components()
                    .any(|p| !matches!(p, Component::Normal(_)))
            {
                return Err("icon path must stay inside the application directory".into());
            }
            let base = manifest
                .parent()
                .unwrap_or(Path::new("."))
                .canonicalize()
                .map_err(super::error)?;
            let path = base.join(relative).canonicalize().map_err(super::error)?;
            if !path.starts_with(&base) {
                return Err("icon symlink leaves application directory".into());
            }
            let mut source = String::new();
            fs::File::open(path)
                .map_err(super::error)?
                .take((SOURCE_BYTES + 1) as u64)
                .read_to_string(&mut source)
                .map_err(super::error)?;
            SvgIcon::parse(&source).map_err(|e| format!("invalid {theme} SVG: {e:?}"))
        };
        integration.icons = Some(IconVariants {
            dark: load("dark")?,
            light: load("light")?,
        });
    }
    Ok(Some(Arc::new(integration)))
}

pub fn inspect(manifest: &AppManifest) -> Value {
    serde_json::json!({
        "actions":manifest.integration.as_ref().map_or_else(Vec::new,|v|v.actions.iter().map(|a|serde_json::json!({
            "id":a.id,"key":a.key.as_str(),"title":a.title.as_str(),"permissions":a.permissions.bits(),
            "accountRequired":a.account_required,"assistantAllowed":a.assistant_allowed,"confirmation":if manifest.abi >= 3 {"user"} else {"always"},
            "result":a.result.map(|k|match k {ValueKind::Text=>"text",ValueKind::Integer=>"integer",ValueKind::Boolean=>"boolean"}),
            "parameters":a.parameters.iter().map(|p|serde_json::json!({"key":p.key.as_str(),"required":p.required,
                "kind":match p.kind {ValueKind::Text=>"text",ValueKind::Integer=>"integer",ValueKind::Boolean=>"boolean"}})).collect::<Vec<_>>()
        })).collect()),
        "icons":manifest.integration.as_ref().and_then(|v|v.icons.as_ref()).map(|_|serde_json::json!({"format":"ogen-svg-1","dark":true,"light":true}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn developer_manifest_imports_real_variants_and_rejects_path_escape_and_misspelled_flags() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../user/counter/manifest-integrations.json");
        let input: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let extension = parse(&input, &path).unwrap().unwrap();
        extension
            .validate(Permissions::NONE.with(Resource::DataShare))
            .unwrap();
        assert_eq!(extension.actions.len(), 1);
        let icons = extension.icons.as_ref().unwrap();
        assert_ne!(icons.dark.segments(), icons.light.segments());
        assert!(parse(&serde_json::json!({}), &path).unwrap().is_none());
        for value in ["../dark.svg", "/tmp/dark.svg", "icons/../../dark.svg"] {
            let mut bad = input.clone();
            bad["icons"]["dark"] = value.into();
            assert!(parse(&bad, &path).is_err());
        }
        let mut bad = input.clone();
        bad["actions"][0]["assistantAllowd"] = true.into();
        assert!(parse(&bad, &path).is_err());
        let mut bad = input.clone();
        bad["actions"][0]["assistantAllowed"] = "yes".into();
        assert!(parse(&bad, &path).is_err());
        let manifest = crate::manifest(path.to_str().unwrap()).unwrap();
        assert_eq!(inspect(&manifest)["actions"][0]["confirmation"], "user");
    }
}
