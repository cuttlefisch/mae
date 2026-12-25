//! Composition (ADR-121 D3): a KB's type notes, with every type they extend,
//! as one schema.
//!
//! - `:EXTENDS: native:NAME@N` pins a native type from the catalog compiled
//!   into this binary; `:EXTENDS: type:X@N` pins another type note in the KB,
//!   whose `:TYPE_VERSION:` must be N. A pin that resolves to nothing is a
//!   declaration error: nothing falls back to another version or to no type.
//! - Extending adds declarations. Overriding an inherited one is an explicit
//!   `:REPLACES: PIN` on the overriding declaration, naming the extended type
//!   whose declaration it replaces, and is reported.
//! - Two types declaring one name of one class, neither replacing the other,
//!   is a clash: the name resolves to nothing (ADR-114 D3), never to the
//!   first one read.
//!
//! A composition with any error refuses the KB's type features, and its
//! errors say why. The schema is still built, best effort, for the report.

use crate::error::{DeclError, DeclErrorKind as E};
use crate::model::*;
use crate::read::{read, Reading};
use mae_org::Span;
use std::collections::{BTreeSet, HashMap, HashSet};

/// One frozen native type version (D3, ADR-114 D5's rule): its text is a
/// `kb-type` note with `:ID: native:NAME` and `:TYPE_VERSION: N`. A release
/// that changes a native type adds an entry and never edits one.
#[derive(Debug, Clone, Copy)]
pub struct NativeType {
    pub name: &'static str,
    pub version: u32,
    pub text: &'static str,
}

/// The catalog compiled into this binary.
///
/// Empty: the first native type's content is decided by ADR-121's structure
/// experiment, and a version cannot be frozen before its content is. Until an
/// entry lands, every `native:` pin is [`E::UnknownPin`].
pub static NATIVE_CATALOG: &[NativeType] = &[];

/// The namespace native types own; a KB's own type note cannot take it.
pub const NATIVE_PREFIX: &str = "native:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeclClass {
    Kind,
    Relation,
    Check,
    View,
    Test,
}

/// A declaration, with the type it came from (a note's `:ID:`, or
/// `native:NAME@N`).
#[derive(Debug, Clone, PartialEq)]
pub struct Sourced<T> {
    pub source: String,
    pub item: T,
}

/// An inherited declaration overridden through `:REPLACES:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub class: DeclClass,
    pub name: String,
    pub by: String,
    pub replaced: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Schema {
    pub kinds: Vec<Sourced<Kind>>,
    pub relations: Vec<Sourced<Relation>>,
    pub checks: Vec<Sourced<Decl>>,
    pub views: Vec<Sourced<Decl>>,
    pub tests: Vec<Sourced<Decl>>,
    pub replaced: Vec<Replacement>,
    /// Names that clash, by match key: each resolves to nothing.
    pub ambiguous: Vec<(DeclClass, String)>,
}

/// A declaration error, and the type note (or native type) it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeError {
    pub source: String,
    pub error: DeclError,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Composition {
    pub schema: Schema,
    pub errors: Vec<ComposeError>,
}

/// What a name resolves to in a schema.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NameMatch<'a, T> {
    Found(&'a Sourced<T>),
    Ambiguous,
    Unknown,
}

impl Composition {
    /// Type features are refused for the KB (D3), and [`Self::errors`] says why.
    pub fn refused(&self) -> bool {
        !self.errors.is_empty()
    }

    pub fn kind(&self, name: &str) -> NameMatch<'_, Kind> {
        lookup(
            &self.schema.kinds,
            &self.schema.ambiguous,
            DeclClass::Kind,
            name,
            |k| &k.decl,
        )
    }

    pub fn relation(&self, name: &str) -> NameMatch<'_, Relation> {
        lookup(
            &self.schema.relations,
            &self.schema.ambiguous,
            DeclClass::Relation,
            name,
            |r| &r.decl,
        )
    }
}

