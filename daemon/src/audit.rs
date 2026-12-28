//! ADR-117 D9, part (a): the read-only auditor.
//!
//! An auditor is a person's sign-in whose token carries a group the daemon's
//! local configuration names (`[audit] groups`), with a second factor. It
//! reads the review event chain (`kb/review.events`) of any KB, member or not.
//! The role is not a membership: `kb_access` never sees it, so it grants no
//! write and no node content.

use serde::Deserialize;

use crate::doc_store::DocStore;
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use crate::review::strength;
use crate::sign_in::{SecondFactorRule, SignIn, StepUpRule};

/// The role as the activity record names it (`detail.role`).
pub const ROLE: &str = "auditor";

/// `[audit]` in `daemon.toml`. Empty (the default): there is no auditor.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuditSettings {
    /// The identity provider's groups whose members are auditors, matched
    /// exactly against the token's `[oauth] groups_claim`.
    pub groups: Vec<String>,
}

impl AuditSettings {
    /// What stops the daemon. `activity_enabled`: an auditor's read must be
    /// recorded, so naming a group needs the activity record (ADR-120) on.
    pub fn issues(&self, activity_enabled: bool) -> Vec<String> {
        let mut problems = Vec::new();
        if self.groups.iter().any(|g| g.trim().is_empty()) {
            problems.push("[audit] groups holds a blank group name".to_string());
        }
        if !self.groups.is_empty() && !activity_enabled {
            problems.push(
                "[audit] groups names an auditor, whose reads must be recorded: set [activity] \
                 enabled = true (ADR-117 D9, ADR-120)"
                    .to_string(),
            );
        }
        problems
    }
}

/// Whether `who` is an auditor under `store`'s configuration: a person's
/// sign-in (never an agent, a self-issued token or an unbound subject) whose
/// token carries one of `[audit] groups`, with a second factor.
///
/// @ai-caution: [security] This is the only way past membership for the reads
/// that ask it. Each condition is necessary, and none may be read from a
/// request parameter or anything a KB carries (principle #16).
pub fn is_auditor(store: &DocStore, who: &ValidatedPrincipal) -> bool {
    let person = who.kind == PrincipalKind::Person && who.credential == Credential::IdpBound;
    let Some(sign_in) = who.sign_in.as_ref().filter(|_| person) else {
        return false;
    };
    let named = store
        .audit_groups()
        .iter()
        .any(|g| !g.is_empty() && sign_in.groups.contains(g));
    named && second_factor_met(sign_in, &store.step_up_rule())
}

/// The auditor's second factor (ADR-117 open point 2, as proposed): one of the
/// operator's `amr` values (ADR-113 E8, `acr` never) on the SIGN-IN, however
/// long ago, since the auditor only reads. To require a fresh one instead, this
/// function is the one place to change: add
/// `&& sign_in.fresh_within(now, op.max_age_secs)`.
fn second_factor_met(sign_in: &SignIn, op: &StepUpRule) -> bool {
    let amr_only = SecondFactorRule {
        amr: strength::accepted(op),
        acr: Vec::new(),
    };
    sign_in.second_factor(&amr_only).is_some()
}

tokio::task_local! {
    static ACTED: std::cell::Cell<bool>;
}

/// The request in scope is being answered under the auditor role.
pub(crate) fn note() {
    // Outside `observed` (no activity record to tell), nothing to mark.
    let _ = ACTED.try_with(|a| a.set(true));
}

/// Run `fut`, and say whether it was answered under the auditor role, for the
/// request's activity event.
pub async fn observed<F: std::future::Future>(fut: F) -> (F::Output, bool) {
    ACTED
        .scope(std::cell::Cell::new(false), async {
            let out = fut.await;
            (out, ACTED.with(std::cell::Cell::get))
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(groups: &[&str]) -> AuditSettings {
        AuditSettings {
            groups: groups.iter().map(|g| g.to_string()).collect(),
        }
    }

    #[test]
    fn the_default_is_no_auditor_and_is_accepted() {
        let unset: AuditSettings = toml::from_str("").unwrap();
        assert!(unset.groups.is_empty());
        assert!(unset.issues(false).is_empty());
    }

    #[test]
    fn a_named_group_needs_the_activity_record() {
        assert!(with(&["a"]).issues(true).is_empty());
        let off = with(&["a"]).issues(false);
        assert!(off.iter().any(|p| p.contains("[activity]")), "{off:?}");
    }

    #[test]
    fn a_blank_group_and_a_misspelt_key_are_refused() {
        for blank in ["", " ", "\t "] {
            assert!(!with(&["a", blank]).issues(true).is_empty(), "{blank:?}");
        }
        assert!(toml::from_str::<AuditSettings>("group = [\"a\"]").is_err());
    }
}
