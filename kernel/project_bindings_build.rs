//! Public, deployment-owned endpoint table. No profile, credential, resolver or
//! Cloud/Store trust is read by this build boundary.
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};
const CONFIG_BYTES: u64 = 65536;
const ROOT_BYTES: u64 = 8192;
const CAPACITY: usize = 32;
fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let metadata = fs::metadata(path).map_err(|_| "public project input metadata")?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err("public project input type or capacity".into());
    }
    let file = fs::File::open(path).map_err(|_| "public project input unavailable")?;
    if !file
        .metadata()
        .map_err(|_| "public project metadata unavailable")?
        .is_file()
    {
        return Err("public project input is not a regular file".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "public project input read failed")?;
    if bytes.len() as u64 > limit {
        return Err("public project input capacity".into());
    }
    Ok(bytes)
}
fn fields(value: &serde_json::Value, names: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("public project object required")?;
    if object.keys().any(|k| !names.contains(&k.as_str())) {
        return Err("unknown public project field".into());
    }
    Ok(())
}
fn hostname(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.is_ascii()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
struct Entry {
    host: String,
    port: u16,
    ip: [u8; 4],
    root: Vec<u8>,
    cleartext: bool,
}
/// Tests and the actual Cargo build use this same generator. Returned paths are
/// rerun inputs only; generated source and certificates contain no local paths.
pub fn generate(input: Option<&Path>, out: &Path) -> Result<Vec<PathBuf>, String> {
    let mut inputs = Vec::new();
    let mut entries = Vec::new();
    if let Some(input) = input {
        let input = fs::canonicalize(input).map_err(|_| "public project configuration path")?;
        if input
            .to_str()
            .is_none_or(|p| p.chars().any(char::is_control))
        {
            return Err("public project path syntax".into());
        }
        let bytes = read(&input, CONFIG_BYTES)?;
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| "public project JSON invalid")?;
        fields(&value, &["schema", "bindings"])?;
        if value["schema"] != 1 {
            return Err("public project schema".into());
        }
        let bindings = value["bindings"]
            .as_array()
            .ok_or("public project bindings array required")?;
        if bindings.len() > CAPACITY {
            return Err("public project bindings capacity".into());
        }
        let parent = input
            .parent()
            .ok_or("public project configuration parent")?;
        let mut unique = BTreeSet::new();
        for binding in bindings {
            fields(binding, &["host", "port", "ip", "ca", "allow_cleartext"])?;
            let host = binding["host"]
                .as_str()
                .ok_or("public project hostname required")?
                .to_ascii_lowercase();
            if !hostname(&host) {
                return Err("public project hostname invalid".into());
            }
            let port = u16::try_from(
                binding["port"]
                    .as_u64()
                    .ok_or("public project port required")?,
            )
            .map_err(|_| "public project port invalid")?;
            if port == 0 || !unique.insert((host.clone(), port)) {
                return Err("public project duplicate endpoint or zero port".into());
            }
            let ip = binding["ip"]
                .as_str()
                .ok_or("public project IPv4 required")?
                .parse::<Ipv4Addr>()
                .map_err(|_| "public project IPv4 invalid")?
                .octets();
            if ip[0] == 0 || ip[0] >= 224 {
                return Err("public project IPv4 unicast required".into());
            }
            let cleartext = binding["allow_cleartext"]
                .as_bool()
                .ok_or("explicit public project cleartext policy required")?;
            let root = match binding.get("ca") {
                None | Some(serde_json::Value::Null) => Vec::new(),
                Some(serde_json::Value::String(path)) => {
                    let path = fs::canonicalize(parent.join(path))
                        .map_err(|_| "public project CA path")?;
                    if path
                        .to_str()
                        .is_none_or(|p| p.chars().any(char::is_control))
                    {
                        return Err("public project CA path syntax".into());
                    }
                    let root = read(&path, ROOT_BYTES)?;
                    if root.is_empty() {
                        return Err("public project CA empty".into());
                    }
                    inputs.push(path);
                    root
                }
                _ => return Err("public project CA path invalid".into()),
            };
            if root.is_empty() && !cleartext {
                return Err("TLS endpoint requires its own public CA".into());
            }
            entries.push(Entry {
                host,
                port,
                ip,
                root,
                cleartext,
            });
        }
        inputs.push(input);
    }
    entries.sort_by(|a, b| (&a.host, a.port).cmp(&(&b.host, b.port)));
    fs::create_dir_all(out).map_err(|_| "public project output directory")?;
    let mut source = String::from(
        "pub struct Entry{pub host:&'static str,pub port:u16,pub ip:[u8;4],pub root:&'static[u8],pub allow_cleartext:bool}\npub static ENTRIES:&[Entry]=&[\n",
    );
    for (n, entry) in entries.iter().enumerate() {
        let name = format!("project_root_{n}.der");
        fs::write(out.join(&name), &entry.root).map_err(|_| "public project CA output")?;
        source.push_str(&format!("Entry{{host:{:?},port:{},ip:{:?},root:include_bytes!(concat!(env!(\"OUT_DIR\"),\"/{name}\")),allow_cleartext:{}}},\n",entry.host,entry.port,entry.ip,entry.cleartext));
    }
    source.push_str("];\n");
    fs::write(out.join("project_bindings.rs"), source)
        .map_err(|_| "public project table output")?;
    Ok(inputs)
}
pub fn configure() {
    println!("cargo:rerun-if-env-changed=GEN_OS_PROJECT_BINDINGS");
    println!("cargo:rerun-if-env-changed=GEN_OS_PROJECT_BINDINGS_IDENTITY");
    let input = std::env::var_os("GEN_OS_PROJECT_BINDINGS").map(PathBuf::from);
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo build output"));
    for path in
        generate(input.as_deref(), &out).expect("invalid public project endpoint configuration")
    {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}
