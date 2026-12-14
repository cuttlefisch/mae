//! `mae-daemon binding list|bind|unbind|set-kind|revoked|unrevoke`: the
//! administrator's side of the identity-provider binding table (ADR-098 D3,
//! Amendment 1 C2/C3).
//!
//! `unbind` also revokes the key (Amendment 5): it is refused on every session
//! until `unrevoke` lifts it, which only this CLI can do.
//!
//! `bind` binds without proof of possession, for development, tests and
//! recovery: a local operator can already mint a token for any fingerprint
//! (`token mint`), so this adds no power. It is recorded `bound_by = admin`
//! and `list` shows which bindings were made which way. A new binding is an
//! `agent`; only `set-kind` makes one a `person`, unless `[oauth]
//! person_groups` is set: then the token's groups decide on every request,
//! and `set-kind` is refused (ADR-098 C3 as amended 2026-12-14).
//!
//! Every change is logged, with the OS user running the command, in the same
//! transaction (ADR-117 D7); `binding log` prints the log, checks its chain
//! and checks that replaying it gives the table.
//!
//! Runs against a serving daemon: the table is its own file
//! ([`BINDINGS_FILE`]) that the listener reads on every request, so an
//! `unbind` or `set-kind` takes effect on the next request.
//!
//! @ai-caution: [security] Operator-only, like `token mint` and `kb member`
//! (CLAUDE.md principle #16): this decides which identity-provider subject acts
//! as which member key and who counts as a person. Never an MCP tool, a Scheme
//! primitive or a network method.

use mae_daemon::identity_binding::{
    log, Actor, BindingError, BindingStore, BoundBy, Selector, BINDINGS_FILE,
};
use mae_daemon::oauth_self_issue::PrincipalKind;

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon binding list\n\
     \x20      mae-daemon binding bind --issuer <iss> --subject <sub> --fingerprint <SHA256:…>\n\
     \x20      mae-daemon binding unbind (--fingerprint <SHA256:…> | --issuer <iss> --subject <sub>)\n\
     \x20      mae-daemon binding set-kind (--fingerprint <SHA256:…> | --issuer <iss> --subject <sub>) --kind person|agent\n\
     \x20      mae-daemon binding log\n\
     \x20      mae-daemon binding revoked\n\
     \x20      mae-daemon binding unrevoke --fingerprint <SHA256:…>";

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    issuer: Option<String>,
    subject: Option<String>,
    fingerprint: Option<String>,
    kind: Option<String>,
}

/// Parse `--flag value` / `--flag=value`. Unknown flags and missing values are
/// usage errors, never ignored.
fn parse(rest: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .ok_or(format!("{flag} needs a value"))
        };
        match flag {
            "--issuer" => a.issuer = Some(value()?),
            "--subject" => a.subject = Some(value()?),
            "--fingerprint" => a.fingerprint = Some(value()?),
            "--kind" => a.kind = Some(value()?),
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(a)
}

/// Exactly one way of naming a binding: a fingerprint, or issuer and subject.
fn selector(a: &Args) -> Result<Selector, String> {
    match (&a.fingerprint, &a.issuer, &a.subject) {
        (Some(fp), None, None) => Ok(Selector::Fingerprint(fp.clone())),
        (None, Some(i), Some(s)) => Ok(Selector::Subject {
            issuer: i.clone(),
            subject: s.clone(),
        }),
        _ => Err("name the binding by --fingerprint, or by --issuer and --subject".into()),
    }
}

/// Why `set-kind` is refused once `[oauth] person_groups` is set: the token
/// decides on every request, and the flag only records what it last showed.
const KIND_FOLLOWS_GROUPS: &str = "[oauth] person_groups is set: whether a binding is a person \
     follows the token's groups on every request, so a kind set here would be overwritten on the \
     next one. Change the person's groups at the identity provider instead";

/// `mae-daemon binding <action> …`. Exit code: 0 done, 1 refused, 2 usage.
pub(crate) fn run(config: &DaemonConfig, rest: &[String]) -> i32 {
    let action = rest.first().map(String::as_str).unwrap_or_default();
    let args = match parse(rest.get(1..).unwrap_or_default()) {
        Ok(a) => a,
        Err(e) => return usage(&e),
    };
    let path = config.resolve_collab_data_dir().join(BINDINGS_FILE);
    let store = match BindingStore::open(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {}: {e}", path.display());
            return 1;
        }
    };
    let result = match action {
        "list" if args == Args::default() => list(&store),
        "log" if args == Args::default() => show_log(&store),
        "revoked" if args == Args::default() => revoked(&store),
        "unrevoke" => unrevoke(&store, &args, &actor(action, &args)),
        "bind" => bind(&store, &args, &actor(action, &args)),
        "unbind" if args.kind.is_none() => unbind(&store, &args, &actor(action, &args)),
        "set-kind" if !config.oauth.person_groups.is_empty() => {
            Err(Refusal::Refused(KIND_FOLLOWS_GROUPS.into()))
        }
        "set-kind" => set_kind(&store, &args, &actor(action, &args)),
        _ => return usage("unknown action or argument"),
    };
    match result {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(Refusal::Usage(e)) => usage(&e),
        Err(Refusal::Refused(e)) => {
            eprintln!("error: {e}");
            1
        }
    }
}

