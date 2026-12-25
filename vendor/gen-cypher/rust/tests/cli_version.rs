#![cfg(feature = "legacy-interop")]

use std::process::Command;

#[test]
fn cli_version_matches_cargo_release() {
    for argument in ["version", "--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_gen-cypher"))
            .arg(argument)
            .output()
            .expect("run CLI version");
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8 CLI version"),
            format!("gen-cypher {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn cli_help_starts_with_current_release() {
    let output = Command::new(env!("CARGO_BIN_EXE_gen-cypher"))
        .arg("--help")
        .output()
        .expect("run CLI help");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout)
            .expect("UTF-8 CLI help")
            .lines()
            .next(),
        Some(concat!("gen-cypher ", env!("CARGO_PKG_VERSION")))
    );
}
