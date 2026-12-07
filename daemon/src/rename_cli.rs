//! `mae-daemon kb rename --kb-id <id> --title <title>`: the operator renames a
//! KB this daemon owns (a seeded KB), signed as the daemon (#1118). The KB's id
//! does not change.
//!
//! @ai-caution: [security] Operator-only, like `kb member` and `kb seed`: it
//! acts as the KB's owner. Never an MCP tool or an agent-reachable RPC
//! (CLAUDE.md principle #16).

use std::sync::Arc;

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon kb rename --kb-id <id> --title <title>\n\
     The title is what lists show for the KB; its id does not change. Up to 200 bytes, no\n\
     control characters. With the daemon running, the change goes through its operator socket\n\
     and reaches connected sessions at once; with it stopped, it is written to the store\n\
     directly. Either way the KB must be owned by this daemon (e.g. a seeded KB).";

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    kb_id: String,
    title: Option<String>,
}

/// Parse `--flag value` / `--flag=value`. Unknown flags and missing values are
/// usage errors, never ignored.
fn parse(rest: &[String]) -> Result<Args, String> {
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
        match flag {
            "--kb-id" => a.kb_id = value()?,
            "--title" => a.title = Some(value()?),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if a.kb_id.is_empty() {
        return Err("--kb-id is required".into());
    }
    if a.title.is_none() {
        return Err("--title is required".into());
    }
    Ok(a)
}

/// Exit code: 0 OK, 1 refused or failed, 2 usage.
pub(crate) async fn run(config: &DaemonConfig, rest: &[String]) -> i32 {
    let args = match parse(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return 2;
        }
    };
    match execute(config, &args).await {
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

async fn execute(config: &DaemonConfig, a: &Args) -> Result<String, String> {
    let title = a.title.as_deref().unwrap_or_default();
    mae_sync::kb::check_kb_name(title).map_err(|e| e.to_string())?;
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let params = serde_json::json!({"kb_id": a.kb_id, "title": title});
    if let Some(r) = mae_daemon::operator_socket::request(&path, "kb.rename", params).await? {
        return Ok(r.to_string());
    }
    let store = crate::seed_apply_cli::open_exclusive(config)?;
    let identity = Arc::new(crate::token_cli::load_identity(config)?);
    store.doc_store.set_signer(Arc::clone(&identity));
    let r =
        mae_daemon::collab_handler::operator_rename(&store.doc_store, &identity, &a.kb_id, title)
            .await?;
    Ok(r.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn arguments_are_parsed_strictly() {
        let a = parse(&v(&["--kb-id", "k", "--title=Mapa de red"])).unwrap();
        assert_eq!(
            (a.kb_id.as_str(), a.title.as_deref()),
            ("k", Some("Mapa de red"))
        );
        assert!(parse(&v(&["--title", "t"])).is_err(), "--kb-id required");
        assert!(parse(&v(&["--kb-id", "k"])).is_err(), "--title required");
        assert!(
            parse(&v(&["--kb-id", "k", "--title"])).is_err(),
            "missing value"
        );
        assert!(
            parse(&v(&["--kb-id", "k", "--title", "t", "--owner", "x"])).is_err(),
            "unknown flag"
        );
    }
}