pub(crate) fn lookup<'a, T>(
    items: &'a [Sourced<T>],
    ambiguous: &[(DeclClass, String)],
    class: DeclClass,
    name: &str,
    decl: impl Fn(&T) -> &Decl,
) -> NameMatch<'a, T> {
    let key = mae_names::fold_key(name.trim());
    if ambiguous.iter().any(|(c, k)| *c == class && *k == key) {
        return NameMatch::Ambiguous;
    }
    match items
        .iter()
        .find(|s| mae_names::fold_key(&decl(&s.item).name) == key)
    {
        Some(s) => NameMatch::Found(s),
        None => NameMatch::Unknown,
    }
}

/// A kind and everything it `:INCLUDES:` (ADR-127 D2).
#[derive(Debug)]
pub struct Included<'a> {
    /// The kind itself, then every kind it includes, directly or not.
    pub kinds: Vec<&'a Kind>,
    /// The `:STATE:` keys in force, lower-cased: the closest declaration on
    /// each `:INCLUDES:` path wins, so what a kind with a `:STATE:` includes
    /// adds none. More than one is a disagreement.
    pub states: BTreeSet<String>,
}

/// [`Included`] for `root`, with `resolve` naming the included kinds. Each
/// kind is visited once, so an include cycle ends.
pub fn included<'a>(
    root: &'a Kind,
    mut resolve: impl FnMut(&str) -> Option<&'a Kind>,
) -> Included<'a> {
    let key = |k: &Kind| mae_names::fold_key(k.decl.name.trim());
    let mut kinds = Vec::new();
    let mut states = BTreeSet::new();
    let mut seen = HashSet::new();
    // First the kinds reached without passing a `:STATE:`, whose states
    // count; then what lies behind one.
    let mut open = vec![root];
    let mut shadowed = Vec::new();
    while let Some(k) = open.pop() {
        if !seen.insert(key(k)) {
            continue;
        }
        kinds.push(k);
        let next = match k.state.as_deref() {
            Some(s) => {
                states.insert(s.trim().to_ascii_lowercase());
                &mut shadowed
            }
            None => &mut open,
        };
        next.extend(k.includes.iter().filter_map(|n| resolve(n)));
    }
    while let Some(k) = shadowed.pop() {
        if seen.insert(key(k)) {
            kinds.push(k);
            shadowed.extend(k.includes.iter().filter_map(|n| resolve(n)));
        }
    }
    Included { kinds, states }
}

/// Compose a KB's type notes (`notes`, as read) over `natives`.
///
/// `context` holds the types of the KBs this KB's types tie to or are tied
/// from (D10, D16), as the caller resolves them under access. They are never
/// merged: a name a context type declares resolves, so the map's `covers`
/// may name the tied type's `procedure`, but contributes nothing else.
pub fn compose(notes: &[Reading], context: &[Reading], natives: &[NativeType]) -> Composition {
    let mut errors = Vec::new();
    let units = Units::gather(notes, natives, &mut errors);
    let schema = merge(&units, &mut errors);
    crate::refs::check(&schema, &units, context, &mut errors);
    errors.sort_by(|a, b| {
        (&a.source, a.error.span.start, a.error.kind).cmp(&(
            &b.source,
            b.error.span.start,
            b.error.kind,
        ))
    });
    Composition { schema, errors }
}

/// One type taking part: a KB note or a native type it pins.
pub(crate) struct Unit {
    pub source: String,
    pub ty: KbType,
    /// Every type this one extends, directly or not, by source.
    pub ancestors: HashSet<String>,
    /// A KB note (D16's map declaration is checked on these).
    pub note: bool,
}

struct Units<'a> {
    list: Vec<Unit>,
    at: HashMap<String, usize>,
    notes: HashMap<String, &'a KbType>,
    natives: &'a [NativeType],
    /// For each note, every note it reaches through `:EXTENDS:`.
    reach: HashMap<String, HashSet<String>>,
}

impl<'a> Units<'a> {
    fn gather(
        notes: &'a [Reading],
        natives: &'a [NativeType],
        errors: &mut Vec<ComposeError>,
    ) -> Vec<Unit> {
        let mut u = Units {
            list: Vec::new(),
            at: HashMap::new(),
            notes: HashMap::new(),
            natives,
            reach: HashMap::new(),
        };
        let mut count: HashMap<&str, usize> = HashMap::new();
        for r in notes {
            *count.entry(r.ty.id.as_str()).or_default() += 1;
        }
        for r in notes {
            u.admit_note(r, count[r.ty.id.as_str()] > 1, errors);
        }
        u.cycles(errors);
        let ids: Vec<String> = notes.iter().map(|r| r.ty.id.clone()).collect();
        for id in ids {
            if u.notes.contains_key(&id) && !u.at.contains_key(&id) {
                u.visit(&id, &mut Vec::new(), errors);
            }
        }
        for u in &mut u.list {
            u.note = notes.iter().any(|r| r.ty.id == u.source);
        }
        u.list
    }

