//! The `kb-type` note's reader (ADR-121 D2): org text in, [`KbType`] and its
//! declaration errors out. Reads through mae-org's one parse and its table
//! view, so the editor, the daemon and the browser read a type identically.

use crate::error::{DeclError, DeclErrorKind as E};
use crate::model::*;
use crate::tables::{read_table, schema_rows, Shape};
use mae_org::{Headline, ParseOptions, Span, SyntaxKind, SyntaxNode, Table};

/// A type note as read: the model, and everything wrong with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub ty: KbType,
    pub errors: Vec<DeclError>,
}

/// Read one `kb-type` note. Never panics on any input: what does not fit the
/// declared shape is a located [`DeclError`], and the rest is still read.
pub fn read(text: &str) -> Reading {
    let doc = mae_org::parse(text, &ParseOptions::default());
    let mut errors = Vec::new();
    let whole = Span::of(&doc.syntax());
    let props: Vec<Prop> = doc
        .property_drawer()
        .map(|d| props_of(d.properties()))
        .unwrap_or_default();
    let get = |k: &str| props.iter().find(|p| p.key.eq_ignore_ascii_case(k));
    let mut ty = KbType::default();
    match get("KIND") {
        Some(p) if p.value.eq_ignore_ascii_case("kb-type") => {}
        other => {
            let span = other.map_or(whole, |p| p.span);
            errors.push(DeclError::new(
                E::NotAKbType,
                span,
                "the note's :KIND: is not kb-type",
            ));
            ty.props = props;
            return Reading { ty, errors };
        }
    }
    match get("ID") {
        Some(p) if !p.value.is_empty() => ty.id = p.value.clone(),
        _ => errors.push(DeclError::new(
            E::MissingId,
            whole,
            "a type note needs an :ID:",
        )),
    }
    ty.version = match get("TYPE_VERSION") {
        Some(p) => match p.value.parse::<u32>() {
            Ok(v) if v > 0 => Some(v),
            _ => {
                errors.push(DeclError::new(
                    E::BadVersion,
                    p.span,
                    "not a positive integer",
                ));
                None
            }
        },
        None => {
            errors.push(DeclError::new(
                E::BadVersion,
                whole,
                "a type note needs :TYPE_VERSION:",
            ));
            None
        }
    };
    if let Some(p) = get("MAP") {
        ty.map = match p.value.to_ascii_lowercase().as_str() {
            "in" => Some(MapRole::In),
            "tied" => Some(MapRole::Tied),
            _ => {
                errors.push(DeclError::new(E::BadMap, p.span, "expected in or tied"));
                None
            }
        };
    }
    ty.extends = get("EXTENDS").map_or(Vec::new(), |p| pins(p, &mut errors));
    ty.ties_to = get("TIES_TO").map_or(Vec::new(), |p| pins(p, &mut errors));
    ty.props = props;
    ty.title = doc
        .keywords()
        .find(|k| k.key().eq_ignore_ascii_case("TITLE"))
        .map(|k| k.value());

    // One declaration per top-level headline (D2); a vocabulary's values are
    // its sub-headlines, read with it.
    for h in doc.syntax().children().filter_map(Headline::cast) {
        read_decl(&h, &mut ty, &mut errors);
    }
    duplicates(&ty, &mut errors);
    with_lines(text, &mut errors);
    errors.sort_by_key(|e| (e.span.start, e.kind));
    Reading { ty, errors }
}

/// A misplaced drawer's error says its line: the text there is not where a
/// reader of the note would look for a declaration.
fn with_lines(text: &str, errors: &mut [DeclError]) {
    for e in errors.iter_mut().filter(|e| e.kind == E::MisplacedDrawer) {
        let line = text[..(e.span.start as usize).min(text.len())]
            .matches('\n')
            .count()
            + 1;
        e.detail = format!("line {line}: {}", e.detail);
    }
}

fn props_of(properties: Vec<mae_org::Property>) -> Vec<Prop> {
    properties
        .into_iter()
        .map(|p| Prop {
            span: Span::of(&p.node),
            key: p.key,
            value: p.value,
        })
        .collect()
}

