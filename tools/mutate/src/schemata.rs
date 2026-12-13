//! Mutant schemata (#1247): every selected mutant applied at once, each behind
//! a runtime switch, so one build serves all of them and each verdict costs a
//! test run alone. The technique is Untch, Offutt and Harrold's (ISSTA 1993).
//!
//! **A wrapper keeps the code's meaning while its switch is off.** An edit's change is
//! the part of its anchor its replacement does not share (common prefix and
//! suffix removed). The wrapper replaces the smallest syntax node enclosing
//! that change, an expression or a run of statements in one block, and
//! chooses at run time between the node's original text and its mutated
//! text, which is the original with the change applied. With the switch on,
//! the file reads exactly as the mutant applied alone would; off, exactly as
//! the original. A whole node is one operand wherever it stands, so wrapping
//! it never regroups the code around it (a fragment such as `2 - 1` out of
//! `x - 2 - 1` would).
//!
//! **One difference is inherent, and stated.** The body of an `if` is a
//! temporary scope in Rust (as is a `match` arm, a closure body, the right of
//! `&&`: every construct that picks one branch to run), so a temporary created
//! inside a wrapped node is dropped at the end of the wrapper rather than of
//! the enclosing statement. A value that borrows one no longer compiles, and
//! that mutant builds alone (below). One that does not borrow it only drops
//! sooner: a lock guard, say, released a little earlier. The check that every
//! wrapper is inert runs each mutant's tests with every switch off, so a
//! difference those tests can see sends the session back to building alone.
//!
//! Some nodes are never wrapped, and the enclosing one is taken instead:
//! - a place an enclosing expression borrows, mutates or matches on (the
//!   operand of `&`, a method's receiver, a field's or an index's base, an
//!   assignment's left side, a `match` or `let` scrutinee): wrapped, it would
//!   become a temporary copy, and for a `Copy` type that compiles and
//!   silently mutates the copy;
//! - a statement run that declares something (`let`, an item): the name would
//!   go out of scope inside the wrapper.
//!
//! A mutant inside another's node is wrapped inside the other's
//! switched-off branch. A mutant that still cannot be wrapped (its change is
//! outside every node, two of its edits fall in one node, or its node crosses
//! another's) builds alone, as before. So does a mutant whose wrapper does not
//! compile, found from the compiler's own error locations, and every mutant of
//! a session whose errors cannot all be placed in a wrapper.
//!
//! The switch is a file in the state directory, its path written into each
//! wrapper: an environment variable would not reach a child process started
//! with a cleared environment. Each process reads it once.

use crate::config::Mutant;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use syn::spanned::Spanned;
use syn::visit::Visit;

/// The switch file's name in the state directory.
pub const SWITCH_FILE: &str = "schemata-active";

/// A wrapped mutant's wrappers: `(file, first line, last line)` in the
/// schemata text, 1-based and inclusive.
pub type Wrappers = Vec<(String, usize, usize)>;

/// `(file, original, schemata text)` per file, the journal's shape.
pub type Files = Vec<(String, String, String)>;

/// What one schemata build would hold.
pub struct Plan {
    pub files: Files,
    /// Each wrapped mutant's id and where its wrappers landed.
    pub wrapped: Vec<(String, Wrappers)>,
    /// The mutants that build alone, with why.
    pub alone: Vec<(String, String)>,
}

