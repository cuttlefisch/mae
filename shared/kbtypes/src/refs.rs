//! A composed schema's names (ADR-121 D3–D5, D16): every kind, vocabulary,
//! relation and value a declaration names must resolve, in the schema or in
//! a context type (a tied KB's, D10), through ADR-114 D3's match key. A name
//! that clashes resolves to nothing. Each failure is a located error.
//!
//! Vocabulary values are checked here only where the vocabulary declares
//! values in a type note. Values that live as the KB's own nodes (an open
//! vocabulary such as `os`) are checked against those nodes by T3's report.

use crate::compose::{
    err, included, lookup, prop_span, ComposeError, DeclClass, NameMatch, Schema, Unit,
};
use crate::error::DeclErrorKind as E;
use crate::model::*;
use crate::read::Reading;
use crate::resolve::{resolve_value, ValueMatch};
use mae_org::Span;
use std::collections::HashMap;

pub(crate) fn check(
    schema: &Schema,
    units: &[Unit],
    context: &[Reading],
    errors: &mut Vec<ComposeError>,
) {
    let names = Names { schema, context };
    for k in &schema.kinds {
        names.kind_refs(&k.source, &k.item, errors);
        names.inherited_state(&k.source, &k.item, errors);
    }
    for r in &schema.relations {
        for key in ["DOMAIN", "RANGE"] {
            let list = if key == "DOMAIN" {
                &r.item.domain
            } else {
                &r.item.range
            };
            for name in list {
                names.need_kind(&r.source, name, at(&r.item.decl, key), errors);
            }
        }
    }
    value_ids(schema, errors);
    for u in units.iter().filter(|u| u.note) {
        names.map_declaration(u, errors);
    }
}

/// What a kind name resolves to, across the schema and its context.
enum Found<'a> {
    Kind(&'a Kind),
    Ambiguous,
    Unknown,
}

struct Names<'a> {
    schema: &'a Schema,
    context: &'a [Reading],
}

