//! mae-render: a frozen revision's HTML to PDF, through pandoc and TeX,
//! styled only by configuration (ADR-126).
//!
//! @stability: experimental
//! @since: 0.14.308
//!
//! This crate holds the parts of the render that decide rather than run, as
//! pure functions:
//! - the `[export]` profiles and their checks ([`profile`]);
//! - the files a profile pins, verified by hash ([`pins`]);
//! - the arguments and environment given to pandoc and xelatex ([`args`]);
//! - images rewritten to the revision's attachments ([`images`]);
//! - the refusals read from what the engine wrote ([`check`]);
//! - the operating-system sandbox every render runs in ([`sandbox`]).
//!
//! The `mae-render` command ([`command`]) runs each job in a re-executed
//! child that applies the sandbox to itself ([`job`]).

pub mod args;
pub mod check;
#[cfg(unix)]
pub mod command;
pub mod images;
#[cfg(unix)]
pub mod job;
pub mod pins;
pub mod profile;
pub mod sandbox;

use serde::{Deserialize, Serialize};

/// A defect in the document, for its author to fix (ADR-126 D6, exit 2).
/// The kinds are a closed, stable set with structured fields, so a client
/// can say each in its own language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// A line overflows the margin by more than the profile allows.
    Overfull {
        line: Option<u32>,
        pt: f64,
    },
    /// An unfilled `[WORD: …]` placeholder in the printed text.
    Placeholder {
        text: String,
    },
    /// A link with no target.
    EmptyLink,
    /// An image source that is not one of the revision's attachments.
    Image {
        src: String,
    },
    HtmlTooLarge {
        bytes: u64,
        max: u64,
    },
    AttachmentsTooLarge {
        bytes: u64,
        max: u64,
    },
    PdfTooLarge {
        bytes: u64,
        max: u64,
    },
}

/// A failure on the operator's side (ADR-126 D6, exit 3): nothing the
/// document's author can change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Failure {
    /// A configuration that cannot be used.
    Config { message: String },
    /// A pinned file whose bytes are not the ones named.
    PinMismatch { path: String },
    /// The sandbox could not be established.
    NoSandbox { message: String },
    /// A resource or time limit stopped the engine.
    Limit { what: String },
    /// The document's language is not hyphenated by its own rules: the
    /// template printed no marker (`found` is `None`), or the image lacks
    /// the language's patterns ([`check::check_hyphenation`]).
    Hyphenation {
        language: String,
        found: Option<String>,
    },
    /// The engine failed for a reason the checks do not name.
    Engine {
        program: String,
        status: Option<i32>,
    },
}

impl Failure {
    pub(crate) fn config(message: impl Into<String>) -> Self {
        Failure::Config {
            message: message.into(),
        }
    }
}