/// `NAME@N …`.
fn pins(p: &Prop, errors: &mut Vec<DeclError>) -> Vec<Pin> {
    p.value
        .split_whitespace()
        .filter_map(|w| {
            let pin = crate::compose::parse_pin(w);
            if pin.is_none() {
                errors.push(DeclError::new(
                    E::BadPin,
                    p.span,
                    format!("{w:?} is not NAME@N"),
                ));
            }
            pin
        })
        .collect()
}

/// A `:PROPERTIES:` drawer in `h`'s own section that is not its property
/// drawer (text comes first), and that holds a line with `key`. Org reads it
/// as a plain drawer; so does this reader, and says so.
fn misplaced_drawer(h: &Headline, key: &str) -> Option<SyntaxNode> {
    let section = h.section()?;
    let has_key = |text: &str| {
        text.lines().any(|l| {
            l.trim_start()
                .to_ascii_uppercase()
                .starts_with(&format!(":{key}:"))
        })
    };
    section.descendants().find(|n| {
        let text = n.text().to_string();
        n.kind() == SyntaxKind::DRAWER
            && text
                .trim_start()
                .to_ascii_uppercase()
                .starts_with(":PROPERTIES:")
            && has_key(&text)
    })
}

fn misplaced(h: &Headline, drawer: &SyntaxNode, what: &str) -> DeclError {
    DeclError::new(
        E::MisplacedDrawer,
        Span::of(drawer),
        format!(
            "the :PROPERTIES: drawer under \"{}\" follows text, so Org reads it as a plain drawer \
             and {what} is not read: move the text after :END:",
            h.title()
        ),
    )
}

fn read_decl(h: &Headline, ty: &mut KbType, errors: &mut Vec<DeclError>) {
    let span = Span::of(h.syntax());
    let Some(drawer) = h.property_drawer() else {
        // Prose: a headline with no drawer declares nothing. A declaration
        // drawer placed after text is refused, never dropped in silence.
        if let Some(d) = misplaced_drawer(h, "DECL") {
            errors.push(misplaced(h, &d, "its declaration"));
        }
        return;
    };
    let props = props_of(drawer.properties());
    let title = h.title();
    let Some(decl_prop) = props.iter().find(|p| p.key.eq_ignore_ascii_case("DECL")) else {
        errors.push(DeclError::new(
            E::MissingDecl,
            span,
            "a headline with properties and no :DECL:",
        ));
        return;
    };
    let class = decl_prop.value.to_ascii_lowercase();
    let (decl_span, decl_value) = (decl_prop.span, decl_prop.value.clone());
    if !["kind", "relation", "check", "view", "test"].contains(&class.as_str()) {
        errors.push(DeclError::new(
            E::UnknownDecl,
            decl_span,
            format!("{decl_value:?} is not kind, relation, check, view or test"),
        ));
        return;
    }
    let name = props
        .iter()
        .find(|p| p.key.eq_ignore_ascii_case("NAME"))
        .map(|p| p.value.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| {
            let rest = title
                .split_once(char::is_whitespace)
                .map(|(_, r)| r.trim())?;
            (!rest.is_empty()).then(|| rest.to_string())
        });
    let Some(name) = name else {
        errors.push(DeclError::new(
            E::MissingName,
            span,
            "no :NAME: and no name in the heading",
        ));
        return;
    };
    let tables = own_tables(h, errors);
    let decl = Decl {
        name,
        props,
        tables,
        span,
    };
    match class.as_str() {
        "kind" => ty.kinds.push(read_kind(decl, h, errors)),
        "relation" => ty.relations.push(read_relation(decl, errors)),
        "check" => ty.checks.push(decl),
        "view" => ty.views.push(decl),
        "test" => ty.tests.push(decl),
        _ => {} // refused above
    }
}

/// The tables in `h`'s own section, never a sub-headline's.
fn own_tables(h: &Headline, errors: &mut Vec<DeclError>) -> Vec<RawTable> {
    let Some(section) = h.section() else {
        return Vec::new();
    };
    section
        .descendants()
        .filter_map(Table::cast)
        .filter_map(|t| read_table(&t, errors))
        .collect()
}

