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

const EXPORT_USAGE: &str = "usage: mae-daemon kb export --kb-id <id> --out <dir> [--force]";

/// The collab store, opened offline and held exclusively until dropped.
pub(crate) struct OfflineStore {
    pub(crate) doc_store: Arc<DocStore>,
    _lock: StoreLock,
}

/// Open the collab store for an operator command that must not share it with
/// a running daemon. Refuses (naming why) if the lock is held or a daemon
/// answers on the control socket.
pub(crate) fn open_exclusive(config: &DaemonConfig) -> Result<OfflineStore, String> {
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
pub(crate) async fn run_apply(config: &DaemonConfig, args: &SeedArgs) -> i32 {
    if args.update {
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
        operator: &operator(),
        attach: Some(seed_attachments(config, &plan)?),
    };
    seed::apply(&store.doc_store, &plan, &target)
        .await
        .map_err(|e| format!("{} ({:?})", e.detail, e.kind))
}

/// `kb seed --update --dry-run`: the plan, and how it differs from the KB as
/// applied. 0 when the apply would go ahead, 1 when it would refuse.
async fn run_update_dry_run(config: &DaemonConfig, args: &SeedArgs) -> i32 {
    match update_dry_run(config, args).await {
        Ok((text, would_apply)) => {
            print!("{text}");
            i32::from(!would_apply)
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

async fn update_dry_run(config: &DaemonConfig, args: &SeedArgs) -> Result<(String, bool), String> {
    let opts = plan_options(args, crate::seed_cli::attachment_limits(config));
    let plan = seed::plan(&opts).map_err(|e| e.to_string())?;
    if !plan.ok() {
        return Ok(match args.json {
            true => (json_text(&seed::render_json(&plan, &opts.exclude)), false),
            false => (seed::render_text(&plan), false),
        });
    }
    let identity = crate::token_cli::load_identity(config)?;
    let store = open_exclusive(config)?;
    let kb_id = args.kb_id.as_deref().unwrap_or_default();
    let d = seed::update_diff(&store.doc_store, &plan, kb_id, &identity.fingerprint())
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
    match update(config, args).await {
        Ok(UpdateOutcome::Updated {
            created,
            written,
            present,
            removed,
        }) => {
            println!(
                "updated: kb={kb} nodes_created={created} nodes_written={written} \
                 nodes_already_present={present} nodes_removed={removed}"
            );
            0
        }
        Ok(UpdateOutcome::AlreadyApplied) => {
            println!("already at this plan: nothing was written");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

async fn update(config: &DaemonConfig, args: &SeedArgs) -> Result<UpdateOutcome, String> {
    let plan = seed::plan(&plan_options(
        args,
        crate::seed_cli::attachment_limits(config),
    ))
    .map_err(|e| e.to_string())?;
    let identity = crate::token_cli::load_identity(config)?;
    let store = open_exclusive(config)?;
    let target = ApplyTarget {
        kb_id: args.kb_id.as_deref().unwrap_or_default(),
        title: None, // an update never retitles (#1118)
        plan_hash: args.plan_hash.as_deref().unwrap_or_default(),
        owner: &identity,
        now: now(),
        author: args.author.as_deref(),
        operator: &operator(),
        attach: Some(seed_attachments(config, &plan)?),
    };
    seed::update(
        &store.doc_store,
        &plan,
        &target,
        args.discard_edits.as_deref(),
    )
    .await
    .map_err(|e| format!("{} ({:?})", e.detail, e.kind))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ExportArgs {
    kb_id: String,
    out: PathBuf,
    force: bool,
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
    match seed::export(&store.doc_store, &args.kb_id, &args.out, args.force).await {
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

/// Who ran the seed: the OS user, recorded with each seed write (ADR-113 A3).
pub(crate) fn operator() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "operator".into())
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
