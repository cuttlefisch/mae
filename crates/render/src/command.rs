//! The `mae-render` command's parent process (ADR-126 D1).
//!
//! It never runs an engine. It reads the request, verifies every input,
//! writes the job, runs the sandboxed child under a wall-clock limit, and
//! answers:
//! - **exit 0**: the whole PDF on stdout, written only once complete, and the
//!   result (fingerprint, engines, sandbox) on fd 4;
//! - **exit 2**: the document's refusals on fd 4;
//! - **exit 3**: the operator's failure on fd 4.
//!
//! Input: the HTML on stdin, the document's metadata as JSON on fd 3.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::args::{HTML_FILE, PDF_FILE, TEMPLATE_FILE};
use crate::images::ATTACHMENTS_DIR;
use crate::job::{self, outcome_path, Engines, Outcome, Plan, PLAN_FILE};
use crate::pins::{verify_attachments, verify_fonts, verify_pinned, Attachments};
use crate::profile::{style_package, Document, ExportConfig, Profile};
use crate::sandbox::Enforced;
use crate::{Failure, Refusal};

pub const EXIT_REFUSED: u8 = 2;
pub const EXIT_FAILED: u8 = 3;
const METADATA_FD: i32 = 3;
const RESULT_FD: i32 = 4;
/// The metadata is a title and some fields: anything near this is not one.
pub const MAX_METADATA_BYTES: u64 = 1 << 20;

/// The command line: `mae-render --config FILE [--attachments DIR]
/// [--work DIR]`, or the child's `--job DIR --config FILE`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub config: Option<PathBuf>,
    pub attachments: Option<PathBuf>,
    pub work: Option<PathBuf>,
    pub job: Option<PathBuf>,
}

pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let slot = match flag.as_str() {
            "--config" => &mut out.config,
            "--attachments" => &mut out.attachments,
            "--work" => &mut out.work,
            "--job" => &mut out.job,
            other => return Err(format!("unknown argument {other:?}")),
        };
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        if slot.replace(PathBuf::from(value)).is_some() {
            return Err(format!("{flag} given twice"));
        }
    }
    if out.config.is_none() {
        return Err("--config is required".into());
    }
    Ok(out)
}

/// What the parent answers with: the exit status and fd 4's JSON, and the
/// PDF on success.
#[derive(Debug)]
pub enum Answer {
    Pdf { pdf: Vec<u8>, result: Value },
    Refused(Vec<Refusal>),
    Failed(Failure),
}

impl Answer {
    pub fn exit_code(&self) -> u8 {
        match self {
            Answer::Pdf { .. } => 0,
            Answer::Refused(_) => EXIT_REFUSED,
            Answer::Failed(_) => EXIT_FAILED,
        }
    }

    pub fn result_json(&self) -> Value {
        match self {
            Answer::Pdf { result, .. } => result.clone(),
            Answer::Refused(r) => json!({ "refusals": r }),
            Answer::Failed(f) => json!({ "failure": f }),
        }
    }
}

pub fn load_config(path: &Path) -> Result<ExportConfig, Failure> {
    load_config_text(path).map(|(_, c)| c)
}

/// The configuration and the text it was parsed from: the child is handed
/// that text, so the two cannot disagree if the file changes in between.
fn load_config_text(path: &Path) -> Result<(String, ExportConfig), Failure> {
    let text = fs::read_to_string(path)
        .map_err(|e| Failure::config(format!("{}: {e}", path.display())))?;
    let config =
        toml::from_str(&text).map_err(|e| Failure::config(format!("{}: {e}", path.display())))?;
    Ok((text, config))
}

/// A file the engines could have written, read as the parent may: a regular
/// file with one link, opened without following a symlink or blocking on a
/// FIFO, and read no further than `max`. `None` is over `max`.
pub fn read_job_file(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(format!("{}: not a regular file of its own", path.display()));
    }
    read_bounded(&mut f, max).map_err(|e| e.to_string())
}

/// The child's configuration, beside the job.
const CHILD_CONFIG_FILE: &str = "config.toml";
/// The job directory, inside the render's own temporary directory.
const JOB_DIR: &str = "job";

