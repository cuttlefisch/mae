//! mae-kbtypes: MAE's KB types (ADR-121).
//! @stability: experimental
//!
//! A KB type is data: an org note of kind `kb-type` that declares kinds,
//! vocabularies, relations, checks, views and tests (D2). This crate reads
//! that note into a model ([`read`]), composes a KB's types with the native
//! types they pin into one schema ([`compose`], D3), and resolves vocabulary
//! labels ([`resolve`]). It is pure (no I/O) and depends on mae-org and
//! mae-names only, so the editor, the daemon and the browser read a type the
//! same way. Nothing in a type is evaluated.

pub mod compose;
pub mod error;
pub mod model;
pub mod read;
mod refs;
pub mod resolve;
mod tables;

pub use compose::{
    compose, ComposeError, Composition, DeclClass, NameMatch, NativeType, Replacement, Schema,
    Sourced, NATIVE_CATALOG, NATIVE_PREFIX,
};
pub use error::{DeclError, DeclErrorKind};
pub use model::*;
pub use read::{read, Reading};
pub use resolve::{key_matches, resolve_value, ValueMatch};
pub use tables::value_type;

#[cfg(test)]
mod compose_tests;
#[cfg(test)]
mod tests;
