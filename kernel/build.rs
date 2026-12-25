#[path = "project_bindings_build.rs"]
mod project_bindings_build;
fn main() {
    println!("cargo:rerun-if-env-changed=GEN_OS_INFERENCE_ELF");
    if std::env::var_os("CARGO_FEATURE_NATIVE_INFERENCE").is_some() {
        let input = std::fs::canonicalize(
            std::env::var_os("GEN_OS_INFERENCE_ELF").expect("explicit native inference capsule"),
        )
        .expect("native inference capsule path");
        assert!(
            std::fs::metadata(&input).expect("capsule metadata").len() <= 32 * 1024 * 1024,
            "capsule image capacity"
        );
        println!("cargo:rerun-if-changed={}", input.display());
        println!("cargo:rustc-env=GEN_OS_INFERENCE_ELF={}", input.display());
    }
    select_device();
    store_configuration();
    cloud_configuration();
    project_bindings_build::configure();
    update_configuration();
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("manifest directory");
    println!("cargo:rustc-link-arg=--build-id=none");
    println!("cargo:rustc-link-arg=--no-undefined");
    println!("cargo:rerun-if-env-changed=GEN_OS_USER_ELF");
    let image = std::env::var("GEN_OS_USER_ELF").unwrap_or_else(|_| {
        format!("{root}/../target/aarch64-unknown-none-softfloat/release/gen-user-demo")
    });
    let image = std::fs::canonicalize(image)
        .expect("Build the Rust EL0 image first: make kernel (or scripts/build_kernel.py)");
    println!("cargo:rerun-if-changed={}", image.display());
    println!("cargo:rustc-env=GEN_OS_USER_ELF={}", image.display());
    println!("cargo:rerun-if-env-changed=GEN_OS_APPS_ELF");
    let apps = std::env::var("GEN_OS_APPS_ELF").unwrap_or_else(|_| {
        format!("{root}/../target/user/aarch64-unknown-none-softfloat/release/gen-user-builtin")
    });
    let apps =
        std::fs::canonicalize(apps).expect("Build native OS apps first: scripts/build_kernel.py");
    println!("cargo:rerun-if-changed={}", apps.display());
    println!("cargo:rustc-env=GEN_OS_APPS_ELF={}", apps.display());
    println!("cargo:rerun-if-env-changed=GEN_OS_PROJECT_ELF");
    let target = std::env::var("TARGET").expect("target");
    let project = std::env::var("GEN_OS_PROJECT_ELF")
        .unwrap_or_else(|_| format!("{root}/../target/user/{target}/release/gen-project-runner"));
    let project = std::fs::canonicalize(project)
        .expect("Build native project runner first: scripts/build_kernel.py");
    assert!(
        std::fs::metadata(&project).expect("project runner").len() <= 1024 * 1024,
        "project runner file bound"
    );
    println!("cargo:rerun-if-changed={}", project.display());
    println!("cargo:rustc-env=GEN_OS_PROJECT_ELF={}", project.display());
}

fn update_configuration() {
    use std::{env, fs, path::PathBuf};
    for key in [
        "GEN_OS_UPDATE_ROOT",
        "GEN_OS_UPDATE_INSTALLED",
        "GEN_OS_UPDATE_TEST_CONSENT",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("build output"));
    let root = if let Some(path) = env::var_os("GEN_OS_UPDATE_ROOT") {
        let path = fs::canonicalize(path).expect("update root");
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read(path).expect("update root bytes")
    } else {
        Vec::new()
    };
    let installed = if let Some(path) = env::var_os("GEN_OS_UPDATE_INSTALLED") {
        let path = fs::canonicalize(path).expect("installed release");
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read(path).expect("installed release bytes")
    } else {
        Vec::new()
    };
    let pin = env::var("GEN_OS_UPDATE_PIN").unwrap_or_default();
    println!("cargo:rerun-if-env-changed=GEN_OS_UPDATE_PIN");
    assert!(
        root.len() <= 128 * 1024 && installed.len() <= 8192 && pin.len() <= 64,
        "update input bounds"
    );
    let consent =
        env::var("GEN_OS_UPDATE_TEST_CONSENT").is_ok_and(|v| v == "disposable-qemu-fixture");
    fs::write(out.join("update_root.json"), root).expect("update root output");
    fs::write(out.join("update_installed.json"), installed).expect("update installed output");
    fs::write(out.join("update_config.rs"),format!("pub const PIN:&str={pin:?};pub const CONSENT:bool={consent};pub static ROOT:&[u8]=include_bytes!(concat!(env!(\"OUT_DIR\"),\"/update_root.json\"));pub static INSTALLED:&[u8]=include_bytes!(concat!(env!(\"OUT_DIR\"),\"/update_installed.json\"));")).expect("update config output");
}

