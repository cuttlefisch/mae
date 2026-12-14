//! A hermetic run: `mae --test PATH --clean` (and `mae check` and `mae org`,
//! which are always hermetic) must not read the user's configuration, touch the user's data,
//! or reach a running daemon, so a result depends on its inputs alone.
//!
//! Before anything else runs (logging can open a file in the data directory),
//! every directory MAE resolves is pointed into a fresh, private sandbox:
//! `HOME` and the XDG config, data, cache, state and runtime directories
//! (principle #13 makes every MAE path XDG-first, and the daemon's socket
//! lives in the runtime directory, so the user's daemon cannot be found), and
//! every `MAE_*` variable is removed (they steer collab, the daemon socket and
//! module paths). The user's `init.scm`, `config.scm`, modules, trusted
//! projects and KB stores are then simply not there; MAE's embedded modules
//! still load. The sandbox is deleted before the process exits.

use std::path::PathBuf;
use std::sync::OnceLock;

static SANDBOX: OnceLock<PathBuf> = OnceLock::new();

/// Whether these arguments ask for a hermetic run.
pub(crate) fn wanted(args: &[String]) -> bool {
    let test = args.iter().any(|a| a == "--test");
    let clean = args.iter().any(|a| a == "--clean" || a == "-q");
    let always = args.get(1).is_some_and(|a| a == "check" || a == "org");
    (test && clean) || always
}

/// Enter the sandbox: create it and point the environment into it. Must be
/// called first thing in `main`, while the process is still single-threaded.
pub(crate) fn enter() -> std::io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!(
        "mae-hermetic-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let dirs = [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_RUNTIME_DIR", "run"),
    ];
    for (_, sub) in dirs {
        std::fs::create_dir_all(root.join(sub))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    let steering: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| k.starts_with("MAE_"))
        .collect();
    // SAFETY-equivalent note: edition 2021 `set_var` is safe; it is called
    // before any thread is spawned (first thing in main), as it must be.
    for k in steering {
        std::env::remove_var(k);
    }
    for (var, sub) in dirs {
        std::env::set_var(var, root.join(sub));
    }
    // No first-run wizard in a hermetic run: there is no user to ask.
    std::env::set_var("MAE_SKIP_WIZARD", "1");
    let _ = SANDBOX.set(root.clone());
    Ok(root)
}

/// Whether this process is running hermetically.
pub(crate) fn active() -> bool {
    SANDBOX.get().is_some()
}

/// Delete the sandbox (if any) and exit with `code`.
pub(crate) fn exit(code: i32) -> ! {
    if let Some(root) = SANDBOX.get() {
        let _ = std::fs::remove_dir_all(root);
    }
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::wanted;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// `check` and `org` are always hermetic; `--test` only with
    /// `--clean`/`-q`; nothing else (an `org` that is not the subcommand,
    /// such as a file named `org`, is not).
    #[test]
    fn which_runs_are_hermetic() {
        assert!(wanted(&args(&["mae", "check", "--kb-dir", "x"])));
        assert!(wanted(&args(&["mae", "org", "probe", "--dir", "x"])));
        assert!(!wanted(&args(&["mae", "notes.org", "org"])));
        assert!(wanted(&args(&["mae", "--test", "t.scm", "--clean"])));
        assert!(wanted(&args(&["mae", "--test", "t.scm", "-q"])));
        assert!(!wanted(&args(&["mae", "--test", "t.scm"])));
        assert!(!wanted(&args(&["mae", "--clean"])));
        assert!(!wanted(&args(&["mae", "notes.org"])));
    }
}