enum Refusal {
    Usage(String),
    Refused(String),
}

impl From<BindingError> for Refusal {
    fn from(e: BindingError) -> Self {
        Refusal::Refused(e.to_string())
    }
}

fn usage(e: &str) -> i32 {
    eprintln!("error: {e}\n{USAGE}");
    2
}

fn list(store: &BindingStore) -> Result<String, Refusal> {
    let mut out = String::from("issuer\tsubject\tfingerprint\tkind\tbound_by\tbound_at\n");
    for b in store.list()? {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            b.issuer,
            b.subject,
            b.fingerprint,
            b.kind.as_str(),
            b.bound_by.as_str(),
            b.bound_at
        ));
    }
    Ok(out)
}

/// The log's actor for this command: the OS user running it, and the command
/// as parsed (never raw argv: one spelling per meaning).
fn actor(action: &str, a: &Args) -> Actor {
    let mut command = format!("binding {action}");
    for (flag, v) in [
        ("--issuer", &a.issuer),
        ("--subject", &a.subject),
        ("--fingerprint", &a.fingerprint),
        ("--kind", &a.kind),
    ] {
        if let Some(v) = v {
            command.push_str(&format!(" {flag} {v}"));
        }
    }
    Actor::Cli {
        os_user: mae_daemon::operator_user::name(),
        command,
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// A field as printed: control characters (tab and newline among them) and
/// the bidirectional overrides are escaped, and so is `\\`, so a subject
/// from an identity provider or argv can never forge a row or hide one.
fn printable(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let bidi = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c == '\\' || c.is_control() || bidi {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// `binding log`: every entry, then whether the chain holds and whether
/// replaying it gives the table. Either failing is a refusal (exit 1),
/// printed after the entries so they can be read.
fn show_log(store: &BindingStore) -> Result<String, Refusal> {
    let entries = store.log()?;
    let mut out = String::from(
        "seq\tat\taction\tissuer\tsubject\tfingerprint\tkind_before\tkind_after\tbound_by\tactor_kind\tactor\tcommand\n",
    );
    let o = |v: &Option<String>| v.as_deref().map_or_else(|| "-".into(), printable);
    for e in &entries {
        let row = [
            e.seq.to_string(),
            e.at.to_string(),
            printable(&e.action),
            printable(&e.issuer),
            printable(&e.subject),
            printable(&e.fingerprint),
            o(&e.kind_before),
            o(&e.kind_after),
            o(&e.bound_by),
            printable(&e.actor_kind),
            printable(&e.actor),
            printable(&e.command),
        ];
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    let refused = |msg: String| {
        print!("{out}");
        Err(Refusal::Refused(msg))
    };
    let n = match log::verify(&entries) {
        Ok(n) => n,
        Err(b) => {
            return refused(format!(
                "the binding log's chain breaks at entry {}: {}",
                b.seq, b.reason
            ))
        }
    };
    let revoked: Vec<String> = store
        .revoked()?
        .into_iter()
        .map(|r| r.fingerprint)
        .collect();
    if let Err(fp) = log::check_revoked(&entries, &revoked) {
        return refused(format!(
            "the revoked keys do not match the binding log at {}",
            printable(&fp)
        ));
    }
    if let Err(m) = log::check_table(&entries, &store.list()?) {
        return refused(format!(
            "the binding table does not match its log at {} {}: {}",
            printable(&m.issuer),
            printable(&m.subject),
            m.reason
        ));
    }
    let head = entries
        .last()
        .map_or(log::ZERO_HASH, |e| e.entry_hash.as_str());
    out.push_str(&format!(
        "chain ok: {n} entries, head {head}; the table and the revoked keys match it\n"
    ));
    Ok(out)
}

fn bind(store: &BindingStore, a: &Args, actor: &Actor) -> Result<String, Refusal> {
    let (Some(iss), Some(sub), Some(fp), None) = (&a.issuer, &a.subject, &a.fingerprint, &a.kind)
    else {
        return Err(Refusal::Usage(
            "bind needs --issuer, --subject and --fingerprint".into(),
        ));
    };
    store.bind(iss, sub, fp, BoundBy::Admin, actor, now())?;
    Ok(format!("bound {iss} {sub} -> {fp} (agent, admin)\n"))
}

fn unbind(store: &BindingStore, a: &Args, actor: &Actor) -> Result<String, Refusal> {
    let sel = selector(a).map_err(Refusal::Usage)?;
    let b = store.unbind(&sel, actor, now())?;
    Ok(format!(
        "unbound {} {} -> {}; the key is revoked until `binding unrevoke`\n",
        printable(&b.issuer),
        printable(&b.subject),
        b.fingerprint
    ))
}

fn revoked(store: &BindingStore) -> Result<String, Refusal> {
    let mut out = String::from("fingerprint\tissuer\tsubject\trevoked_at\n");
    for r in store.revoked()? {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            r.fingerprint,
            printable(&r.issuer),
            printable(&r.subject),
            r.revoked_at
        ));
    }
    Ok(out)
}

fn unrevoke(store: &BindingStore, a: &Args, actor: &Actor) -> Result<String, Refusal> {
    let (Some(fp), None, None, None) = (&a.fingerprint, &a.issuer, &a.subject, &a.kind) else {
        return Err(Refusal::Usage("unrevoke needs --fingerprint only".into()));
    };
    let r = store.unrevoke(fp, actor, now())?;
    Ok(format!(
        "unrevoked {}; it may be bound again\n",
        r.fingerprint
    ))
}

fn set_kind(store: &BindingStore, a: &Args, actor: &Actor) -> Result<String, Refusal> {
    let kind = a
        .kind
        .as_deref()
        .and_then(PrincipalKind::parse)
        .ok_or_else(|| Refusal::Usage("--kind must be person or agent".into()))?;
    let sel = selector(a).map_err(Refusal::Usage)?;
    let b = store.set_kind(&sel, kind, actor, now())?;
    Ok(format!(
        "{} {} -> {} is now {}\n",
        b.issuer,
        b.subject,
        b.fingerprint,
        kind.as_str()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_binding_is_named_exactly_one_way() {
        let both = parse(&s(&[
            "--fingerprint",
            "f",
            "--issuer",
            "i",
            "--subject",
            "x",
        ]))
        .unwrap();
        assert!(selector(&both).is_err(), "two selectors must be refused");
        let half = parse(&s(&["--issuer", "i"])).unwrap();
        assert!(
            selector(&half).is_err(),
            "issuer without subject names nothing"
        );
        let fp = parse(&s(&["--fingerprint=f"])).unwrap();
        assert_eq!(selector(&fp), Ok(Selector::Fingerprint("f".into())));
    }

    /// A subject from an identity provider or argv cannot add a row, split
    /// one, or hide text: tab, newline, escape and the bidi overrides are
    /// escaped, and so is `\\`, so an escape cannot be faked either.
    #[test]
    fn a_logged_field_cannot_forge_a_row_of_the_log() {
        let forged = "x\n9\t1\tset_kind\u{1b}[2K\u{202e}\\n";
        let shown = printable(forged);
        assert!(
            !shown.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{shown:?}"
        );
        assert_eq!(shown, "x\\n9\\t1\\tset_kind\\u{1b}[2K\\u{202e}\\\\n");
        assert_eq!(printable("ana@example.com"), "ana@example.com");
    }

    /// With `[oauth] person_groups` set, `set-kind` is refused and changes
    /// nothing: the token's groups decide on every request, so a flag set by
    /// hand would be overwritten and only mislead. Without it, the same
    /// command works. Kills: the refusal dropped, or checked after the write.
    #[test]
    fn set_kind_is_refused_while_groups_decide() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = DaemonConfig::default();
        config.collab.storage.data_dir = Some(dir.path().join("collab"));
        let fp = mae_mcp::identity::Identity::generate("ana").fingerprint();
        let bind = s(&[
            "bind",
            "--issuer",
            "https://idp",
            "--subject",
            "ana",
            "--fingerprint",
            &fp,
        ]);
        assert_eq!(run(&config, &bind), 0);
        let set = s(&["set-kind", "--fingerprint", &fp, "--kind", "person"]);
        config.oauth.person_groups = s(&["mae-people"]);
        assert_eq!(run(&config, &set), 1);
        let path = config.collab_data_dir().join(BINDINGS_FILE);
        let kind = || BindingStore::open(&path).unwrap().list().unwrap()[0].kind;
        assert_eq!(kind(), PrincipalKind::Agent);
        config.oauth.person_groups.clear();
        assert_eq!(run(&config, &set), 0);
        assert_eq!(kind(), PrincipalKind::Person);
    }

    #[test]
    fn unknown_flags_and_missing_values_are_usage_errors() {
        assert!(parse(&s(&["--fingerprnt", "f"])).is_err());
        assert!(parse(&s(&["--kind"])).is_err());
    }
}
