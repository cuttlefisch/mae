//! A type note's tables (ADR-121 D2, D4): read through mae-org's table view,
//! rows ragged as written. A missing cell is absent and an empty one is "",
//! so a row shorter or longer than its header is reported, never padded or
//! cut. Org's special rows and `table.el` tables are refused.

use crate::error::{DeclError, DeclErrorKind as E};
use crate::model::*;
use mae_org::{Span, Table};

/// A table as written, or `None` (with an error) when it is no org table.
pub(crate) fn read_table(t: &Table, errors: &mut Vec<DeclError>) -> Option<RawTable> {
    let span = t.span();
    if t.is_table_el() {
        errors.push(DeclError::new(
            E::TableEl,
            span,
            "a table.el table is not read",
        ));
        return None;
    }
    let cells = |row: &mae_org::TableRow| -> Vec<Cell> {
        row.cells()
            .into_iter()
            .map(|c| Cell {
                text: c.value(),
                span: c.span,
            })
            .collect()
    };
    let Some(header) = t.header() else {
        errors.push(DeclError::new(
            E::MissingHeader,
            span,
            "a header row followed by a rule",
        ));
        return None;
    };
    let mut rows = Vec::new();
    for row in t.body() {
        if let Some(m) = row.mark() {
            errors.push(DeclError::new(
                E::SpecialRow,
                row.span(),
                format!("special row {m:?}"),
            ));
            continue;
        }
        rows.push(cells(&row));
    }
    Some(RawTable {
        name: t.name(),
        header: cells(&header),
        rows,
        span,
    })
}

/// What a table is, by its first header cell (D4, D5.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `property | …`: a kind's property schema.
    Properties,
    /// `field | …`: more fields of the note.
    Fields,
    /// `column | …`: repeated records with typed columns.
    Records,
    /// `property | lang | label | help`, or `#+NAME: labels`.
    Labels,
}

impl Shape {
    pub(crate) fn of(t: &RawTable) -> Option<Shape> {
        let first = t.header.first().map(|c| c.text.to_ascii_lowercase());
        let labels_header = t.header.iter().any(|c| c.text.eq_ignore_ascii_case("lang"));
        if t.name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case("labels"))
            || labels_header
        {
            return Some(Shape::Labels);
        }
        match first.as_deref() {
            Some("property") => Some(Shape::Properties),
            Some("field") => Some(Shape::Fields),
            Some("column") => Some(Shape::Records),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Shape::Properties | Shape::Labels => "property",
            Shape::Fields => "field",
            Shape::Records => "column",
        }
    }

    fn columns(self) -> &'static [&'static str] {
        match self {
            Shape::Labels => &["property", "lang", "label", "help"],
            Shape::Properties => &[
                "property",
                "required",
                "value",
                "location",
                "form",
                "separator",
                "claim",
            ],
            Shape::Fields => &[
                "field",
                "required",
                "value",
                "location",
                "form",
                "separator",
            ],
            Shape::Records => &["column", "required", "value", "form", "separator"],
        }
    }

    fn needed(self) -> &'static [&'static str] {
        match self {
            Shape::Labels => &["property", "lang", "label"],
            Shape::Properties => &["property", "required", "value"],
            Shape::Fields => &["field", "required", "value"],
            Shape::Records => &["column", "required", "value"],
        }
    }
}

/// The header's column index for each name, reporting unknown, repeated and
/// missing columns.
fn column_index(
    t: &RawTable,
    shape: Shape,
    errors: &mut Vec<DeclError>,
) -> Option<std::collections::HashMap<&'static str, usize>> {
    let mut at = std::collections::HashMap::new();
    for (i, c) in t.header.iter().enumerate() {
        let name = c.text.to_ascii_lowercase();
        match shape.columns().iter().find(|k| **k == name) {
            Some(k) if !at.contains_key(k) => {
                at.insert(*k, i);
            }
            _ => errors.push(DeclError::new(
                E::UnknownColumn,
                c.span,
                format!(
                    "{:?} is not a column of this table, or is written twice",
                    c.text
                ),
            )),
        }
    }
    let missing: Vec<&str> = shape
        .needed()
        .iter()
        .copied()
        .filter(|k| !at.contains_key(k))
        .collect();
    if !missing.is_empty() {
        errors.push(DeclError::new(
            E::MissingColumn,
            t.span,
            format!("missing {missing:?}"),
        ));
        return None;
    }
    Some(at)
}

/// The cell under column `i`, reporting a short row when it was needed.
fn cell(row: &[Cell], i: Option<usize>) -> Option<&Cell> {
    i.and_then(|i| row.get(i))
}

fn row_span(row: &[Cell], table: Span) -> Span {
    match (row.first(), row.last()) {
        (Some(a), Some(b)) => Span {
            start: a.span.start,
            end: b.span.end,
        },
        _ => table,
    }
}

