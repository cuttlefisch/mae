//! mae-daemon — background KB persistence, collaboration, and maintenance service.
//!
//! @stability: stable
//!
//! Provides:
//! - CozoDB with SQLite storage backend (no sled SIGABRT on nightly)
//! - JSON-RPC API over Unix socket for editor KB queries
//! - TCP collab server (CRDT sync, WAL-first persistence, PSK auth)
//! - Background file watching, ingestion, and health checks
//! - Optional: AI hygiene suggestions, embedding generation
//!
//! The daemon is optional — the editor works standalone with local sled-backed
//! CozoDB. The daemon is an upgrade that provides persistent SQLite KB,
//! collaboration, and services that outlive the editor session.

mod activity_cli;
mod anchor_cli;
mod backup;
mod binding_cli;
mod checkpoint_cli;
mod cli;
mod config;
#[cfg(test)]
mod config_bind_tests;
mod config_guards;
mod conn_limit;
mod dialer;
mod directory_task;
pub mod enrichment;
mod handler;
mod history_cli;
pub mod hygiene;
mod import_cli;
#[cfg(test)]
mod lazy_fetch_client;
pub mod maintenance;
mod member_cli;
mod oauth;
mod oauth_activity;
mod oauth_binding;
mod oauth_blobs;
mod oauth_config;
mod oauth_head_timeout;
mod oauth_tls;
mod p2p;
mod projection_stores;
mod rename_cli;
mod review_cli;
mod scheduler;
mod seed_apply_cli;
mod seed_cli;
mod seed_live;
mod tenant;
#[cfg(test)]
mod tests;
mod ticket;
mod token_cli;
mod verify_tick;
mod withdraw_cli;
mod writers_cli;
mod ws;

use config::DaemonConfig;
use handler::DaemonState;
use mae_daemon::{collab_handler, doc_store, kb_doc_migration, storage};
use mae_kb::CozoKbStore;
use mae_mcp::broadcast::{EventBroadcaster, SharedBroadcaster};
use scheduler::DaemonScheduler;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::BufReader;
use tokio::net::UnixListener;
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn};

const VERSION: &str = env!("CARGO_PKG_VERSION");
use mae_daemon::BUILD_SHA;

/// The collab listener's authentication provider, resolved once at startup and
/// cloned (Arc-backed) per connection.
#[derive(Clone)]
enum CollabAuth {
    /// No authentication (trusted loopback).
    None,
    /// Symmetric pre-shared keys (trusted_keys keystore + legacy psk).
    Psk(Arc<mae_mcp::auth::PskAuth>),
    /// Asymmetric Ed25519, plaintext JSON KeyAuth handshake (tls=false fallback).
    Key {
        identity: Arc<mae_mcp::identity::Identity>,
        authorized: Arc<mae_mcp::identity::AuthorizedKeys>,
    },
    /// Asymmetric Ed25519 over native mTLS (default for key mode) — encryption +
    /// mutual auth + pinning unified in the TLS layer (ADR-017).
    KeyTls {
        acceptor: mae_mcp::tls::TlsAcceptor,
        authorized: Arc<mae_mcp::identity::AuthorizedKeys>,
    },
}

/// Are these two paths the same store file?
///
/// Canonicalises when both sides resolve (so a symlinked or `..`-containing
/// data dir still matches), and falls back to plain equality when either does
/// not exist yet.
pub(crate) fn same_store_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