/// Wrap every mutant that can be wrapped, except those in `exclude`.
pub fn plan(
    root: &Path,
    mutants: &[&Mutant],
    switch: &Path,
    exclude: &BTreeMap<String, String>,
) -> Plan {
    let mut files: BTreeMap<String, Source> = BTreeMap::new();
    let mut alone = Vec::new();
    let mut accepted: Vec<Site> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for m in mutants {
        if let Some(why) = exclude.get(&m.id) {
            alone.push((m.id.clone(), why.clone()));
            continue;
        }
        let found = sites(root, m, &mut files).and_then(|s| {
            let crosses = s
                .iter()
                .any(|a| accepted.iter().any(|b| a.file == b.file && crossing(a, b)));
            if crosses {
                Err("its node crosses another mutant's".to_string())
            } else {
                Ok(s)
            }
        });
        match found {
            Ok(s) => {
                accepted.extend(s);
                ids.push(m.id.clone());
            }
            Err(why) => alone.push((m.id.clone(), why)),
        }
    }
    let Some(path) = switch.to_str() else {
        alone.extend(
            ids.into_iter()
                .map(|id| (id, "the switch path is not UTF-8".into())),
        );
        return Plan {
            files: Vec::new(),
            wrapped: Vec::new(),
            alone,
        };
    };
    // Every schemata file must parse: one that does not is a defect here,
    // and its mutants build alone rather than fail the whole build.
    let (out_files, mut lines) = loop {
        let (out, lines) = render(&files, &accepted, path);
        let bad: BTreeSet<&str> = out
            .iter()
            .filter(|(_, _, text)| syn::parse_file(text).is_err())
            .map(|(f, _, _)| f.as_str())
            .collect();
        if bad.is_empty() {
            break (out, lines);
        }
        let dropped = culprits_in(&files, &accepted, path, &bad);
        accepted.retain(|s| !dropped.contains(&s.id));
        ids.retain(|id| !dropped.contains(id));
        alone.extend(
            dropped
                .into_iter()
                .map(|id| (id, "its file's schemata text does not parse".to_string())),
        );
    };
    let wrapped = ids
        .into_iter()
        .map(|id| {
            let l = lines.remove(&id).unwrap_or_default();
            (id, l)
        })
        .collect();
    Plan {
        files: out_files,
        wrapped,
        alone,
    }
}

/// The mutants to drop from files whose schemata text does not parse:
/// those whose wrappers alone break their file, or, when none does alone,
/// every mutant in it.
fn culprits_in(
    files: &BTreeMap<String, Source>,
    accepted: &[Site],
    switch: &str,
    bad: &BTreeSet<&str>,
) -> BTreeSet<String> {
    let in_bad: BTreeSet<&str> = accepted
        .iter()
        .filter(|s| bad.contains(s.file.as_str()))
        .map(|s| s.id.as_str())
        .collect();
    let alone_breaks = |id: &str| {
        let own: Vec<&Site> = accepted.iter().filter(|s| s.id == id).collect();
        let own: Vec<Site> = own.iter().map(|s| (*s).clone()).collect();
        render(files, &own, switch)
            .0
            .iter()
            .any(|(_, _, text)| syn::parse_file(text).is_err())
    };
    let guilty: BTreeSet<String> = in_bad
        .iter()
        .filter(|id| alone_breaks(id))
        .map(|id| id.to_string())
        .collect();
    if guilty.is_empty() {
        in_bad.into_iter().map(str::to_string).collect()
    } else {
        guilty
    }
}

/// For `--check`: how many of `mutants` wrap, and how many build alone, by
/// reason.
pub fn report(root: &Path, mutants: &[&Mutant]) -> (usize, BTreeMap<String, usize>) {
    let plan = plan(root, mutants, Path::new("/switch"), &BTreeMap::new());
    let mut why = BTreeMap::new();
    for (_, reason) in plan.alone {
        *why.entry(reason).or_default() += 1;
    }
    (plan.wrapped.len(), why)
}

/// Two ranges that overlap with neither inside the other.
fn crossing(a: &Site, b: &Site) -> bool {
    let overlap = a.start < b.end && b.start < a.end;
    let nested = (a.start <= b.start && b.end <= a.end) || (b.start <= a.start && a.end <= b.end);
    overlap && !nested
}

/// Write every file's wrappers, outermost first and nested ones inside their
/// parent's switched-off branch, and note the lines each landed on.
fn render(
    files: &BTreeMap<String, Source>,
    sites: &[Site],
    switch: &str,
) -> (Files, BTreeMap<String, Wrappers>) {
    let mut per_file: BTreeMap<&str, Vec<&Site>> = BTreeMap::new();
    for s in sites {
        per_file.entry(&s.file).or_default().push(s);
    }
    let mut out = Vec::new();
    let mut lines = BTreeMap::new();
    for (file, mut sites) in per_file {
        // Outer before inner: by start, then the longer first.
        sites.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        let original = &files[file].text;
        let mut w = Writer {
            original,
            switch,
            file,
            text: String::new(),
            lines: &mut lines,
        };
        w.range(0, original.len(), &sites);
        let text = w.text;
        out.push((file.to_string(), original.clone(), text));
    }
    (out, lines)
}

struct Writer<'a> {
    original: &'a str,
    switch: &'a str,
    file: &'a str,
    text: String,
    lines: &'a mut BTreeMap<String, Wrappers>,
}

