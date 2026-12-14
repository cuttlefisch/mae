//! `mae org SUBCOMMAND --dir DIR [--rev REV] [--format jsonl|text]`: reads
//! of an org tree by path, with no registration (research 126, R3). A thin
//! layer over [`mae_kb::org_query`], which holds every rule; an MCP tool
//! calls the same library.
//!
//! Always hermetic (hermetic.rs), like `mae check`: no user configuration,
//! init.scm, registry, daemon, GUI or network. Dispatched from argv before
//! anything else in `main` runs.
//!
//! stdout carries the answer only (JSONL by default, one object per line);
//! diagnostics go to stderr. Exit 0: ran, nothing to report. Exit 1: ran and
//! `links-check` found something. Exit 2: a usage or I/O error, or `get`
//! found an id declared more than once (every copy is still printed).

use std::path::PathBuf;

use mae_kb::org_query::{self, OrgTree, Pattern};
use serde::Serialize;

pub(crate) const USAGE: &str = "\
USAGE:
  mae org SUBCOMMAND --dir DIR [--rev REV] [--format jsonl|text]

Reads the org files under DIR that are its KB sources: not hidden, not
gitignored below DIR, with .maeignore overriding both. No registration,
no daemon, no user configuration.

SUBCOMMANDS:
  search PATTERN [--regex] [--context N] [--limit N]
                 Every matching line (exhaustive, file order) with its
                 enclosing node. Case-sensitive substring, or a regex.
  get ID         The node with :ID: ID. Several copies: all printed, exit 2.
  links-to ID    Every link to ID ([[id:ID]], [[id:ID][desc]], ...).
  links-check    Links to ids no file declares, and ids declared twice.
                 Exit 1 if any.
  probe          Counts: files, nodes, links, duplicate ids, and .org files
                 the scope rule leaves out.

OPTIONS:
  --dir DIR      The tree to read (required).
  --rev REV      Read DIR as it is at git revision REV, without touching
                 the working tree, index or HEAD.
  --format F     jsonl (default: one JSON object per line) or text.
  --             Ends options (for a PATTERN that starts with '-').

EXIT: 0 nothing to report, 1 links-check findings, 2 usage or I/O error.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Jsonl,
    Text,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Sub {
    Search {
        pattern: String,
        regex: bool,
        context: usize,
        limit: Option<usize>,
    },
    Get(String),
    LinksTo(String),
    LinksCheck,
    Probe,
}

#[derive(Debug, PartialEq)]
pub(crate) struct OrgArgs {
    pub sub: Sub,
    pub dir: PathBuf,
    pub rev: Option<String>,
    pub format: Format,
}

/// What a run asks for: help, or a command.
#[derive(Debug, PartialEq)]
pub(crate) enum Parsed {
    Help,
    Run(OrgArgs),
}

fn number(flag: &str, v: &str) -> Result<usize, String> {
    v.parse()
        .map_err(|_| format!("{flag} needs a non-negative whole number, not {v:?}"))
}

