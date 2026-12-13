//! `mae-daemon kb set-writers --kb-id <id> (--none | --members)`: the
//! operator makes a KB this daemon owns read-only, or writable by its members
//! again (G1.2). Read-only: every content write is refused with kind
//! `kb_read_only`, while `kb seed --update` keeps the KB current.
//!
//! @ai-caution: [security] Operator-only, like `kb member` and `kb rename`.
//! Never an MCP tool or an agent-reachable RPC (CLAUDE.md principle #16).

use std::sync::Arc;

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon kb set-writers --kb-id <id> (--none | --members)\n\
     --none makes the KB read-only: every content write is refused (kind kb_read_only), signed\n\
     or not, by any member on any transport; only `kb seed --update` changes it. --members lets\n\
     its members write again. With the daemon running, the change goes through its operator\n\
     socket and holds for every write from the moment it answers; with it stopped, it is\n\
     written to the store. Either way the KB must be owned by this daemon (e.g. a seeded KB).";

#[derive(Debug, PartialEq, Eq)]
struct Args {
    kb_id: String,
    read_only: bool,
}

/// Parse strictly: exactly one of `--none`/`--members`, unknown flags refused.
fn parse(rest: &[String]) -> Result<Args, String> {
    let (mut kb_id, mut writers) = (None, None);
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.split_once('=') {
            Some(("--kb-id", v)) => kb_id = Some(v.to_string()),
            None if arg == "--kb-id" => {
                kb_id = Some(it.next().cloned().ok_or("--kb-id needs a value")?)
            }
            None if arg == "--none" || arg == "--members" => {
                if writers.replace(arg == "--none").is_some() {
                    return Err("give one of --none and --members, once".into());
                }
            }
            _ => return Err(format!("unknown argument '{arg}'")),
        }
    }
    let kb_id = kb_id
        .filter(|k| !k.is_empty())
        .ok_or("--kb-id is required")?;
    let read_only = writers.ok_or("one of --none and --members is required")?;
    Ok(Args { kb_id, read_only })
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
    let os_user = mae_daemon::operator_user::name();
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let writers = if a.read_only { "none" } else { "members" };
    let params = serde_json::json!({"kb_id": a.kb_id, "writers": writers, "os_user": os_user});
    if let Some(r) = mae_daemon::operator_socket::request(&path, "kb.set_writers", params).await? {
        return Ok(r.to_string());
    }
    let store = crate::seed_apply_cli::open_exclusive(config)?;
    let identity = Arc::new(crate::token_cli::load_identity(config)?);
    let r = mae_daemon::collab_handler::operator_set_writers(
        &store.doc_store,
        &identity,
        &a.kb_id,
        a.read_only,
        &os_user,
    )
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
        let a = parse(&v(&["--kb-id", "k", "--none"])).unwrap();
        assert_eq!(
            a,
            Args {
                kb_id: "k".into(),
                read_only: true
            }
        );
        let a = parse(&v(&["--members", "--kb-id=k"])).unwrap();
        assert_eq!(
            a,
            Args {
                kb_id: "k".into(),
                read_only: false
            }
        );
        for bad in [
            &["--none"][..],
            &["--kb-id", "k"],
            &["--kb-id", "k", "--none", "--members"],
            &["--kb-id", "k", "--none", "--none"],
            &["--kb-id", "k", "--none", "--all"],
            &["--kb-id"],
            &["--kb-id", "", "--none"],
        ] {
            assert!(parse(&v(bad)).is_err(), "{bad:?}");
        }
    }
}