impl Writer<'_> {
    /// `original[lo..hi]` with `sites` (all inside it, sorted outer first)
    /// wrapped.
    fn range(&mut self, lo: usize, hi: usize, sites: &[&Site]) {
        let mut at = lo;
        let mut i = 0;
        while i < sites.len() {
            let s = sites[i];
            // Everything nested in `s` goes in its switched-off branch.
            let inner = sites[i + 1..]
                .iter()
                .take_while(|t| t.start < s.end)
                .count();
            self.text.push_str(&self.original[at..s.start]);
            // On a line of its own: a region may start where a `//`
            // comment's line ends, and the wrapper would be commented out.
            self.text.push('\n');
            let first = self.line();
            self.text.push_str(&format!(
                "{open}if {on} {{\n{mutated}\n}} else {{\n",
                open = s.kind.open(),
                on = switch_expr(&s.id, self.switch),
                mutated = s.mutated,
            ));
            self.range(s.start, s.end, &sites[i + 1..i + 1 + inner]);
            self.text.push_str(&format!("\n}}{}", s.kind.close()));
            let last = self.line();
            self.lines
                .entry(s.id.clone())
                .or_default()
                .push((self.file.to_string(), first, last));
            at = s.end;
            i += 1 + inner;
        }
        self.text.push_str(&self.original[at..hi]);
    }

    fn line(&self) -> usize {
        self.text.matches('\n').count() + 1
    }
}

/// The switch: true in a process whose switch file names `id`.
fn switch_expr(id: &str, path: &str) -> String {
    format!(
        "{{ static MAE_MUTANT_ON: ::std::sync::OnceLock<bool> = ::std::sync::OnceLock::new(); \
         *MAE_MUTANT_ON.get_or_init(|| ::std::fs::read_to_string({path:?}).map_or(false, \
         |s| s.trim() == {id:?})) }}"
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Parenthesised, so it is one operand wherever it stands.
    Expr,
    /// One block statement in place of the run.
    Stmts,
}

impl Kind {
    /// The mutated text is still one expression, or a block's contents.
    fn parses(self, text: &str) -> bool {
        match self {
            // syn parses `let p = e` as an expression; Rust allows it only
            // as an `if` or `while` condition.
            Kind::Expr => !matches!(
                syn::parse_str::<syn::Expr>(text),
                Ok(syn::Expr::Let(_)) | Err(_)
            ),
            Kind::Stmts => syn::parse_str::<syn::Block>(&format!("{{\n{text}\n}}")).is_ok(),
        }
    }

    fn open(self) -> &'static str {
        match self {
            Kind::Expr => "({ ",
            Kind::Stmts => "{ ",
        }
    }

    fn close(self) -> &'static str {
        match self {
            Kind::Expr => " })",
            Kind::Stmts => " }",
        }
    }
}

#[derive(Clone)]
struct Site {
    id: String,
    file: String,
    /// The wrapped region of the original file.
    start: usize,
    end: usize,
    kind: Kind,
    /// The region's text with the mutant's change applied.
    mutated: String,
}

struct Source {
    text: String,
    index: Option<Index>,
}

/// Where a mutant's edits land in the original files, or why it cannot be
/// wrapped.
fn sites(
    root: &Path,
    m: &Mutant,
    files: &mut BTreeMap<String, Source>,
) -> Result<Vec<Site>, String> {
    let mut out: Vec<Site> = Vec::new();
    for e in &m.edits {
        if !e.file.ends_with(".rs") {
            return Err("edits a file that is not Rust".into());
        }
        if !files.contains_key(&e.file) {
            let text = std::fs::read_to_string(root.join(&e.file))
                .map_err(|err| format!("{}: {err}", e.file))?;
            let index = Index::of(&text);
            files.insert(e.file.clone(), Source { text, index });
        }
        let src = &files[&e.file];
        let Some(index) = &src.index else {
            return Err(format!("{} does not parse", e.file));
        };
        if src.text.matches(e.find.as_str()).count() != 1 {
            return Err("an anchor is not unique in the original file".into());
        }
        let at = src.text.find(e.find.as_str()).unwrap_or(0);
        let (p, s) = shared_ends(&e.find, &e.replace);
        let change = (at + p, at + e.find.len() - s);
        let middle = &e.replace[p..e.replace.len() - s];
        let candidates = index.enclosing(&src.text, change);
        if candidates.is_empty() {
            return Err("its change is outside every node that can be wrapped".into());
        }
        // Switched on, the wrapper must be the mutant applied alone: its
        // mutated text a whole node in the mutant's own file too, or the
        // parentheses would regroup it (`w && f` + `(x)` is not `w && f(x)`).
        let classic = src.text.replacen(e.find.as_str(), &e.replace, 1);
        let classic_index = Index::of(&classic).ok_or("the mutant alone does not parse")?;
        // The smallest node whose mutated text is still one of its kind: a
        // mutant that turns an expression into a `let` wraps its statement.
        let (start, end, kind, mutated) = candidates
            .into_iter()
            .map(|(start, end, kind)| {
                let mutated = format!(
                    "{}{middle}{}",
                    &src.text[start..change.0],
                    &src.text[change.1..end]
                );
                (start, end, kind, mutated)
            })
            .find(|(start, _, kind, mutated)| {
                kind.parses(mutated)
                    && classic_index.is_node(&classic, *start, start + mutated.len(), *kind)
            })
            .ok_or("no node holding its change still parses mutated")?;
        let site = Site {
            id: m.id.clone(),
            file: e.file.clone(),
            start,
            end,
            kind,
            mutated,
        };
        if out
            .iter()
            .any(|o| o.file == site.file && o.start < site.end && site.start < o.end)
        {
            return Err("two of its edits fall in one node".into());
        }
        out.push(site);
    }
    Ok(out)
}