fn select_device() {
    use std::{env, fs, path::PathBuf};
    println!("cargo:rerun-if-env-changed=GEN_OS_DEVICE");
    println!("cargo:rerun-if-env-changed=GEN_OS_DEVICE_VARIANT");
    println!("cargo:rerun-if-env-changed=GEN_OS_BSP_STAGE");
    println!("cargo:rerun-if-env-changed=OGEN_PROBE_SESSION");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap();
    let id = env::var("GEN_OS_DEVICE").unwrap_or_else(|_| "qemu-virt".into());
    assert!(
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "invalid BSP identity"
    );
    let manifest = root.join("devices").join(&id).join("device.json");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let mut profile: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).expect("BSP manifest")).expect("BSP JSON");
    assert_eq!(profile["schema"], 1, "BSP schema");
    assert_eq!(profile["id"], id, "BSP identity");
    let stage = env::var("GEN_OS_BSP_STAGE").unwrap_or_else(|_| "production".into());
    let development = env::var_os("CARGO_FEATURE_DEVELOPMENT_PREVIEW").is_some();
    let installation = env::var_os("CARGO_FEATURE_DEVELOPMENT_INSTALLATION").is_some();
    let enrollment = env::var_os("CARGO_FEATURE_DEVICE_ENROLLMENT").is_some();
    if profile["status"] == "supported" {
        assert!(
            stage == "production" && !development && !installation && !enrollment,
            "Do not apply a development profile to a supported BSP"
        );
    } else {
        assert!(
            profile["status"] == "research"
                && development
                && ((stage == "development" && !installation && !enrollment)
                    || (stage == "installation" && installation)),
            "Research BSP requires its explicit preview or installation contract"
        );
        let candidate = root.join("devices").join(&id).join(if installation {
            "installation.json"
        } else {
            "development.json"
        });
        println!("cargo:rerun-if-changed={}", candidate.display());
        let development: serde_json::Value =
            serde_json::from_slice(&fs::read(candidate).expect("implemented development BSP"))
                .expect("development BSP JSON");
        assert!(
            development["schema"] == 1
                && development["device"] == id
                && development["purpose"]
                    == if installation {
                        "native-core-installation"
                    } else {
                        "native-core-preview"
                    }
                && development["persistent_installation"] == installation,
            "Invalid development BSP contract"
        );
        profile["kernel"] = development["kernel"].clone();
        profile["variants"] = development["variants"].clone();
        let session =
            env::var("OGEN_PROBE_SESSION").expect("A fresh development session is required");
        assert!(session.len() == 32 && session.bytes().all(|b| b.is_ascii_hexdigit()));
        let mut descriptor = b"OGEN_PROBE_CTX_1".to_vec();
        for pair in session.as_bytes().chunks_exact(2) {
            descriptor.push(u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap());
        }
        assert!(descriptor[16..].iter().any(|&byte| byte != 0));
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
        fs::write(
            out.join("development_session.rs"),
            format!("#[used]\nstatic SESSION:[u8;32]={descriptor:?};\n"),
        )
        .expect("development session output");
    }
    let kernel = &profile["kernel"];
    assert_eq!(
        kernel["target"].as_str().unwrap(),
        env::var("TARGET").unwrap(),
        "BSP CPU target"
    );
    let enabled = |feature: &str| {
        env::var_os(format!(
            "CARGO_FEATURE_{}",
            feature.replace('-', "_").to_ascii_uppercase()
        ))
        .is_some()
    };
    let feature = kernel["feature"].as_str().expect("BSP feature");
    assert!(enabled(feature), "BSP Cargo feature missing");
    assert_eq!(
        env::vars()
            .filter(|(key, _)| key.starts_with("CARGO_FEATURE_PLATFORM_"))
            .count(),
        1,
        "select exactly one BSP"
    );
    let variants = profile["variants"].as_object().expect("BSP variants");
    let default = variants
        .iter()
        .find(|(_, v)| {
            v["features"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| enabled(f.as_str().unwrap()))
                && variants
                    .values()
                    .flat_map(|v| v["features"].as_array().unwrap())
                    .all(|f| {
                        !enabled(f.as_str().unwrap())
                            || v["features"].as_array().unwrap().contains(f)
                    })
        })
        .map(|(name, _)| name.as_str())
        .expect("matching BSP variant");
    let selected = env::var("GEN_OS_DEVICE_VARIANT").unwrap_or_else(|_| default.into());
    let variant = variants.get(&selected).expect("known BSP variant");
    for f in variants
        .values()
        .flat_map(|v| v["features"].as_array().unwrap())
    {
        assert_eq!(
            enabled(f.as_str().unwrap()),
            variant["features"].as_array().unwrap().contains(f),
            "BSP variant and Cargo features differ"
        );
    }
    let file = |name: &str| {
        let value = std::path::Path::new(name);
        assert!(!value.is_absolute(), "BSP path must be relative");
        let path = root.join(value).canonicalize().expect("BSP source file");
        assert!(
            path.starts_with(&root) && path.is_file(),
            "BSP path outside repository"
        );
        println!("cargo:rerun-if-changed={}", path.display());
        path
    };
    let source = file(kernel["source"].as_str().unwrap());
    let linker = file(kernel["linker"].as_str().unwrap());
    let entry = file(kernel["entry"].as_str().unwrap());
    for path in kernel["extra_sources"].as_array().unwrap() {
        file(path.as_str().unwrap());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(
        out.join("active_device.rs"),
        format!(
            "#[path = {source:?}]\nmod implementation;\npub type Active = implementation::Board;\n"
        ),
    )
    .expect("BSP selection output");
    println!("cargo:rustc-link-arg=-T{}", linker.display());
    println!(
        "cargo:rustc-link-arg=-L{}",
        root.join(
            if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
                "kernel/src/arch/x86_64"
            } else {
                "kernel/src/arch/aarch64"
            }
        )
        .display()
    );
    println!("cargo:rustc-env=GEN_OS_ENTRY={}", entry.display());
}