fn read_kind(decl: Decl, h: &Headline, errors: &mut Vec<DeclError>) -> Kind {
    let mut kind = Kind {
        vocabulary: None,
        ordered_facet: false,
        implied_facets: Vec::new(),
        derived_facets: Vec::new(),
        identified_by: Vec::new(),
        includes: Vec::new(),
        state: None,
        properties: Vec::new(),
        field_tables: Vec::new(),
        record_tables: Vec::new(),
        labels: Vec::new(),
        values: Vec::new(),
        decl,
    };
    for p in &kind.decl.props {
        let key = p.key.to_ascii_uppercase();
        match key.as_str() {
            "VOCABULARY" => {
                kind.vocabulary = match p.value.to_ascii_lowercase().as_str() {
                    "open" => Some(Openness::Open),
                    "closed" => Some(Openness::Closed),
                    _ => {
                        errors.push(DeclError::new(
                            E::BadVocabulary,
                            p.span,
                            "expected open or closed",
                        ));
                        None
                    }
                }
            }
            "FACET" => kind.ordered_facet = p.value.eq_ignore_ascii_case("ordered"),
            "IDENTIFIED_BY" => kind.identified_by = identified_by(p, errors),
            "INCLUDES" => kind.includes = words(&p.value),
            "STATE" => {
                let state = p.value.trim();
                if crate::tables::NEVER_CLAIM_KEYS
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(state))
                {
                    errors.push(DeclError::new(
                        E::ReservedClaim,
                        p.span,
                        format!("{state:?} is written by the engine or is a node field"),
                    ));
                } else if !state.is_empty() {
                    kind.state = Some(state.to_string());
                }
            }
            _ => {
                if let Some(f) = key.strip_prefix("DERIVED_FACET_") {
                    kind.derived_facets.push((f.to_string(), p.value.clone()));
                } else if let Some(f) = key.strip_prefix("FACET_") {
                    kind.implied_facets.push((f.to_string(), p.value.clone()));
                }
            }
        }
    }
    kind_tables(&mut kind, errors);
    // ADR-127 D2: the state is hashed apart from the claim, never in both.
    if let Some(state) = kind.state.as_deref() {
        for row in kind.properties.iter().filter(|r| r.claim) {
            if row.key.trim().eq_ignore_ascii_case(state) {
                errors.push(DeclError::new(
                    E::BadClaim,
                    row.span,
                    format!(
                        "{state:?} is this kind's :STATE:, which is hashed apart, never a claim"
                    ),
                ));
            }
        }
    }
    if kind.vocabulary.is_some() {
        for child in h.children() {
            if let Some(v) = vocab_value(&child, errors) {
                kind.values.push(v);
            }
        }
    }
    kind
}

/// A kind's tables: its property schema, field and record tables, labels.
fn kind_tables(kind: &mut Kind, errors: &mut Vec<DeclError>) {
    let tables = std::mem::take(&mut kind.decl.tables);
    for t in &tables {
        match Shape::of(t) {
            Some(Shape::Properties) => {
                if !kind.properties.is_empty() {
                    errors.push(DeclError::new(
                        E::BadTable,
                        t.span,
                        "a second property schema",
                    ));
                }
                kind.properties = schema_rows(t, Shape::Properties, errors);
            }
            Some(shape @ (Shape::Fields | Shape::Records)) => {
                let Some(name) = t.name.clone() else {
                    errors.push(DeclError::new(
                        E::BadTable,
                        t.span,
                        "a field or record table needs #+NAME",
                    ));
                    continue;
                };
                let rows = schema_rows(t, shape, errors);
                let table = SchemaTable {
                    name,
                    rows,
                    span: t.span,
                };
                match shape {
                    Shape::Fields => kind.field_tables.push(table),
                    _ => kind.record_tables.push(table),
                }
            }
            Some(Shape::Labels) => kind.labels = crate::tables::labels(t, errors),
            None => errors.push(DeclError::new(
                E::UnknownTable,
                t.span,
                "the first header cell is not property, field, column, or a labels table's",
            )),
        }
    }
    kind.decl.tables = tables;
}