/// The lengths of the longest common prefix and suffix of `a` and `b`, on
/// character boundaries and never overlapping.
fn shared_ends(a: &str, b: &str) -> (usize, usize) {
    let p = a
        .char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i);
    let p = (0..=p).rev().find(|&i| b.is_char_boundary(i)).unwrap_or(0);
    let room = a.len().min(b.len()) - p;
    let s = a[p..]
        .chars()
        .rev()
        .zip(b[p..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .scan(0, |acc, n| {
            *acc += n;
            Some(*acc)
        })
        .take_while(|&n| n <= room)
        .last()
        .unwrap_or(0);
    (p, s)
}

/// `[start, end)` without leading or trailing whitespace.
fn trim(text: &str, start: usize, end: usize) -> (usize, usize) {
    let t = &text[start..end];
    let lead = t.len() - t.trim_start().len();
    if lead == t.len() {
        return (start, start);
    }
    (start + lead, end - (t.len() - t.trim_end().len()))
}

/// A file's wrappable nodes, as byte ranges.
struct Index {
    /// Expressions that are not places.
    exprs: Vec<(usize, usize)>,
    /// Every expression, places included.
    nodes: BTreeSet<(usize, usize)>,
    /// Expressions standing as a statement with no `;` (a block-like one,
    /// or a block's value): wrapped as a block, which needs no `;` either.
    bare: BTreeSet<(usize, usize)>,
    /// Per block, each statement's range and whether it declares anything.
    blocks: Vec<Vec<(usize, usize, bool)>>,
}

impl Index {
    fn of(text: &str) -> Option<Index> {
        let file = syn::parse_file(text).ok()?;
        let mut v = Collect {
            offsets: LineStarts::of(text),
            exprs: BTreeSet::new(),
            places: BTreeSet::new(),
            bare: BTreeSet::new(),
            blocks: Vec::new(),
        };
        v.visit_file(&file);
        let exprs = v.exprs.difference(&v.places).copied().collect();
        Some(Index {
            exprs,
            nodes: v.exprs.clone(),
            bare: v.bare,
            blocks: v.blocks,
        })
    }

    /// Whether `[start, end)` (trimmed) is one node of `kind` here: a whole
    /// expression, or for a statement run nothing, a run of statements or a
    /// bare expression.
    fn is_node(&self, text: &str, start: usize, end: usize, kind: Kind) -> bool {
        let (s, e) = trim(text, start, end);
        match kind {
            Kind::Expr => self.nodes.contains(&(s, e)),
            Kind::Stmts => {
                s == e
                    || self.bare.contains(&(s, e))
                    || self.blocks.iter().any(|stmts| {
                        let Some(i) = stmts.iter().position(|t| t.0 == s) else {
                            return false;
                        };
                        stmts[i..].iter().any(|t| t.1 == e)
                    })
            }
        }
    }

    /// Every node holding `change`, each widened only over whitespace, as
    /// `(start, end, kind)`, smallest first.
    fn enclosing(&self, text: &str, change: (usize, usize)) -> Vec<(usize, usize, Kind)> {
        let holds = |(ns, ne): (usize, usize)| -> Option<(usize, usize)> {
            let lo = change.0.min(ns);
            let hi = change.1.max(ne);
            let gap = |a: usize, b: usize| text[a..b].trim().is_empty();
            (gap(lo, ns) && gap(ne, hi) && ns < ne).then_some((lo, hi))
        };
        let mut found: Vec<(usize, usize, Kind)> = Vec::new();
        let mut offer = |r: (usize, usize), k: Kind| found.push((r.0, r.1, k));
        for &e in &self.exprs {
            if let Some(r) = holds(e) {
                let kind = if self.bare.contains(&e) {
                    Kind::Stmts
                } else {
                    Kind::Expr
                };
                offer(r, kind);
            }
        }
        for stmts in &self.blocks {
            for i in 0..stmts.len() {
                for j in i..stmts.len() {
                    if stmts[j].2 {
                        break;
                    }
                    if let Some(r) = holds((stmts[i].0, stmts[j].1)) {
                        offer(r, Kind::Stmts);
                        break;
                    }
                }
            }
        }
        found.sort_by_key(|&(s, e, k)| (e - s, k == Kind::Stmts));
        found
    }
}

/// Byte offset of each line's start, to turn a span's line and character
/// column into a byte offset.
struct LineStarts<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineStarts<'a> {
    fn of(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        LineStarts { text, starts }
    }

    fn offset(&self, lc: proc_macro2::LineColumn) -> Option<usize> {
        let line = *self.starts.get(lc.line.checked_sub(1)?)?;
        let rest = &self.text[line..];
        match rest.char_indices().nth(lc.column) {
            Some((i, _)) => Some(line + i),
            None if rest.chars().count() == lc.column => Some(line + rest.len()),
            None => None,
        }
    }

    fn range(&self, span: proc_macro2::Span) -> Option<(usize, usize)> {
        Some((self.offset(span.start())?, self.offset(span.end())?))
    }
}

