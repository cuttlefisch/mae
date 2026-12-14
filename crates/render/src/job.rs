//! One render job, run by the sandboxed child process (ADR-126 D1, D4).
//!
//! The parent has verified every input and written it into the job
//! directory: the HTML, the template and style from their verified bytes,
//! the printable attachments as `<sha>.<ext>`, and [`Plan`]. The child
//! applies the sandbox to itself, runs the engines in the job directory, and
//! leaves the PDF there on success.
//!
//! The job directory is the only place the engines may write, so nothing the
//! parent trusts is read from it but the PDF, and that only as a regular
//! file with one link. The child's [`Outcome`] goes to `outcome.json` beside
//! the job, through a descriptor opened before the sandbox: the engines can
//! neither reach it nor plant it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::args::{
    engine_env, pandoc_args, pandoc_read_args, LOG_FILE, PDF_FILE, READ_FILE, TEX_FILE, TREE_FILE,
    XELATEX_ARGS,
};
use crate::check::{check_hyphenation, check_log, check_tex};
use crate::images::rewrite_images;
use crate::pins::Attachments;
use crate::profile::{CopyKind, Document, ExportConfig};
use crate::sandbox::{self, Enforced};
use crate::{Failure, Refusal};

pub const PLAN_FILE: &str = "plan.json";
pub const OUTCOME_FILE: &str = "outcome.json";

/// What the parent hands the child, besides the files.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub document: Document,
    /// The printable type of each attachment, by hash.
    pub attachments: Attachments,
}

/// The engines' versions, as they report them (D5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engines {
    pub pandoc: String,
    pub xelatex: String,
}

/// What the child leaves for the parent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Rendered { engines: Engines, sandbox: Enforced },
    Refused { refusals: Vec<Refusal> },
    Failed { failure: Failure },
}

/// The child's whole run. Never panics on a bad input: every way it can
/// end is an [`Outcome`], which it writes into the job before returning.
pub fn run(job: &Path, config: &ExportConfig) -> Outcome {
    if let Err(failure) = close_inherited() {
        return Outcome::Failed { failure };
    }
    // Not dumpable: no process of the same user may trace or read the
    // child, engines included (they reset it on exec, and are refused
    // ptrace by the filter besides).
    #[cfg(target_os = "linux")]
    // SAFETY: prctl with constant arguments.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
    let mut out = match outcome_file(job) {
        Ok(f) => f,
        Err(failure) => return Outcome::Failed { failure },
    };
    let outcome = match plan(job).and_then(|p| render(job, config, &p)) {
        Ok(o) => o,
        Err(failure) => Outcome::Failed { failure },
    };
    use std::io::Write;
    let _ = out.write_all(&serde_json::to_vec(&outcome).unwrap_or_default());
    outcome
}

/// Where the child's outcome goes: beside the job, never in it.
pub fn outcome_path(job: &Path) -> PathBuf {
    job.parent().unwrap_or(job).join(OUTCOME_FILE)
}

/// Opened before the sandbox exists, close-on-exec, so no engine holds it.
fn outcome_file(job: &Path) -> Result<fs::File, Failure> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(outcome_path(job))
        .map_err(|e| Failure::config(format!("the job's outcome: {e}")))
}

/// Every descriptor but the standard three is closed before anything runs:
/// whatever the caller left open (a socket, say) is not the engines'.
/// Where `close_range` is missing (before Linux 5.9, or filtered), each
/// open descriptor is closed by number instead; one that stays open fails
/// the job.
fn close_inherited() -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: close_range(2) on numbers this process does not use:
        // nothing has been opened yet, and std holds none of its own.
        if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } == 0 {
            return Ok(());
        }
    }
    let open: Vec<i32> = fs::read_dir("/dev/fd")
        .map_err(|e| Failure::config(format!("/dev/fd: {e}")))?
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect();
    for fd in open {
        // SAFETY: closing a descriptor number; the directory's own, which
        // is already closed, gives EBADF and is ignored.
        unsafe { libc::close(fd) };
    }
    // SAFETY: fcntl(F_GETFD) only asks whether a number is open.
    match (3..1024).find(|&fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0) {
        None => Ok(()),
        Some(fd) => Err(Failure::config(format!("descriptor {fd} stayed open"))),
    }
}