fn read_bounded(r: &mut impl Read, max: u64) -> Result<Option<Vec<u8>>, std::io::Error> {
    let mut buf = Vec::new();
    r.take(max + 1).read_to_end(&mut buf)?;
    Ok((buf.len() as u64 <= max).then_some(buf))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The inputs a render reads, all verified, held in memory.
struct Inputs {
    html: Vec<u8>,
    template: Vec<u8>,
    style: Vec<u8>,
    attachments: Attachments,
    attachments_dir: Option<PathBuf>,
}

/// Everything the parent decides before a job exists: sizes, pins and
/// attachments. A refusal here costs no engine run.
fn gather(
    profile: &Profile,
    html: Vec<u8>,
    attachments_dir: Option<&Path>,
) -> Result<Result<Inputs, Vec<Refusal>>, Failure> {
    let template = verify_pinned(&profile.template)?;
    let style = verify_pinned(&profile.style)?;
    verify_fonts(&profile.fonts)?;
    let (attachments, total) = match attachments_dir {
        Some(dir) => verify_attachments(dir, profile.limits.max_attachments_bytes)?,
        None => (Attachments::new(), 0),
    };
    if total > profile.limits.max_attachments_bytes {
        return Ok(Err(vec![Refusal::AttachmentsTooLarge {
            bytes: total,
            max: profile.limits.max_attachments_bytes,
        }]));
    }
    Ok(Ok(Inputs {
        html,
        template,
        style,
        attachments,
        attachments_dir: attachments_dir.map(Path::to_path_buf),
    }))
}

fn write_job(
    job: &Path,
    profile: &Profile,
    doc: &Document,
    inputs: &Inputs,
) -> Result<(), Failure> {
    let io = |e: std::io::Error| Failure::config(format!("writing the job: {e}"));
    let package = style_package(&profile.style.path).map_err(Failure::config)?;
    fs::write(job.join(HTML_FILE), &inputs.html).map_err(io)?;
    fs::write(job.join(TEMPLATE_FILE), &inputs.template).map_err(io)?;
    fs::write(job.join(format!("{package}.sty")), &inputs.style).map_err(io)?;
    let dir = job.join(ATTACHMENTS_DIR);
    fs::create_dir(&dir).map_err(io)?;
    if let Some(src) = &inputs.attachments_dir {
        for (hash, ext) in &inputs.attachments {
            if let Some(ext) = ext {
                // Copied from the bytes just verified would mean holding
                // them all; they were verified in place and are copied now,
                // so the copy is re-checked against its name.
                let bytes = fs::read(src.join(hash)).map_err(io)?;
                if sha256_hex(&bytes) != *hash {
                    return Err(Failure::PinMismatch {
                        path: src.join(hash).display().to_string(),
                    });
                }
                fs::write(dir.join(format!("{hash}.{ext}")), bytes).map_err(io)?;
            }
        }
    }
    let plan = Plan {
        document: doc.clone(),
        attachments: inputs.attachments.clone(),
    };
    fs::write(
        job.join(PLAN_FILE),
        serde_json::to_vec(&plan).map_err(|e| Failure::config(e.to_string()))?,
    )
    .map_err(io)
}

/// What the render was made from (ADR-126 D5): the same fingerprint means
/// the same input, profile, pinned files and engines, so the same bytes.
pub fn fingerprint(
    html: &[u8],
    doc: &Document,
    profile: &Profile,
    attachments: &Attachments,
    engines: &Engines,
) -> String {
    let canonical = json!({
        "v": 1,
        "html": sha256_hex(html),
        "document": doc,
        "profile": {
            "name": doc.profile,
            "engine": profile.engine,
            "template": profile.template.sha256,
            "style": profile.style.sha256,
            "fonts": profile.fonts.manifest_sha256,
            "size": profile.size,
            "geometry": profile.geometry,
            "max_overfull_pt": profile.max_overfull_pt,
            "furniture": profile.furniture,
        },
        "attachments": attachments.keys().collect::<Vec<_>>(),
        "engines": engines,
    });
    sha256_hex(canonical.to_string().as_bytes())
}

/// Runs the child on the job, under the wall-clock limit, and reads what it
/// left. The child is its own process group, so the limit kills the
/// engines with it.
fn run_child(job: &Path, config_path: &Path, config: &ExportConfig) -> Result<Outcome, Failure> {
    use std::os::unix::process::ExitStatusExt;
    let me = std::env::current_exe().map_err(|e| Failure::config(e.to_string()))?;
    let stderr = std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|e| Failure::config(e.to_string()))?;
    let mut child = Command::new(me)
        .arg("--job")
        .arg(job)
        .arg("--config")
        .arg(config_path)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::from(stderr))
        .process_group(0)
        .spawn()
        .map_err(|e| Failure::config(format!("starting the job: {e}")))?;
    let deadline = Instant::now() + Duration::from_secs(config.sandbox.wall_seconds);
    let status = loop {
        if exited(child.id()) {
            // Whatever the engines left running goes with the child. Killed
            // before the child is reaped: until then its pid, and so the
            // group's id, cannot be anyone else's.
            // SAFETY: kill(2) on the child's own process group.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            break child.wait().map_err(|e| Failure::config(e.to_string()))?;
        }
        if Instant::now() >= deadline {
            // SAFETY: kill(2) on the child's own process group.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            return Err(Failure::Limit {
                what: "wall-clock time".into(),
            });
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    // A child that did not exit by itself left no outcome to trust.
    match status.signal() {
        Some(libc::SIGXCPU) => {
            return Err(Failure::Limit {
                what: "cpu time".into(),
            })
        }
        Some(libc::SIGKILL) => {
            return Err(Failure::Limit {
                what: "killed (cpu or memory)".into(),
            })
        }
        Some(_) => {
            return Err(Failure::Engine {
                program: "mae-render job".into(),
                status: None,
            })
        }
        None => {}
    }
    let bytes = read_job_file(&outcome_path(job), MAX_METADATA_BYTES)
        .map_err(|e| Failure::config(format!("the job's outcome: {e}")))?
        .ok_or_else(|| Failure::config("the job's outcome is over 1 MiB"))?;
    serde_json::from_slice(&bytes).map_err(|e| Failure::config(format!("the job's outcome: {e}")))
}

