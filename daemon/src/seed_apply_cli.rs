//! `mae-daemon kb seed` (apply) and `mae-daemon kb export`: the two operator
//! commands that open the collab store offline.
//!
//! Store access follows the `checkpoint`/`restore` precedent (an offline
//! `DocStore` over `state.db`), with what that precedent lacked: the store lock
//! (`mae_daemon::store_lock`), which the serving daemon also takes, and a check
//! that no daemon answers on the control socket (one built before the lock
//! existed does not take it). Lock first, then check.
//!
//! @ai-caution: [security] Operator commands, like `token mint`: applying names
//! a KB's owner and writes its content as the daemon. Neither may become an MCP
//! tool or an agent-reachable RPC (CLAUDE.md principle #16; ADR-113 A4: no agent
//! principal can perform the imported act).

use std::path::PathBuf;
use std::sync::Arc;

use mae_daemon::doc_store::DocStore;
use mae_daemon::seed::{self, ApplyOutcome, ApplyTarget, UpdateOutcome};
use mae_daemon::storage;
use mae_daemon::store_lock::StoreLock;

use crate::config::DaemonConfig;
use crate::seed_cli::{plan_options, SeedArgs};

const EXPORT_USAGE: &str =
    "usage: mae-daemon kb export --kb-id <id> --out <dir> [--force] [--new-pages <folder>]";

/// The collab store, opened offline and held exclusively until dropped.
pub(crate) struct OfflineStore {
    pub(crate) doc_store: Arc<DocStore>,
    _lock: StoreLock,
}

/// Open the collab store for an operator command that must not share it with
/// a running daemon. Refuses (naming why) if the lock is held, a daemon
/// answers on the control socket, or a `backup install` is unfinished.
pub(crate) fn open_exclusive(config: &DaemonConfig) -> Result<OfflineStore, String> {
    crate::backup::refuse_start_after_incomplete_install(config)?;
    let dir = config.resolve_collab_data_dir();
    let lock = StoreLock::acquire(&dir)?;
    if std::os::unix::net::UnixStream::connect(&config.socket).is_ok() {
        return Err(format!(
            "a daemon is answering on {}: stop it first",
            config.socket.display()
        ));
    }
    let db_path = dir.join("state.db");
    let backend =
        storage::SqliteBackend::open_with_pool_size(&db_path, config.collab.storage.shard_count)
            .map_err(|e| format!("open {}: {e}", db_path.display()))?;
    let doc_store = Arc::new(DocStore::new(
        Arc::new(backend),
        config.collab.storage.compact_threshold,
    ));
    // ADR-115: the attachment store beside it, as the serving daemon opens
    // it, so a seed can store a page's images and an export write them back.
    // Off when the daemon serves no attachments: a plan with images is then
    // refused by name rather than seeded without them.
    if config.oauth.attachments_enabled {
        let root = dir.join(mae_daemon::blob_store::DIR);
        let blobs = mae_daemon::blob_store::BlobStore::open(&root)
            .map_err(|e| format!("open {}: {e}", root.display()))?;
        doc_store.set_blob_store(Arc::new(blobs));
    }
    Ok(OfflineStore {
        doc_store,
        _lock: lock,
    })
}

