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

/// The options and positional arguments of one subcommand, as written.
#[derive(Default)]
struct Flags {
    dir: Option<PathBuf>,
    rev: Option<String>,
    text: bool,
    regex: bool,
    context: usize,
    limit: Option<usize>,
    positional: Vec<String>,
}

/// Read `args` (after the subcommand `name`) into [`Flags`]. Search's
/// options are refused on any other subcommand.
fn flags(name: &str, args: &[String]) -> Result<Flags, String> {
    let mut f = Flags::default();
    let mut it = args.iter();
    let mut ended = false;
    let search_only = |flag: &str| -> Result<(), String> {
        if name == "search" {
            Ok(())
        } else {
            Err(format!("{flag} is only for search"))
        }
    };
    while let Some(a) = it.next() {
        if ended || !a.starts_with('-') || a == "-" {
            f.positional.push(a.clone());
            continue;
        }
        let mut value = |flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
        match a.as_str() {
            "--" => ended = true,
            "--dir" => f.dir = Some(PathBuf::from(value(a)?)),
            "--rev" => f.rev = Some(value(a)?),
            "--format" => {
                f.text = match value(a)?.as_str() {
                    "jsonl" => false,
                    "text" => true,
                    v => return Err(format!("unknown format {v:?}: jsonl or text")),
                }
            }
            "--regex" => {
                search_only(a)?;
                f.regex = true;
            }
            "--context" => {
                search_only(a)?;
                f.context = number(a, &value(a)?)?;
            }
            "--limit" => {
                search_only(a)?;
                match number(a, &value(a)?)? {
                    0 => return Err("--limit must be at least 1".into()),
                    n => f.limit = Some(n),
                }
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(f)
}

/// The subcommand `name` with its positional arguments checked.
fn subcommand(name: &str, f: &Flags) -> Result<Sub, String> {
    let one = |what: &str| -> Result<String, String> {
        match f.positional.as_slice() {
            [v] => Ok(v.clone()),
            [] => Err(format!("{name} needs {what}")),
            more => Err(format!("{name} takes one {what}, got {}", more.len())),
        }
    };
    let none = |sub: Sub| -> Result<Sub, String> {
        match f.positional.first() {
            None => Ok(sub),
            Some(v) => Err(format!("{name} takes no argument, got {v:?}")),
        }
    };
    match name {
        "search" => Ok(Sub::Search {
            pattern: one("a PATTERN")?,
            regex: f.regex,
            context: f.context,
            limit: f.limit,
        }),
        "get" => Ok(Sub::Get(one("an ID")?)),
        "links-to" => Ok(Sub::LinksTo(one("an ID")?)),
        "links-check" => none(Sub::LinksCheck),
        "probe" => none(Sub::Probe),
        other => Err(format!("unknown subcommand {other:?}")),
    }
}

/// The arguments after `org`, or why they cannot run.
pub(crate) fn parse(args: &[String]) -> Result<Parsed, String> {
    let Some(name) = args.first() else {
        return Err("a subcommand is required".into());
    };
    if args.iter().any(|a| a == "--help" || a == "-h") && !args.iter().any(|a| a == "--") {
        return Ok(Parsed::Help);
    }
    let f = flags(name, &args[1..])?;
    let sub = subcommand(name, &f)?;
    let dir = f.dir.ok_or("--dir DIR is required")?;
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    if let Some(why) = f.rev.as_deref().and_then(org_query::rev::refuse_rev) {
        return Err(why);
    }
    Ok(Parsed::Run(OrgArgs {
        sub,
        dir,
        rev: f.rev,
        format: if f.text { Format::Text } else { Format::Jsonl },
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

/// What one subcommand produced, before the tree's warnings are added.
#[derive(Default)]
struct Answer {
    out: String,
    stderr: Vec<String>,
    code: i32,
}

/// Run `a.sub` on a loaded tree.
fn answer(a: &OrgArgs, tree: &OrgTree) -> Result<Outcome, String> {
    let jsonl = a.format == Format::Jsonl;
    let ans = match &a.sub {
        Sub::Search {
            pattern,
            regex,
            context,
            limit,
        } => {
            let p = Pattern::new(pattern, *regex)?;
            search(tree.search(&p, *context, *limit), jsonl)
        }
        Sub::Get(id) => get(id, tree.get(id), jsonl),
        Sub::LinksTo(id) => links_to(tree.links_to(id), jsonl),
        Sub::LinksCheck => links_check(tree.links_check(), jsonl),
        Sub::Probe => probe(tree.probe(), jsonl),
    };
    let mut stderr = tree.warnings.clone();
    stderr.extend(ans.stderr);
    Ok(Outcome {
        stdout: ans.out,
        stderr,
        code: ans.code,
    })
}

fn search(r: org_query::SearchResult, jsonl: bool) -> Answer {
    let mut out = String::new();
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
            out += &format!("{}-{}-{l}\n", h.file, h.line + 1 + i);
        }
    }
    if r.truncated {
        out += &if jsonl {
            json(&serde_json::json!({"truncated": true, "matches": r.total}))
        } else {
            format!(
                "-- truncated: {} of {} matches shown\n",
                r.hits.len(),
                r.total
            )
        };
    }
    Answer {
        out,
        ..Answer::default()
    }
}

/// Every copy is printed; more than one is ambiguous, which exits 2.
fn get(id: &str, nodes: Vec<org_query::NodeRecord>, jsonl: bool) -> Answer {
    let mut a = Answer::default();
    for n in &nodes {
        a.out += &if jsonl {
            json(n)
        } else {
            format!(
                "{}:{}-{}: {} [{}] {}\n{}\n",
                n.file, n.line_start, n.line_end, n.id, n.kind, n.title, n.body
            )
        };
    }
    if nodes.is_empty() {
        a.stderr.push(format!("no node with id {id:?}"));
    }
    if nodes.len() > 1 {
        let at: Vec<_> = nodes
            .iter()
            .map(|n| format!("{}:{}", n.file, n.line_start))
            .collect();
        a.stderr.push(format!(
            "id {id:?} is declared {} times: {}",
            nodes.len(),
            at.join(", ")
        ));
        a.code = 2;
    }
    a
}

fn links_to(links: Vec<org_query::LinkRecord>, jsonl: bool) -> Answer {
    let mut out = String::new();
    for l in &links {
        out += &if jsonl {
            json(l)
        } else {
            format!(
                "{}:{}: {} ({}): {}\n",
                l.file,
                l.line,
                l.src_id.as_deref().unwrap_or("-"),
                l.src_title.as_deref().unwrap_or(""),
                l.text
            )
        };
    }
    Answer {
        out,
        ..Answer::default()
    }
}

/// Findings exit 1.
fn links_check(c: org_query::LinksCheck, jsonl: bool) -> Answer {
    let mut out = String::new();
    for b in &c.broken {
        out += &match (jsonl, &b.ambiguous_between) {
            (true, _) => json(b),
            (false, None) => format!("{}:{}: no node {}\n", b.file, b.line, b.target),
            (false, Some(h)) => format!(
                "{}:{}: {} is held by several nodes: {}\n",
                b.file,
                b.line,
                b.target,
                h.join(", ")
            ),
        };
    }
    for d in &c.duplicates {
        out += &if jsonl {
            json(d)
        } else {
            format!("duplicate id {}: {}\n", d.duplicate_id, d.files.join(", "))
        };
    }
    Answer {
        out,
        stderr: Vec::new(),
        code: if c.is_clean() { 0 } else { 1 },
    }
}

fn probe(p: org_query::Probe, jsonl: bool) -> Answer {
    let out = if jsonl {
        json(&p)
    } else {
        format!(
            "files: {}\nnodes: {}\nlinks: {}\nduplicate_ids: {}\nexcluded_files: {}\n",
            p.files, p.nodes, p.links, p.duplicate_ids, p.excluded_files
        )
    };
    Answer {
        out,
        ..Answer::default()
    }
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