/// Whether the child has ended, without reaping it (`WNOWAIT`).
fn exited(pid: u32) -> bool {
    // SAFETY: waitid on our own child, into a zeroed siginfo it fills.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) == 0
            && info.si_pid() != 0
    }
}

/// The parent's whole run, given its inputs as bytes.
pub fn render(
    config_text: &str,
    config: &ExportConfig,
    doc: &Document,
    html: Vec<u8>,
    attachments_dir: Option<&Path>,
    work: &Path,
) -> Answer {
    match render_inner(config_text, config, doc, html, attachments_dir, work) {
        Ok(a) => a,
        Err(f) => Answer::Failed(f),
    }
}

fn render_inner(
    config_text: &str,
    config: &ExportConfig,
    doc: &Document,
    html: Vec<u8>,
    attachments_dir: Option<&Path>,
    work: &Path,
) -> Result<Answer, Failure> {
    let profile = config.profile_for(doc)?;
    let max_html = profile.limits.max_html_bytes;
    if html.len() as u64 > max_html {
        return Ok(Answer::Refused(vec![Refusal::HtmlTooLarge {
            bytes: html.len() as u64,
            max: max_html,
        }]));
    }
    let inputs = match gather(profile, html, attachments_dir)? {
        Ok(i) => i,
        Err(refusals) => return Ok(Answer::Refused(refusals)),
    };
    let tmp = tempfile::Builder::new()
        .prefix("mae-render-")
        .tempdir_in(work)
        .map_err(|e| Failure::config(format!("{}: {e}", work.display())))?;
    let io = |e: std::io::Error| Failure::config(format!("writing the job: {e}"));
    let job = tmp.path().join(JOB_DIR);
    fs::create_dir(&job).map_err(io)?;
    let child_config = tmp.path().join(CHILD_CONFIG_FILE);
    fs::write(&child_config, config_text).map_err(io)?;
    write_job(&job, profile, doc, &inputs)?;
    let (engines, sandbox) = match run_child(&job, &child_config, config)? {
        Outcome::Rendered { engines, sandbox } => (engines, sandbox),
        Outcome::Refused { refusals } => return Ok(Answer::Refused(refusals)),
        Outcome::Failed { failure } => return Err(failure),
    };
    let max_pdf = profile.limits.max_pdf_bytes;
    let pdf = match read_job_file(&job.join(PDF_FILE), max_pdf) {
        Ok(Some(pdf)) => pdf,
        Ok(None) => {
            let bytes = fs::symlink_metadata(job.join(PDF_FILE)).map_or(max_pdf + 1, |m| m.len());
            return Ok(Answer::Refused(vec![Refusal::PdfTooLarge {
                bytes,
                max: max_pdf,
            }]));
        }
        Err(e) => {
            return Err(Failure::Engine {
                program: format!("xelatex left no PDF to read: {e}"),
                status: Some(0),
            })
        }
    };
    let result = result_json(
        fingerprint(&inputs.html, doc, profile, &inputs.attachments, &engines),
        &engines,
        &sandbox,
        pdf.len(),
    );
    Ok(Answer::Pdf { pdf, result })
}

