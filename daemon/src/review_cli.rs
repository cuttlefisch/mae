//! `mae-daemon kb review export|verify|set-policy` (ADR-113 E10): the
//! operator's side of the review event chain, and of the review policy of a KB
//! this daemon owns.
//!
//! `export` writes a KB's chain as JSON Lines (header, events, a head signed
//! now), to `--out` or stdout: through the running daemon's operator socket
//! or, with it stopped, from the store. `verify` checks such a file with no
//! daemon configuration or database at all, under a key the operator brings
//! (`--key`), never the one the file claims, and with `--against`, that it
//! extends a head kept from an earlier export: the only check that shows the
//! chain's last events removed by whoever holds the daemon's key.
//!
//! `set-policy` sets a daemon-owned KB's review policy (a seeded KB has no
//! person as its owner, so without it nobody could ever enable review on one).
//! It takes the object `kb/review.set_policy` takes, validated the same way,
//! through the running daemon's operator socket or, with it stopped, on the
//! store; the change is recorded on the review log as the operator.
//!
//! @ai-caution: [security] Operator-only (the operator socket or the store),
//! never an MCP tool or an agent-reachable RPC (principle #16). `kb/review.events`
//! is the owner's paged read of the same lines.

use std::path::PathBuf;
use std::sync::Arc;

use mae_daemon::review::chain;

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon kb review export --kb-id <id> [--out <file>]\n\
     \x20      mae-daemon kb review verify --in <file> --key <base64> [--against <head-file>]\n\
     \x20      mae-daemon kb review set-policy --kb-id <id> (--json <object> | --file <path>)\n\
     set-policy: the object kb/review.set_policy takes (review_enabled, in_force_on_approval,\n\
     reviewers, approvers, draft_readers, group_labels, forbid_self_approval, …), for a KB this daemon owns; running or\n\
     stopped daemon.\n\
     export: running or stopped daemon, to stdout without --out; verify needs neither the\n\
     daemon nor its configuration.\n\
     A head file is one exported `head` line, kept where the daemon's key and database do not reach.";

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    kb_id: Option<String>,
    out: Option<PathBuf>,
    input: Option<PathBuf>,
    key: Option<String>,
    against: Option<PathBuf>,
    json: Option<String>,
    file: Option<PathBuf>,
}

/// Parse `--flag value` / `--flag=value` for `action`. Unknown flags and
/// missing values are usage errors, never ignored.
fn parse(action: &str, rest: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or(format!("{flag} needs a value"))
        };
        match (action, flag) {
            ("export", "--kb-id") => a.kb_id = Some(value()?),
            ("export", "--out") => a.out = Some(value()?.into()),
            ("verify", "--in") => a.input = Some(value()?.into()),
            ("verify", "--key") => a.key = Some(value()?),
            ("verify", "--against") => a.against = Some(value()?.into()),
            ("set-policy", "--kb-id") => a.kb_id = Some(value()?),
            ("set-policy", "--json") => a.json = Some(value()?),
            ("set-policy", "--file") => a.file = Some(value()?.into()),
            (_, other) => return Err(format!("unknown argument '{other}'")),
        }
    }
    let missing = match action {
        "export" if a.kb_id.is_none() => Some("--kb-id"),
        "verify" if a.input.is_none() => Some("--in"),
        "verify" if a.key.is_none() => Some("--key"),
        "set-policy" if a.kb_id.is_none() => Some("--kb-id"),
        "set-policy" if a.json.is_some() == a.file.is_some() => {
            return Err("set-policy takes exactly one of --json or --file".into())
        }
        "export" | "verify" | "set-policy" => None,
        _ => return Err(format!("unknown action '{action}'")),
    };
    match missing {
        Some(m) => Err(format!("{m} is required")),
        None => Ok(a),
    }
}

/// Whether `rest` (after `kb`) is `review verify …`, which runs before any
/// configuration is resolved: a verifier must not need the daemon's files.
pub(crate) fn is_offline_verify(subcommand: Option<&str>, rest: &[String]) -> bool {
    subcommand == Some("kb")
        && rest.first().map(String::as_str) == Some("review")
        && rest.get(1).map(String::as_str) == Some("verify")
}