impl<'a> Names<'a> {
    fn kind(&self, name: &str) -> Found<'a> {
        let s = self.schema;
        match lookup(&s.kinds, &s.ambiguous, DeclClass::Kind, name, |k| &k.decl) {
            NameMatch::Found(k) => Found::Kind(&k.item),
            NameMatch::Ambiguous => Found::Ambiguous,
            NameMatch::Unknown => {
                let key = mae_names::fold_key(name.trim());
                self.context
                    .iter()
                    .flat_map(|r| &r.ty.kinds)
                    .find(|k| mae_names::fold_key(&k.decl.name) == key)
                    .map_or(Found::Unknown, Found::Kind)
            }
        }
    }

    fn has_relation(&self, name: &str) -> Result<(), E> {
        let s = self.schema;
        match lookup(&s.relations, &s.ambiguous, DeclClass::Relation, name, |r| {
            &r.decl
        }) {
            NameMatch::Found(_) => Ok(()),
            NameMatch::Ambiguous => Err(E::AmbiguousRef),
            NameMatch::Unknown => {
                let key = mae_names::fold_key(name.trim());
                let found = self
                    .context
                    .iter()
                    .flat_map(|r| &r.ty.relations)
                    .any(|r| mae_names::fold_key(&r.decl.name) == key);
                found.then_some(()).ok_or(E::UnknownRef)
            }
        }
    }

    /// The kind `name` names, or an error at `span`.
    fn need_kind(
        &self,
        source: &str,
        name: &str,
        span: Span,
        errors: &mut Vec<ComposeError>,
    ) -> Option<&'a Kind> {
        match self.kind(name) {
            Found::Kind(k) => Some(k),
            Found::Ambiguous => {
                errors.push(err(
                    source,
                    E::AmbiguousRef,
                    span,
                    format!("{name:?} clashes, so names no kind"),
                ));
                None
            }
            Found::Unknown => {
                errors.push(err(
                    source,
                    E::UnknownRef,
                    span,
                    format!("no type declares a kind {name:?}"),
                ));
                None
            }
        }
    }

    /// The vocabulary a facet names, or an error at `span`.
    fn need_facet(
        &self,
        source: &str,
        facet: &str,
        span: Span,
        errors: &mut Vec<ComposeError>,
    ) -> Option<&'a Kind> {
        let k = self.need_kind(source, facet, span, errors)?;
        if k.vocabulary.is_none() {
            errors.push(err(
                source,
                E::NotAVocabulary,
                span,
                format!("{facet:?} is a kind, not a vocabulary"),
            ));
            return None;
        }
        Some(k)
    }

    /// ADR-127 D2: a `claim: yes` row and the `:STATE:` it is hashed apart
    /// as may sit in different kinds of one `:INCLUDES:` chain. Either way
    /// the row would be dropped, so it is refused. (A kind holding both is
    /// refused where it is read.)
    fn inherited_state(&self, source: &str, k: &Kind, errors: &mut Vec<ComposeError>) {
        let inc = included(k, |name| match self.kind(name) {
            Found::Kind(k) => Some(k),
            _ => None,
        });
        // Two states are refused when a hash is asked for (AmbiguousState).
        let (Some(state), 1) = (inc.states.first(), inc.states.len()) else {
            return;
        };
        let is_state = |key: &str| key.trim().eq_ignore_ascii_case(state);
        for (i, from) in inc.kinds.iter().enumerate() {
            let own = from.state.as_deref().is_some_and(is_state);
            if !own && from.properties.iter().any(|r| r.claim && is_state(&r.key)) {
                errors.push(err(
                    source,
                    E::BadClaim,
                    at(&k.decl, if i == 0 { "STATE" } else { "INCLUDES" }),
                    format!(
                        "{state:?} is the :STATE: of {:?}, which is hashed apart, but kind {:?} \
                         declares it a claim",
                        k.decl.name, from.decl.name
                    ),
                ));
            }
        }
    }

    fn kind_refs(&self, source: &str, k: &Kind, errors: &mut Vec<ComposeError>) {
        let tables = k.field_tables.iter().chain(&k.record_tables);
        for row in k.properties.iter().chain(tables.flat_map(|t| &t.rows)) {
            if let ValueType::Ref(kinds) = &row.value {
                for name in kinds {
                    self.need_kind(source, name, row.span, errors);
                }
            }
        }
        for name in &k.includes {
            self.need_kind(source, name, at(&k.decl, "INCLUDES"), errors);
        }
        for (facet, value) in &k.implied_facets {
            let span = at(&k.decl, &format!("FACET_{facet}"));
            if let Some(vocab) = self.need_facet(source, facet, span, errors) {
                implied_value(source, vocab, value, span, errors);
            }
        }
        for (facet, relation) in &k.derived_facets {
            let span = at(&k.decl, &format!("DERIVED_FACET_{facet}"));
            self.need_facet(source, facet, span, errors);
            if let Err(kind) = self.has_relation(relation) {
                errors.push(err(
                    source,
                    kind,
                    span,
                    format!("{relation:?} names no single relation"),
                ));
            }
        }
    }

    /// D16: every KB type note says whether it is a map or tied to one.
    fn map_declaration(&self, u: &Unit, errors: &mut Vec<ComposeError>) {
        let has = |key: &str| u.ty.props.iter().any(|p| p.key.eq_ignore_ascii_case(key));
        let id_span = prop_span(&u.ty, "ID");
        match u.ty.map {
            None if !has("MAP") => errors.push(err(
                &u.source,
                E::MissingMap,
                id_span,
                "no :MAP: declaration: a declaration error, never inferred from content (D16)",
            )),
            None => {} // a bad :MAP: value, reported by the reader
            Some(MapRole::In) => match u
                .ty
                .props
                .iter()
                .find(|p| p.key.eq_ignore_ascii_case("MAP_FACET"))
            {
                Some(p) => {
                    self.need_facet(&u.source, p.value.trim(), p.span, errors);
                }
                None => errors.push(err(
                    &u.source,
                    E::MissingMapFacet,
                    prop_span(&u.ty, "MAP"),
                    ":MAP: in needs :MAP_FACET:",
                )),
            },
            Some(MapRole::Tied) if !has("TIES_TO") => errors.push(err(
                &u.source,
                E::MissingTiesTo,
                prop_span(&u.ty, "MAP"),
                ":MAP: tied needs :TIES_TO:",
            )),
            Some(MapRole::Tied) => {}
        }
    }
}

/// An implied facet's value must be one of the vocabulary's declared values,
/// when it declares any in a type note.
fn implied_value(
    source: &str,
    vocab: &Kind,
    value: &str,
    span: Span,
    errors: &mut Vec<ComposeError>,
) {
    if vocab.values.is_empty() {
        return; // values are the KB's nodes: checked by T3's report
    }
    let (kind, why) = match resolve_value(&vocab.values, value) {
        ValueMatch::Value(_) => return,
        ValueMatch::Ambiguous(_) => (E::AmbiguousRef, "names more than one value"),
        ValueMatch::Unknown => (E::UnknownRef, "is not a value"),
    };
    errors.push(err(
        source,
        kind,
        span,
        format!("{value:?} {why} of {:?}", vocab.decl.name),
    ));
}

/// A value id is a node id: one vocabulary value per id across the schema.
fn value_ids(schema: &Schema, errors: &mut Vec<ComposeError>) {
    let mut seen: HashMap<&str, &str> = HashMap::new();
    for k in &schema.kinds {
        for v in &k.item.values {
            if let Some(first) = seen.insert(&v.id, &k.item.decl.name) {
                errors.push(err(
                    &k.source,
                    E::NameClash,
                    v.span,
                    format!(
                        "value {:?} is declared in {first:?} and {:?}",
                        v.id, k.item.decl.name
                    ),
                ));
            }
        }
    }
}

/// Where a declaration's `key` is written, or the declaration itself.
fn at(d: &Decl, key: &str) -> Span {
    d.get(key).map_or(d.span, |p| p.span)
}
