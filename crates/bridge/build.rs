//! Records, at build time, what Settings > About > Components shows about
//! how the engine was built: the Rust compiler's own `--version` (from the
//! `RUSTC` Cargo sets for build scripts) and the versions of a few crates
//! from the workspace's `Cargo.lock`. Nothing is typed by hand: a value
//! that cannot be read is recorded as empty, and the app then says so.

use std::path::Path;
use std::process::Command;

/// Crates whose locked version the About page lists.
const LOCKED: &[&str] = &[
    "flutter_rust_bridge",
    "rusqlite",
    "git2",
    "duckdb",
    "tokio-postgres",
    "mysql",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let lock = Path::new(&manifest).join("../../Cargo.lock");
    println!("cargo:rerun-if-changed={}", lock.display());

    let rustc = std::env::var_os("RUSTC")
        .and_then(|rustc| Command::new(rustc).arg("--version").output().ok())
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let text = std::fs::read_to_string(&lock).unwrap_or_default();
    let packages = parse_lock(&text);
    let mut out = String::new();
    out.push_str(&format!("pub const RUSTC_VERSION: &str = {rustc:?};\n"));
    out.push_str("pub const LOCKED_CRATES: &[(&str, &str)] = &[\n");
    for name in LOCKED {
        let versions: Vec<&str> = packages
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect();
        // Several locked versions of one crate: list them all rather than pick one.
        let version = versions.join(", ");
        out.push_str(&format!("    ({name:?}, {version:?}),\n"));
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("build_info.rs");
    if let Err(e) = std::fs::write(&dest, out) {
        panic!("cannot write {}: {e}", dest.display());
    }
}

/// `(name, version)` of every `[[package]]` in a `Cargo.lock`.
fn parse_lock(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    // Only `[[package]]` tables describe what is built; other tables (such
    // as `[[patch.unused]]`) carry their own name/version pairs.
    let mut in_package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[[package]]";
            name = None;
        } else if !in_package {
            continue;
        } else if let Some(v) = value_of(line, "name") {
            name = Some(v);
        } else if let Some(v) = value_of(line, "version") {
            if let Some(n) = name.take() {
                out.push((n, v));
            }
        }
    }
    out
}

fn value_of(line: &str, key: &str) -> Option<String> {
    let (k, v) = line.split_once('=')?;
    (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
}