/// Where an apply reads the plan's attachment files (the commit it was made
/// from), under `[oauth]`'s bounds, charged to the shared bucket of
/// principals in no tenant: the daemon writes a seed (ADR-115 B2).
fn seed_attachments(
    config: &DaemonConfig,
    plan: &seed::SeedPlan,
) -> Result<seed::SeedAttachments, String> {
    let reader = seed::GitBlobs::open(std::path::Path::new(&plan.source.repo), &plan.source.commit)
        .map_err(|e| e.to_string())?;
    Ok(seed::SeedAttachments {
        reader: Arc::new(reader),
        limits: crate::seed_cli::attachment_limits(config),
        quota: Some(mae_daemon::blob_store::StorageQuota::unassigned(
            config.oauth.default_storage_bytes,
        )),
    })
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Recompute the plan from git, then apply it (or, with `--update`, update
/// the KB to it, or show how an update would). 0 applied (or already), 1
/// refused or failed.
pub(crate) async fn run_apply(config: &DaemonConfig, args: &SeedArgs, raw: &[String]) -> i32 {
    if args.update {
        // A running daemon runs the update itself (G1.1a); with none, it
        // runs here on the stopped store, as before.
        if let Some(code) = crate::seed_live::run_on_daemon(config, raw).await {
            return code;
        }
        return match args.dry_run {
            true => run_update_dry_run(config, args).await,
            false => run_update(config, args).await,
        };
    }
    match apply(config, args).await {
        Ok(ApplyOutcome::Applied { created, present }) => {
            println!(
                "applied: kb={} nodes_written={created} nodes_already_present={present}",
                args.kb_id.as_deref().unwrap_or_default()
            );
            0
        }
        Ok(ApplyOutcome::AlreadyApplied) => {
            println!("already applied: nothing was written");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

async fn apply(config: &DaemonConfig, args: &SeedArgs) -> Result<ApplyOutcome, String> {
    let plan = seed::plan(&plan_options(
        args,
        crate::seed_cli::attachment_limits(config),
    ))
    .map_err(|e| e.to_string())?;
    let identity = crate::token_cli::load_identity(config)?;
    let store = open_exclusive(config)?;
    let target = ApplyTarget {
        kb_id: args.kb_id.as_deref().unwrap_or_default(),
        title: args.title.as_deref(),
        plan_hash: args.plan_hash.as_deref().unwrap_or_default(),
        owner: &identity,
        now: now(),
        author: args.author.as_deref(),
        operator: &mae_daemon::operator_user::name(),
        attach: Some(seed_attachments(config, &plan)?),
    };
    seed::apply(&store.doc_store, &plan, &target)
        .await
        .map_err(|e| format!("{} ({:?})", e.detail, e.kind))
}

/// `kb seed --update --dry-run`: the plan, and how it differs from the KB as
/// applied. 0 when the apply would go ahead, 1 when it would refuse.
async fn run_update_dry_run(config: &DaemonConfig, args: &SeedArgs) -> i32 {
    Report::of_dry_run(update_dry_run_on(config, args, StoreAt::Offline).await).print()
}

/// Where an update reads and writes the store: the running daemon's own, or
/// opened here, exclusively, once the plan is made (so a plan that cannot be
/// made says why without touching the store).
pub(crate) enum StoreAt<'a> {
    Live(&'a DocStore),
    /// A running daemon's store, its KB held read-only for the update.
    Pinned(&'a mae_daemon::doc_store::ReadOnlyPin),
    Offline,
}

/// What a command prints and returns: the same whether it ran here or in
/// the daemon (`seed_live`).
pub(crate) struct Report {
    pub(crate) exit: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Report {
    pub(crate) fn error(exit: i32, e: &str) -> Self {
        Report {
            exit,
            stdout: String::new(),
            stderr: format!("error: {e}\n"),
        }
    }

    pub(crate) fn print(&self) -> i32 {
        print!("{}", self.stdout);
        eprint!("{}", self.stderr);
        self.exit
    }

    /// An update dry run: 0 when the update would go ahead, 1 when not.
    pub(crate) fn of_dry_run(result: Result<(String, bool), String>) -> Self {
        match result {
            Ok((text, would_apply)) => Report {
                exit: i32::from(!would_apply),
                stdout: text,
                stderr: String::new(),
            },
            Err(e) => Report::error(1, &e),
        }
    }

    /// An update: 0 updated (or already), 1 refused or failed.
    pub(crate) fn of_update(kb: &str, result: Result<UpdateOutcome, String>) -> Self {
        let stdout = match result {
            Ok(UpdateOutcome::Updated {
                created,
                written,
                present,
                removed,
            }) => format!(
                "updated: kb={kb} nodes_created={created} nodes_written={written} \
                 nodes_already_present={present} nodes_removed={removed}\n"
            ),
            Ok(UpdateOutcome::AlreadyApplied) => {
                "already at this plan: nothing was written\n".to_string()
            }
            Err(e) => return Report::error(1, &e),
        };
        Report {
            exit: 0,
            stdout,
            stderr: String::new(),
        }
    }
}

/// The plan `args` name, computed off the async workers: `seed::plan` runs
/// git and reads the repository, which can take seconds.
async fn plan_for(
    config: &DaemonConfig,
    args: &SeedArgs,
) -> Result<(seed::SeedPlan, mae_daemon::seed::PlanOptions), String> {
    let opts = plan_options(args, crate::seed_cli::attachment_limits(config));
    let o = opts.clone();
    let plan = tokio::task::spawn_blocking(move || seed::plan(&o))
        .await
        .map_err(|e| format!("planning stopped: {e}"))?
        .map_err(|e| e.to_string())?;
    Ok((plan, opts))
}

/// `kb seed --update --dry-run` against `store`: the plan, and how it
/// differs from the KB as applied, with whether the update would go ahead.
pub(crate) async fn update_dry_run_on(
    config: &DaemonConfig,
    args: &SeedArgs,
    at: StoreAt<'_>,
) -> Result<(String, bool), String> {
    let (plan, opts) = plan_for(config, args).await?;
    if !plan.ok() {
        return Ok(match args.json {
            true => (json_text(&seed::render_json(&plan, &opts.exclude)), false),
            false => (seed::render_text(&plan), false),
        });
    }
    let identity = crate::token_cli::load_identity(config)?;
    let held;
    let store = match at {
        StoreAt::Live(s) => s,
        StoreAt::Pinned(pin) => pin.store(),
        StoreAt::Offline => {
            held = open_exclusive(config)?;
            &*held.doc_store
        }
    };
    let kb_id = args.kb_id.as_deref().unwrap_or_default();
    let d = seed::update_diff(store, &plan, kb_id, &identity.fingerprint())
        .await
        .map_err(|e| format!("{} ({:?})", e.detail, e.kind))?;
    let token = args.discard_edits.as_deref();
    let would = seed::update_would_apply(&d, token);
    let text = match args.json {
        true => json_text(&seed::render_update_json(&plan, &opts.exclude, &d, token)),
        false => seed::render_update_text(&plan, &d, token),
    };
    Ok((text, would))
}

fn json_text(v: &serde_json::Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default())
}

/// `kb seed --update`: 0 updated (or already), 1 refused or failed.
async fn run_update(config: &DaemonConfig, args: &SeedArgs) -> i32 {
    let kb = args.kb_id.as_deref().unwrap_or_default();
    let operator = mae_daemon::operator_user::name();
    let result = update_on(config, args, StoreAt::Offline, &operator).await;
    Report::of_update(kb, result).print()
}

/// `kb seed --update` against `store`, recorded as run by `operator`.
pub(crate) async fn update_on(
    config: &DaemonConfig,
    args: &SeedArgs,
    at: StoreAt<'_>,
    operator: &str,
) -> Result<UpdateOutcome, String> {
    let (plan, _) = plan_for(config, args).await?;
    let identity = crate::token_cli::load_identity(config)?;
    let held;
    let store = match at {
        StoreAt::Live(s) => s,
        StoreAt::Pinned(pin) => pin.store(),
        StoreAt::Offline => {
            held = open_exclusive(config)?;
            &*held.doc_store
        }
    };
    let target = ApplyTarget {
        kb_id: args.kb_id.as_deref().unwrap_or_default(),
        title: None, // an update never retitles (#1118)
        plan_hash: args.plan_hash.as_deref().unwrap_or_default(),
        owner: &identity,
        now: now(),
        author: args.author.as_deref(),
        operator,
        attach: Some(seed_attachments(config, &plan)?),
    };
    seed::update(store, &plan, &target, args.discard_edits.as_deref())
        .await
        .map_err(|e| format!("{} ({:?})", e.detail, e.kind))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ExportArgs {
    kb_id: String,
    out: PathBuf,
    force: bool,
    /// A folder inside `out` for pages created after the seed.
    new_pages: Option<String>,
}

fn parse_export_args(args: &[String]) -> Result<ExportArgs, String> {
    let mut a = ExportArgs::default();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = match args[i].split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (args[i].as_str(), None),
        };
        i += 1;
        if flag == "--force" && inline.is_none() {
            a.force = true;
            continue;
        }
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                args.get(i - 1)
                    .filter(|v| !v.starts_with("--"))
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs a value"))?
            }
        };
        match flag {
            "--kb-id" => a.kb_id = value,
            "--out" => a.out = PathBuf::from(value),
            "--new-pages" => a.new_pages = Some(value),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if a.kb_id.is_empty() || a.out.as_os_str().is_empty() {
        return Err("--kb-id and --out are required".into());
    }
    Ok(a)
}

/// `kb export`: 0 every node written, 1 a node refused or the export failed,
/// 2 usage.
pub(crate) async fn run_export(config: &DaemonConfig, rest: &[String]) -> i32 {
    let args = match parse_export_args(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n{EXPORT_USAGE}");
            return 2;
        }
    };
    let store = match open_exclusive(config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    // G3.3: a withdrawn KB still exports, recorded first and said so.
    match store.doc_store.kb_withdrawn(&args.kb_id).await {
        Ok(false) => {}
        Ok(true) => {
            match crate::withdraw_cli::record_withdrawn_export(config, &args.kb_id, &args.out) {
                Ok(note) => println!("note: {note}"),
                Err(e) => {
                    eprintln!("error: {e}");
                    return 1;
                }
            }
        }
        Err(e) => {
            eprintln!(
                "error: whether KB '{}' is withdrawn could not be read: {e}",
                args.kb_id
            );
            return 1;
        }
    }
    let opts = seed::ExportOptions {
        force: args.force,
        new_pages: args.new_pages.as_deref(),
    };
    match seed::export_with(&store.doc_store, &args.kb_id, &args.out, opts).await {
        Ok(report) => print_export(&report),
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn print_export(report: &seed::ExportReport) -> i32 {
    for note in &report.notes {
        println!("note: {note}");
    }
    for r in &report.refused {
        println!("refused: {} [{}] {}", r.node_id, r.kind.as_str(), r.detail);
    }
    println!(
        "exported: written={} attachments={} refused={}",
        report.written.len(),
        report.attachments.len(),
        report.refused.len()
    );
    i32::from(!report.refused.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn export_args_need_kb_and_out_and_refuse_unknowns() {
        let a = parse_export_args(&args(&["--kb-id", "k", "--out=d", "--force"])).unwrap();
        assert_eq!(a.new_pages, None);
        let b = parse_export_args(&args(&["--kb-id", "k", "--out", "d", "--new-pages", "new"]));
        assert_eq!(b.unwrap().new_pages.as_deref(), Some("new"));
        assert_eq!((a.kb_id.as_str(), a.force), ("k", true));
        for bad in [
            &["--kb-id", "k"][..],
            &["--out", "d"],
            &["--kb-id", "k", "--out", "d", "--forse"],
            &["--kb-id", "k", "--out", "d", "--force=yes"],
        ] {
            assert!(parse_export_args(&args(bad)).is_err(), "{bad:?}");
        }
    }
}