struct Collect<'a> {
    offsets: LineStarts<'a>,
    exprs: BTreeSet<(usize, usize)>,
    places: BTreeSet<(usize, usize)>,
    bare: BTreeSet<(usize, usize)>,
    blocks: Vec<Vec<(usize, usize, bool)>>,
}

impl Collect<'_> {
    fn place(&mut self, e: &syn::Expr) {
        if let Some(r) = self.offsets.range(e.span()) {
            self.places.insert(r);
        }
    }
}

impl<'ast> Visit<'ast> for Collect<'_> {
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        if let Some(r) = self.offsets.range(e.span()) {
            self.exprs.insert(r);
        }
        use syn::Expr as E;
        match e {
            E::Reference(r) => self.place(&r.expr),
            E::MethodCall(m) => self.place(&m.receiver),
            E::Field(f) => self.place(&f.base),
            E::Index(i) => self.place(&i.expr),
            E::Assign(a) => self.place(&a.left),
            E::Binary(b) if is_compound_assign(&b.op) => self.place(&b.left),
            E::Match(m) => {
                self.place(&m.expr);
                // An arm's block-like body may omit its comma; wrapped as a
                // block it still may.
                for arm in &m.arms {
                    if let Some(r) = self.offsets.range(arm.body.span()) {
                        self.bare.insert(r);
                    }
                }
            }
            // `else` takes only `if` or a block: its `if` is wrapped instead.
            E::If(i) => {
                if let Some((_, other)) = &i.else_branch {
                    self.place(other);
                }
            }
            // A `let` condition stands only in an `if` or `while`; and its
            // scrutinee may be bound into by reference.
            E::Let(l) => {
                self.place(e);
                self.place(&l.expr);
            }
            E::ForLoop(f) => self.place(&f.expr),
            _ => {}
        }
        syn::visit::visit_expr(self, e);
    }

    // An attribute's arguments are not code a mutant changes at run time.
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    // Nothing evaluated at compile time can read a switch: a `const` or
    // `static` initializer, a `const fn`, an array length. A change there has
    // no node to wrap, and builds alone, instead of costing a build round to
    // find its wrapper does not compile.
    fn visit_item_const(&mut self, _: &'ast syn::ItemConst) {}
    fn visit_item_static(&mut self, _: &'ast syn::ItemStatic) {}
    fn visit_impl_item_const(&mut self, _: &'ast syn::ImplItemConst) {}
    fn visit_trait_item_const(&mut self, _: &'ast syn::TraitItemConst) {}
    fn visit_expr_const(&mut self, _: &'ast syn::ExprConst) {}
    fn visit_type_array(&mut self, _: &'ast syn::TypeArray) {}

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if f.sig.constness.is_none() {
            syn::visit::visit_item_fn(self, f);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if f.sig.constness.is_none() {
            syn::visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_local(&mut self, l: &'ast syn::Local) {
        // `let x = e` moves `e` whole, wrapped or not. Any other pattern may
        // bind into `e` by reference (`ref`) or leave part of it unmoved
        // (`_`, `..`), which a wrapper would turn into a temporary moved and
        // dropped at the end of the statement.
        if let Some(init) = &l.init {
            if !by_value(&l.pat) {
                self.place(&init.expr);
            }
        }
        syn::visit::visit_local(self, l);
    }

    fn visit_block(&mut self, b: &'ast syn::Block) {
        let stmts = b
            .stmts
            .iter()
            .filter_map(|s| {
                if let syn::Stmt::Expr(e, None) = s {
                    if let Some(r) = self.offsets.range(e.span()) {
                        self.bare.insert(r);
                    }
                }
                let (start, end) = self.offsets.range(s.span())?;
                let declares = matches!(s, syn::Stmt::Local(_) | syn::Stmt::Item(_));
                Some((start, end, declares))
            })
            .collect();
        self.blocks.push(stmts);
        syn::visit::visit_block(self, b);
    }
}

/// A pattern that binds its whole value to one name, by value.
fn by_value(p: &syn::Pat) -> bool {
    match p {
        syn::Pat::Ident(i) => i.by_ref.is_none() && i.subpat.is_none(),
        syn::Pat::Type(t) => by_value(&t.pat),
        _ => false,
    }
}

fn is_compound_assign(op: &syn::BinOp) -> bool {
    use syn::BinOp as B;
    matches!(
        op,
        B::AddAssign(_)
            | B::SubAssign(_)
            | B::MulAssign(_)
            | B::DivAssign(_)
            | B::RemAssign(_)
            | B::BitXorAssign(_)
            | B::BitAndAssign(_)
            | B::BitOrAssign(_)
            | B::ShlAssign(_)
            | B::ShrAssign(_)
    )
}

/// Every `file:line` a compiler error points at, `--> path:line:col` lines
/// under an `error` heading, with `path` resolved against `cwd`. `None` when
/// an error carries no location (a linker failure, say): it cannot be placed.
pub fn error_locations(output: &str, cwd: &Path) -> Option<Vec<(PathBuf, usize)>> {
    let mut out = Vec::new();
    let mut in_error = false;
    let mut located = true;
    for line in output.lines() {
        if line.starts_with("error") || line.starts_with("warning") {
            if in_error && !located {
                return None;
            }
            // The closing summaries (cargo's, rustc's, nextest's) name no
            // source location.
            let summary = line.starts_with("error: could not compile")
                || line.starts_with("error: aborting")
                || line.starts_with("error: build failed")
                || line.starts_with("error: command `");
            in_error = line.starts_with("error") && !summary;
            located = !in_error;
            continue;
        }
        if in_error && !located {
            if let Some(loc) = line.trim_start().strip_prefix("--> ") {
                let mut parts = loc.rsplitn(3, ':');
                let (_col, line_no, path) = (parts.next(), parts.next(), parts.next());
                let (Some(n), Some(p)) = (line_no.and_then(|n| n.parse().ok()), path) else {
                    return None;
                };
                out.push((normalize(&cwd.join(p)), n));
                located = true;
            }
        }
    }
    if in_error && !located {
        return None;
    }
    Some(out)
}

/// `path` with `.` and `..` resolved lexically.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The wrapped mutant each error falls in (the innermost wrapper holding its
/// line), or `None` when one falls in none.
pub fn culprits(plan: &Plan, root: &Path, errors: &[(PathBuf, usize)]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for (path, line) in errors {
        let hit = plan
            .wrapped
            .iter()
            .flat_map(|(id, sites)| sites.iter().map(move |s| (id, s)))
            .filter(|(_, (file, first, last))| {
                normalize(&root.join(file)) == *path && (*first..=*last).contains(line)
            })
            .min_by_key(|(_, (_, first, last))| last - first)?;
        if !out.contains(hit.0) {
            out.push(hit.0.clone());
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "schemata_tests.rs"]
mod tests;
