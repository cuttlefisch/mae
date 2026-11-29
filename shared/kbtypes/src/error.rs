//! Declaration errors: what is wrong with a type note, located. Data, never a
//! panic or a silent drop. ADR-121 D3: a KB whose type has a declaration error
//! gets no type features, and the report says why.

use mae_org::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeclErrorKind {
    /// The note's `:KIND:` is not `kb-type`.
    NotAKbType,
    MissingId,
    /// `:TYPE_VERSION:` absent, or not a positive integer.
    BadVersion,
    /// A `NAME@N` pin that does not parse.
    BadPin,
    /// `:MAP:` other than `in` or `tied`.
    BadMap,
    /// A headline with a property drawer and no `:DECL:`.
    MissingDecl,
    UnknownDecl,
    MissingName,
    /// Two declarations of one class whose names share a match key.
    DuplicateName,
    /// An org special row (`! ^ _ $ # * /`): refused in a type note (D2).
    SpecialRow,
    /// A `table.el` table: not an org table.
    TableEl,
    /// A table with no header row (a header is the first row, followed by a rule).
    MissingHeader,
    /// A table whose first header cell names no known table shape.
    UnknownTable,
    /// A header column the table's shape does not have, or one written twice.
    UnknownColumn,
    /// A column the table's shape needs.
    MissingColumn,
    /// A row shorter than its header where a needed cell is missing.
    MissingCell,
    /// A row longer than its header.
    ExtraCell,
    /// A second main property schema, or a field or record table without a name.
    BadTable,
    /// `required` other than `yes` or `no`.
    BadRequired,
    UnknownValueType,
    BadCardinality,
    /// `:IDENTIFIED_BY:` that is not a list of parenthesised key groups.
    BadIdentifiedBy,
    /// `:VOCABULARY:` other than `open` or `closed`.
    BadVocabulary,
    /// A vocabulary value headline without an `:ID:`.
    ValueWithoutId,
    /// `:ORDER:` that is not an integer.
    BadOrder,
    // Composition (D3, D16): across a KB's type notes and what they extend.
    /// A pin the binary's catalog or the KB does not have (D3: refused,
    /// never a fallback to another version or to no type).
    UnknownPin,
    /// A type that extends itself, through any number of pins.
    ExtendsCycle,
    /// Two type notes in one KB with one `:ID:`.
    DuplicateTypeId,
    /// A KB type note whose `:ID:` takes the reserved `native:` namespace.
    ReservedName,
    /// Two types declare one name of one class, and neither replaces the
    /// other (ADR-114 D3: a tie is ambiguous, never a pick).
    NameClash,
    /// `:REPLACES:` that names no type this one extends, or one with no
    /// declaration of this name and class.
    ReplacesNothing,
    /// A kind, vocabulary, relation or value name that no type declares.
    UnknownRef,
    /// A name that clashes, so resolves to nothing.
    AmbiguousRef,
    /// A facet that names a kind which is no vocabulary.
    NotAVocabulary,
    /// No `:MAP:` (D16: never inferred from content).
    MissingMap,
    /// `:MAP: in` without `:MAP_FACET:`.
    MissingMapFacet,
    /// `:MAP: tied` without `:TIES_TO:`.
    MissingTiesTo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclError {
    pub kind: DeclErrorKind,
    pub span: Span,
    /// What was found, for a person: never an id or a value of the KB's
    /// content beyond the type note's own text.
    pub detail: String,
}

impl DeclError {
    pub(crate) fn new(kind: DeclErrorKind, span: Span, detail: impl Into<String>) -> Self {
        DeclError {
            kind,
            span,
            detail: detail.into(),
        }
    }
}