#[tokio::main]
async fn main() {
    // @ai-caution: [multi-instance] Global flags are parsed ONCE, up front, and
    // every subcommand below resolves its config from `cli` — never by calling
    // `DaemonConfig::load()` itself. See `cli.rs` for what that regression cost.
    let cli = cli::Cli::parse(std::env::args());

    if cli.version {
        println!("mae-daemon {VERSION} ({BUILD_SHA})");
        return;
    }
    if cli.help {
        print!("{}", cli::USAGE);
        return;
    }

    // ADR-113 E10: the chain verifier needs no daemon configuration or
    // database, so it runs before either is looked for.
    if review_cli::is_offline_verify(cli.subcommand.as_deref(), &cli.rest) {
        std::process::exit(review_cli::run(None, &cli.rest[1..]).await);
    }
    // ADR-120 D8: so does the activity record's.
    if activity_cli::is_offline_verify(cli.subcommand.as_deref(), &cli.rest) {
        std::process::exit(activity_cli::run(None, &cli.rest));
    }

    let config = match cli.resolve_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(2);
        }
    };

    if cli.check_config {
        run_check_config(&config);
        return;
    }

    // A `backup install` that did not finish has not yet given every KB its
    // new incarnation: a subcommand that writes the collab store is refused
    // on it exactly as serving is (below).
    if writes_the_collab_store(cli.subcommand.as_deref(), &cli.rest) {
        exit_if_install_incomplete(&config);
    }

    if let Some(code) = cli
        .subcommand
        .as_deref()
        .and_then(|sub| run_admin_subcommand(sub, &cli.rest, &config))
    {
        std::process::exit(code);
    }
    match cli.subcommand.as_deref() {
        Some("doctor") => {
            let other = match &cli.compare_with {
                Some(path) => {
                    if !path.exists() {
                        eprintln!(
                            "Error: --compare-with: config not found: {}",
                            path.display()
                        );
                        std::process::exit(2);
                    }
                    match DaemonConfig::load_from(path) {
                        Ok(c) => Some(c),
                        Err(e) => {
                            eprintln!("Error: --compare-with: {e}");
                            std::process::exit(2);
                        }
                    }
                }
                None => None,
            };
            std::process::exit(run_doctor(&config, other.as_ref()));
        }
        // ADR-032 checkpoints: the CRDT-truth backup/rollback artifact. Wired to a
        // real surface because until now it had ZERO production callers (#632) —
        // a rollback mechanism that has only ever run in a unit test is an
        // assumption, not a safety net.
        Some("checkpoint") => {
            std::process::exit(checkpoint_cli::run_checkpoint(&config, &cli.rest).await);
        }
        Some("restore") => {
            std::process::exit(checkpoint_cli::run_restore(&config, &cli.rest).await);
        }
        // Whole-instance backup (every store, registry, collab store, identity)
        // with a manifest a restore rehearsal can check against. See backup/mod.rs.
        Some("backup") => {
            if cli.rest.first().map(String::as_str) == Some("create") {
                history_cli::sign_before_backup(&config).await;
                // ADR-120 D7: every backup includes an activity head.
                activity_cli::sign_before_backup(&config);
            }
            std::process::exit(backup::run(&config, &cli.rest))
        }
        // Native-KB seed (plan / apply) and export: `seed_cli`, `seed_apply_cli`.
        Some("kb") => std::process::exit(seed_cli::run_kb(&config, &cli.rest).await),
        // ADR-120: the activity record's status, export and verify.
        Some("activity") => std::process::exit(activity_cli::run(Some(&config), &cli.rest)),
        _ => {}
    }

    // @ai-caution: [cli] Every known subcommand has returned above, so what
    // reaches here is a request to serve or a usage error. Serving opens every
    // store and runs open-time migrations: a typo must never get that far (#955).
    if let Err(e) = cli.serve_check() {
        eprintln!("mae-daemon: {e}\n\n{}", cli::USAGE);
        std::process::exit(2);
    }

    // Initialize tracing
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&config.log_level));
    // The activity record's JSON lines own stdout when sent there: the text
    // log then goes to stderr, so stdout carries one JSON object per line.
    let json_on_stdout = config.activity.enabled
        && config.activity.json_lines == mae_daemon::activity::JsonLines::Stdout;
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    if json_on_stdout {
        log.with_writer(std::io::stderr).init();
    } else {
        log.init();
    }

    tracing::info!(version = VERSION, build = BUILD_SHA, "mae-daemon starting");

    // Before any store is opened: a `backup install` that did not finish has
    // not yet given every KB its new incarnation, and is run again instead.
    exit_if_install_incomplete(&config);

    // Initialize KB store with SQLite backend
    let data_dir = config.effective_data_dir();
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        tracing::warn!(error = %e, path = %data_dir.display(), "Failed to create data directory");
    }
    let db_path = data_dir.join("daemon-kb.cozo");
    // Plaintext a crashed `backup create` left in its staging.
    backup::sweep_at_start(&config);

    let state = Arc::new(Mutex::new(DaemonState::new()));

    // ADR-060 Phase C: replace the empty (zero-behavior-change) tenant
    // registry `DaemonState::new()` starts with with the real one built from
    // loaded config. Validated at `--check-config` time (`run_check_config`)
    // and here too — a daemon that fails to start on a config error a
    // separate check command would have caught is the wrong asymmetry, so
    // this validates unconditionally rather than only under `--check-config`.
    let site_components = refuse_invalid_config(&config);
    {
        let mut s = state.lock().await;
        s.tenants = Arc::new(tenant::TenantRegistry::from_config(&config.tenant));
    }

    match CozoKbStore::open_with_engine(&db_path, "sqlite") {
        Ok(store) => {
            let store = Arc::new(store);
            let mut s = state.lock().await;
            s.store = Some(Arc::clone(&store));
            s.rebuild_query_layer();
            tracing::info!(path = %db_path.display(), "KB store opened (SQLite)");
        }
        Err(e) => {
            tracing::error!(error = %e, path = %db_path.display(), "Failed to open KB store");
            eprintln!(
                "Error: failed to open KB store at {}: {e}",
                db_path.display()
            );
            eprintln!("The daemon requires CozoDB with SQLite storage.");
            std::process::exit(1);
        }
    }

    // ADR-060 (issue #460): load federated KB instances from kb-registry.toml
    // and open each one's store — before this, NOTHING did this for the
    // daemon binary, so Phase A-D's whole per-tenant instance-addressing
    // mechanism (instance_stores, per-tenant quotas, tenant-boundary role
    // isolation) was unreachable in a real running daemon process:
    // `state.registry` stayed permanently empty and every `instance_addr`-
    // scoped request resolved to `DaemonError::UnknownInstance`, no matter
    // what was configured on disk. Scoped down from the editor's own
    // federation bootstrap (`crates/mae/src/bootstrap.rs::init_kb_federation`):
    // no org-dir-import fallback (the daemon serves CozoDB stores, it
    // doesn't own org-file editing) and no ADR-020 stranded-instance
    // recovery reconstruction (an editor-specific robustness concern for a
    // human-driven session) — just the core "load the registry, open each
    // enabled non-primary instance's CozoDB store" path, which is what the
    // addressing mechanism actually needs to be reachable. A missing/failed
    // instance store is logged and skipped, not fatal — one bad instance
    // must not prevent the primary store (already open above) from serving.
    {
        let registry = mae_kb::federation::KbRegistry::load(&data_dir);
        let mut s = state.lock().await;
        for inst in &registry.instances {
            if !inst.enabled {
                continue;
            }
            // Skip only the instance whose store IS this daemon's own store —
            // opening the same file twice is the thing to avoid.
            //
            // @ai-caution: [kb-truth] This used to test `inst.primary`, which
            // is NOT that question: the flag means "first row ever registered
            // on this machine" (see `resolve_kb_store`). On any machine where
            // the first-registered KB is an ordinary user KB, its real store
            // was never opened here, and `resolve_kb_store` then handed out
            // the daemon's own store in its place — so the daemon reimported
            // that KB into the wrong file, indefinitely and silently.
            if same_store_file(&inst.db_path, &db_path) {
                // It genuinely is this daemon's store. Register the handle we
                // already have under its uuid so `resolve_kb_store` stays a
                // plain uuid lookup with no special case.
                if let Some(primary) = s.store.clone() {
                    s.instance_stores.insert(inst.uuid.clone(), primary);
                }
                continue;
            }
            if !inst.db_path.exists() {
                tracing::warn!(
                    name = %inst.name, uuid = %inst.uuid, db = %inst.db_path.display(),
                    "federated KB instance has no on-disk CozoDB store, skipping"
                );
                continue;
            }
            match CozoKbStore::open_with_engine(&inst.db_path, "sqlite") {
                Ok(inst_store) => {
                    tracing::info!(name = %inst.name, uuid = %inst.uuid, "federated KB instance opened");
                    s.instance_stores
                        .insert(inst.uuid.clone(), Arc::new(inst_store));
                }
                Err(e) => {
                    tracing::warn!(
                        name = %inst.name, uuid = %inst.uuid, error = %e,
                        "failed to open federated KB instance, skipping"
                    );
                }
            }
        }
        s.registry = registry;
        s.rebuild_query_layer();
    }

    // Clean stale socket
    let socket_path = &config.socket;
    if socket_path.exists() {
        // Check if another daemon is running
        match tokio::net::UnixStream::connect(socket_path).await {
            Ok(_) => {
                eprintln!(
                    "Error: another daemon is already listening on {}",
                    socket_path.display()
                );
                std::process::exit(1);
            }
            Err(_) => {
                // Stale socket — clean it up
                if let Err(e) = std::fs::remove_file(socket_path) {
                    tracing::warn!(error = %e, path = %socket_path.display(), "Failed to remove stale socket");
                }
            }
        }
    }

    // Ensure socket parent directory exists
    if let Some(parent) = socket_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            tracing::warn!(error = %e, path = %parent.display(), "Failed to create socket directory");
        }
    }

    let listener = match UnixListener::bind(socket_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!(
                "Error: failed to bind socket {}: {e}",
                socket_path.display()
            );
            std::process::exit(1);
        }
    };
    tracing::info!(socket = %socket_path.display(), "KB listener ready");

    // Shutdown channel
    let (shutdown_tx, _) = tokio::sync::broadcast::channel::<()>(1);

    // Start scheduler
    // #461: previously called the bare `DaemonConfig::load()` here (hardcoded
    // default path) instead of the already-resolved `config` local -- a
    // `--config <path>` override on the CLI was silently ignored by the
    // scheduler's own config-derived behavior (maintenance/enrichment
    // intervals) while everything else in `main()` correctly honored it.
    let scheduler = DaemonScheduler::new(config.clone(), Arc::clone(&state));
    let scheduler_shutdown = shutdown_tx.subscribe();
    let scheduler_handle = tokio::spawn(async move {
        scheduler.run(scheduler_shutdown).await;
    });

    // --- Collab doc_store (absorbed from mae-state-server) ---
    // ADR-053/Phase G (#382): constructed once here (not inside
    // `spawn_collab_server`) so it can also be shared with the OAuth
    // listener's `kb/query.*` surface below — that surface needs read
    // access to the same `DocStore`, independent of whether the TCP
    // listener's own auth setup succeeds.
    let mut doc_store_for_query: Option<Arc<doc_store::DocStore>> = None;
    // ADR-067 Phase D3: the daemon's own key-mode identity, shared with the
    // OAuth listener below for self-issued-token minting/validation. `None`
    // for psk/none collab auth (no Ed25519 identity exists) or when collab
    // is disabled entirely.
    let mut daemon_identity_for_oauth: Option<Arc<mae_mcp::identity::Identity>> = None;
    if config.collab.enabled {
        let collab_issues = config.check_collab();
        if !collab_issues.is_empty() {
            for issue in &collab_issues {
                error!(issue = %issue, "collab configuration error");
            }
            // Non-fatal: KB service continues, collab disabled
            warn!("collab service disabled due to config errors");
        } else if let Some((doc_store, broadcaster, server_start_time)) = init_doc_store(&config)
            .await
            .unwrap_or_else(|locked| exit_store_locked(&locked))
        {
            doc_store_for_query = Some(Arc::clone(&doc_store));
            // @ai-caution: [daemon-state] These two go into `DaemonState` HERE,
            // outside `spawn_collab_server`'s auth match — not inside its
            // `"key"` arm, where they lived until #647. They are properties of
            // "the collab server is running", not of how it authenticates.
            //
            // Under psk/none they were left `None` while the collab server ran
            // normally, so `daemon/status` reported `kb_collections: []` and
            // `primary_exists: false` for a daemon that genuinely hosted the
            // primary — and an editor reading those decided never to route KB
            // reads through it (`should_attach_daemon_reads`). `kb/node_crdt`
            // returned `NotReady` for the same reason.
            //
            // ADR-053 hit this and routed around it rather than fixing it:
            // `doc_store_for_query` above exists precisely so the OAuth query
            // surface works "independent of whether the TCP listener's own auth
            // setup succeeds". That was the third such workaround. `owner`
            // stays key-mode-only, correctly — it is a signing identity that
            // only exists in key mode.
            {
                let mut st = state.lock().await;
                st.doc_store = Some(Arc::clone(&doc_store));
                st.broadcaster = Some(broadcaster.clone());
            }
            // ADR-098 Amendment 5: a revoked key is refused from the first
            // accept, on every listener, whether or not OAuth is on. The OAuth
            // listener reuses this store (`DocStore::bindings`).
            if let Some(b) = open_identity_bindings(&config) {
                doc_store.set_bindings(b);
            }
            spawn_operator_socket(&config, Arc::clone(&doc_store), broadcaster.clone()).await;
            spawn_projector(&config, Arc::clone(&state), Arc::clone(&doc_store)).await;
            spawn_node_anchor_refresh(Arc::clone(&doc_store));
            daemon_identity_for_oauth = spawn_collab_server(
                &config,
                Arc::clone(&state),
                doc_store,
                broadcaster,
                server_start_time,
            )
            .await;
        } else {
            warn!("collab service disabled");
        }
    } else {
        info!("collab service disabled in config");
    }

    // --- The activity record (ADR-120), before the listener it records ---
    let activity = activity_cli::start(&config).await;
    state.lock().await.activity = activity.clone();

    // --- OAuth 2.1 resource-server listener (ADR-052); kb/query.* (ADR-053/Phase G) ---
    spawn_oauth_listener(
        &config,
        &state,
        (doc_store_for_query.clone(), site_components),
        (daemon_identity_for_oauth.clone(), activity.clone()),
    )
    .await;

    // KB accept loop
    let accept_state = Arc::clone(&state);
    let accept_shutdown = shutdown_tx.subscribe();
    let kb_socket_limiter = conn_limit::ConnLimiter::new(config.kb_socket.max_connections);
    // Share the counter with `daemon/status` (Arc-backed clone, no new state to
    // keep in sync). Deliberately NOT sourced from the broadcaster, which is
    // only installed under key-mode auth — see `handler::connection_report`.
    state.lock().await.kb_conn = Some(kb_socket_limiter.clone());
    let kb_socket_idle_timeout = std::time::Duration::from_secs(config.kb_socket.idle_timeout_secs);
    let accept_handle = tokio::spawn(async move {
        accept_loop(
            listener,
            accept_state,
            accept_shutdown,
            kb_socket_limiter,
            kb_socket_idle_timeout,
        )
        .await;
    });

    // Wait for shutdown signal (Ctrl-C or SIGTERM)
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("Received Ctrl-C, shutting down");
        }
        _ = async {
            #[cfg(unix)]
            {
                let mut sigterm = tokio::signal::unix::signal(
                    tokio::signal::unix::SignalKind::terminate(),
                ).expect("failed to register SIGTERM handler");
                sigterm.recv().await;
            }
            #[cfg(not(unix))]
            {
                std::future::pending::<()>().await;
            }
        } => {
            tracing::info!("Received SIGTERM, shutting down");
        }
    }

    // The ADR-036 migration's exit criterion, reported where an operator will
    // see it. A run that ends at zero is evidence the hub can move to
    // `require_signed_content_ops = true`; a non-zero count names work still to
    // do. See `content_op_policy`.
    let unsigned = unsigned_content_ops(doc_store_for_query.as_deref());
    if unsigned == 0 {
        tracing::info!(
            "collab: 0 unsigned content ops accepted this run — safe to set \
             [collab.auth] require_signed_content_ops = true"
        );
    } else {
        tracing::warn!(
            count = unsigned,
            "collab: accepted unsigned content ops this run (ADR-036 hub migration) — \
             a client is still sending them; do not enable require_signed_content_ops yet"
        );
    }

    // ADR-113 O17: switches to E2E refused over plaintext, a mesh peer's
    // included (each also logged when it happened).
    let refused = doc_store_for_query
        .as_deref()
        .map_or(0, |d| d.e2e_switches_refused());
    if refused > 0 {
        tracing::warn!(
            count = refused,
            "collab: refused writes that would switch a KB to E2E over plaintext this run"
        );
    }

    // ADR-120 D10: the record's last event of this run.
    if let Some(record) = &activity {
        activity_cli::stop(record).await;
    }

    // Broadcast shutdown
    let _ = shutdown_tx.send(());

    // Clean up socket (best-effort at shutdown)
    let _ = std::fs::remove_file(socket_path);
    let _ = std::fs::remove_file(mae_daemon::operator_socket::path(
        &config.effective_data_dir(),
    ));

    // Wait for tasks
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let _ = scheduler_handle.await;
        let _ = accept_handle.await;
    })
    .await;

    tracing::info!("mae-daemon stopped");
}

