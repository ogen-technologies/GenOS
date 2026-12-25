#[path = "../../../kernel/project_bindings_build.rs"]
mod configuration;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "ogen-project-bindings-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn entry() -> serde_json::Value {
    serde_json::json!({"host":"Industrial.Example","port":443,"ip":"192.0.2.2","ca":"root.der","allow_cleartext":false})
}
fn generate(value: serde_json::Value) -> Result<(), String> {
    let dir = Directory::new();
    fs::write(
        dir.0.join("root.der"),
        include_bytes!("../../../crates/network/tests/fixtures/ca.der"),
    )
    .unwrap();
    let config = dir.0.join("bindings.json");
    fs::write(&config, serde_json::to_vec(&value).unwrap()).unwrap();
    configuration::generate(Some(&config), &dir.0.join("output")).map(|_| ())
}
#[test]
fn public_table_is_canonical_and_has_no_implicit_trust_or_paths() {
    let _build_hook: fn() = configuration::configure;
    let dir = Directory::new();
    let out = dir.0.join("out");
    configuration::generate(None, &out).unwrap();
    assert!(
        fs::read_to_string(out.join("project_bindings.rs"))
            .unwrap()
            .contains("ENTRIES:&[Entry]=&[\n];")
    );
    fs::write(
        dir.0.join("root.der"),
        include_bytes!("../../../crates/network/tests/fixtures/ca.der"),
    )
    .unwrap();
    let input = dir.0.join("bindings.json");
    fs::write(
        &input,
        serde_json::to_vec(&serde_json::json!({"schema":1,"bindings":[entry()]})).unwrap(),
    )
    .unwrap();
    let dependencies = configuration::generate(Some(&input), &out).unwrap();
    assert_eq!(dependencies.len(), 2);
    assert!(dependencies.iter().all(|p| p.is_absolute()));
    let source = fs::read_to_string(out.join("project_bindings.rs")).unwrap();
    assert!(source.contains("industrial.example"));
    assert!(!source.contains(dir.0.to_str().unwrap()));
    assert_eq!(
        fs::read(out.join("project_root_0.der")).unwrap(),
        include_bytes!("../../../crates/network/tests/fixtures/ca.der")
    );
}
#[test]
fn rejects_ambiguous_endpoints_invalid_addresses_and_missing_or_excessive_roots() {
    for (field, value) in [
        ("host", serde_json::json!("bad/host")),
        ("host", serde_json::json!("-bad.example")),
        ("ip", serde_json::json!("0.1.2.3")),
        ("ip", serde_json::json!("224.0.0.1")),
        ("port", serde_json::json!(0)),
        ("ca", serde_json::Value::Null),
        ("token", serde_json::json!("not allowed")),
    ] {
        let mut binding = entry();
        binding[field] = value;
        assert!(generate(serde_json::json!({"schema":1,"bindings":[binding]})).is_err());
    }
    let mut duplicate = entry();
    duplicate["host"] = serde_json::json!("industrial.example");
    assert!(generate(serde_json::json!({"schema":1,"bindings":[entry(),duplicate]})).is_err());
    assert!(generate(serde_json::json!({"schema":1,"bindings":vec![entry();33]})).is_err());
    for size in [0, 8193] {
        let dir = Directory::new();
        fs::write(dir.0.join("root.der"), vec![0; size]).unwrap();
        let input = dir.0.join("bindings.json");
        fs::write(
            &input,
            serde_json::to_vec(&serde_json::json!({"schema":1,"bindings":[entry()]})).unwrap(),
        )
        .unwrap();
        assert!(configuration::generate(Some(&input), &dir.0.join("out")).is_err());
    }
    let mut cleartext = entry();
    cleartext["ca"] = serde_json::Value::Null;
    cleartext["allow_cleartext"] = serde_json::json!(true);
    assert!(generate(serde_json::json!({"schema":1,"bindings":[cleartext]})).is_ok());
}
