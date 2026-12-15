//! KB checks (ADR-121 D6): one report contract, and the checks that need no
//! KB type yet. The type-declared checks (in-vocabulary, agrees-with,
//! has-heading, reachable-from, ...) arrive with ADR-121 T2–T4 and report
//! through the same [`report`] contract.

pub mod dangling;
pub mod near;
pub mod reach;
pub mod report;

pub use report::{exit_code, Finding, Severity, NOT_EVALUATED};