/// The HTML's own metadata (`<title>`, `<meta name=…>`) is the document's
/// text in the place pandoc reads the furniture from: dropped, so the only
/// metadata the writer sees is what `-M` gives it (ADR-126 D3).
fn without_metadata(tree: &mut serde_json::Value) {
    if let Some(meta) = tree.get_mut("meta") {
        *meta = serde_json::json!({});
    }
}

fn plan(job: &Path) -> Result<Plan, Failure> {
    let bytes = fs::read(job.join(PLAN_FILE)).map_err(|e| Failure::config(e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| Failure::config(format!("plan: {e}")))
}

fn render(job: &Path, config: &ExportConfig, plan: &Plan) -> Result<Outcome, Failure> {
    let doc = &plan.document;
    let profile = config.profile_for(doc)?;
    let mut sandbox_config = config.sandbox.clone();
    sandbox_config.read_only.push(profile.fonts.dir.clone());
    let enforced = sandbox::apply(&sandbox_config, job)?;

    let env = engine_env(doc.epoch, job, &config.sandbox.path)?;
    let engines = Engines {
        pandoc: version(job, &env, "pandoc")?,
        xelatex: version(job, &env, "xelatex")?,
    };

    engine(job, &env, "pandoc", &pandoc_read_args())?;
    let mut tree: serde_json::Value = read_json(&job.join(READ_FILE))?;
    without_metadata(&mut tree);
    let refusals = rewrite_images(&mut tree, &plan.attachments);
    if !refusals.is_empty() {
        return Ok(Outcome::Refused { refusals });
    }
    fs::write(job.join(TREE_FILE), tree.to_string()).map_err(io_failure)?;

    engine(job, &env, "pandoc", &pandoc_args(doc, profile)?)?;
    let tex = fs::read_to_string(job.join(TEX_FILE)).map_err(io_failure)?;
    let refusals = check_tex(&tex, doc.copy == CopyKind::Draft);
    if !refusals.is_empty() {
        return Ok(Outcome::Refused { refusals });
    }

    let xelatex: Vec<String> = XELATEX_ARGS.iter().map(|a| a.to_string()).collect();
    for _ in 0..2 {
        engine(job, &env, "xelatex", &xelatex)?;
    }
    let log =
        String::from_utf8_lossy(&fs::read(job.join(LOG_FILE)).map_err(io_failure)?).into_owned();
    check_hyphenation(&log, &doc.language)?;
    let refusals = check_log(&log, profile.max_overfull_pt);
    if !refusals.is_empty() {
        return Ok(Outcome::Refused { refusals });
    }
    if !job.join(PDF_FILE).is_file() {
        return Err(Failure::Engine {
            program: "xelatex".into(),
            status: Some(0),
        });
    }
    Ok(Outcome::Rendered {
        engines,
        sandbox: enforced,
    })
}

fn io_failure(e: std::io::Error) -> Failure {
    Failure::Engine {
        program: format!("mae-render: {e}"),
        status: None,
    }
}

fn read_json(path: &PathBuf) -> Result<serde_json::Value, Failure> {
    let bytes = fs::read(path).map_err(io_failure)?;
    serde_json::from_slice(&bytes).map_err(|e| Failure::Engine {
        program: format!("pandoc wrote a tree that is not JSON: {e}"),
        status: None,
    })
}

/// The engine's absolute path, searched in the configured `PATH`.
///
/// Spawning by bare name with a replaced environment makes std fall back
/// from `posix_spawn` to a fork path that calls a syscall the sandbox's
/// filter refuses (measured: `EPERM`). An absolute path spawns directly.
pub fn resolve(program: &str, path: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    path.split(':')
        .filter(|d| d.starts_with('/'))
        .map(|d| Path::new(d).join(program))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

fn path_of(env: &[(String, String)]) -> &str {
    env.iter()
        .find(|(k, _)| k == "PATH")
        .map_or("", |(_, v)| v.as_str())
}

fn command(job: &Path, env: &[(String, String)], program: &str) -> Result<Command, Failure> {
    let exe = resolve(program, path_of(env)).ok_or_else(|| Failure::Engine {
        program: format!("{program}: not found on the configured PATH"),
        status: None,
    })?;
    let mut c = Command::new(exe);
    c.current_dir(job)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null());
    Ok(c)
}

/// Runs an engine to completion. Its output goes to this process's stdout,
/// which the parent has pointed at stderr: never at the PDF's stream.
fn engine(
    job: &Path,
    env: &[(String, String)],
    program: &str,
    args: &[String],
) -> Result<(), Failure> {
    let status = command(job, env, program)?
        .args(args)
        .status()
        .map_err(|e| Failure::Engine {
            program: format!("{program}: {e}"),
            status: None,
        })?;
    match status.success() {
        true => Ok(()),
        false => Err(engine_failure(program, status)),
    }
}

/// An engine stopped by a signal from a limit is the limit; anything else
/// is the engine's failure.
fn engine_failure(program: &str, status: std::process::ExitStatus) -> Failure {
    use std::os::unix::process::ExitStatusExt;
    match status.signal() {
        Some(libc::SIGXCPU) => Failure::Limit {
            what: format!("{program}: cpu time"),
        },
        // The CPU limit's hard kill, or the cgroup's memory limit.
        Some(libc::SIGKILL) => Failure::Limit {
            what: format!("{program}: killed (cpu or memory)"),
        },
        Some(libc::SIGXFSZ) => Failure::Limit {
            what: format!("{program}: file size"),
        },
        _ => Failure::Engine {
            program: program.into(),
            status: status.code(),
        },
    }
}

/// The first line of `program --version`.
fn version(job: &Path, env: &[(String, String)], program: &str) -> Result<String, Failure> {
    let out = command(job, env, program)?
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .map_err(|e| Failure::Engine {
            program: format!("{program}: {e}"),
            status: None,
        })?;
    let text = String::from_utf8_lossy(&out.stdout);
    match (out.status.success(), text.lines().next()) {
        (true, Some(line)) if !line.trim().is_empty() => Ok(line.trim().to_string()),
        _ => Err(engine_failure(program, out.status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_is_found_only_as_an_executable_file_on_an_absolute_path_entry() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        fs::create_dir(&bin).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::write(bin.join("tool"), "").unwrap();
        fs::write(bin.join("plain"), "").unwrap();
        fs::set_permissions(bin.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(bin.join("dir")).unwrap();
        let path = format!("relative:{}", bin.display());
        assert_eq!(resolve("tool", &path), Some(bin.join("tool")));
        assert_eq!(resolve("plain", &path), None);
        assert_eq!(resolve("dir", &path), None);
        assert_eq!(resolve("missing", &path), None);
        assert_eq!(resolve("tool", "relative"), None);
    }

    #[test]
    fn the_htmls_own_metadata_never_reaches_the_writer() {
        let mut tree = serde_json::json!({
            "pandoc-api-version": [1, 23],
            "meta": {"footer-left": {"t": "MetaString", "c": "Approved copy"},
                     "draft": {"t": "MetaBool", "c": true}},
            "blocks": [{"t": "Para", "c": []}],
        });
        without_metadata(&mut tree);
        assert_eq!(tree["meta"], serde_json::json!({}));
        assert_eq!(tree["blocks"].as_array().unwrap().len(), 1);
    }
}
