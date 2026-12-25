//! mae-kbtypes: MAE's KB types (ADR-121).
//! @stability: experimental
//!
//! A KB type is data: an org note of kind `kb-type` that declares kinds,
//! vocabularies, relations, checks, views and tests (D2). This crate reads
//! that note into a model ([`read`]), composes a KB's types with the native
//! types they pin into one schema ([`compose`], D3), resolves vocabulary
//! labels ([`resolve`]), and gives the Scheme runtime a neutral [`Tree`] of
//! a note, which [`tree_to_org`] writes back only when it reads back as
//! written ([`tree`]). It is pure (no I/O) and depends on mae-org and
//! mae-names only, so the editor, the daemon and the browser read a type the
//! same way. Nothing in a type is evaluated.

pub mod compose;
pub mod error;
pub mod model;
mod note;
pub mod read;
mod refs;
pub mod resolve;
mod tables;
pub mod tree;

pub use compose::{
    compose, included, ComposeError, Composition, DeclClass, Included, NameMatch, NativeType,
    Replacement, Schema, Sourced, NATIVE_CATALOG, NATIVE_PREFIX,
};
pub use error::{DeclError, DeclErrorKind};
pub use model::*;
pub use read::{read, Reading};
pub use resolve::{key_matches, resolve_value, ValueMatch};
pub use tables::{value_type, NEVER_CLAIM_KEYS};
pub use tree::{
    composition_to_tree, from_tree, reading_to_tree, rewrite_keeps_text, to_org, to_tree,
    tree_to_org, type_note_id, Tree, TreeError,
};

#[cfg(test)]
mod claim_tests;
#[cfg(test)]
mod compose_tests;
#[cfg(test)]
mod misplaced_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tree_tests;