/// The configuration problems that refuse to start the daemon, checked before
/// anything is opened: `[[tenant]]` (ADR-060 Phase C) and every KB's slot
/// components (ADR-119 Amendment 4 H1). `--check-config` and `doctor` report
/// the same problems through the same functions. Exits 1 on any problem;
/// otherwise the loaded components, for the site.
fn refuse_invalid_config(
    config: &DaemonConfig,
) -> Arc<mae_daemon::site_components::SiteComponents> {
    let tenant_issues = config.check_tenants();
    for issue in &tenant_issues {
        tracing::error!(issue = %issue, "tenant configuration error");
    }
    if !tenant_issues.is_empty() {
        eprintln!("Error: invalid [[tenant]] configuration (see log for details)");
        std::process::exit(1);
    }
    let directory = config.directory.issues();
    if !directory.is_empty() {
        eprintln!("Error: invalid [directory]; the daemon will not start:");
        for p in &directory {
            tracing::error!(problem = %p, "directory configuration error");
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    let verify = config.verify.issues();
    if !verify.is_empty() {
        eprintln!("Error: invalid [verify]; the daemon will not start:");
        for p in &verify {
            tracing::error!(problem = %p, "verify configuration error");
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    let audit = config.audit.issues(config.activity.enabled);
    if !audit.is_empty() {
        eprintln!("Error: invalid [audit]; the daemon will not start:");
        for p in &audit {
            tracing::error!(problem = %p, "audit configuration error");
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    let second_factor = config.oauth.check_second_factor();
    if !second_factor.is_empty() {
        eprintln!("Error: invalid second-factor configuration; the daemon will not start:");
        for p in &second_factor {
            tracing::error!(problem = %p, "second-factor configuration error");
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    match mae_daemon::site_components::SiteComponents::load(&config.oauth.site_components) {
        Ok(c) => Arc::new(c),
        Err(problems) => {
            eprintln!("Error: invalid [oauth.site_components]; the daemon will not start:");
            for p in &problems {
                tracing::error!(problem = %p, "site component configuration error");
                eprintln!("  - {p}");
            }
            std::process::exit(1);
        }
    }
}

/// The operator's socket (`mae-daemon kb member` and `kb review export`
/// against this running daemon): owner-only, in the data directory. A failure
/// to bind is logged, and those commands then refuse while the daemon runs, as
/// before.
async fn spawn_operator_socket(
    config: &DaemonConfig,
    doc_store: Arc<doc_store::DocStore>,
    broadcaster: mae_mcp::broadcast::SharedBroadcaster,
) {
    #[cfg(not(unix))]
    {
        let _ = (config, doc_store, broadcaster);
        info!("operator socket: not on this platform; `kb member` needs the daemon stopped");
    }
    #[cfg(unix)]
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    #[cfg(unix)]
    match mae_daemon::operator_socket::bind(&path).await {
        Ok(listener) => {
            info!(socket = %path.display(), "operator socket ready");
            tokio::spawn(mae_daemon::operator_socket::serve(
                listener,
                doc_store,
                broadcaster,
                Some(seed_live::live_runner(config.clone())),
            ));
        }
        Err(e) => warn!(socket = %path.display(), error = %e, "operator socket not started"),
    }
}

/// Start the OAuth 2.1 resource-server HTTPS listener (ADR-052; `kb/query.*`,
/// ADR-053/Phase G) when configured. Split out of `main` so the serve path
/// reads as a sequence of listeners rather than one function holding each.
async fn spawn_oauth_listener(
    config: &DaemonConfig,
    state: &Arc<Mutex<DaemonState>>,
    (doc_store, site_components): (
        Option<Arc<doc_store::DocStore>>,
        Arc<mae_daemon::site_components::SiteComponents>,
    ),
    (daemon_identity, activity): (
        Option<Arc<mae_mcp::identity::Identity>>,
        Option<Arc<mae_daemon::activity::writer::ActivityRecord>>,
    ),
) {
    if !config.oauth.enabled {
        info!("OAuth resource-server listener disabled in config (default)");
        return;
    }
    if config.oauth.canonical_resource_uri.is_empty() {
        error!(
            "oauth.enabled is true but canonical_resource_uri is not set — OAuth listener disabled"
        );
        return;
    }
    // ADR-067 Phase D3: `None` unless BOTH the operator opted in AND this
    // daemon actually has a key-mode identity to validate against (see
    // `daemon_identity_for_oauth`'s own doc comment) — a `kid: "self"` token on
    // any other daemon just falls through to the ordinary JWKS path
    // (`oauth::handle_request`), where it fails as an unknown key like any
    // other bogus `kid`.
    // Amendment 4 H1: a KB ID with a typo in the site's configuration loads
    // cleanly and the KB it meant serves without its components, home page
    // or title. KBs are created at run time, so this warns, never refuses.
    if let Some(store) = &doc_store {
        let o = &config.oauth;
        let ids = o
            .site_components
            .keys()
            .chain(o.site_home.keys())
            .chain(o.site_title.keys());
        for kb_id in mae_daemon::site_components::unmatched_kb_ids(store, ids).await {
            warn!(
                kb_id = %kb_id,
                "[oauth] site configuration names a KB this daemon does not have \
                 (a typo, or a KB not created yet): it has no effect until that KB exists"
            );
        }
    }
    let self_issue = if config.oauth.self_issued_tokens_enabled {
        daemon_identity.map(|identity| mae_daemon::oauth_self_issue::SelfIssueConfig {
            identity,
            audience: config.oauth.canonical_resource_uri.clone(),
            ttl_secs: config.oauth.self_issued_token_ttl_secs,
        })
    } else {
        None
    };
    // ADR-111 P1: `jwks_url` is optional when self-issued tokens are the only
    // ones in use. With NEITHER, no token could ever validate — a listener that
    // refuses everyone is a misconfiguration, reported rather than started.
    if config.oauth.jwks_url.is_empty() && self_issue.is_none() {
        error!(
            "oauth.enabled is true but no token could ever validate: jwks_url is unset and              self-issued tokens are unavailable (they need oauth.self_issued_tokens_enabled =              true and collab.auth.mode = \"key\") — OAuth listener disabled"
        );
        return;
    }
    if config.oauth.webview_enabled {
        // ADR-119 Amendment 2 B4: accepted for one minor release, then removed.
        warn!(
            "oauth.webview_enabled is deprecated and ignored: ADR-073's view at \
             /kb/<kb-id>/view is retired; the live site (oauth.site_enabled) serves \
             /kb/<kb-id>/<id>"
        );
    }
    let server_config = oauth::ResourceServerConfig {
        canonical_resource_uri: config.oauth.canonical_resource_uri.clone(),
        principal_claim: config.oauth.principal_claim.clone(),
        groups_claim: config.oauth.groups_claim.clone(),
        allowed_groups: config.oauth.allowed_groups.clone(),
        person_groups: config.oauth.person_groups.clone().into(),
        jwks_url: config.oauth.jwks_url.clone(),
        jwks_ca_file: config.oauth.jwks_ca_file.clone(),
        issuer: config.oauth.issuer.clone(),
        kb_query_enabled: config.oauth.kb_query_enabled,
        site_enabled: config.oauth.site_enabled,
        site_locale: config.oauth.site_locale.clone(),
        site_hidden_namespaces: config.oauth.site_hidden_namespaces.clone(),
        site_home: config.oauth.site_home.clone(),
        site_title: config.oauth.site_title.clone(),
        site_components,
        max_request_body_bytes: config.oauth.max_request_body_bytes,
        kb_query_max_body_bytes: config.oauth.kb_query_max_body_bytes,
        kb_query_max_scan_nodes: config.oauth.kb_query_max_scan_nodes,
        kb_query_search_max_nodes: config.oauth.kb_query_search_max_nodes,
        kb_query_max_search_results: config.oauth.kb_query_max_search_results,
        kb_query_max_model_nodes: config.oauth.kb_query_max_model_nodes,
        kb_query_max_model_ports: config.oauth.kb_query_max_model_ports,
        second_factor: config.oauth.second_factor_rule(),
    };
    let bind = config.oauth.bind;
    let cert_path = config.oauth.cert_path.clone();
    let key_path = config.oauth.key_path.clone();
    let oauth_limiter = conn_limit::ConnLimiter::new(config.oauth.max_connections);
    // ADR-060 Phase C (#456): the OAuth listener charges against the same
    // per-tenant budget as the collab listener, keyed on the token's mapped
    // principal.
    let oauth_quota: Arc<dyn mae_daemon::quota::QuotaCharger> =
        Arc::new(tenant::TenantQuota(Arc::clone(&state.lock().await.tenants)));
    let ws = oauth_ws_state(
        config,
        state,
        doc_store.as_ref(),
        &oauth_quota,
        self_issue.is_some(),
    )
    .await;
    state.lock().await.oauth_conn = Some(oauth_limiter.clone());
    let (bindings, binding_routes) = oauth_identity_binding(config, doc_store.as_ref());
    // ADR-113: publication review checks a named performer against them.
    if let (Some(ds), Some(b)) = (doc_store.as_ref(), bindings.as_ref()) {
        ds.set_bindings(Arc::clone(b));
    }
    let blobs = oauth_blob_routes(config, doc_store.is_some());
    if let (Some(routes), Some(store)) = (blobs.as_ref(), doc_store.as_ref()) {
        store.set_blob_store(Arc::clone(&routes.store));
    }
    if let Some(store) = doc_store.as_ref() {
        // G5.7: only this listener reads the grants, so the sync starts here.
        directory_task::start(config, store, activity.clone());
        store.site_cache().set_capacity(config.oauth.site_cache_kbs);
        // ADR-113 E8: what a controlled act's second-factor check reads.
        store.set_step_up_rule(config.oauth.step_up_rule());
        // ADR-117 D9: from this file only.
        store.set_audit_groups(config.audit.groups.clone());
    }
    let listener = match oauth::Listener::new(server_config, doc_store, self_issue, oauth_quota, ws)
    {
        Ok(l) => l
            .with_identity_binding(bindings, binding_routes)
            .with_blobs(blobs)
            .with_activity(activity)
            .with_request_head_timeout(std::time::Duration::from_secs(
                config.oauth.request_head_timeout_secs,
            )),
        Err(e) => {
            error!(error = %e, "OAuth listener disabled");
            return;
        }
    };
    tokio::spawn(async move {
        if let Err(e) =
            oauth::run_oauth_listener(listener, bind, (&cert_path, &key_path), oauth_limiter).await
        {
            error!(error = %e, "OAuth listener failed to start");
        }
    });
}

/// ADR-115: a KB's attachments, when `attachments_enabled` and a `DocStore`
/// exists to gate them. A store that cannot be opened is logged and the routes
/// stay off (their paths then fall through like any other).
fn oauth_blob_routes(
    config: &DaemonConfig,
    has_doc_store: bool,
) -> Option<Arc<oauth_blobs::BlobRoutes>> {
    if !config.oauth.attachments_enabled {
        return None;
    }
    if !has_doc_store {
        error!("oauth.attachments_enabled needs collab.enabled (a KB's access decides who may read its attachments); attachments are off");
        return None;
    }
    let limits = match oauth_blobs::BlobLimits::from_config(&config.oauth) {
        Ok(l) => l,
        Err(e) => {
            error!(error = %e, "attachments are off");
            return None;
        }
    };
    let root = config
        .resolve_collab_data_dir()
        .join(mae_daemon::blob_store::DIR);
    match mae_daemon::blob_store::BlobStore::open(&root) {
        Ok(store) => Some(Arc::new(oauth_blobs::BlobRoutes::new(
            Arc::new(store),
            limits,
        ))),
        Err(e) => {
            error!(error = %e, path = %root.display(), "cannot open the attachment store; attachments are off");
            None
        }
    }
}

/// The binding table (ADR-098 D3) and, when `identity_binding_enabled`, the
/// proof-of-possession routes (Amendment 1, C2). A table that cannot be opened
/// is logged and left `None`: every external token then stays an unbound
/// subject (fail closed), and the routes do not exist.
fn oauth_identity_binding(
    config: &DaemonConfig,
    doc_store: Option<&Arc<doc_store::DocStore>>,
) -> (
    Option<Arc<mae_daemon::identity_binding::BindingStore>>,
    Option<oauth_binding::BindingRoutes>,
) {
    let bindings = doc_store
        .and_then(|d| d.bindings().cloned())
        .or_else(|| open_identity_bindings(config));
    let routes = config.oauth.identity_binding_enabled.then(|| {
        oauth_binding::BindingRoutes::new(
            config.oauth.identity_challenge_ttl_secs,
            config.oauth.identity_max_pending_challenges,
        )
    });
    (bindings, routes)
}

/// The identity binding table, opened once per process: it carries the
/// revoked keys every listener refuses (ADR-098 Amendment 5).
fn open_identity_bindings(
    config: &DaemonConfig,
) -> Option<Arc<mae_daemon::identity_binding::BindingStore>> {
    let path = config
        .resolve_collab_data_dir()
        .join(mae_daemon::identity_binding::BINDINGS_FILE);
    match mae_daemon::identity_binding::BindingStore::open(&path) {
        Ok(s) => Some(Arc::new(s)),
        Err(e) => {
            error!(error = %e, path = %path.display(), "cannot open the identity binding table; \
                   every identity-provider token will be an unbound subject, and no revoked key \
                   is refused");
            None
        }
    }
}

/// The sync WebSocket's state (ADR-099), when `oauth.ws_enabled`: the collab
/// session's dependencies, shared with the collab listener — the same doc
/// store, broadcaster, artifact bridge and tenant quota — so a socket session
/// is the same kind of session as any other.
async fn oauth_ws_state(
    config: &DaemonConfig,
    state: &Arc<Mutex<DaemonState>>,
    doc_store: Option<&Arc<doc_store::DocStore>>,
    quota: &Arc<dyn mae_daemon::quota::QuotaCharger>,
    self_issue_available: bool,
) -> Option<ws::WsState> {
    let st = state.lock().await;
    let deps = match (doc_store, st.broadcaster.as_ref()) {
        (Some(ds), Some(bc)) => Some(mae_daemon::collab_handler::SessionDeps {
            doc_store: Arc::clone(ds),
            broadcaster: Arc::clone(bc),
            start_time: st.started_at,
            artifact_store: Arc::new(handler::DaemonArtifactStore(Arc::clone(state))),
            quota: Arc::clone(quota),
            kb_query_limits: config.oauth.kb_query_limits(),
        }),
        _ => None,
    };
    ws::state_from_config(&config.oauth, deps, self_issue_available)
}

/// Spawn the collab TCP server (absorbed from mae-state-server).
/// Launch the P2P mesh endpoint (ADR-025 / #88).
///
/// Reuses the key-mode daemon `identity` as the iroh node identity (so a peer's
/// `EndpointId` is exactly its `authorized_keys` principal) and the same
/// `authorized` set as the TCP listener's access gate, sharing `doc_store` +
/// `broadcaster` so mesh peers and local clients see one document set.
/// Best-effort: a bad relay config or a bind failure disables the mesh but
/// leaves the rest of the daemon running.
#[allow(clippy::too_many_arguments)]
async fn spawn_p2p_mesh(
    p2p: &config::P2pConfig,
    identity: &mae_mcp::identity::Identity,
    authorized_keys_path: std::path::PathBuf,
    doc_store: Arc<doc_store::DocStore>,
    broadcaster: SharedBroadcaster,
    start_time: std::time::Instant,
    state: Arc<Mutex<DaemonState>>,
    kb_query_limits: mae_daemon::kb_query::KbQueryLimits,
    self_issue: Option<mae_daemon::oauth_self_issue::SelfIssueConfig>,
) {
    let relay_mode = match p2p::relay_mode_from_config(&p2p.relay) {
        Ok(mode) => mode,
        Err(e) => {
            error!(error = %e, "P2P mesh disabled: invalid relay configuration");
            return;
        }
    };
    let endpoint = match p2p::bind_endpoint(identity, relay_mode).await {
        Ok(ep) => ep,
        Err(e) => {
            error!(error = %e, "P2P mesh disabled: failed to bind iroh endpoint");
            return;
        }
    };
    info!(
        fingerprint = %identity.fingerprint(),
        relay = %p2p.relay,
        connection_gate = %p2p.connection_gate,
        authorized = mae_mcp::identity::AuthorizedKeys::load(&authorized_keys_path).len(),
        "P2P mesh endpoint bound (ADR-025); accepting peers"
    );
    // Publish a clone to the control-socket state so `p2p/mint_ticket` can build
    // join tickets; the accept loop below owns the original.
    state.lock().await.p2p_endpoint = Some(endpoint.clone());
    // Background dialer (ADR-025/026): drain `p2p/join_ticket` requests and pull the
    // joined KBs (dial by node-id, verify, anchor, fetch). Shares the doc_store with
    // the accept loop so a pulled KB is immediately served onward.
    tokio::spawn(dialer::run_dialer(
        Arc::clone(&state),
        Arc::clone(&doc_store),
        broadcaster.clone(),
        endpoint.clone(),
    ));
    tokio::spawn(p2p::serve(
        endpoint,
        authorized_keys_path,
        p2p.gate_open(),
        doc_store,
        broadcaster,
        start_time,
        conn_limit::ConnLimiter::new(p2p.max_connections),
        Arc::new(handler::DaemonArtifactStore(Arc::clone(&state))),
        Arc::new(tenant::TenantQuota(Arc::clone(&state.lock().await.tenants))),
        kb_query_limits,
        self_issue,
    ));
}

/// Construct + warm up the collab `DocStore`/`broadcaster` (open storage, hydrate
/// blocklists, recover documents) — split out from `spawn_collab_server` (ADR-053/
/// Phase G, #382) so the OAuth listener's `kb/query.*` surface can share the SAME
/// `DocStore` instance without depending on the TCP listener's own setup/auth/accept
/// logic. Returns `Ok(None)` on any construction failure (already logged) — same
/// disable-collab-non-fatally behavior as before this split, just observable to the
/// caller instead of an internal early `return`. A store another process holds is
/// `Err(StoreLocked)`, which the caller turns into an exit, never a silent degrade.
/// The collab store is held by another process (an operator's `kb seed`,
/// `kb export` or `restore`). Serving without it would leave this daemon up
/// with collab AND the OAuth `kb/query` surface silently off, health checks
/// passing; so it exits instead, with `EX_TEMPFAIL` (75): a supervisor's
/// restart succeeds once the operator command finishes.
#[derive(Debug)]
struct StoreLocked(String);

const EXIT_STORE_LOCKED: i32 = 75;

/// A `backup install` did not finish (its marker is in the collab directory):
/// `EX_DATAERR` (65), since the store on disk is not to be served until the
/// install is run again. A supervisor's restart keeps exiting with it.
const EXIT_INSTALL_INCOMPLETE: i32 = 65;

/// Exit [`EXIT_INSTALL_INCOMPLETE`] while a `backup install`'s marker is in
/// the collab directory: the one refusal for serving and for every
/// subcommand [`writes_the_collab_store`] names.
fn exit_if_install_incomplete(config: &DaemonConfig) {
    if let Err(e) = backup::refuse_start_after_incomplete_install(config) {
        tracing::error!(error = %e, "an unfinished backup install; exiting");
        eprintln!("mae-daemon: {e}");
        std::process::exit(EXIT_INSTALL_INCOMPLETE);
    }
}

/// The subcommands that open the collab store (`state.db`) to write it,
/// refused like serving while a `backup install` is unfinished: `checkpoint`
/// and `restore` (`checkpoint_cli`), every `kb …` command (`seed_cli::run_kb`,
/// whose store commands open it through `seed_apply_cli::open_exclusive`),
/// and `backup create` (which signs history heads in it first). Not refused:
/// `backup install`, which completes the install; `backup restore` and
/// `verify`, which read a restored directory; `doctor`, which inspects the
/// store read-only (`storage::inspect_store`); `activity`, its own database;
/// and the key, token, binding and directory commands, which do not open
/// `state.db`. The two store openers refuse too, for a subcommand added
/// later and missing here.
fn writes_the_collab_store(sub: Option<&str>, rest: &[String]) -> bool {
    match sub {
        Some("checkpoint" | "restore" | "kb") => true,
        Some("backup") => rest.first().map(String::as_str) == Some("create"),
        _ => false,
    }
}

fn exit_store_locked(locked: &StoreLocked) -> ! {
    error!(error = %locked.0, "collab store is locked by another process; exiting");
    eprintln!(
        "mae-daemon: the collab store is in use by another process ({}); refusing to start \
         without it. Finish or stop that command (kb seed, kb export, restore) and start again.",
        locked.0
    );
    std::process::exit(EXIT_STORE_LOCKED)
}

/// The collab store lock this daemon holds (see `init_doc_store`).
static STORE_LOCK: std::sync::OnceLock<mae_daemon::store_lock::StoreLock> =
    std::sync::OnceLock::new();

/// How many unsigned content ops the collab store accepted this run (0 without one).
fn unsigned_content_ops(doc_store: Option<&doc_store::DocStore>) -> u64 {
    doc_store.map_or(0, |d| d.content_op_policy().unsigned_accepted())
}

/// ADR-125 D7: `[bin]` as the store enforces it. A setting under its floor
/// stops the daemon, as `[activity]`'s does.
fn bin_policy(config: &DaemonConfig) -> mae_daemon::node_bin::BinPolicy {
    let problems = config.bin.problems();
    if !problems.is_empty() {
        for p in &problems {
            error!(problem = %p, "bin configuration error");
            eprintln!("Error: {p}");
        }
        std::process::exit(1);
    }
    config.bin.policy()
}

async fn init_doc_store(
    config: &DaemonConfig,
) -> Result<
    Option<(
        Arc<doc_store::DocStore>,
        SharedBroadcaster,
        std::time::Instant,
    )>,
    StoreLocked,
> {
    let collab = &config.collab;
    let collab_data_dir = config.resolve_collab_data_dir();
    // Held for the life of the process, so an offline operator command
    // (`kb seed`, `kb export`, `restore`) cannot write this store under us.
    match mae_daemon::store_lock::StoreLock::acquire(&collab_data_dir) {
        Ok(lock) => {
            let _ = STORE_LOCK.set(lock);
        }
        Err(e) => return Err(StoreLocked(e)),
    }
    let db_path = collab_data_dir.join("state.db");
    let backend =
        match storage::SqliteBackend::open_with_pool_size(&db_path, collab.storage.shard_count) {
            Ok(b) => Arc::new(b),
            Err(e) => {
                error!(error = %e, path = %db_path.display(), "failed to open collab SQLite");
                return Ok(None);
            }
        };

    let doc_store = Arc::new(
        doc_store::DocStore::new(backend.clone(), collab.storage.compact_threshold)
            .with_max_documents(collab.sync.max_documents)
            .with_max_wal_entries(collab.storage.max_wal_entries)
            .with_max_document_size(collab.sync.max_document_size_bytes)
            .with_max_message_bytes(collab.sync.max_message_bytes)
            .with_max_update_size(collab.sync.max_update_size_bytes)
            .with_require_signed_content_ops(collab.auth.require_signed_content_ops)
            .with_bin_policy(bin_policy(config)),
    );
    // Hydrate the local per-KB state before anything serves: the blocklist (ADR-039 A2)
    // and the content anchors (ADR-036 Amendment 1 F1) membership is derived under.
    doc_store.load_local_state().await;
    let broadcaster: SharedBroadcaster = Arc::new(std::sync::Mutex::new(EventBroadcaster::new()));
    // Shared by the TCP listener and the P2P mesh so both report the same uptime.
    let server_start_time = std::time::Instant::now();

    // Prepare the doc store from storage before anything serves: migrate legacy
    // addresses, then warm every document. Both live in `kb_doc_migration`, which
    // explains why the ORDER matters and why an un-migratable store must not start.
    if !kb_doc_migration::prepare_doc_store(backend.as_ref(), &doc_store).await {
        return Ok(None);
    }

    Ok(Some((doc_store, broadcaster, server_start_time)))
}

/// Wire the CRDT→Cozo projector (ADR-029 B2/B3).
///
/// Until this existed, `Projector` and `DocStore::set_change_feed` had **zero**
/// production callers: `change_tx` was never set, so `emit_change` dropped every
/// event and nothing kept the Cozo projection in step with CRDT writes. A collaborative
/// edit propagated live to connected editors and was simultaneously invisible to
/// `kb/search`, `kb/health`, the live site, and every `kb/query.*` caller — all of which
/// read Cozo.
///
/// Two things are wired here, in this order:
///
/// 1. **`rebuild_kb` per registered KB**, so a daemon that starts with a cold or stale
///    projection heals from CRDT truth immediately rather than serving an empty graph
///    until the first live write happens to arrive.
/// 2. **The change feed**, so subsequent mutations project incrementally.
///
/// A projection failure is logged, never fatal: Cozo is a derived view (ADR-029), so a
/// daemon that cannot project must still serve sync. That is also why this is
/// best-effort per KB — one unreadable collection must not stop the others.
/// Derive every readable hosted KB's anchor claims in the background, so a
/// seeded KB (which has no Cozo projection) resolves its headline ids from
/// the first lookup. Incremental: only nodes written since their claims were
/// derived are read. Lookups refresh on their own too, so a slow or failed
/// pass costs time, never a wrong answer.
fn spawn_node_anchor_refresh(doc_store: Arc<doc_store::DocStore>) {
    tokio::spawn(async move {
        let t = std::time::Instant::now();
        let (kbs, e2e, failed, r) = mae_daemon::node_anchors::refresh_all(&doc_store).await;
        info!(
            kbs,
            e2e_skipped = e2e,
            failed,
            nodes = r.nodes,
            derived = r.derived,
            forgotten = r.forgotten,
            ms = t.elapsed().as_millis() as u64,
            "node anchors: refreshed"
        );
    });
}

async fn spawn_projector(
    config: &DaemonConfig,
    state: Arc<Mutex<DaemonState>>,
    doc_store: Arc<doc_store::DocStore>,
) {
    if !config.collab.projector_enabled {
        info!("projector disabled in config — cozo projection will not track CRDT writes");
        return;
    }

    let stores = Arc::new(projection_stores::DaemonProjectionStores::new(Arc::clone(
        &state,
    )));
    let projector = Arc::new(mae_daemon::projector::Projector::new(
        Arc::clone(&doc_store),
        stores,
    ));

    // Startup self-heal. Collect the KB ids first so `DaemonState`'s lock is not held
    // across the projection work (ADR-054).
    let kb_ids: Vec<String> = {
        let st = state.lock().await;
        st.registry
            .instances
            .iter()
            .filter(|i| i.enabled)
            // #732: address the collection doc by the KB's MINTED id, not its
            // display name. `rebuild_kb` reads `kbc:{kb_id}`, and every other
            // daemon site (dialer, checkpoint, kb_membership, and
            // `scheduler.rs`'s own `collab_id` lookup) uses the minted id. Using
            // the name meant that for any KB shared after ADR-105 D4 started
            // minting uuids, the startup self-heal read a document that does not
            // exist and silently did nothing -- the failure is downgraded to
            // `debug!` below, so a cold projection just stayed cold until the
            // next live write happened to arrive.
            .map(|i| i.collab_id.clone().unwrap_or_else(|| i.name.clone()))
            .collect()
    };
    for kb_id in kb_ids {
        match projector.rebuild_kb(&kb_id).await {
            Ok(n) => info!(kb = %kb_id, nodes = n, "projector: rebuilt cozo projection from CRDT"),
            Err(e) => {
                // Expected for a KB this daemon holds no `kbc:` doc for (never shared
                // here) — that is not an error, just nothing to project.
                tracing::debug!(kb = %kb_id, error = %e, "projector: no rebuild")
            }
        }
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    doc_store.set_change_feed(tx);
    tokio::spawn(async move {
        // `run` consumes the projector; unwrap the Arc now that setup is done.
        match Arc::try_unwrap(projector) {
            Ok(p) => p.run(rx).await,
            Err(_) => tracing::error!("projector still shared at spawn — change feed not drained"),
        }
    });
    info!("projector wired: cozo projection now tracks CRDT writes");
}

/// ADR-067 Phase D3: returns the daemon's own key-mode identity (`None` for
/// psk/none auth, which have no such identity) so the caller can share it
/// with the OAuth listener's self-issued-token support -- the SAME identity
/// already installed as the doc-store signer and, when P2P is enabled, the
/// iroh node identity, never a second independently-loaded one.
async fn spawn_collab_server(
    config: &DaemonConfig,
    state: Arc<Mutex<DaemonState>>,
    doc_store: Arc<doc_store::DocStore>,
    broadcaster: SharedBroadcaster,
    server_start_time: std::time::Instant,
) -> Option<Arc<mae_mcp::identity::Identity>> {
    let collab = &config.collab;
    let collab_data_dir = config.resolve_collab_data_dir();
    // ADR-067 Phase D2: `Copy`, reused for both the P2P mesh listener below
    // and the TCP collab loop further down -- reuses the SAME `[oauth].
    // kb_query_*` limits the OAuth HTTPS listener already uses (config.rs's
    // `#[serde(default)]` gives sane defaults even when `[oauth]` is absent
    // from daemon.toml entirely, so this needs no new config surface to
    // work out of the box; a deployment wanting different limits per
    // transport would need a real config split, not attempted here).
    let kb_query_limits = config.oauth.kb_query_limits();

    // Create the auth provider for this listener.
    //   "psk": trust a SET of symmetric keys (keystore + legacy psk/psk_command).
    //   "key": asymmetric Ed25519 — own identity + authorized_keys (ADR-017).
    //   else:  no auth (trusted loopback).
    // Daemon-wide, fixed at startup (`init_doc_store` hands it to the store): whether
    // the HUB also demands an ADR-036 signature on content ops (the mesh always does).
    // See `content_op_policy` for why the accommodation needed a lever and a counter.
    if collab.auth.require_signed_content_ops {
        tracing::info!("collab: unsigned content ops will be REJECTED on the hub transport too");
    }

    let auth_mode = collab.auth.mode.clone();
    // ADR-067 Phase D3: set inside the "key" arm below; stays `None` for
    // psk/none auth, which have no Ed25519 identity to self-issue with.
    let mut identity_for_oauth: Option<Arc<mae_mcp::identity::Identity>> = None;
    // The mint-side counterpart: `Some` only when self-issued tokens are
    // BOTH operator-enabled AND this daemon has a key-mode identity to sign
    // with -- threaded into `collab_handler`'s new `kb/query.self_token` RPC
    // the same way `kb_query_limits` already is (ADR-067 Phase D2).
    let mut self_issue_for_collab: Option<mae_daemon::oauth_self_issue::SelfIssueConfig> = None;
    let collab_auth: CollabAuth = match auth_mode.as_str() {
        "psk" => {
            let mut keys: Vec<(Option<String>, String)> = Vec::new();
            // Legacy: psk_command / psk → one unnamed trusted key.
            if let Some(key) = mae_mcp::auth::load_psk(
                collab.auth.psk_command.as_deref(),
                collab.auth.psk.as_deref(),
            )
            .await
            {
                keys.push((None, key));
            }
            // Keystore: every entry is a trusted peer credential.
            if let Some(path) = collab.auth.keystore_path() {
                match mae_mcp::keystore::load_optional(&path) {
                    Ok(Some(ks)) => {
                        if let Some(w) = ks.permission_warning() {
                            warn!("{w}");
                        }
                        for e in ks.entries {
                            keys.push((e.name, e.secret));
                        }
                        info!(path = %path.display(), keys = keys.len(), "loaded collab keystore");
                    }
                    Ok(None) => debug!(path = %path.display(), "no collab keystore present"),
                    Err(e) => {
                        warn!(path = %path.display(), error = %e, "failed to read collab keystore")
                    }
                }
            }
            if keys.is_empty() {
                error!(
                    "collab.auth.mode = 'psk' but no keys available (empty keystore and no psk)"
                );
                warn!("collab service disabled");
                return None;
            }
            info!(
                auth = "psk",
                trusted_keys = keys.len(),
                "collab authentication configured"
            );
            CollabAuth::Psk(Arc::new(mae_mcp::auth::PskAuth::from_keys(keys)))
        }
        "key" => {
            let dir = match collab.auth.identity_dir() {
                Some(d) => d,
                None => {
                    error!("collab.auth.mode = 'key' but no identity dir (set XDG_DATA_HOME/HOME)");
                    warn!("collab service disabled");
                    return None;
                }
            };
            let identity = match mae_mcp::identity::Identity::load_or_generate(&dir, "daemon") {
                Ok(id) => Arc::new(id),
                Err(e) => {
                    error!(error = %e, dir = %dir.display(), "failed to load daemon identity");
                    warn!("collab service disabled");
                    return None;
                }
            };
            identity_for_oauth = Some(Arc::clone(&identity));
            if config.oauth.self_issued_tokens_enabled {
                self_issue_for_collab = Some(mae_daemon::oauth_self_issue::SelfIssueConfig {
                    identity: Arc::clone(&identity),
                    audience: config.oauth.canonical_resource_uri.clone(),
                    ttl_secs: config.oauth.self_issued_token_ttl_secs,
                });
            }
            let ak_path = collab
                .auth
                .authorized_keys_path()
                .unwrap_or_else(|| dir.join("authorized_keys"));
            let authorized = mae_mcp::identity::AuthorizedKeys::load(&ak_path);
            if authorized.is_empty() {
                error!(
                    "collab.auth.mode = 'key' but authorized_keys ({}) is empty — no client can \
                     connect (authorize one with: mae-daemon authorize <pubkey-line>)",
                    ak_path.display()
                );
                warn!("collab service disabled");
                return None;
            }
            let authorized = Arc::new(authorized);

            // ADR-026: install the daemon identity as the membership signer, so the
            // mutation handlers sign + append op-log entries for KBs this daemon
            // owns. Only key mode signs; psk/none keep the legacy unsigned path.
            doc_store.set_signer(Arc::clone(&identity));

            // ADR-018 (#73): install the authorized_keys path so `load_collection`
            // can resolve legacy v1 (label-based) collections to fingerprint-anchored
            // v2 automatically on load, preserving v1 access without a re-share.
            doc_store.set_authorized_keys_path(ak_path.clone());

            // ADR-025 §"Driving surfaces": expose the owner identity to the local
            // control socket, so `p2p/share_kb` can ESTABLISH a mesh share
            // (create/widen the collection doc to P2p) without a collab session
            // — the CLI/editor self-sufficient `kb-share-p2p` path. Key mode
            // only, and genuinely so: a P2P share needs the owner-SIGNING
            // identity, and `config.rs` already rejects `p2p.enabled` unless
            // `auth.mode == "key"`, so P2P cannot work in psk/none regardless.
            {
                // doc_store + broadcaster are installed by the caller, for every
                // auth mode (#647). Only the owner identity is key-mode-specific.
                let mut st = state.lock().await;
                st.owner = Some(Arc::clone(&identity));
            }

            // P2P mesh (ADR-025 / #88): reuse this key-mode identity as the iroh
            // node identity and gate inbound peers on the same authorized_keys
            // set, sharing the doc_store + broadcaster with the TCP listener.
            if collab.p2p.enabled {
                // Pass the authorized_keys PATH (not a snapshot): the mesh gate
                // re-reads it per accept so authorize/revoke/approve take effect
                // live (I-10).
                spawn_p2p_mesh(
                    &collab.p2p,
                    &identity,
                    ak_path.clone(),
                    Arc::clone(&doc_store),
                    broadcaster.clone(),
                    server_start_time,
                    Arc::clone(&state),
                    kb_query_limits,
                    self_issue_for_collab.clone(),
                )
                .await;
            }

            if collab.auth.tls {
                // I-10: the verifier reloads `authorized_keys` per handshake
                // (mtime-gated), so `mae-daemon authorize`/`revoke` take effect
                // on the running daemon without a restart. The `authorized`
                // snapshot below is kept only for the startup log + handler
                // principal/label resolution.
                match mae_mcp::tls::server_config_reloading(&identity, &ak_path) {
                    Ok(cfg) => {
                        info!(
                            auth = "key",
                            tls = true,
                            fingerprint = %identity.fingerprint(),
                            authorized = authorized.len(),
                            "collab authentication configured (mTLS)"
                        );
                        CollabAuth::KeyTls {
                            acceptor: mae_mcp::tls::TlsAcceptor::from(cfg),
                            authorized,
                        }
                    }
                    Err(e) => {
                        error!(error = %e, "failed to build TLS server config");
                        warn!("collab service disabled");
                        return None;
                    }
                }
            } else {
                info!(
                    auth = "key",
                    tls = false,
                    fingerprint = %identity.fingerprint(),
                    authorized = authorized.len(),
                    "collab authentication configured (plaintext KeyAuth)"
                );
                CollabAuth::Key {
                    identity,
                    authorized,
                }
            }
        }
        other => {
            info!(auth = %other, "collab authentication configured");
            CollabAuth::None
        }
    };

    // Bind TCP
    let tcp_listener = match tokio::net::TcpListener::bind(&collab.bind).await {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            error!(addr = %collab.bind, "collab address already in use");
            warn!("collab service disabled");
            return None;
        }
        Err(e) => {
            error!(error = %e, addr = %collab.bind, "failed to bind collab TCP");
            warn!("collab service disabled");
            return None;
        }
    };

    info!(
        bind = %collab.bind,
        data_dir = %collab_data_dir.display(),
        "collab server started"
    );

    // Spawn background compaction + eviction task
    {
        let compact_interval = collab.sync.compaction_interval_secs;
        let eviction_secs = collab.sync.idle_eviction_secs;
        let store = Arc::clone(&doc_store);
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(compact_interval.max(10)));
            interval.tick().await; // skip first immediate tick
            loop {
                interval.tick().await;

                let names = store.document_names().await;
                for name in &names {
                    if let Err(e) = store.compact_doc(name).await {
                        warn!(doc = %name, error = %e, "background compaction failed");
                    }
                }
                if !names.is_empty() {
                    debug!(count = names.len(), "background compaction complete");
                }

                if eviction_secs > 0 {
                    let evicted = store.evict_idle(eviction_secs).await;
                    if !evicted.is_empty() {
                        debug!(count = evicted.len(), "idle eviction complete");
                    }
                }
            }
        });
    }

    // Spawn TCP accept loop
    // #342: bound the count of concurrently accepted sockets (authenticated or
    // not) — before this, nothing capped how many stalled/never-authenticating
    // connections could accumulate, each parking a task+socket forever.
    // ADR-054: the counter/guard itself now lives in conn_limit::ConnLimiter,
    // shared with the KB Unix-socket and P2P listeners — behavior-identical
    // to the inline version this replaces (same Relaxed ordering, same
    // 0-means-unlimited semantics, same panic-safe RAII decrement).
    let max_connections = collab.max_connections;
    let limiter = conn_limit::ConnLimiter::new(max_connections);
    state.lock().await.collab_conn = Some(limiter.clone());
    // ADR-061 Phase D3: one shared handle, cloned per connection below (same
    // pattern as `doc_store`/`broadcaster`) -- bridges `kb/fetch_artifact` to
    // this daemon's local KB content store.
    let artifact_store: Arc<dyn mae_daemon::artifact_store::ArtifactStore> =
        Arc::new(handler::DaemonArtifactStore(Arc::clone(&state)));
    // ADR-060 Phase C (#456): the same shared-handle-cloned-per-connection pattern,
    // bridging the listeners' quota seam to this daemon's `TenantRegistry`. Snapshot
    // the registry `Arc` here rather than locking `DaemonState` per request —
    // `state.tenants` is assigned once at startup and never replaced.
    let quota_charger: Arc<dyn mae_daemon::quota::QuotaCharger> = {
        let tenants = Arc::clone(&state.lock().await.tenants);
        Arc::new(tenant::TenantQuota(tenants))
    };
    tokio::spawn(async move {
        loop {
            match tcp_listener.accept().await.map(mae_mcp::tuned) {
                Ok((stream, addr)) => {
                    let Some(guard) = limiter.try_acquire() else {
                        warn!(
                            %addr,
                            max_connections,
                            "collab TCP: connection cap reached, rejecting new connection"
                        );
                        drop(stream); // closes the socket immediately
                        continue;
                    };
                    info!(addr = %addr, "collab TCP client connected");
                    let store = Arc::clone(&doc_store);
                    let bc = Arc::clone(&broadcaster);
                    let auth = collab_auth.clone();
                    let artifacts = Arc::clone(&artifact_store);
                    let quota = Arc::clone(&quota_charger);
                    let self_issue = self_issue_for_collab.clone();
                    tokio::spawn(async move {
                        let _guard = guard;
                        // mTLS path needs the whole stream (cannot pre-split).
                        if let CollabAuth::KeyTls {
                            acceptor,
                            authorized,
                        } = auth
                        {
                            // #342: same deadline as the plaintext auth paths'
                            // handshake (collab_handler::HANDSHAKE_TIMEOUT_SECS) —
                            // an accepted-but-silent TLS handshake would otherwise
                            // park a task+socket forever.
                            let tls_accept = tokio::time::timeout(
                                std::time::Duration::from_secs(
                                    collab_handler::HANDSHAKE_TIMEOUT_SECS,
                                ),
                                acceptor.accept(stream),
                            )
                            .await;
                            match tls_accept {
                                Err(_elapsed) => {
                                    warn!(
                                        %addr,
                                        timeout_secs = collab_handler::HANDSHAKE_TIMEOUT_SECS,
                                        "TLS handshake timed out, dropping connection"
                                    );
                                    return;
                                }
                                Ok(Err(e)) => {
                                    warn!(%addr, error = %e, "TLS handshake failed");
                                    return;
                                }
                                Ok(Ok(tls)) => {
                                    let peer = {
                                        let (_, conn) = tls.get_ref();
                                        // I-10: re-read authorized_keys fresh so the resolved
                                        // LABEL reflects post-startup authorize/revoke (the cert
                                        // verifier is already live); the startup `authorized`
                                        // snapshot would show a stale/fingerprint-only label.
                                        let live = mae_mcp::identity::AuthorizedKeys::load(
                                            authorized.path(),
                                        );
                                        conn.peer_certificates().and_then(|c| {
                                            mae_mcp::tls::peer_identity_from_tls(c, &live)
                                        })
                                    };
                                    let Some(peer) = peer else {
                                        warn!(%addr, "TLS peer cert not resolvable to an identity");
                                        return;
                                    };
                                    // ADR-098 Amendment 5: a revoked key ends here,
                                    // and on every frame after (the session loop).
                                    if store.key_refusal(&peer.fingerprint).await.is_some() {
                                        warn!(%addr, peer = %peer.label, "mTLS client's key is revoked or uncheckable; refused");
                                        return;
                                    }
                                    info!(%addr, peer = %peer.label, "mTLS client authenticated");
                                    let (r, w) = tokio::io::split(tls);
                                    collab_handler::handle_client_authenticated(
                                        BufReader::new(r),
                                        w,
                                        peer,
                                        store,
                                        bc,
                                        server_start_time,
                                        mae_sync::kb::Transport::Hub,
                                        artifacts,
                                        quota,
                                        kb_query_limits,
                                        self_issue,
                                    )
                                    .await;
                                }
                            }
                            return;
                        }

                        // Plaintext paths (psk / legacy key / none): split the TCP stream.
                        let (reader, writer) = stream.into_split();
                        let reader = BufReader::new(reader);
                        match auth {
                            CollabAuth::Psk(a) => {
                                collab_handler::handle_client_with_auth(
                                    reader,
                                    writer,
                                    a.as_ref(),
                                    store,
                                    bc,
                                    server_start_time,
                                    mae_sync::kb::Transport::Hub,
                                    artifacts,
                                    quota,
                                    kb_query_limits,
                                    self_issue,
                                )
                                .await;
                            }
                            CollabAuth::Key {
                                identity,
                                authorized,
                            } => {
                                let ka = mae_mcp::auth::KeyAuth::server(identity, authorized);
                                collab_handler::handle_client_with_auth(
                                    reader,
                                    writer,
                                    &ka,
                                    store,
                                    bc,
                                    server_start_time,
                                    mae_sync::kb::Transport::Hub,
                                    artifacts,
                                    quota,
                                    kb_query_limits,
                                    self_issue,
                                )
                                .await;
                            }
                            CollabAuth::None => {
                                collab_handler::handle_client(
                                    reader,
                                    writer,
                                    store,
                                    bc,
                                    server_start_time,
                                    mae_sync::kb::Transport::Hub,
                                    artifacts,
                                    quota,
                                    kb_query_limits,
                                    self_issue,
                                )
                                .await;
                            }
                            CollabAuth::KeyTls { .. } => unreachable!("handled above"),
                        }
                    });
                }
                Err(e) => error!(error = %e, "collab TCP accept error"),
            }
        }
    });

    identity_for_oauth
}

/// Every problem `[oauth.site_components]` has (ADR-119 H1): the same load
/// the daemon runs at startup, for `--check-config` and `doctor`.
fn site_component_problems(config: &DaemonConfig) -> Vec<String> {
    mae_daemon::site_components::SiteComponents::load(&config.oauth.site_components)
        .err()
        .unwrap_or_default()
}

/// `doctor`'s line for `[oauth.site_components]`: the problems that would
/// refuse to start the daemon (ADR-119 H1), counted.
fn doctor_site_components(config: &DaemonConfig) -> usize {
    let issues = site_component_problems(config);
    match (config.oauth.site_components.len(), issues.len()) {
        (0, _) => println!("  site components: none configured"),
        (n, 0) => println!("  site components: OK ({n} KB(s))"),
        (_, k) => {
            println!("  site components: {k} issue(s); the daemon will not start");
            for issue in &issues {
                println!("    - {issue}");
            }
        }
    }
    issues.len()
}

fn run_check_config(config: &DaemonConfig) {
    // Every resource this instance claims, in one block, so an operator running
    // two instances can diff the two reports and see any collision — including
    // identity/authorized_keys/keystore, which default to a SHARED location
    // regardless of `data_dir` (see `DaemonConfig::instance_paths`).
    println!("Instance resources (must be unique per instance):");
    for (label, value) in config.instance_paths().labelled() {
        println!("  {label:<16} {value}");
    }
    println!("Log level: {}", config.log_level);

    // Collab config
    println!("Collab enabled: {}", config.collab.enabled);
    if config.collab.enabled {
        // bind / collab data_dir / keystore / authorized_keys / identity are
        // reported once above, in the instance-resources block.
        println!("  storage.backend: {}", config.collab.storage.backend);
        println!(
            "  storage.compact_threshold: {}",
            config.collab.storage.compact_threshold
        );
        println!(
            "  sync.heartbeat_interval_secs: {}",
            config.collab.sync.heartbeat_interval_secs
        );
        println!("  sync.max_documents: {}", config.collab.sync.max_documents);
        println!("  auth.mode: {}", config.collab.auth.mode);
        if config.collab.auth.mode == "none" {
            // The default is "none", and DAEMON_ADMIN recommends "key" — so the
            // config that says nothing about auth is the UNAUTHENTICATED one.
            // Say so here rather than letting an operator infer it from silence.
            println!("    ! anyone who can reach this port can sync; set auth.mode = \"key\"");
        }
        if config.collab.auth.mode == "psk" {
            println!("    keys: {}", config.collab.auth.keystore_key_count());
        }
        if config.collab.auth.mode == "key" {
            println!(
                "  auth.tls: {} ({})",
                config.collab.auth.tls,
                if config.collab.auth.tls {
                    "mTLS — encrypted"
                } else {
                    "plaintext JSON KeyAuth"
                }
            );
            // #652: a CHECK must not mutate. `load_or_generate` wrote a private
            // key as whoever ran the check — as root under Ansible's
            // `validate=`, leaving the service unable to read its own identity.
            if let Some(dir) = config.collab.auth.identity_dir() {
                match mae_mcp::identity::Identity::load_secret(&dir, "daemon") {
                    Some(id) => println!("  auth.identity: {}", id.fingerprint()),
                    None if dir.join("id_ed25519").exists() => println!(
                        "  auth.identity: <unreadable or malformed at {}>",
                        dir.join("id_ed25519").display()
                    ),
                    None => println!(
                        "  auth.identity: <none yet — generated on first start, or by `mae-daemon identity`>"
                    ),
                }
            }
            println!(
                "  auth.authorized_keys: {} key(s)",
                config.collab.auth.authorized_key_count()
            );
        }

        // [collab.p2p] — the iroh mesh transport (ADR-025).
        println!("  p2p.enabled: {}", config.collab.p2p.enabled);
        if config.collab.p2p.enabled {
            println!("    p2p.relay: {}", config.collab.p2p.relay);
            println!(
                "    p2p.connection_gate: {}",
                config.collab.p2p.connection_gate
            );
        }

        let issues = config.check_collab();
        if !issues.is_empty() {
            eprintln!("Collab configuration issues:");
            for issue in &issues {
                eprintln!("  - {issue}");
            }
            std::process::exit(1);
        }
    }

    // ADR-060 Phase C: [[tenant]] validation, independent of collab.enabled.
    println!("  tenants: {}", config.tenant.len());
    let tenant_issues = config.check_tenants();
    if !tenant_issues.is_empty() {
        eprintln!("Tenant configuration issues:");
        for issue in &tenant_issues {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }
    let second_factor = config.oauth.check_second_factor();
    if !second_factor.is_empty() {
        eprintln!("Second-factor configuration issues:");
        for p in &second_factor {
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    let audit = config.audit.issues(config.activity.enabled);
    if !audit.is_empty() {
        eprintln!("Audit configuration issues:");
        for p in &audit {
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    // ADR-120 D9/D11: a retention under its floor stops the daemon.
    let (activity_problems, activity_warnings) = activity_cli::check(config);
    println!("Activity record enabled: {}", config.activity.enabled);
    for w in &activity_warnings {
        println!("  ! {w}");
    }
    if !activity_problems.is_empty() {
        eprintln!("Activity configuration issues:");
        for issue in &activity_problems {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }
    // G5.7: the directory sync's settings have no defaults.
    let directory = config.directory.issues();
    if config.directory.configured() {
        println!(
            "Directory reader grants: {} KB(s), every {}s",
            config.directory.kbs.len(),
            config.directory.interval_secs.unwrap_or(0)
        );
    }
    if !directory.is_empty() {
        eprintln!("Directory configuration issues:");
        for p in &directory {
            eprintln!("  - {p}");
        }
        std::process::exit(1);
    }
    // ADR-125 D7: the bin's retention has a floor.
    println!(
        "Bin: undo {} min, purge after {} days",
        config.bin.undo_minutes, config.bin.purge_after_days
    );
    let bin_problems = config.bin.problems();
    if !bin_problems.is_empty() {
        eprintln!("Bin configuration issues:");
        for issue in &bin_problems {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }
    // `[backup] recipients`: public keys only, each one valid.
    let backup_problems = config.backup.problems();
    println!("Backup recipients: {}", config.backup.recipients.len());
    if !backup_problems.is_empty() {
        eprintln!("Backup configuration issues:");
        for issue in &backup_problems {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }
    // ADR-123 D11: the checks, and whether each could run now.
    println!("Verify checks: {}", config.verify.check.len());
    for c in &config.verify.check {
        println!("  {} (kb {}, every {} s)", c.name, c.kb, c.interval_secs);
    }
    let mut verify_issues = config.verify.issues();
    if verify_issues.is_empty() {
        verify_issues = config.verify.preflight();
    }
    if !verify_issues.is_empty() {
        eprintln!("Verify configuration issues:");
        for issue in &verify_issues {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }
    // ADR-119 H1: what would refuse to start the daemon is a check failure here.
    let component_issues = site_component_problems(config);
    println!(
        "  site components: {} KB(s)",
        config.oauth.site_components.len()
    );
    if !component_issues.is_empty() {
        eprintln!("Site component configuration issues:");
        for issue in &component_issues {
            eprintln!("  - {issue}");
        }
        std::process::exit(1);
    }

    println!("Config OK");
}

/// `mae-daemon keygen [name]` — generate a random key, append it to the
/// keystore (creating it 0600), and print it so it can be copied to peers.
fn run_keygen(config: &DaemonConfig, name: Option<&str>) -> i32 {
    let path = match config.collab.auth.keystore_path() {
        Some(p) => p,
        None => {
            eprintln!("error: cannot resolve keystore path (set XDG_DATA_HOME or HOME)");
            return 1;
        }
    };
    let secret = mae_mcp::keystore::generate_secret();
    match mae_mcp::keystore::add_key(&path, name, &secret) {
        Ok(count) => {
            let label = name
                .map(|n| format!("'{n}'"))
                .unwrap_or_else(|| "unnamed".into());
            println!("Added {label} key to {}", path.display());
            println!("Keystore now holds {count} key(s).");
            println!();
            println!("Trusted-keys line (this host already trusts it):");
            match name {
                Some(n) => println!("  {n} {secret}"),
                None => println!("  {secret}"),
            }
            println!();
            println!("To let a peer connect, copy the EXACT line above into its keystore");
            println!("(same path: {}).", path.display());
            println!("The secret is symmetric — both sides must hold the identical line.");
            0
        }
        Err(e) => {
            eprintln!("error: failed to add key to {}: {e}", path.display());
            1
        }
    }
}

/// `mae-daemon keys` — list the names (and fingerprints) of trusted keys.
fn run_keys_list(config: &DaemonConfig) -> i32 {
    let path = match config.collab.auth.keystore_path() {
        Some(p) => p,
        None => {
            eprintln!("error: cannot resolve keystore path");
            return 1;
        }
    };
    match mae_mcp::keystore::load_optional(&path) {
        Ok(Some(ks)) => {
            if let Some(w) = ks.permission_warning() {
                eprintln!("warning: {w}");
            }
            println!("Trusted keys in {} ({}):", path.display(), ks.len());
            for e in &ks.entries {
                // Show a short fingerprint, never the secret itself.
                let fp: String = e.secret.chars().take(8).collect();
                println!("  {:<16} {}…", e.name.as_deref().unwrap_or("(unnamed)"), fp);
            }
            0
        }
        Ok(None) => {
            println!("No keystore at {} (run: mae-daemon keygen)", path.display());
            0
        }
        Err(e) => {
            eprintln!("error: failed to read keystore {}: {e}", path.display());
            1
        }
    }
}

/// `mae-daemon identity` — print this daemon's Ed25519 public key + fingerprint
/// (generating the keypair if absent). Share the fingerprint out-of-band so
/// clients can verify the TOFU prompt.
fn run_identity(config: &DaemonConfig) -> i32 {
    let dir = match config.collab.auth.identity_dir() {
        Some(d) => d,
        None => {
            eprintln!("error: cannot resolve identity dir (set XDG_DATA_HOME or HOME)");
            return 1;
        }
    };
    match mae_mcp::identity::Identity::load_or_generate_reporting(&dir, "daemon") {
        Ok((id, newly_generated)) => {
            println!("Daemon identity ({}):", dir.join("id_ed25519").display());
            println!("  fingerprint: {}", id.fingerprint());
            println!("  public key:  {}", id.public().to_line());
            if newly_generated {
                // KL1 (SECURITY_REVIEW §6.1): make first creation loud + actionable for the
                // operator — losing this key loses access to every shared KB (no recovery).
                eprintln!();
                eprintln!("  ⚠ {}", mae_mcp::identity::IDENTITY_BACKUP_ADVISORY);
            }
            0
        }
        Err(e) => {
            eprintln!("error: failed to load/generate identity: {e}");
            1
        }
    }
}

/// `mae-daemon authorized` — list trusted client public keys.
fn run_authorized_list(config: &DaemonConfig) -> i32 {
    let path = match config.collab.auth.authorized_keys_path() {
        Some(p) => p,
        None => {
            eprintln!("error: cannot resolve authorized_keys path");
            return 1;
        }
    };
    let ak = mae_mcp::identity::AuthorizedKeys::load(&path);
    println!(
        "Authorized client keys in {} ({}):",
        path.display(),
        ak.len()
    );
    for pk in ak.entries() {
        println!(
            "  {:<16} {}",
            pk.label.as_deref().unwrap_or("(unlabeled)"),
            pk.fingerprint()
        );
    }
    0
}

/// `mae-daemon authorize <pubkey-line>` — add a client public key line
/// (`mae-ed25519 <b64> <label>`) to authorized_keys.
fn run_authorize(config: &DaemonConfig, rest: &[String]) -> i32 {
    if rest.is_empty() {
        eprintln!("usage: mae-daemon authorize <mae-ed25519 <b64> [label]>");
        eprintln!("   or: mae-daemon authorize --from-ssh-pub <path/to/id_ed25519.pub> [label]");
        return 2;
    }
    // --from-ssh-pub <file> [label]: import an OpenSSH Ed25519 PUBLIC key (only
    // the public half — never a private key) as a trusted peer.
    let pk = if rest[0] == "--from-ssh-pub" {
        let file = match rest.get(1) {
            Some(f) => f,
            None => {
                eprintln!("usage: mae-daemon authorize --from-ssh-pub <file> [label]");
                return 2;
            }
        };
        let line = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: cannot read {file}: {e}");
                return 1;
            }
        };
        let label = rest.get(2).cloned();
        match mae_mcp::identity::PublicKey::from_ssh_line(line.trim(), label) {
            Some(pk) => pk,
            None => {
                eprintln!("error: {file} is not an ssh-ed25519 public key");
                return 1;
            }
        }
    } else {
        let line = rest.join(" ");
        match mae_mcp::identity::PublicKey::from_line(&line) {
            Some(pk) => pk,
            None => {
                eprintln!("error: not a valid key line (expected 'mae-ed25519 <b64> [label]')");
                return 1;
            }
        }
    };
    let path = match config.collab.auth.authorized_keys_path() {
        Some(p) => p,
        None => {
            eprintln!("error: cannot resolve authorized_keys path");
            return 1;
        }
    };
    let fp = pk.fingerprint();
    let label = pk.label.clone().unwrap_or_default();
    let add_result = match mae_mcp::identity::AuthorizedKeys::update(&path, |ak| ak.add(pk)) {
        Ok((_ak, r)) => r,
        Err(e) => {
            eprintln!("error: authorized_keys not changed: {e}");
            return 1;
        }
    };
    match add_result {
        Ok(()) => {
            println!("Authorized {label} ({fp}) → {}", path.display());
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Distinguish a re-authorize of the same key (benign) from a label
            // collision with a DIFFERENT key (rejected — labels must be unique).
            let msg = e.to_string();
            if msg.contains("label") {
                eprintln!("error: {msg}");
                eprintln!("  pick a unique label, or `mae-daemon revoke <label>` first.");
                1
            } else {
                println!("Already authorized: {fp}");
                0
            }
        }
        Err(e) => {
            eprintln!("error: failed to authorize: {e}");
            1
        }
    }
}

/// The synchronous administrative subcommands; `None` if `sub` is not one.
///
/// Symmetric keystore (psk mode): `keygen [name]`, `keys`. Asymmetric key mode
/// (ADR-017/018): `identity`, `authorized`, `authorize <pubkey-line>` (labels
/// must be unique), `revoke <label|SHA256:fp>`. `token mint --sub <principal>
/// [--ttl <duration>]` (ADR-111 P1, `token_cli`). `binding list|bind|unbind|
/// set-kind` (ADR-098 D3, `binding_cli`). And `ping`, the liveness probe.
/// (`kb seed` / `kb export` open the store, so they run in `main`'s async match.)
fn run_admin_subcommand(sub: &str, rest: &[String], config: &DaemonConfig) -> Option<i32> {
    let first = rest.first().map(|s| s.as_str());
    Some(match sub {
        "keygen" => run_keygen(config, first),
        "keys" => run_keys_list(config),
        "identity" => run_identity(config),
        "authorized" => run_authorized_list(config),
        "authorize" => run_authorize(config, rest),
        "revoke" => run_revoke(config, first),
        "ping" => run_ping(config),
        "token" => token_cli::run_token(config, rest),
        "binding" => binding_cli::run(config, rest),
        "directory" => directory_task::run_cli(config, rest),
        _ => return None,
    })
}

/// `mae-daemon ping` — exit 0 iff the running instance answers `daemon/status`
/// on its KB socket within a few seconds. The container HEALTHCHECK.
///
/// Liveness, not readiness: "is this process serving?". `doctor` answers "is
/// it configured to work?" and must not be the liveness probe — a fresh
/// instance with no client authorized yet is correctly not ready, and
/// restarting it would fix nothing.
fn run_ping(config: &DaemonConfig) -> i32 {
    let mut client = mae_mcp::daemon_client::DaemonClient::new(&config.socket);
    client.set_timeout(std::time::Duration::from_secs(3));
    let answer = client.connect().map_err(|e| e.to_string()).and_then(|()| {
        client
            .call("daemon/status", serde_json::json!({}))
            .map_err(|e| e.to_string())
    });
    match answer {
        Ok(status) => {
            let version = status["version"].as_str().unwrap_or("?");
            println!(
                "ok: mae-daemon {version} answering on {}",
                config.socket.display()
            );
            0
        }
        Err(e) => {
            eprintln!("not answering on {}: {e}", config.socket.display());
            1
        }
    }
}

/// `mae-daemon revoke <label>` — remove authorized client key(s) by label.
fn run_revoke(config: &DaemonConfig, target: Option<&str>) -> i32 {
    let target = match target {
        Some(l) => l,
        None => {
            eprintln!("usage: mae-daemon revoke <label|SHA256:fingerprint>");
            return 2;
        }
    };
    let path = match config.collab.auth.authorized_keys_path() {
        Some(p) => p,
        None => {
            eprintln!("error: cannot resolve authorized_keys path");
            return 1;
        }
    };
    // Revoke by fingerprint (the precise, unambiguous identity — ADR-018) or by a
    // now-unique label.
    let by_fp = target.starts_with("SHA256:");
    let updated = mae_mcp::identity::AuthorizedKeys::update(&path, |ak| {
        if by_fp {
            ak.revoke_by_fingerprint(target)
        } else {
            ak.revoke(target)
        }
    });
    let result = match updated {
        Ok((_ak, r)) => r,
        Err(e) => {
            eprintln!("error: authorized_keys not changed: {e}");
            return 1;
        }
    };
    match result {
        Ok(0) => {
            println!("No authorized key matching '{target}'");
            0
        }
        Ok(n) => {
            println!("Revoked {n} key(s) matching '{target}'");
            0
        }
        Err(e) => {
            eprintln!("error: failed to revoke: {e}");
            1
        }
    }
}

/// Returns a process exit code: non-zero iff `--compare-with` found a resource
/// the two instances share. Everything else `doctor` reports is advisory — this
/// one is a hard "these two cannot both run", so it must be scriptable in a
/// deploy gate rather than something an operator has to eyeball.
/// Diagnose an instance. Returns the process exit code: 0 when everything it
/// checked is healthy, 1 when it reported something that stops this instance
/// working.
///
/// @ai-caution: [deploy] A diagnostic that reports problems and exits 0 cannot
/// be used by anything automated. This one printed `collab config: 1 issue(s) —
/// no client can connect` and still exited 0, so `HEALTHCHECK` treated the
/// container as healthy and Ansible's `command` module — which fails on a
/// non-zero rc for free — had to assert on scraped stdout instead. Anything
/// added here that means "this instance will not work" must increment
/// `problems`; anything advisory must not.
fn run_doctor(config: &DaemonConfig, compare_with: Option<&DaemonConfig>) -> i32 {
    // Counted, not returned early: doctor's whole value is printing the FULL
    // picture, so a failure must not cut the report short.
    let mut problems: usize = 0;
    println!("mae-daemon doctor");
    println!("  version: {VERSION} ({BUILD_SHA})");

    // Which instance is this? Print it first — every line below describes THIS
    // instance's resources, and on a host running staging + production the only
    // way to know which one you just diagnosed is to see the paths.
    println!("  instance resources:");
    for (label, value) in config.instance_paths().labelled() {
        println!("    {label:<16} {value}");
    }

    let data_dir = config.effective_data_dir();
    if !data_dir.exists() {
        println!("    (kb data_dir does not exist yet — it will be created)");
    }

    // Check collab
    if config.collab.enabled {
        if config.collab.auth.mode == "psk" {
            if let Some(p) = config.collab.auth.keystore_path() {
                let n = config.collab.auth.keystore_key_count();
                println!("  collab keystore: {} ({n} key(s))", p.display());
                if let Some(w) = mae_mcp::keystore::permission_warning(&p) {
                    println!("    ! {w}");
                }
            }
        }
        let issues = config.check_collab();
        if issues.is_empty() {
            println!("  collab config: OK");
        } else {
            println!("  collab config: {} issue(s)", issues.len());
            problems += issues.len();
            for issue in &issues {
                println!("    - {issue}");
            }
        }

        // Check collab storage. Read-only: doctor runs beside a live daemon, so
        // it must not open the store as a writer (that started a second
        // checkpointer and ran schema DDL outside the daemon's writer slot).
        let db_path = config.collab_data_dir().join("state.db");
        let policy = storage::CheckpointPolicy::PRODUCTION;
        match storage::inspect_store(&db_path, &policy) {
            Ok(storage::StoreInspection::Absent) => println!(
                "  collab sqlite: not created yet ({}); the daemon creates it on first start",
                db_path.display()
            ),
            Ok(found @ storage::StoreInspection::Present { wal_bytes, .. }) => {
                println!(
                    "  collab sqlite: OK ({}, {} shard(s))",
                    db_path.display(),
                    config.collab.storage.shard_count
                );
                println!("    WAL file: {wal_bytes} bytes");
                if found.wal_over_backstop() {
                    println!(
                        "    ! the WAL is past twice its checkpoint backstop: a read held open \
                         (a backup?) is keeping checkpoints from backfilling it"
                    );
                }
            }
            Err(e) => {
                println!("  collab sqlite: FAILED ({e})");
                problems += 1;
            }
        }
        print_live_storage(config);

        // ADR-036 Amendment 1 F2, "log wins, made visible": a listed member the
        // governing signed op-log does not admit has no access. Deriving that
        // needs the store open as a writer, which doctor never does (above), so
        // it points at the offline listing instead.
        if db_path.exists() {
            println!(
                "  kb membership: not checked here; with the daemon stopped, `mae-daemon kb \
                 anchor` lists member-list entries a KB's signed op-log does not admit"
            );
        }

        if config.collab.auth.mode == "none" {
            println!("  collab auth: none — the port is UNAUTHENTICATED");
            println!("    ! set [collab.auth] mode = \"key\" before exposing it off-host");
        } else {
            println!("  collab auth: {}", config.collab.auth.mode);
        }

        // Check port
        match std::net::TcpListener::bind(config.collab.bind) {
            Ok(_) => println!("  collab port {}: available", config.collab.bind.port()),
            Err(e) => println!(
                "  collab port {}: {} ({})",
                config.collab.bind.port(),
                e,
                config.collab.bind
            ),
        }
    } else {
        println!("  collab: disabled");
    }

    // The OAuth listener claims a second port; on a two-instance host it
    // collides just as readily as the collab one, so check it the same way.
    if config.oauth.enabled {
        match std::net::TcpListener::bind(config.oauth.bind) {
            Ok(_) => println!("  oauth port {}: available", config.oauth.bind.port()),
            Err(e) => println!("  oauth port {}: {e}", config.oauth.bind.port()),
        }
    } else {
        println!("  oauth: disabled");
    }
    problems += doctor_site_components(config);

    println!("  yrs version: {}", env!("MAE_YRS_VERSION"));

    let Some(other) = compare_with else {
        return doctor_exit(problems);
    };
    let conflicts = config
        .instance_paths()
        .conflicts_with(&other.instance_paths());
    if conflicts.is_empty() {
        println!("  side-by-side: OK — shares no resource with the compared instance");
        return doctor_exit(problems);
    }
    println!("  side-by-side: {} SHARED resource(s):", conflicts.len());
    for c in &conflicts {
        println!("    ! {c}");
    }
    println!(
        "    These two instances cannot both run as configured. Note that \
         identity_dir/authorized_keys/keystore do NOT follow data_dir — set them \
         explicitly per instance (see docs/DAEMON_ADMIN.md §1)."
    );
    doctor_exit(problems + conflicts.len())
}

/// What the running daemon says about its WAL: a pending ADR-037 scrub lives
/// only in that process's memory, so it is asked over the control socket.
/// Advisory: a scrub pending is not a broken instance, and no daemon running
/// is not a problem either (a store's open and close each empty the WAL).
fn print_live_storage(config: &DaemonConfig) {
    let mut client = mae_mcp::daemon_client::DaemonClient::new(&config.socket);
    client.set_timeout(std::time::Duration::from_secs(2));
    let status = client
        .connect()
        .ok()
        .and_then(|()| client.call("daemon/status", serde_json::json!({})).ok());
    let Some(storage) = status
        .as_ref()
        .map(|s| &s["storage"])
        .filter(|s| s.is_object())
    else {
        println!("    WAL scrub: unknown (no daemon answering with its store)");
        return;
    };
    let frames = storage["wal_frames"].as_u64().unwrap_or(0);
    let warn_at = storage["wal_warn_frames"].as_u64().unwrap_or(u64::MAX);
    println!("    live WAL: {frames} frame(s); warns past {warn_at}");
    match storage["scrub_pending"].as_object() {
        None => println!("    WAL scrub: none pending"),
        Some(p) => println!(
            "    ! WAL scrub (ADR-037) pending for {}s, covering {} removed document(s): \
             a reader is holding the WAL",
            p.get("pending_secs").and_then(|v| v.as_u64()).unwrap_or(0),
            p.get("docs").and_then(|v| v.as_u64()).unwrap_or(0),
        ),
    }
}

/// Print the verdict and map it to an exit code.
///
/// The line is printed unconditionally so that a reader (and a CI log) sees a
/// verdict rather than having to re-derive one from the report above it.
fn doctor_exit(problems: usize) -> i32 {
    if problems == 0 {
        println!("  verdict: OK");
        0
    } else {
        println!("  verdict: {problems} problem(s) — this instance will not work as configured");
        1
    }
}

/// Accept loop: spawn a task per KB client connection.
///
/// `max_connections` is enforced via `limiter` (ADR-054) — this socket is
/// local/filesystem-permissions-only trust (SECURITY.md), so there is no
/// per-principal/per-IP identity to sub-limit against, only a total cap,
/// same shape as the collab TCP listener's own `#342` fix.
async fn accept_loop(
    listener: UnixListener,
    state: Arc<Mutex<DaemonState>>,
    mut shutdown: tokio::sync::broadcast::Receiver<()>,
    limiter: conn_limit::ConnLimiter,
    idle_timeout: std::time::Duration,
) {
    loop {
        tokio::select! {
            _ = shutdown.recv() => break,
            result = listener.accept() => {
                match result {
                    Ok((stream, _addr)) => {
                        let Some(guard) = limiter.try_acquire() else {
                            // `current()` is the ACTIVE count, not the cap — the
                            // field was named `max_connections`, so this log line
                            // reported the wrong quantity under the right label.
                            tracing::warn!(
                                active = limiter.current(),
                                max_connections = limiter.max(),
                                "KB socket: connection cap reached, rejecting new connection"
                            );
                            drop(stream);
                            continue;
                        };
                        let client_state = Arc::clone(&state);
                        tokio::spawn(async move {
                            let _guard = guard;
                            if let Err(e) = handle_client(stream, client_state, idle_timeout).await {
                                tracing::debug!(error = %e, "Client disconnected");
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "Accept failed");
                    }
                }
            }
        }
    }
}

/// Handle a single KB client connection using Content-Length framed JSON-RPC.
///
/// `idle_timeout` (0 = disabled) bounds how long the server waits for the
/// *next* request on an already-open connection — `DaemonClient` keeps one
/// persistent connection open for a whole editor session and transparently
/// reconnects on I/O error, so a server-side idle-close here is self-healing
/// from the client's perspective, not a hard failure (verified by
/// `kb_socket_connection_limit_tests.rs`).
async fn handle_client(
    stream: tokio::net::UnixStream,
    state: Arc<Mutex<DaemonState>>,
    idle_timeout: std::time::Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);

    loop {
        let read_fut = mae_mcp::read_message(&mut reader);
        let msg = if idle_timeout.is_zero() {
            read_fut.await?
        } else {
            match tokio::time::timeout(idle_timeout, read_fut).await {
                Ok(result) => result?,
                Err(_) => {
                    tracing::debug!(
                        idle_timeout_secs = idle_timeout.as_secs(),
                        "KB socket: closing idle connection"
                    );
                    return Ok(());
                }
            }
        };
        let msg = match msg {
            Some(msg) => msg,
            None => return Ok(()), // Client disconnected
        };

        let request: Value = serde_json::from_str(&msg)?;
        let id = request.get("id").cloned();
        let method = request["method"].as_str().unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(json!({}));

        // Handle shutdown request
        if method == "daemon/shutdown" {
            let response = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"shutting_down": true}
            });
            let body = serde_json::to_vec(&response)?;
            mae_mcp::write_framed(&mut writer, &body, std::time::Duration::from_secs(5)).await?;
            return Ok(());
        }

        let response = match handler::dispatch(method, params, &state).await {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result,
            }),
            Err(e) => {
                // `DaemonError::Internal` wraps raw internal error text (I/O errors,
                // storage-backend errors, etc.) that may reveal paths or internal
                // state — log it server-side and send clients a generic message.
                // Other variants (InvalidParams, NotReady, MethodNotFound) are
                // already client-safe, actionable messages by construction.
                let client_message = if let handler::DaemonError::Internal(_) = &e {
                    error!(error = %e, method, "internal error handling daemon request");
                    "internal error".to_string()
                } else {
                    e.to_string()
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": e.code(),
                        "message": client_message,
                    },
                })
            }
        };

        let body = serde_json::to_vec(&response)?;
        mae_mcp::write_framed(&mut writer, &body, std::time::Duration::from_secs(5)).await?;
    }
}