/// The arguments after `org`, or why they cannot run.
pub(crate) fn parse(args: &[String]) -> Result<Parsed, String> {
    if args.is_empty() {
        return Err("a subcommand is required".into());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") && !args.iter().any(|a| a == "--") {
        return Ok(Parsed::Help);
    }
    let name = args[0].as_str();
    let mut dir = None;
    let mut rev = None;
    let mut format = Format::Jsonl;
    let (mut regex, mut context, mut limit) = (false, 0, None);
    let mut positional = Vec::new();
    let mut it = args[1..].iter();
    let mut ended = false;
    while let Some(a) = it.next() {
        if ended || !a.starts_with('-') || a == "-" {
            positional.push(a.clone());
            continue;
        }
        let mut value = |flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
        let search_only = |flag: &str| -> Result<(), String> {
            if name == "search" {
                Ok(())
            } else {
                Err(format!("{flag} is only for search"))
            }
        };
        match a.as_str() {
            "--" => ended = true,
            "--dir" => dir = Some(PathBuf::from(value("--dir")?)),
            "--rev" => rev = Some(value("--rev")?),
            "--format" => {
                format = match value("--format")?.as_str() {
                    "jsonl" => Format::Jsonl,
                    "text" => Format::Text,
                    f => return Err(format!("unknown format {f:?}: jsonl or text")),
                }
            }
            "--regex" => {
                search_only(a)?;
                regex = true;
            }
            "--context" => {
                search_only(a)?;
                context = number(a, &value(a)?)?;
            }
            "--limit" => {
                search_only(a)?;
                let n = number(a, &value(a)?)?;
                if n == 0 {
                    return Err("--limit must be at least 1".into());
                }
                limit = Some(n);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let one = |what: &str| -> Result<String, String> {
        match positional.as_slice() {
            [v] => Ok(v.clone()),
            [] => Err(format!("{name} needs {what}")),
            _ => Err(format!("{name} takes one {what}, got {}", positional.len())),
        }
    };
    let none = || -> Result<(), String> {
        match positional.first() {
            None => Ok(()),
            Some(v) => Err(format!("{name} takes no argument, got {v:?}")),
        }
    };
    let sub = match name {
        "search" => Sub::Search {
            pattern: one("a PATTERN")?,
            regex,
            context,
            limit,
        },
        "get" => Sub::Get(one("an ID")?),
        "links-to" => Sub::LinksTo(one("an ID")?),
        "links-check" => none().map(|_| Sub::LinksCheck)?,
        "probe" => none().map(|_| Sub::Probe)?,
        other => return Err(format!("unknown subcommand {other:?}")),
    };
    let dir = dir.ok_or("--dir DIR is required")?;
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if let Some(why) = rev.as_deref().and_then(org_query::rev::refuse_rev) {
        return Err(why);
    }
    Ok(Parsed::Run(OrgArgs {
        sub,
        dir,
        rev,
        format,
    }))
}

/// A finished run: what to print on stdout, and the exit code.
pub(crate) struct Outcome {
    pub stdout: String,
    pub stderr: Vec<String>,
    pub code: i32,
}

fn json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("plain structs serialize") + "\n"
}

/// Run `a.sub` on a loaded tree.
fn answer(a: &OrgArgs, tree: &OrgTree) -> Result<Outcome, String> {
    let jsonl = a.format == Format::Jsonl;
    let mut out = String::new();
    let mut stderr: Vec<String> = tree.warnings.clone();
    let mut code = 0;
    match &a.sub {
        Sub::Search {
            pattern,
            regex,
            context,
            limit,
        } => {
            let p = Pattern::new(pattern, *regex)?;
            let r = tree.search(&p, *context, *limit);
            for h in &r.hits {
                if jsonl {
                    out += &json(h);
                    continue;
                }
                let first = h.line - h.before.len();
                for (i, l) in h.before.iter().enumerate() {
                    out += &format!("{}-{}-{l}\n", h.file, first + i);
                }
                out += &format!("{}:{}:{}\n", h.file, h.line, h.text);
                for (i, l) in h.after.iter().enumerate() {
                    out += &format!("{}-{}-{l}\n", h.file, h.line + 1 + i, l = l);
                }
            }
            if r.truncated {
                if jsonl {
                    out += &json(&serde_json::json!({"truncated": true, "matches": r.total}));
                } else {
                    out += &format!(
                        "-- truncated: {} of {} matches shown\n",
                        r.hits.len(),
                        r.total
                    );
                }
            }
        }
        Sub::Get(id) => {
            let nodes = tree.get(id);
            for n in &nodes {
                if jsonl {
                    out += &json(n);
                } else {
                    out += &format!(
                        "{}:{}-{}: {} [{}] {}\n{}\n",
                        n.file, n.line_start, n.line_end, n.id, n.kind, n.title, n.body
                    );
                }
            }
            if nodes.is_empty() {
                stderr.push(format!("no node with id {id:?}"));
            }
            if nodes.len() > 1 {
                let files: Vec<_> = nodes
                    .iter()
                    .map(|n| format!("{}:{}", n.file, n.line_start))
                    .collect();
                stderr.push(format!(
                    "id {id:?} is declared {} times: {}",
                    nodes.len(),
                    files.join(", ")
                ));
                code = 2;
            }
        }
        Sub::LinksTo(id) => {
            for l in tree.links_to(id) {
                if jsonl {
                    out += &json(&l);
                } else {
                    out += &format!(
                        "{}:{}: {} ({}): {}\n",
                        l.file,
                        l.line,
                        l.src_id.as_deref().unwrap_or("-"),
                        l.src_title.as_deref().unwrap_or(""),
                        l.text
                    );
                }
            }
        }
        Sub::LinksCheck => {
            let c = tree.links_check();
            for b in &c.broken {
                if jsonl {
                    out += &json(b);
                } else {
                    match &b.ambiguous_between {
                        None => out += &format!("{}:{}: no node {}\n", b.file, b.line, b.target),
                        Some(h) => {
                            out += &format!(
                                "{}:{}: {} is held by several nodes: {}\n",
                                b.file,
                                b.line,
                                b.target,
                                h.join(", ")
                            )
                        }
                    }
                }
            }
            for d in &c.duplicates {
                if jsonl {
                    out += &json(d);
                } else {
                    out += &format!("duplicate id {}: {}\n", d.duplicate_id, d.files.join(", "));
                }
            }
            if !c.is_clean() {
                code = 1;
            }
        }
        Sub::Probe => {
            let p = tree.probe();
            if jsonl {
                out += &json(&p);
            } else {
                out += &format!(
                    "files: {}\nnodes: {}\nlinks: {}\nduplicate_ids: {}\nexcluded_files: {}\n",
                    p.files, p.nodes, p.links, p.duplicate_ids, p.excluded_files
                );
            }
        }
    }
    Ok(Outcome {
        stdout: out,
        stderr,
        code,
    })
}

/// Run a parsed command, at a revision when one is given.
pub(crate) fn run(a: &OrgArgs) -> Result<Outcome, String> {
    let at = |root: &std::path::Path| OrgTree::load(root).and_then(|t| answer(a, &t));
    match &a.rev {
        None => at(&a.dir),
        Some(rev) => org_query::rev::with_revision(&a.dir, rev, at)?,
    }
}

/// `mae org ...`: runs and exits when `args[1]` is `org`; returns otherwise.
pub(crate) fn handle(args: &[String]) {
    if args.get(1).map(String::as_str) != Some("org") {
        return;
    }
    let parsed = match parse(&args[2..]) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("mae org: {e}\n\n{USAGE}");
            crate::hermetic::exit(2)
        }
    };
    let a = match parsed {
        Parsed::Help => {
            print!("{USAGE}");
            crate::hermetic::exit(0)
        }
        Parsed::Run(a) => a,
    };
    match run(&a) {
        Ok(o) => {
            for line in &o.stderr {
                eprintln!("mae org: {line}");
            }
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            if stdout.write_all(o.stdout.as_bytes()).is_err() || stdout.flush().is_err() {
                crate::hermetic::exit(2)
            }
            crate::hermetic::exit(o.code)
        }
        Err(e) => {
            eprintln!("mae org: {e}");
            crate::hermetic::exit(2)
        }
    }
}
