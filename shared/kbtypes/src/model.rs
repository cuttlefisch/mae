//! What a `kb-type` note declares (ADR-121 D2–D5), as read. Names are kept as
//! written; nothing here is resolved against another type (composition, D14,
//! does that), and nothing is evaluated.

use mae_org::Span;

/// A property as written in a drawer: key as written, value, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prop {
    pub key: String,
    pub value: String,
    pub span: Span,
}

/// One `kb-type` note.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KbType {
    /// The note's `:ID:` (`type:shop-map`).
    pub id: String,
    /// `:TYPE_VERSION:`, a positive integer (D11: versions are immutable).
    pub version: Option<u32>,
    /// The note's `#+title:`, when it has one.
    pub title: Option<String>,
    /// `:MAP:` (D16): `in`, `tied`, or absent.
    pub map: Option<MapRole>,
    /// `:EXTENDS:` and `:TIES_TO:` pins, `NAME@N`.
    pub extends: Vec<Pin>,
    pub ties_to: Vec<Pin>,
    /// Every file-level property, in order, as written.
    pub props: Vec<Prop>,
    pub kinds: Vec<Kind>,
    pub relations: Vec<Relation>,
    /// Checks, views and tests: read for shape here, compiled later (T3, D7, D13).
    pub checks: Vec<Decl>,
    pub views: Vec<Decl>,
    pub tests: Vec<Decl>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapRole {
    In,
    Tied,
}

/// A pinned type version, `NAME@N` (`native:service-map@1`, `type:shop-map@1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub name: String,
    pub version: u32,
}

/// A declaration's shared part: its name, its drawer, its tables, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub name: String,
    pub props: Vec<Prop>,
    pub tables: Vec<RawTable>,
    /// The whole headline (heading line to the end of its subtree).
    pub span: Span,
}

impl Decl {
    /// The first property `key` names, compared ignoring ASCII case (drawer
    /// keys are ASCII, D4).
    pub fn get(&self, key: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.key.eq_ignore_ascii_case(key))
    }
}

/// A table as written: its `#+NAME`, header cells, body rows (ragged, as
/// written; a missing cell is absent, an empty one is ""), and where.
#[derive(Debug, Clone, PartialEq)]
pub struct RawTable {
    pub name: Option<String>,
    pub header: Vec<Cell>,
    pub rows: Vec<Vec<Cell>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The cell's value, `\vert` read as `|`.
    pub text: String,
    pub span: Span,
}

/// A kind (D4), or a vocabulary, which is a kind whose values are nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct Kind {
    pub decl: Decl,
    /// `:VOCABULARY:` `open` or `closed`; `None` for a plain kind.
    pub vocabulary: Option<Openness>,
    /// `:FACET: ordered` marks a vocabulary as an ordered facet.
    pub ordered_facet: bool,
    /// `:FACET_<F>: value` (implied, D4), keyed by the facet as written.
    pub implied_facets: Vec<(String, String)>,
    /// `:DERIVED_FACET_<F>: relation`.
    pub derived_facets: Vec<(String, String)>,
    /// `:IDENTIFIED_BY: (a b) (c)`: alternative key tuples (D6 identity).
    pub identified_by: Vec<Vec<String>>,
    /// `:INCLUDES:` other kinds whose property schema this one copies.
    pub includes: Vec<String>,
    /// `:STATE:` (ADR-127 D2): the property that holds an item's state (a
    /// task's progress, a question's answer status). Hashed apart from the
    /// claim (the state hash), so a status word moving marks only what is
    /// declared to depend on state.
    pub state: Option<String>,
    /// The property schema, in display order (row order is display order).
    pub properties: Vec<PropertyRow>,
    /// Named field tables (`field | …`) and record tables (`column | …`).
    pub field_tables: Vec<SchemaTable>,
    pub record_tables: Vec<SchemaTable>,
    /// The `labels` table: `property | lang | label | help`.
    pub labels: Vec<Label>,
    /// A vocabulary's values: its child headlines that carry an `:ID:`.
    pub values: Vec<VocabValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Openness {
    Open,
    Closed,
}

/// One row of a property schema, field table or record table.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyRow {
    /// The key (`property`, `field` or `column`), as written.
    pub key: String,
    pub required: bool,
    pub value: ValueType,
    /// `location` (`drawer` or `table:NAME`), when written.
    pub location: Option<String>,
    /// `form` (`link`, `id` or `label`), when written.
    pub form: Option<String>,
    /// `separator`, when written.
    pub separator: Option<String>,
    /// `claim` (ADR-127): the property is part of what a reader relies on, so
    /// it enters the node's claim hash. Absent or empty is `no`. Only a
    /// drawer property of a kind's property schema can be one; a table field
    /// is body text, which the claim hash covers already.
    pub claim: bool,
    pub span: Span,
}

/// A named field or record table's schema.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaTable {
    pub name: String,
    pub rows: Vec<PropertyRow>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub property: String,
    pub lang: String,
    pub label: String,
    pub help: String,
}

/// A vocabulary value node declared in the type note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VocabValue {
    pub id: String,
    /// Its heading, the default label.
    pub label: String,
    pub order: Option<i64>,
    pub aliases: Vec<String>,
    pub span: Span,
}

/// A value type (D4). Names inside are as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueType {
    String,
    Int,
    Date,
    Bool,
    /// `pattern(REGEX)`; `|` is written `\vert` in a table (D2).
    Pattern(String),
    /// `ref(KIND …)`.
    Ref(Vec<String>),
    /// `record-id`: the column naming a register row (D5.9).
    RecordId,
}

/// A relation (D5).
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub decl: Decl,
    pub inverse: Option<String>,
    pub domain: Vec<String>,
    pub range: Vec<String>,
    pub cardinality: Option<Cardinality>,
    pub rules: Vec<String>,
}

/// `MIN..MAX`, `MAX` `None` for `n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cardinality {
    pub min: u32,
    pub max: Option<u32>,
}