    /// Record a note's own read errors and claim its id. A duplicated id is
    /// claimed by none of its notes: a tie, never the first or last read.
    fn admit_note(&mut self, r: &'a Reading, duplicated: bool, errors: &mut Vec<ComposeError>) {
        let source = if r.ty.id.is_empty() {
            "?".to_string()
        } else {
            r.ty.id.clone()
        };
        errors.extend(r.errors.iter().map(|e| ComposeError {
            source: source.clone(),
            error: e.clone(),
        }));
        if r.ty.id.is_empty() {
            return;
        }
        let span = prop_span(&r.ty, "ID");
        if r.ty.id.starts_with(NATIVE_PREFIX) {
            errors.push(err(
                &source,
                E::ReservedName,
                span,
                "native: names are the catalog's",
            ));
        } else if duplicated {
            errors.push(err(
                &source,
                E::DuplicateTypeId,
                span,
                "another type note has this :ID:",
            ));
        } else {
            self.notes.insert(r.ty.id.clone(), &r.ty);
        }
    }

    /// The notes each note reaches, and an error on every note in a cycle.
    /// Decided over the whole graph, so which note is blamed and which edge
    /// is dropped never depends on where a walk starts.
    fn cycles(&mut self, errors: &mut Vec<ComposeError>) {
        let edges = |id: &str| -> Vec<String> {
            self.notes[id]
                .extends
                .iter()
                .filter(|p| {
                    self.notes
                        .get(&p.name)
                        .is_some_and(|t| t.version == Some(p.version))
                })
                .map(|p| p.name.clone())
                .collect()
        };
        let mut reach = HashMap::new();
        for id in self.notes.keys() {
            let mut seen: HashSet<String> = HashSet::new();
            let mut todo = edges(id);
            while let Some(n) = todo.pop() {
                if seen.insert(n.clone()) {
                    todo.extend(edges(&n));
                }
            }
            reach.insert(id.clone(), seen);
        }
        let mut ids: Vec<&String> = self.notes.keys().collect();
        ids.sort();
        for id in ids {
            if reach[id].contains(id) {
                let mut cycle: Vec<&str> = reach[id]
                    .iter()
                    .filter(|m| reach[*m].contains(id))
                    .map(String::as_str)
                    .collect();
                cycle.sort_unstable();
                let detail = format!("extends itself through {}", cycle.join(", "));
                errors.push(err(
                    id,
                    E::ExtendsCycle,
                    prop_span(self.notes[id], "EXTENDS"),
                    detail,
                ));
            }
        }
        self.reach = reach;
    }

    /// Whether the edge `from` → `to` lies on a cycle (it is then dropped).
    fn in_cycle(&self, from: &str, to: &str) -> bool {
        from == to || self.reach.get(to).is_some_and(|r| r.contains(from))
    }

