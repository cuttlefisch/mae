//! Pins the dev-profile debuginfo settings of both workspaces. They live here
//! because this crate's tests run in CI and belong to neither workspace.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const WHY: &str = "full debuginfo was 66-69% of each 731-957 MB daemon test binary \
    (line tables about 6%) and a worktree's target/ about 38 GB. For a debugger session use \
    CARGO_PROFILE_DEV_DEBUG=2 (CONTRIBUTING.md, \"Debug information\") instead of editing this";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> toml::Table {
    let path = repo().join(rel);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{rel}: {e}"));
    toml::from_str(&text).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn debug_of<'a>(manifest: &'a toml::Table, package: Option<&str>) -> Option<&'a toml::Value> {
    let dev = manifest.get("profile")?.get("dev")?;
    match package {
        Some(name) => dev.get("package")?.get(name)?.get("debug"),
        None => dev.get("debug"),
    }
}

#[test]
fn both_workspaces_keep_line_tables_for_our_code_and_none_for_dependencies() {
    for manifest in ["Cargo.toml", "daemon/Cargo.toml"] {
        let m = read(manifest);
        assert_eq!(
            debug_of(&m, None).and_then(|v| v.as_str()),
            Some("line-tables-only"),
            "{manifest} [profile.dev] debug: line tables keep file:line in backtraces; {WHY}"
        );
        assert_eq!(
            debug_of(&m, Some("*")).and_then(|v| v.as_bool()),
            Some(false),
            "{manifest} [profile.dev.package.\"*\"] debug: dependencies carry none; {WHY}"
        );
    }
}

/// `package."*"` matches every non-member, and to the daemon workspace the
/// `shared/` crates are non-members: without their own entry their backtrace
/// frames lose file:line.
#[test]
fn the_daemon_keeps_line_tables_for_the_shared_crates_it_builds() {
    let manifest = read("daemon/Cargo.toml");
    let members: BTreeSet<String> = manifest["workspace"]
        .get("members")
        .and_then(|m| m.as_array())
        .map(|m| m.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|dir| {
            let m = read(&format!("daemon/{dir}/Cargo.toml"));
            m["package"]["name"].as_str().unwrap().to_owned()
        })
        .chain(
            manifest
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .map(str::to_owned),
        )
        .collect();
    let lock = read("daemon/Cargo.lock");
    let ours: Vec<&str> = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        // No `source` means a path dependency. Vendored or patched third-party
        // code by path is not ours, hence the prefix.
        .filter(|p| p.get("source").is_none())
        .filter_map(|p| p["name"].as_str())
        .filter(|n| n.starts_with("mae") && !members.contains(*n))
        .collect();
    assert!(
        !ours.is_empty(),
        "found no shared crates in daemon/Cargo.lock"
    );
    for name in ours {
        assert_eq!(
            debug_of(&manifest, Some(name)).and_then(|v| v.as_str()),
            Some("line-tables-only"),
            "daemon/Cargo.toml needs [profile.dev.package.{name}] debug = \"line-tables-only\""
        );
    }
}
