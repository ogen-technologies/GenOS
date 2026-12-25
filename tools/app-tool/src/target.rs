//! JSON authoring adapter; the signed contract owns all semantic validation.
use gen_app_contract::{ExecutableArchitecture, ExecutableTarget, ViewportConstraints};
pub fn parse(value: &serde_json::Value) -> Result<Option<ExecutableTarget>, String> {
    let Some(v) = value.get("target") else {
        return Ok(None);
    };
    let object = v.as_object().ok_or("target must be an object")?;
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "architecture" | "surfaces" | "viewport" | "requiredInputs"
        )
    }) {
        return Err("unknown target field".into());
    }
    let architecture = match v["architecture"].as_str() {
        Some("aarch64") => ExecutableArchitecture::Aarch64,
        Some("x86_64") => ExecutableArchitecture::X86_64,
        _ => return Err("unsupported executable architecture".into()),
    };
    let mut surfaces = 0;
    for entry in v["surfaces"].as_array().ok_or("target surfaces")? {
        let bit = match entry.as_str() {
            Some("compact") => 1,
            Some("windowed") => 2,
            _ => return Err("unknown surface".into()),
        };
        if surfaces & bit != 0 {
            return Err("duplicate surface".into());
        }
        surfaces |= bit;
    }
    let viewport = v["viewport"].as_object().ok_or("target viewport")?;
    if viewport.keys().any(|key| {
        !matches!(
            key.as_str(),
            "minWidth" | "minHeight" | "maxWidth" | "maxHeight"
        )
    }) {
        return Err("unknown viewport field".into());
    }
    let dimension = |name: &str| -> Result<u16, String> {
        u16::try_from(v["viewport"][name].as_u64().ok_or("viewport dimension")?)
            .map_err(|_| "viewport dimension".into())
    };
    let mut required_inputs = 0;
    for entry in v["requiredInputs"].as_array().ok_or("required inputs")? {
        let bit = match entry.as_str() {
            Some("touch") => 1,
            Some("pointer") => 2,
            Some("keyboard") => 4,
            _ => return Err("unknown input".into()),
        };
        if required_inputs & bit != 0 {
            return Err("duplicate input".into());
        }
        required_inputs |= bit;
    }
    let result = ExecutableTarget {
        architecture,
        surfaces,
        required_inputs,
        viewport: ViewportConstraints {
            min_width: dimension("minWidth")?,
            min_height: dimension("minHeight")?,
            max_width: dimension("maxWidth")?,
            max_height: dimension("maxHeight")?,
        },
    };
    result.validate().map_err(|_| "invalid executable target")?;
    Ok(Some(result))
}