    /// Admit the type `source` names and, first, everything it extends.
    /// `stack` holds the types being admitted, to find a cycle.
    fn visit(
        &mut self,
        source: &str,
        stack: &mut Vec<String>,
        errors: &mut Vec<ComposeError>,
    ) -> Option<usize> {
        if let Some(&i) = self.at.get(source) {
            return Some(i);
        }
        let ty = self.load(source, errors)?;
        stack.push(source.to_string());
        let mut ancestors = HashSet::new();
        for pin in &ty.extends {
            let target = pin_source(pin);
            if self.in_cycle(source, &target) {
                continue; // reported once per note in the cycle
            }
            if source.starts_with(NATIVE_PREFIX) && !target.starts_with(NATIVE_PREFIX) {
                let detail = format!("a native type pins only native types, not {target}");
                errors.push(err(
                    source,
                    E::UnknownPin,
                    prop_span(&ty, "EXTENDS"),
                    detail,
                ));
                continue;
            }
            if stack.contains(&target) {
                let detail = format!("{target} extends {source}, so this is a cycle");
                errors.push(err(
                    source,
                    E::ExtendsCycle,
                    prop_span(&ty, "EXTENDS"),
                    detail,
                ));
                continue;
            }
            match self.resolve_pin(pin, &target) {
                Ok(()) => {
                    if let Some(i) = self.visit(&target, stack, errors) {
                        ancestors.insert(target);
                        ancestors.extend(self.list[i].ancestors.iter().cloned());
                    }
                }
                Err(detail) => errors.push(err(
                    source,
                    E::UnknownPin,
                    prop_span(&ty, "EXTENDS"),
                    detail,
                )),
            }
        }
        stack.pop();
        self.list.push(Unit {
            source: source.to_string(),
            ty,
            ancestors,
            note: false,
        });
        self.at.insert(source.to_string(), self.list.len() - 1);
        Some(self.list.len() - 1)
    }

    /// Whether `pin` names a type this KB or this binary has.
    fn resolve_pin(&self, pin: &Pin, target: &str) -> Result<(), String> {
        if let Some(name) = pin.name.strip_prefix(NATIVE_PREFIX) {
            return match self
                .natives
                .iter()
                .find(|n| n.name == name && n.version == pin.version)
            {
                Some(_) => Ok(()),
                None => Err(format!("this binary has no {target}")),
            };
        }
        match self.notes.get(&pin.name) {
            Some(t) if t.version == Some(pin.version) => Ok(()),
            Some(t) => Err(format!(
                "{} is at version {}, not {}",
                pin.name,
                t.version.map_or("?".to_string(), |v| v.to_string()),
                pin.version
            )),
            None => Err(format!("this KB has no type {}", pin.name)),
        }
    }

    /// A KB note as read, or a native type read from the catalog's text.
    fn load(&self, source: &str, errors: &mut Vec<ComposeError>) -> Option<KbType> {
        if let Some(t) = self.notes.get(source) {
            return Some((*t).clone());
        }
        let (name, version) = source.strip_prefix(NATIVE_PREFIX)?.rsplit_once('@')?;
        let native = self
            .natives
            .iter()
            .find(|n| n.name == name && version.parse() == Ok(n.version))?;
        let Reading {
            ty,
            errors: read_errors,
        } = read(native.text);
        errors.extend(read_errors.into_iter().map(|e| ComposeError {
            source: source.to_string(),
            error: e,
        }));
        if ty.id != format!("{NATIVE_PREFIX}{name}") || ty.version != Some(native.version) {
            let detail = format!(
                "the catalog's {source} holds {:?} at {:?}",
                ty.id, ty.version
            );
            errors.push(err(source, E::UnknownPin, prop_span(&ty, "ID"), detail));
        }
        Some(ty)
    }
}

/// The source a pin names: a native type's `native:NAME@N`, or a note's id.
pub(crate) fn pin_source(pin: &Pin) -> String {
    if pin.name.starts_with(NATIVE_PREFIX) {
        format!("{}@{}", pin.name, pin.version)
    } else {
        pin.name.clone()
    }
}

pub(crate) fn prop_span(ty: &KbType, key: &str) -> Span {
    ty.props
        .iter()
        .find(|p| p.key.eq_ignore_ascii_case(key))
        .map_or(Span { start: 0, end: 0 }, |p| p.span)
}

pub(crate) fn err(source: &str, kind: E, span: Span, detail: impl Into<String>) -> ComposeError {
    ComposeError {
        source: source.to_string(),
        error: DeclError::new(kind, span, detail),
    }
}

/// `NAME@N`, N a positive integer.
pub(crate) fn parse_pin(w: &str) -> Option<Pin> {
    let (name, v) = w.rsplit_once('@')?;
    let version = v.parse::<u32>().ok().filter(|v| *v > 0)?;
    (!name.is_empty()).then(|| Pin {
        name: name.to_string(),
        version,
    })
}