fn vocab_value(h: &Headline, errors: &mut Vec<DeclError>) -> Option<VocabValue> {
    let span = Span::of(h.syntax());
    if h.property_drawer().is_none() {
        if let Some(d) = misplaced_drawer(h, "ID") {
            errors.push(misplaced(h, &d, "the value"));
            return None;
        }
    }
    let props = h
        .property_drawer()
        .map(|d| props_of(d.properties()))
        .unwrap_or_default();
    let get = |k: &str| props.iter().find(|p| p.key.eq_ignore_ascii_case(k));
    let order = match get("ORDER") {
        Some(p) => match p.value.parse::<i64>() {
            Ok(o) => Some(o),
            Err(_) => {
                errors.push(DeclError::new(E::BadOrder, p.span, "not an integer"));
                None
            }
        },
        None => None,
    };
    let Some(id) = get("ID").map(|p| p.value.clone()).filter(|v| !v.is_empty()) else {
        errors.push(DeclError::new(
            E::ValueWithoutId,
            span,
            "a vocabulary value needs an :ID:",
        ));
        return None;
    };
    Some(VocabValue {
        id,
        label: h.title(),
        order,
        aliases: get("ALIASES").map_or(Vec::new(), |p| aliases(&p.value)),
        span,
    })
}

fn read_relation(decl: Decl, errors: &mut Vec<DeclError>) -> Relation {
    let get = |k: &str| decl.get(k).map(|p| p.value.clone());
    let cardinality = decl.get("CARDINALITY").and_then(|p| {
        let c = cardinality(&p.value);
        if c.is_none() {
            errors.push(DeclError::new(
                E::BadCardinality,
                p.span,
                "expected MIN..MAX or MIN..n",
            ));
        }
        c
    });
    Relation {
        inverse: get("INVERSE").filter(|v| !v.is_empty()),
        domain: words(&get("DOMAIN").unwrap_or_default()),
        range: words(&get("RANGE").unwrap_or_default()),
        rules: words(&get("RULES").unwrap_or_default()),
        cardinality,
        decl,
    }
}

/// `MIN..MAX` or `MIN..n`, with `MIN <= MAX`.
pub(crate) fn cardinality(s: &str) -> Option<Cardinality> {
    let (lo, hi) = s.trim().split_once("..")?;
    let min = lo.trim().parse::<u32>().ok()?;
    let max = match hi.trim() {
        "n" | "N" => None,
        h => Some(h.parse::<u32>().ok().filter(|m| *m >= min)?),
    };
    Some(Cardinality { min, max })
}

/// `(a b) (c)`: one or more parenthesised groups of keys.
fn identified_by(p: &Prop, errors: &mut Vec<DeclError>) -> Vec<Vec<String>> {
    let mut groups = Vec::new();
    let mut rest = p.value.trim();
    while !rest.is_empty() {
        let parsed = rest
            .strip_prefix('(')
            .and_then(|r| r.split_once(')'))
            .map(|(inside, after)| (words(inside), after.trim_start()));
        match parsed {
            Some((keys, after)) if !keys.is_empty() => {
                groups.push(keys);
                rest = after;
            }
            _ => {
                errors.push(DeclError::new(
                    E::BadIdentifiedBy,
                    p.span,
                    "expected (key …) groups",
                ));
                return Vec::new();
            }
        }
    }
    groups
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

/// `:ALIASES:` as org-roam writes it: words, or `"quoted phrases"`.
pub(crate) fn aliases(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            let (a, after) = r.split_once('"').unwrap_or((r, ""));
            if !a.trim().is_empty() {
                out.push(a.trim().to_string());
            }
            rest = after.trim_start();
        } else {
            let (a, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            out.push(a.to_string());
            rest = after.trim_start();
        }
    }
    out
}

/// Two declarations of one class with one match key (ADR-114 D3). Kinds and
/// vocabularies share one namespace: a vocabulary is a kind.
fn duplicates(ty: &KbType, errors: &mut Vec<DeclError>) {
    let classes: [Vec<&Decl>; 5] = [
        ty.kinds.iter().map(|k| &k.decl).collect(),
        ty.relations.iter().map(|r| &r.decl).collect(),
        ty.checks.iter().collect(),
        ty.views.iter().collect(),
        ty.tests.iter().collect(),
    ];
    for decls in classes {
        let mut seen: std::collections::HashMap<String, &Decl> = Default::default();
        for d in decls {
            if let Some(first) = seen.insert(mae_names::fold_key(&d.name), d) {
                errors.push(DeclError::new(
                    E::DuplicateName,
                    d.span,
                    format!("{:?} is declared twice (also {:?})", d.name, first.name),
                ));
            }
        }
    }
}