/// `rest` is what follows `kb review`. Exit code: 0 OK, 1 refused or not
/// verified, 2 usage.
pub(crate) async fn run(config: Option<&DaemonConfig>, rest: &[String]) -> i32 {
    let action = rest.first().map(String::as_str).unwrap_or_default();
    let args = match parse(action, rest.get(1..).unwrap_or_default()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return 2;
        }
    };
    let result = match (action, config) {
        ("verify", _) => verify(&args),
        ("export", Some(config)) => export(config, &args).await,
        ("set-policy", Some(config)) => set_policy(config, &args).await,
        _ => Err(format!("{action} needs the daemon's configuration")),
    };
    match result {
        Ok(out) => {
            println!("{out}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// The policy object `--json` or `--file` holds, for KB `kb_id`: a JSON object,
/// whose own `kb_id`, if it names one, must be the same KB.
fn policy_object(
    a: &Args,
    kb_id: &str,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let text = match (&a.json, &a.file) {
        (Some(j), _) => j.clone(),
        (None, Some(f)) => {
            std::fs::read_to_string(f).map_err(|e| format!("cannot read {}: {e}", f.display()))?
        }
        (None, None) => return Err("set-policy takes --json or --file".into()),
    };
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("the policy is not JSON: {e}"))?;
    let serde_json::Value::Object(mut obj) = value else {
        return Err("the policy must be a JSON object".into());
    };
    match obj.remove("kb_id") {
        Some(serde_json::Value::String(k)) if k != kb_id => {
            Err(format!("the policy names KB '{k}', not --kb-id '{kb_id}'"))
        }
        Some(serde_json::Value::String(_)) | None => Ok(obj),
        Some(_) => Err("the policy's kb_id must be a string".into()),
    }
}

/// `set-policy`: through the running daemon's operator socket, else on the
/// stopped store as the daemon's identity (the owner of a KB it owns).
async fn set_policy(config: &DaemonConfig, a: &Args) -> Result<String, String> {
    let kb_id = a.kb_id.as_deref().unwrap_or_default();
    let policy = policy_object(a, kb_id)?;
    let os_user = mae_daemon::operator_user::name();
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let live = serde_json::json!({"kb_id": kb_id, "policy": policy, "os_user": os_user});
    if let Some(result) =
        mae_daemon::operator_socket::request(&path, "review.set_policy", live).await?
    {
        return Ok(serde_json::to_string_pretty(&result).expect("plain data"));
    }
    let store = crate::seed_apply_cli::open_exclusive(config)?;
    let ds = &store.doc_store;
    ds.set_signer(Arc::new(crate::token_cli::load_identity(config)?));
    // What the validation reads besides the KB, loaded as the serving daemon
    // loads it, so the stopped store judges a policy exactly as the running
    // one would: the second factors `[oauth]` accepts (E8's precondition) and
    // the binding table (who is a person, ADR-117 D8). Unreadable bindings
    // refuse here rather than judge every named member not a person.
    ds.set_step_up_rule(config.oauth.step_up_rule());
    let bindings = config
        .resolve_collab_data_dir()
        .join(mae_daemon::identity_binding::BINDINGS_FILE);
    let table = mae_daemon::identity_binding::BindingStore::open(&bindings)
        .map_err(|e| format!("open {}: {e}", bindings.display()))?;
    ds.set_bindings(Arc::new(table));
    let mut params = policy;
    params.insert("kb_id".into(), serde_json::json!(kb_id));
    let result = mae_daemon::review::operator_set_policy(
        &store.doc_store,
        kb_id,
        &serde_json::Value::Object(params),
        &os_user,
    )
    .await
    .map_err(|e| e.message)?;
    Ok(serde_json::to_string_pretty(&result).expect("plain data"))
}

async fn export(config: &DaemonConfig, a: &Args) -> Result<String, String> {
    let kb_id = a.kb_id.as_deref().unwrap_or_default();
    let socket = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let text = match mae_daemon::operator_socket::request_export(&socket, kb_id).await? {
        Some(text) => text,
        None => {
            let store = crate::seed_apply_cli::open_exclusive(config)?;
            store
                .doc_store
                .set_signer(Arc::new(crate::token_cli::load_identity(config)?));
            mae_daemon::review::export_text(&store.doc_store, kb_id)
                .await
                .map_err(|e| e.message)?
        }
    };
    let Some(path) = &a.out else {
        // `run` ends what it prints with the newline taken off here.
        return Ok(text.strip_suffix('\n').unwrap_or(&text).to_string());
    };
    // Never overwrite: an export kept earlier is what a later one is checked against.
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    std::io::Write::write_all(&mut f, text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let head = text.lines().last().expect("an export ends with its head");
    Ok(format!(
        "wrote {} ({} events); its head line, to keep elsewhere:\n{head}",
        path.display(),
        text.lines().count() - 2,
    ))
}

fn verify(a: &Args) -> Result<String, String> {
    let path = a.input.as_ref().unwrap();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let key = chain::parse_key(a.key.as_deref().unwrap_or_default())
        .ok_or("--key is not a base64 Ed25519 public key")?;
    let against = match &a.against {
        None => None,
        Some(p) => {
            let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let v: serde_json::Value =
                serde_json::from_str(t.trim()).map_err(|e| format!("{}: {e}", p.display()))?;
            Some(v)
        }
    };
    let v = chain::verify_export(&text, &key, against.as_ref())
        .map_err(|e| format!("NOT VERIFIED: {e}"))?;
    let mut out = format!(
        "KB {}: {} events, head {}",
        v.kb_id, v.events, v.head_entry_hash
    );
    if let Some(seq) = v.against_seq {
        out.push_str(&format!("\nextends the kept head at event {seq}"));
    }
    out.push_str("\nverified");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_belong_to_their_action_and_required_ones_are_required() {
        assert!(parse("export", &v(&["--kb-id", "k", "--out", "f"])).is_ok());
        assert!(parse("export", &v(&["--kb-id", "k"])).is_ok());
        assert!(parse("export", &v(&["--out", "f"])).is_err());
        assert!(parse("verify", &v(&["--in", "f", "--key=AA"])).is_ok());
        assert!(parse("verify", &v(&["--in", "f"])).is_err());
        assert!(parse("verify", &v(&["--in", "f", "--key", "k", "--kb-id", "k"])).is_err());
        assert!(parse("export", &v(&["--kb-id", "k", "--out", "f", "--key", "k"])).is_err());
        assert!(parse("delete", &v(&[])).is_err());
    }

    #[test]
    fn set_policy_takes_a_kb_and_exactly_one_policy_source() {
        assert!(parse("set-policy", &v(&["--kb-id", "k", "--json", "{}"])).is_ok());
        assert!(parse("set-policy", &v(&["--kb-id=k", "--file=p.json"])).is_ok());
        assert!(parse("set-policy", &v(&["--json", "{}"])).is_err());
        assert!(parse("set-policy", &v(&["--kb-id", "k"])).is_err());
        let both = v(&["--kb-id", "k", "--json", "{}", "--file", "p"]);
        assert!(parse("set-policy", &both).is_err());
        // another action's flags are not set-policy's
        assert!(parse(
            "set-policy",
            &v(&["--kb-id", "k", "--json", "{}", "--out", "f"])
        )
        .is_err());
        assert!(parse(
            "export",
            &v(&["--kb-id", "k", "--out", "f", "--json", "{}"])
        )
        .is_err());
    }

    fn policy(json: &str, kb: &str) -> Result<serde_json::Value, String> {
        let a = Args {
            json: Some(json.into()),
            ..Args::default()
        };
        policy_object(&a, kb).map(serde_json::Value::Object)
    }

    #[test]
    fn the_policy_is_an_object_for_the_named_kb_only() {
        let ok = policy(r#"{"review_enabled": true, "kb_id": "k"}"#, "k").unwrap();
        assert_eq!(ok, serde_json::json!({"review_enabled": true}));
        assert!(policy(r#"{"review_enabled": true}"#, "k").is_ok());
        let other = policy(r#"{"kb_id": "other", "review_enabled": true}"#, "k").unwrap_err();
        assert!(other.contains("'other'"), "{other}");
        assert!(policy(r#"{"kb_id": 7}"#, "k").is_err());
        assert!(policy("[true]", "k").is_err());
        assert!(policy("review_enabled=true", "k").is_err());
    }
}