/// A property schema, field table or record table's rows.
pub(crate) fn schema_rows(
    t: &RawTable,
    shape: Shape,
    errors: &mut Vec<DeclError>,
) -> Vec<PropertyRow> {
    let Some(at) = column_index(t, shape, errors) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in &t.rows {
        let span = row_span(row, t.span);
        if row.len() > t.header.len() {
            errors.push(DeclError::new(
                E::ExtraCell,
                span,
                "more cells than the header",
            ));
        }
        let get = |k: &str| cell(row, at.get(k).copied());
        let (Some(key), Some(req), Some(val)) = (get(shape.key()), get("required"), get("value"))
        else {
            errors.push(DeclError::new(
                E::MissingCell,
                span,
                "a needed cell is missing",
            ));
            continue;
        };
        let required = match req.text.to_ascii_lowercase().as_str() {
            "yes" => true,
            "no" => false,
            _ => {
                errors.push(DeclError::new(
                    E::BadRequired,
                    req.span,
                    "expected yes or no",
                ));
                continue;
            }
        };
        let Some(value) = value_type(&val.text) else {
            errors.push(DeclError::new(
                E::UnknownValueType,
                val.span,
                format!("{:?} is not a value type", val.text),
            ));
            continue;
        };
        let opt = |k: &str| get(k).map(|c| c.text.clone()).filter(|v| !v.is_empty());
        let location = opt("location");
        let Some(claim) = claim_cell(get("claim"), &key.text, location.as_deref(), errors) else {
            continue;
        };
        out.push(PropertyRow {
            key: key.text.clone(),
            required,
            value,
            location,
            form: opt("form"),
            separator: opt("separator"),
            claim,
            span,
        });
    }
    out
}

/// Keys that are never claim-bearing (ADR-127 D2): node fields, and what the
/// engine itself writes into a drawer (the review trace, access stamps, the
/// activity hash). Compared ignoring ASCII case, as drawer keys are (D4).
/// A row that declares one `claim: yes` is [`E::ReservedClaim`]: stamping a
/// review must never move the hash other notes compare against.
pub const NEVER_CLAIM_KEYS: &[&str] = &[
    "id",
    "custom_id",
    "kind",
    "aliases",
    "link-checked",
    "last-accessed",
    "hash",
];

/// The `claim` cell of a property row: `yes`, `no`, or absent/empty (`no`).
/// `None` (with an error) for any other text, for `yes` on a key the engine
/// writes, and for `yes` on a property that is not in the drawer.
fn claim_cell(
    cell: Option<&Cell>,
    key: &str,
    location: Option<&str>,
    errors: &mut Vec<DeclError>,
) -> Option<bool> {
    let Some(c) = cell else {
        return Some(false);
    };
    match c.text.to_ascii_lowercase().as_str() {
        "" | "no" => Some(false),
        "yes"
            if NEVER_CLAIM_KEYS
                .iter()
                .any(|k| k.eq_ignore_ascii_case(key.trim())) =>
        {
            errors.push(DeclError::new(
                E::ReservedClaim,
                c.span,
                format!("{key:?} is written by the engine or is a node field, never a claim"),
            ));
            None
        }
        "yes" if location.is_some_and(|l| !l.eq_ignore_ascii_case("drawer")) => {
            errors.push(DeclError::new(
                E::BadClaim,
                c.span,
                "only a drawer property is a claim; a table field is body text",
            ));
            None
        }
        "yes" => Some(true),
        _ => {
            errors.push(DeclError::new(E::BadClaim, c.span, "expected yes or no"));
            None
        }
    }
}

pub(crate) fn labels(t: &RawTable, errors: &mut Vec<DeclError>) -> Vec<Label> {
    let Some(at) = column_index(t, Shape::Labels, errors) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in &t.rows {
        let span = row_span(row, t.span);
        if row.len() > t.header.len() {
            errors.push(DeclError::new(
                E::ExtraCell,
                span,
                "more cells than the header",
            ));
        }
        let get = |k: &str| cell(row, at.get(k).copied()).map(|c| c.text.clone());
        let (Some(property), Some(lang), Some(label)) =
            (get("property"), get("lang"), get("label"))
        else {
            errors.push(DeclError::new(
                E::MissingCell,
                span,
                "a needed cell is missing",
            ));
            continue;
        };
        out.push(Label {
            property,
            lang,
            label,
            help: get("help").unwrap_or_default(),
        });
    }
    out
}

/// A value type as written (D4).
pub fn value_type(s: &str) -> Option<ValueType> {
    let s = s.trim();
    let call = |name: &str| {
        s.strip_prefix(name)
            .and_then(|r| r.strip_prefix('('))
            .and_then(|r| r.strip_suffix(')'))
    };
    if let Some(p) = call("pattern") {
        return (!p.is_empty()).then(|| ValueType::Pattern(p.to_string()));
    }
    if let Some(r) = call("ref") {
        let kinds: Vec<String> = r.split_whitespace().map(str::to_string).collect();
        return (!kinds.is_empty()).then_some(ValueType::Ref(kinds));
    }
    match s.to_ascii_lowercase().as_str() {
        "string" => Some(ValueType::String),
        "int" => Some(ValueType::Int),
        "date" => Some(ValueType::Date),
        "bool" => Some(ValueType::Bool),
        "record-id" => Some(ValueType::RecordId),
        _ => None,
    }
}
