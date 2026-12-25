//! `mae-daemon kb seed`: plan, then apply, the seed of a native KB from a
//! tagged commit; and `mae-daemon kb export`, which writes a seeded KB back.
//!
//! `--dry-run` reads git, writes nothing, and prints what a seed would create
//! and every reason it must not, with the plan's hash (see `mae_daemon::seed`).
//! Without it the command applies: it recomputes the plan from git and writes
//! only if the plan has no refusal and its hash is the `--plan-hash` the
//! operator reviewed. Apply and export open the store offline, under its lock
//! (`seed_apply_cli`).
//!
//! `--update` moves a KB an earlier seed made to a new revision
//! (`mae_daemon::seed::update`). Its dry run compares the plan with the KB as
//! applied, so it too opens the store (and refuses while a daemon serves it);
//! its apply needs the reviewed `--plan-hash`, and `--discard-edits
//! <edits_hash>` when the dry run listed nodes edited outside the seed: the
//! hash binds the discard to exactly the edits the dry run showed.
//!
//! @ai-caution: [security] An operator command, like `token mint`: seeding names
//! a KB's owner. It must not become an MCP tool or an agent-reachable RPC
//! (CLAUDE.md principle #16).

use std::path::PathBuf;

use mae_daemon::seed::{self, PlanOptions};

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon kb seed --dry-run --git <repo> --rev <tag-or-commit>\n\
     \x20      mae-daemon kb seed --git <repo> --rev <tag-or-commit> --kb-id <id> --plan-hash <hash> [--author <SHA256:…>]\n\
     \x20      mae-daemon kb seed --update --dry-run --git <repo> --rev <tag-or-commit> --kb-id <id>\n\
     \x20      mae-daemon kb seed --update --git <repo> --rev <tag-or-commit> --kb-id <id> --plan-hash <hash> [--discard-edits <edits_hash>] [--author <SHA256:…>]\n\
     \x20      mae-daemon kb export --kb-id <id> --out <dir> [--force]\n\
     \x20      mae-daemon kb import [--dry-run] --kb-id <id> --dir <import-dir> [--import-hash <hash>] [--json]\n\
     \x20      mae-daemon kb member add|remove|list --kb-id <id> [--member <SHA256:…>] [--role viewer|editor]\n\
     \x20      mae-daemon kb rename --kb-id <id> --title <title>\n\
     \x20      mae-daemon kb withdraw|restore --kb-id <id> --reason <text>\n\
     \x20      mae-daemon kb anchor --kb-id <id> [--public-key <base64>]\n\
     \x20      mae-daemon kb history head|verify --kb-id <id> [--out <file>] [--against <head-file>]\n\
     \x20      mae-daemon kb review export --kb-id <id> [--out <file>]\n\
     \x20      mae-daemon kb review verify --in <file> --key <base64> [--against <head-file>]\n\
     \x20      mae-daemon kb review set-policy --kb-id <id> (--json <object> | --file <path>)\n\
     \x20   [--include <glob>]... [--exclude <path>]... [--require-canonical]\n\
     \x20   [--max-body-bytes <n>] [--code-property <KEY>]\n\
     \x20   [--allow-received-times] [--json]\n\
     \x20   [--name <name>] [--owner <principal>] [--owner-label <label>] [--kb-id <id>]\n\
     \x20   [--title <title>] [--attachments-manifest <registry.json>]\n\
     \x20 --include: repo-relative glob, repeatable; `**` crosses directories, `*` does not\n\
     \x20            (default: **/*.org)\n\
     \x20 --exclude: an exact selected path to leave out, repeatable; always reported\n\
     \x20 --discard-edits: the edits_hash an --update dry run printed; the update overwrites\n\
     \x20            exactly those edits outside the seed, and refuses if they changed\n\
     \x20 --title: the KB's title, set when the seed creates it (--kb-id stays its identity);\n\
     \x20            up to 200 characters, no control characters. Not with --update\n\
     \x20 --author: the member who wrote the seeded content, attested by the operator; recorded\n\
     \x20            per write and in the review log, so a publication review knows its authors\n\
     \x20 --attachments-manifest: the publication's registry of downloads; each linked file it\n\
     \x20            names must have its sha256 and not be an image. Its own sha256 is in plan_hash";

/// `mae-daemon kb <action> …`. Exit code: 0 OK, 1 refused or failed, 2 usage.
pub(crate) async fn run_kb(config: &DaemonConfig, rest: &[String]) -> i32 {
    match rest.first().map(String::as_str) {
        Some("seed") => match run_seed(&rest[1..], attachment_limits(config)) {
            Step::Exit(code) => code,
            Step::Store(args) => crate::seed_apply_cli::run_apply(config, &args, &rest[1..]).await,
        },
        Some("export") => crate::seed_apply_cli::run_export(config, &rest[1..]).await,
        Some("import") => crate::import_cli::run(config, &rest[1..]).await,
        Some("member") => crate::member_cli::run(config, &rest[1..]).await,
        Some("rename") => crate::rename_cli::run(config, &rest[1..]).await,
        Some("set-writers") => crate::writers_cli::run(config, &rest[1..]).await,
        Some("withdraw") => crate::withdraw_cli::run(config, true, &rest[1..]).await,
        Some("restore") => crate::withdraw_cli::run(config, false, &rest[1..]).await,
        Some("anchor") => crate::anchor_cli::run(config, &rest[1..]).await,
        Some("history") => crate::history_cli::run(config, &rest[1..]).await,
        Some("review") => crate::review_cli::run(Some(config), &rest[1..]).await,
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// What `kb seed` does after parsing: exit (a dry run, or a usage error), or
/// go on to what needs the store (an apply, or anything with `--update`).
#[derive(Debug)]
pub(crate) enum Step {
    Exit(i32),
    Store(Box<SeedArgs>),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SeedArgs {
    pub(crate) dry_run: bool,
    /// Update a KB an earlier seed made, rather than create one.
    pub(crate) update: bool,
    /// With `--update`: the dry run's `edits_hash`, to overwrite exactly the
    /// edits outside the seed it named.
    pub(crate) discard_edits: Option<String>,
    git: Option<PathBuf>,
    rev: Option<String>,
    include: Vec<String>,
    exclude: Vec<String>,
    max_body_bytes: Option<usize>,
    require_canonical: bool,
    allow_received_times: bool,
    pub(crate) json: bool,
    name: Option<String>,
    owner: Option<String>,
    owner_label: Option<String>,
    pub(crate) kb_id: Option<String>,
    /// The KB's title, set when the seed creates the KB (#1118); its identity
    /// stays `kb_id`. Validated by `seed_title`.
    pub(crate) title: Option<String>,
    code_property: Option<String>,
    /// The `plan_hash` reviewed in the dry run; required to apply.
    pub(crate) plan_hash: Option<String>,
    /// The member the operator attests wrote the seeded content (ADR-113 A3):
    /// a key fingerprint.
    pub(crate) author: Option<String>,
    /// The publication's registry of downloads, each linked file it names
    /// checked against it (G1.5, `mae_daemon::seed::AttachmentsManifest`).
    attachments_manifest: Option<PathBuf>,
}

fn run_seed(args: &[String], limits: seed::AttachmentLimits) -> Step {
    // Parsing reads nothing. `--dry-run` is a flag of the parse, not a word
    // searched for in the raw arguments: `--name --dry-run` names a KB
    // "--dry-run" (refused as a value) rather than passing the guard.
    let parsed = match parse_seed_args(args).and_then(validate_mode) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return Step::Exit(2);
        }
    };
    if !parsed.dry_run || parsed.update {
        return Step::Store(Box::new(parsed));
    }
    Step::Exit(dry_run(&parsed, limits))
}

/// The plan options the arguments name (the same for a dry run and an apply,
/// so the apply recomputes exactly the plan that was reviewed).
pub(crate) fn plan_options(parsed: &SeedArgs, limits: seed::AttachmentLimits) -> PlanOptions {
    PlanOptions {
        repo: parsed.git.clone().unwrap_or_default(),
        rev: parsed.rev.clone().unwrap_or_default(),
        include: parsed.include.clone(),
        exclude: parsed.exclude.clone(),
        max_body_bytes: parsed
            .max_body_bytes
            .unwrap_or(seed::DEFAULT_MAX_BODY_BYTES),
        require_canonical: parsed.require_canonical,
        code_property: parsed.code_property.clone(),
        allow_received_times: parsed.allow_received_times,
        attachment_limits: limits,
        attachments_manifest: parsed.attachments_manifest.clone(),
    }
}

/// The attachment bounds `[oauth]` sets (ADR-115 D7): a seed reads and
/// processes files under the same limits as an upload, in its dry run too.
pub(crate) fn attachment_limits(config: &DaemonConfig) -> seed::AttachmentLimits {
    seed::AttachmentLimits {
        max_bytes: config.oauth.max_attachment_bytes,
        max_pixels: config.oauth.max_attachment_pixels,
    }
}

/// The default plan options for `repo` at `rev`, as a bare `kb seed` would use.
#[cfg(test)]
pub(crate) fn plan_options_for_test(repo: &std::path::Path, rev: &str) -> PlanOptions {
    plan_options(
        &SeedArgs {
            git: Some(repo.to_path_buf()),
            rev: Some(rev.to_string()),
            ..SeedArgs::default()
        },
        seed::AttachmentLimits::default(),
    )
}

fn dry_run(parsed: &SeedArgs, limits: seed::AttachmentLimits) -> i32 {
    let opts = plan_options(parsed, limits);
    match seed::plan(&opts) {
        Ok(plan) => {
            if parsed.json {
                let report = seed::render_json(&plan, &opts.exclude);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
            } else {
                print!("{}", seed::render_text(&plan));
            }
            if plan.ok() {
                0
            } else {
                1
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// `--flag value`, `--flag=value`, and the three switches. Unknown flags are
/// errors: a typo must not plan something other than what was asked.
/// The arguments of `kb seed`, parsed and checked as the command checks them.
pub(crate) fn parse(args: &[String]) -> Result<SeedArgs, String> {
    parse_seed_args(args).and_then(validate_mode)
}

fn parse_seed_args(args: &[String]) -> Result<SeedArgs, String> {
    let mut a = SeedArgs::default();
    let mut i = 0;
    while i < args.len() {
        let (flag, inline) = match args[i].split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (args[i].as_str(), None),
        };
        i += 1;
        if let Some(switch) = switch(&mut a, flag) {
            if inline.is_some() {
                return Err(format!("{flag} takes no value"));
            }
            *switch = true;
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
        set_value(&mut a, flag, value)?;
    }
    validate(a)
}

/// The boolean flags.
fn switch<'a>(a: &'a mut SeedArgs, flag: &str) -> Option<&'a mut bool> {
    match flag {
        "--dry-run" => Some(&mut a.dry_run),
        "--require-canonical" => Some(&mut a.require_canonical),
        "--allow-received-times" => Some(&mut a.allow_received_times),
        "--json" => Some(&mut a.json),
        "--update" => Some(&mut a.update),
        _ => None,
    }
}

fn set_value(a: &mut SeedArgs, flag: &str, value: String) -> Result<(), String> {
    match flag {
        "--git" => a.git = Some(PathBuf::from(value)),
        "--attachments-manifest" => a.attachments_manifest = Some(PathBuf::from(value)),
        "--rev" => a.rev = Some(value),
        "--include" => a.include.push(value),
        "--exclude" => a.exclude.push(value),
        "--max-body-bytes" => {
            let n: usize = value
                .parse()
                .map_err(|_| format!("--max-body-bytes {value:?} is not a number"))?;
            a.max_body_bytes = Some(n);
        }
        "--name" => a.name = Some(value),
        "--owner" => a.owner = Some(value),
        "--owner-label" => a.owner_label = Some(value),
        "--kb-id" => a.kb_id = Some(value),
        "--title" => a.title = Some(seed_title(&value)?),
        "--code-property" => a.code_property = Some(value),
        "--plan-hash" => a.plan_hash = Some(value),
        "--author" if !mae_daemon::identity_binding::is_fingerprint(&value) => {
            return Err(format!(
                "--author {value:?} is not a key fingerprint (SHA256:…)"
            ))
        }
        "--author" => a.author = Some(value),
        "--discard-edits" if value.is_empty() => {
            return Err("--discard-edits needs the dry run's edits_hash".into())
        }
        "--discard-edits" => a.discard_edits = Some(value),
        other => return Err(format!("unknown argument '{other}'")),
    }
    Ok(())
}

/// The longest KB title a seed sets, in characters: room for a descriptive
/// title, short enough for a header and a list.
pub(crate) const MAX_TITLE_CHARS: usize = 200;

/// A seed's `--title`: trimmed, not empty, at most MAX_TITLE_CHARS characters
/// and free of control characters, which would corrupt a header or a log line.
pub(crate) fn seed_title(value: &str) -> Result<String, String> {
    let t = value.trim();
    if t.is_empty() {
        return Err("--title needs a title".into());
    }
    if t.chars().count() > MAX_TITLE_CHARS {
        return Err(format!(
            "--title is longer than {MAX_TITLE_CHARS} characters"
        ));
    }
    if t.chars().any(char::is_control) {
        return Err("--title holds a control character".into());
    }
    Ok(t.to_string())
}

/// An apply needs the KB id and the reviewed hash, and takes none of the
/// ownership flags: the KB is the daemon's (members come with ADR-098).
fn validate_mode(a: SeedArgs) -> Result<SeedArgs, String> {
    if a.title.is_some() && a.update {
        return Err(
            "--title applies when a seed creates a KB; an existing KB's title changes by an \
             owner's signed rename, not by an update"
                .into(),
        );
    }
    if a.title.is_some() && a.dry_run {
        return Err("--title applies to an apply, not a dry run: a dry run writes nothing".into());
    }
    if a.discard_edits.is_some() && !a.update {
        return Err("--discard-edits applies only to --update".into());
    }
    if a.update && a.kb_id.is_none() {
        return Err("--update needs --kb-id <id>: the KB to update".into());
    }
    if a.dry_run && a.author.is_some() {
        return Err("--author applies to an apply, not a dry run: a dry run writes nothing".into());
    }
    if a.dry_run {
        return Ok(a);
    }
    if a.kb_id.is_none() {
        return Err("applying needs --kb-id <id>".into());
    }
    if a.plan_hash.as_deref().is_none_or(str::is_empty) {
        return Err("applying needs --plan-hash <hash> (from the dry run)".into());
    }
    if a.name.is_some() || a.owner.is_some() || a.owner_label.is_some() {
        return Err(
            "--name/--owner/--owner-label do not apply: a seeded KB is named by --kb-id and \
             owned by the daemon's identity"
                .into(),
        );
    }
    Ok(a)
}

fn validate(a: SeedArgs) -> Result<SeedArgs, String> {
    if a.git.is_none() {
        return Err("--git <repo> is required".into());
    }
    if a.rev.as_deref().is_none_or(str::is_empty) {
        return Err("--rev <tag-or-commit> is required".into());
    }
    if a.max_body_bytes == Some(0) {
        return Err("--max-body-bytes must be greater than zero".into());
    }
    if let Some(id) = &a.kb_id {
        if !mae_sync::kb_id_is_addressable(id) {
            return Err(format!(
                "--kb-id {id:?} is not addressable (it must not contain ':')"
            ));
        }
    }
    if let Some(k) = &a.code_property {
        if k.is_empty() || k.contains(':') || k.chars().any(char::is_whitespace) {
            return Err(format!("--code-property {k:?} is not a property key"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(dup) = a.exclude.iter().find(|x| !seen.insert(*x)) {
        return Err(format!("--exclude {dup:?} is given twice"));
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// G1.5: `--attachments-manifest` reaches the plan, for a dry run, an
    /// apply and an update alike (one `plan_options`). Kills:
    /// `manifest-never-planned`.
    #[test]
    fn the_attachments_manifest_reaches_the_plan() {
        let base = ["--git=/r", "--rev=v1", "--kb-id", "k"];
        for mode in [
            &["--dry-run"][..],
            &["--plan-hash", "h"],
            &["--update", "--dry-run"],
        ] {
            let mut v = base.to_vec();
            v.extend_from_slice(mode);
            v.extend_from_slice(&["--attachments-manifest", "/m/registry.json"]);
            let parsed = parse_seed_args(&args(&v)).and_then(validate_mode).unwrap();
            let opts = plan_options(&parsed, seed::AttachmentLimits::default());
            assert_eq!(
                opts.attachments_manifest.as_deref(),
                Some(std::path::Path::new("/m/registry.json")),
                "{mode:?}"
            );
        }
        let none = parse_seed_args(&args(&["--git=/r", "--rev=v1", "--dry-run"])).unwrap();
        assert_eq!(
            plan_options(&none, seed::AttachmentLimits::default()).attachments_manifest,
            None
        );
    }

    /// `--title` (#1118): kept trimmed for an apply; refused empty, too long,
    /// with a control character, with --update and on a dry run.
    #[test]
    fn a_title_is_validated_and_only_for_creating_apply() {
        let apply = |extra: &[&str]| {
            let mut v = vec!["--git=/r", "--rev=v1", "--kb-id", "k", "--plan-hash", "h"];
            v.extend_from_slice(extra);
            parse_seed_args(&args(&v)).and_then(validate_mode)
        };
        assert_eq!(
            apply(&["--title", "  Mapa del sistema "])
                .unwrap()
                .title
                .as_deref(),
            Some("Mapa del sistema")
        );
        assert_eq!(apply(&[]).unwrap().title, None);
        let long = "x".repeat(MAX_TITLE_CHARS + 1);
        let exact = "é".repeat(MAX_TITLE_CHARS); // counted in characters, not bytes
        assert!(apply(&["--title", &exact]).is_ok());
        for bad in [
            "   ",
            long.as_str(),
            "line\nbreak",
            "tab\there",
            "nul\u{0}x",
        ] {
            assert!(apply(&["--title", bad]).is_err(), "{bad:?} was accepted");
        }
        let update = parse_seed_args(&args(&[
            "--git=/r", "--rev=v1", "--kb-id", "k", "--update", "--title", "T",
        ]))
        .and_then(validate_mode);
        assert!(update.unwrap_err().contains("signed rename"));
        let dry = parse_seed_args(&args(&[
            "--dry-run",
            "--git=/r",
            "--rev=v1",
            "--title",
            "T",
        ]))
        .and_then(validate_mode);
        assert!(dry.unwrap_err().contains("dry run"));
    }

    fn exit(step: Step) -> i32 {
        match step {
            Step::Exit(code) => code,
            Step::Store(a) => panic!("expected an exit, got an apply of {a:?}"),
        }
    }

    /// Without `--dry-run`, an apply that does not name its KB and the reviewed
    /// hash is a usage error before anything is read: the repository named here
    /// does not exist, and the exit is 2, not a git error (1).
    #[test]
    fn an_apply_without_kb_id_and_plan_hash_refuses_before_reading() {
        for a in [
            &["--git", "/nonexistent/repo", "--rev", "v1"][..],
            &["--git=/nonexistent/repo", "--rev=v1", "--kb-id", "k"],
            &["--git=/nonexistent/repo", "--rev=v1", "--plan-hash", "h"],
            &["--git=/r", "--rev=v1", "--kb-id", "k", "--plan-hash", ""],
            &[
                "--git=/r",
                "--rev=v1",
                "--kb-id",
                "k",
                "--plan-hash",
                "h",
                "--owner",
                "x",
            ],
        ] {
            assert_eq!(
                exit(run_seed(&args(a), seed::AttachmentLimits::default())),
                2,
                "{a:?}"
            );
        }
        match run_seed(
            &args(&["--git=/r", "--rev=v1", "--kb-id=k", "--plan-hash=h"]),
            seed::AttachmentLimits::default(),
        ) {
            Step::Store(a) => assert_eq!(a.plan_hash.as_deref(), Some("h")),
            Step::Exit(c) => panic!("a complete apply must reach apply, got exit {c}"),
        }
    }

    /// `--update` names its KB, dry run or not; `--discard-edits` belongs to
    /// `--update` and carries the dry run's edits hash; an update dry run goes
    /// on to the store (it compares with the KB), and an update apply still
    /// needs the reviewed hash. Kills: an update with no KB reaching the store,
    /// `--discard-edits` silently ignored, or a bare `--discard-edits` taken
    /// for consent.
    #[test]
    fn update_flags_are_checked_before_reading() {
        let up = [
            "--update",
            "--git=/r",
            "--rev=v1",
            "--kb-id=k",
            "--plan-hash=h",
        ];
        let with = |extra: &[&'static str]| [&up[..], extra].concat();
        for bad in [
            vec!["--update", "--dry-run", "--git", "/r", "--rev", "v1"],
            vec!["--update", "--git", "/r", "--rev", "v1", "--plan-hash", "h"],
            vec![
                "--dry-run",
                "--git",
                "/r",
                "--rev",
                "v1",
                "--discard-edits=e",
            ],
            vec![
                "--git=/r",
                "--rev=v1",
                "--kb-id=k",
                "--plan-hash=h",
                "--discard-edits=e",
            ],
            with(&["--discard-edits"]),
            with(&["--discard-edits="]),
            with(&["--discard-edits", "--json"]),
            vec!["--update", "--git=/r", "--rev=v1", "--kb-id=k"],
            vec![
                "--update=yes",
                "--dry-run",
                "--git=/r",
                "--rev=v1",
                "--kb-id=k",
            ],
        ] {
            assert_eq!(
                exit(run_seed(&args(&bad), seed::AttachmentLimits::default())),
                2,
                "{bad:?}"
            );
        }
        let dry = run_seed(
            &args(&["--update", "--dry-run", "--git=/r", "--rev=v1", "--kb-id=k"]),
            seed::AttachmentLimits::default(),
        );
        assert!(matches!(dry, Step::Store(a) if a.update && a.dry_run));
        let apply = run_seed(
            &args(&with(&["--discard-edits", "e1"])),
            seed::AttachmentLimits::default(),
        );
        assert!(matches!(
            apply,
            Step::Store(a) if a.update && a.discard_edits.as_deref() == Some("e1") && !a.dry_run
        ));
        let plain = run_seed(&args(&up), seed::AttachmentLimits::default());
        assert!(matches!(plain, Step::Store(a) if a.discard_edits.is_none() && a.author.is_none()));
    }

    /// `--author` takes a key fingerprint, on an apply or an update only.
    #[test]
    fn author_is_a_fingerprint_on_a_write() {
        let fp = mae_mcp::identity::Identity::generate("author").fingerprint();
        let apply = ["--git=/r", "--rev=v1", "--kb-id=k", "--plan-hash=h"];
        for extra in [&["--update"][..], &[]] {
            let a = [extra, &apply[..], &["--author", fp.as_str()]].concat();
            let ok = run_seed(&args(&a), seed::AttachmentLimits::default());
            assert!(matches!(ok, Step::Store(s) if s.author.as_deref() == Some(fp.as_str())));
        }
        for bad in [
            [&apply[..], &["--author", "alice"]].concat(),
            [&apply[..], &["--author", "SHA256:"]].concat(),
            [&apply[..], &["--author"]].concat(),
            vec!["--dry-run", "--git=/r", "--rev=v1", "--author", fp.as_str()],
        ] {
            assert_eq!(
                exit(run_seed(&args(&bad), seed::AttachmentLimits::default())),
                2,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_missing_repo_with_dry_run_is_an_error_not_a_plan() {
        let code = exit(run_seed(
            &args(&["--dry-run", "--git", "/nonexistent/repo", "--rev", "v1"]),
            seed::AttachmentLimits::default(),
        ));
        assert_eq!(code, 1);
    }

    #[test]
    fn repeatable_flags_and_both_value_forms_parse() {
        let a = parse_seed_args(&args(&[
            "--dry-run",
            "--git=/r",
            "--rev",
            "v1",
            "--include",
            "notes/**/*.org",
            "--include=extra/*.org",
            "--exclude",
            "notes/a.org",
            "--exclude=notes/b.org",
            "--json",
        ]))
        .unwrap();
        assert_eq!(a.include, vec!["notes/**/*.org", "extra/*.org"]);
        assert_eq!(a.exclude, vec!["notes/a.org", "notes/b.org"]);
        assert!(a.json);
    }

    /// `--dry-run` must be parsed as the flag it is. Kills: searching the raw
    /// arguments for the word, which `--name --dry-run` passed.
    #[test]
    fn dry_run_is_a_flag_not_a_word_in_the_arguments() {
        let code = exit(run_seed(
            &args(&[
                "--git",
                "/nonexistent/repo",
                "--rev",
                "v1",
                "--name",
                "--dry-run",
            ]),
            seed::AttachmentLimits::default(),
        ));
        assert_eq!(code, 2);
        assert!(parse_seed_args(&args(&[
            "--git",
            "/r",
            "--rev",
            "v1",
            "--name",
            "--dry-run"
        ]))
        .is_err());
        assert!(parse_seed_args(&args(&["--dry-run=yes", "--git", "/r", "--rev", "v1"])).is_err());
        let a = parse_seed_args(&args(&["--git", "/r", "--rev", "v1", "--name", "kb"])).unwrap();
        assert!(!a.dry_run);
    }

    #[test]
    fn unknown_flags_duplicates_and_bad_values_are_usage_errors() {
        for bad in [
            &["--dry-run", "--git", "/r", "--rev", "v1", "--skip", "x"][..],
            &[
                "--dry-run",
                "--git",
                "/r",
                "--rev",
                "v1",
                "--exclude",
                "a",
                "--exclude",
                "a",
            ],
            &["--dry-run", "--git", "/r", "--rev", "v1", "--kb-id", "a:b"],
            &[
                "--dry-run",
                "--git",
                "/r",
                "--rev",
                "v1",
                "--max-body-bytes",
                "0",
            ],
            &["--dry-run", "--rev", "v1"],
            &["--dry-run", "--git", "/r", "--rev"],
        ] {
            assert!(
                parse_seed_args(&args(bad)).is_err(),
                "{bad:?} must be refused"
            );
        }
    }
}