fn result_json(fingerprint: String, engines: &Engines, sandbox: &Enforced, bytes: usize) -> Value {
    #[derive(Serialize)]
    struct Result<'a> {
        fingerprint: String,
        engine_versions: &'a Engines,
        sandbox: &'a Enforced,
        bytes: usize,
    }
    serde_json::to_value(Result {
        fingerprint,
        engine_versions: engines,
        sandbox,
        bytes,
    })
    .unwrap_or(Value::Null)
}

/// An inherited descriptor, marked close-on-exec so no engine inherits it.
fn inherited(fd: i32) -> Option<File> {
    // SAFETY: fcntl on a descriptor number; ownership is taken only if it
    // is open, and only once per number.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 {
            return None;
        }
        libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        Some(File::from_raw_fd(fd))
    }
}

/// The process's entry point; returns the exit status.
pub fn main(args: &[String]) -> u8 {
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("mae-render: {e}");
            return EXIT_FAILED;
        }
    };
    let config_path = args.config.as_deref().unwrap_or(Path::new(""));
    if let Some(job_dir) = &args.job {
        return match load_config(config_path) {
            Ok(config) => match job::run(job_dir, &config) {
                Outcome::Failed { .. } => EXIT_FAILED,
                Outcome::Refused { .. } => EXIT_REFUSED,
                Outcome::Rendered { .. } => 0,
            },
            Err(_) => EXIT_FAILED,
        };
    }
    let (Some(mut meta_fd), Some(mut result_fd)) = (inherited(METADATA_FD), inherited(RESULT_FD))
    else {
        eprintln!("mae-render: the metadata must be on fd 3 and fd 4 open for the result");
        return EXIT_FAILED;
    };
    let answer = parent(config_path, &args, &mut meta_fd);
    // The result first: a PDF goes out only with its result delivered.
    if result_fd
        .write_all(answer.result_json().to_string().as_bytes())
        .is_err()
    {
        return EXIT_FAILED;
    }
    drop(result_fd);
    if let Answer::Pdf { pdf, .. } = &answer {
        let mut out = std::io::stdout().lock();
        if out.write_all(pdf).and_then(|_| out.flush()).is_err() {
            return EXIT_FAILED;
        }
    }
    answer.exit_code()
}

fn parent(config_path: &Path, args: &Args, meta_fd: &mut File) -> Answer {
    let (config_text, config) = match load_config_text(config_path) {
        Ok(c) => c,
        Err(f) => return Answer::Failed(f),
    };
    let doc: Document = match read_bounded(meta_fd, MAX_METADATA_BYTES) {
        Ok(Some(bytes)) => match serde_json::from_slice(&bytes) {
            Ok(d) => d,
            Err(e) => return Answer::Failed(Failure::config(format!("metadata: {e}"))),
        },
        Ok(None) => return Answer::Failed(Failure::config("metadata over 1 MiB")),
        Err(e) => return Answer::Failed(Failure::config(format!("metadata: {e}"))),
    };
    let max_html = config
        .profile_for(&doc)
        .map(|p| p.limits.max_html_bytes)
        .unwrap_or(0);
    let html = match read_bounded(&mut std::io::stdin().lock(), max_html) {
        Ok(Some(h)) => h,
        Ok(None) => {
            return Answer::Refused(vec![Refusal::HtmlTooLarge {
                bytes: max_html + 1,
                max: max_html,
            }])
        }
        Err(e) => return Answer::Failed(Failure::config(format!("stdin: {e}"))),
    };
    let work = args.work.clone().unwrap_or_else(std::env::temp_dir);
    render(
        &config_text,
        &config,
        &doc,
        html,
        args.attachments.as_deref(),
        &work,
    )
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
