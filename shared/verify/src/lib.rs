//! mae-verify: certified verdicts over typed system models (ADR-123).
//! @stability: experimental
//!
//! A requirement is a formula over a [`model::Snapshot`] of a system:
//! typed objects with unknown attributes and open kinds. [`prove::prove`]
//! decides it where the snapshot allows, as pass, fail or unknown, and for a
//! pass or a fail builds a [`cert::Cert`]. [`kernel::check`] then checks that
//! certificate without trusting the prover. A verdict means the formula has
//! that value in every completion of the snapshot: no fact the snapshot
//! lacks can overturn it.
//!
//! The kernel's twin in Lean (`lean/`) checks the same JSON and is proved
//! sound; the two are held together by shared fixtures and differential
//! tests. Pure: no I/O outside the command-line front end (`main.rs`), the
//! Lean checker it runs ([`lean`]) and, behind the `kb` feature, the read of
//! a KB's store (`kb`).

pub mod api;
pub mod assemble;
pub mod assemble_close;
pub mod assemble_domain;
pub mod assemble_fs;
pub mod assemble_provenance;
pub mod assemble_sig;
pub mod basis;
pub mod cert;
pub mod coverage;
pub mod define;
pub mod family;
pub mod formula;
#[cfg(feature = "kb")]
pub mod kb;
pub mod kernel;
pub mod lean;
pub mod model;
pub mod oscal;
pub mod project;
pub mod prove;
pub mod report;

pub use cert::Cert;
pub use formula::{parse, typecheck, Formula};
pub use kernel::{check, Policy};
pub use model::Snapshot;
pub use prove::{prove, Outcome};

#[cfg(test)]
mod assemble_close_tests;
#[cfg(test)]
mod assemble_domain_tests;
#[cfg(test)]
mod assemble_fs_tests;
#[cfg(test)]
mod assemble_provenance_tests;
#[cfg(test)]
mod assemble_sig_tests;
#[cfg(test)]
mod assemble_tests;
#[cfg(test)]
mod basis_tests;
#[cfg(test)]
mod catalogue_tests;
#[cfg(test)]
mod coverage_tests;
#[cfg(test)]
mod evidence_example_tests;
#[cfg(test)]
mod family_tests;
#[cfg(test)]
mod forge;
#[cfg(test)]
mod golden_tests;
#[cfg(all(test, unix))]
mod lean_gate_tests;
#[cfg(test)]
mod lean_twin_tests;
#[cfg(test)]
mod oracle;
#[cfg(test)]
mod oscal_tests;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod tests;