fn store_configuration() {
    use std::{env, fs, path::PathBuf};
    for name in [
        "GEN_OS_STORE_CA",
        "GEN_OS_STORE_HOST",
        "GEN_OS_STORE_IP",
        "GEN_OS_STORE_PORT",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("build output"));
    let enabled = env::var_os("GEN_OS_STORE_CA");
    let (host, ip, port, root) = if let Some(path) = enabled {
        let path = fs::canonicalize(path).expect("store CA file");
        println!("cargo:rerun-if-changed={}", path.display());
        let root = fs::read(path).expect("store CA DER");
        assert!(!root.is_empty() && root.len() <= 8192, "store CA limit");
        let host = env::var("GEN_OS_STORE_HOST").expect("GEN_OS_STORE_HOST is required");
        assert!(
            !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'),
            "DNS name required"
        );
        let ip = env::var("GEN_OS_STORE_IP")
            .expect("GEN_OS_STORE_IP is required")
            .parse::<std::net::Ipv4Addr>()
            .expect("store IPv4")
            .octets();
        let port = env::var("GEN_OS_STORE_PORT")
            .unwrap_or_else(|_| "443".into())
            .parse::<u16>()
            .expect("store port");
        assert!(port > 0);
        (host, ip, port, root)
    } else {
        (String::new(), [0; 4], 443, Vec::new())
    };
    fs::write(out.join("store_root.der"), root).expect("CA output");
    fs::write(out.join("store_config.rs"),format!("pub const HOST:&str={host:?};pub const IP:[u8;4]={ip:?};pub const PORT:u16={port};pub static ROOT:&[u8]=include_bytes!(concat!(env!(\"OUT_DIR\"),\"/store_root.der\"));")).expect("store config output");
}

fn cloud_configuration() {
    use std::{env, fs, path::PathBuf};
    for name in [
        "GEN_OS_CLOUD_CA",
        "GEN_OS_CLOUD_HOST",
        "GEN_OS_CLOUD_IP",
        "GEN_OS_CLOUD_PORT",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("build output"));
    let (host, ip, port, root) = if let Some(path) = env::var_os("GEN_OS_CLOUD_CA") {
        let path = fs::canonicalize(path).expect("cloud CA file");
        println!("cargo:rerun-if-changed={}", path.display());
        let root = fs::read(path).expect("cloud CA DER");
        assert!(!root.is_empty() && root.len() <= 8192, "cloud CA limit");
        let host = env::var("GEN_OS_CLOUD_HOST").expect("GEN_OS_CLOUD_HOST is required");
        assert!(
            !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
            "cloud DNS name required"
        );
        let ip = env::var("GEN_OS_CLOUD_IP")
            .expect("GEN_OS_CLOUD_IP is required")
            .parse::<std::net::Ipv4Addr>()
            .expect("cloud IPv4")
            .octets();
        let port = env::var("GEN_OS_CLOUD_PORT")
            .unwrap_or_else(|_| "443".into())
            .parse::<u16>()
            .expect("cloud port");
        assert!(port != 0);
        (host, ip, port, root)
    } else {
        assert!(
            env::var_os("GEN_OS_CLOUD_HOST").is_none()
                && env::var_os("GEN_OS_CLOUD_IP").is_none()
                && env::var_os("GEN_OS_CLOUD_PORT").is_none(),
            "cloud endpoint requires a CA"
        );
        (String::new(), [0; 4], 443, Vec::new())
    };
    let audience = if host.is_empty() {
        String::new()
    } else if port == 443 {
        format!("https://{host}")
    } else {
        format!("https://{host}:{port}")
    };
    fs::write(out.join("cloud_root.der"), root).expect("cloud CA output");
    fs::write(out.join("cloud_config.rs"),format!("pub const HOST:&str={host:?};pub const IP:[u8;4]={ip:?};pub const PORT:u16={port};pub const AUDIENCE:&str={audience:?};pub static ROOT:&[u8]=include_bytes!(concat!(env!(\"OUT_DIR\"),\"/cloud_root.der\"));")).expect("cloud config output");
}