fn merge(units: &[Unit], errors: &mut Vec<ComposeError>) -> Schema {
    let mut s = Schema::default();
    let kinds = merge_class(
        units,
        DeclClass::Kind,
        |t| &t.kinds,
        |k| &k.decl,
        &mut s,
        errors,
    );
    let relations = merge_class(
        units,
        DeclClass::Relation,
        |t| &t.relations,
        |r| &r.decl,
        &mut s,
        errors,
    );
    let checks = merge_class(
        units,
        DeclClass::Check,
        |t| &t.checks,
        |d| d,
        &mut s,
        errors,
    );
    let views = merge_class(units, DeclClass::View, |t| &t.views, |d| d, &mut s, errors);
    let tests = merge_class(units, DeclClass::Test, |t| &t.tests, |d| d, &mut s, errors);
    Schema {
        kinds,
        relations,
        checks,
        views,
        tests,
        ..s
    }
}

/// One class's declarations across every unit: one winner per match key, or
/// none when the key clashes.
fn merge_class<T: Clone>(
    units: &[Unit],
    class: DeclClass,
    items: impl Fn(&KbType) -> &Vec<T>,
    decl: impl Fn(&T) -> &Decl,
    schema: &mut Schema,
    errors: &mut Vec<ComposeError>,
) -> Vec<Sourced<T>> {
    let mut groups: Vec<(String, Vec<(usize, &T)>)> = Vec::new();
    for (u, unit) in units.iter().enumerate() {
        for item in items(&unit.ty) {
            let key = mae_names::fold_key(&decl(item).name);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, members)) => members.push((u, item)),
                None => groups.push((key, vec![(u, item)])),
            }
        }
    }
    let mut out = Vec::new();
    for (key, members) in groups {
        let remaining = replace(units, class, &members, &decl, schema, errors);
        match remaining.as_slice() {
            [(u, item)] => out.push(Sourced {
                source: units[*u].source.clone(),
                item: (*item).clone(),
            }),
            _ => {
                clash(units, &remaining, &decl, errors);
                schema.ambiguous.push((class, key));
            }
        }
    }
    out
}

/// Drop the members another member validly `:REPLACES:`, reporting each
/// replacement and each `:REPLACES:` that replaces nothing.
fn replace<'m, T>(
    units: &[Unit],
    class: DeclClass,
    members: &[(usize, &'m T)],
    decl: &impl Fn(&T) -> &Decl,
    schema: &mut Schema,
    errors: &mut Vec<ComposeError>,
) -> Vec<(usize, &'m T)> {
    let mut gone = HashSet::new();
    for &(u, item) in members {
        let d = decl(item);
        let Some(p) = d.get("REPLACES") else { continue };
        let target = parse_pin(p.value.trim()).map(|pin| pin_source(&pin));
        let target = target.unwrap_or_else(|| p.value.trim().to_string());
        let hit = members
            .iter()
            .position(|&(v, _)| units[v].source == target && units[u].ancestors.contains(&target));
        match hit {
            Some(i) => {
                gone.insert(i);
                schema.replaced.push(Replacement {
                    class,
                    name: d.name.clone(),
                    by: units[u].source.clone(),
                    replaced: target,
                });
            }
            None => errors.push(err(
                &units[u].source,
                E::ReplacesNothing,
                p.span,
                format!(
                    "no type this one extends, named {target:?}, declares {:?}",
                    d.name
                ),
            )),
        }
    }
    members
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, m)| *m)
        .collect()
}

/// Report a clash on every declaration in it, unless they all come from one
/// note (the reader already reported that as a duplicate).
fn clash<T>(
    units: &[Unit],
    members: &[(usize, &T)],
    decl: &impl Fn(&T) -> &Decl,
    errors: &mut Vec<ComposeError>,
) {
    let sources: HashSet<&str> = members
        .iter()
        .map(|(u, _)| units[*u].source.as_str())
        .collect();
    if sources.len() < 2 {
        return;
    }
    let mut all: Vec<&str> = sources.into_iter().collect();
    all.sort_unstable();
    for (u, item) in members {
        let d = decl(item);
        errors.push(err(
            &units[*u].source,
            E::NameClash,
            d.span,
            format!(
                "{:?} is declared by {}, and none replaces the others",
                d.name,
                all.join(", ")
            ),
        ));
    }
}
