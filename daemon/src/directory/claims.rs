//! Readers from the sign-in's group claim (ADR-117 Amendment 2).
//!
//! With `[directory] source = "claims"`, a sign-in reads a KB when its own
//! validated token lists, in `oauth.groups_claim`, a group `[directory.kbs]`
//! maps to that KB. Nothing is stored and nothing is synced: the decision is
//! made per request, from that request's token alone.
//!
//! The HTTPS listener runs each authenticated request inside [`scope`], which
//! holds the token's issuer, subject and groups for that request only.
//! [`reads`] is asked from `directory_role`, the one place a directory
//! principal's role is decided, and answers from that scope: a request outside
//! one (the `/ws` socket, a spawned task, any other transport) reads nothing,
//! and no token can lend its groups to another request.
//!
//! Everything else is Amendment 1's: the role is `viewer`, only an
//! identity-provider sign-in matches ([`super::reader::eligible`]), never on
//! an E2E KB, a member keeps its own role, and `kb/query.my_kbs` lists the KB
//! with `"via": "directory"`.
//!
//! @ai-caution: [security] [`scope`] is entered only by the HTTPS listener,
//! after the token validated (signature, issuer, audience, expiry), and only
//! with that token's own claims. Entering it anywhere else, or from anything
//! but a validated token, is a way to grant read access (principle #16).

use std::collections::BTreeMap;
use std::future::Future;

use crate::oauth_self_issue::ValidatedPrincipal;

/// The claims one request's token carries.
#[derive(Debug, Clone)]
struct Claimed {
    issuer: String,
    subject: String,
    groups: Vec<String>,
}

tokio::task_local! {
    static CLAIMED: Claimed;
}

/// Run `fut` with `vp`'s groups in scope, when `vp` is an identity-provider
/// sign-in that names its issuer and subject. Anything else runs unscoped,
/// so it reads nothing through a claim.
pub async fn scope<F: Future>(vp: &ValidatedPrincipal, fut: F) -> F::Output {
    let claimed =
        super::reader::eligible(vp)
            .zip(vp.sign_in.as_ref())
            .map(|((issuer, subject), sign_in)| Claimed {
                issuer: issuer.to_string(),
                subject: subject.to_string(),
                groups: sign_in.groups.clone(),
            });
    match claimed {
        Some(c) => CLAIMED.scope(c, fut).await,
        None => fut.await,
    }
}

/// Whether the request in scope, signed in as exactly `(issuer, subject)`,
/// reads `kb_id` through a group `kbs` maps to it. No scope, another subject,
/// or no mapped group: no.
pub fn reads(
    kbs: &BTreeMap<String, Vec<String>>,
    kb_id: &str,
    issuer: &str,
    subject: &str,
) -> bool {
    CLAIMED
        .try_with(|c| c.issuer == issuer && c.subject == subject && granted(kbs, kb_id, &c.groups))
        .unwrap_or(false)
}

/// Whether `groups` holds a group `kbs` maps to `kb_id`, matched exactly.
pub fn granted(kbs: &BTreeMap<String, Vec<String>>, kb_id: &str, groups: &[String]) -> bool {
    kbs.get(kb_id)
        .is_some_and(|mapped| mapped.iter().any(|g| groups.contains(g)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kbs() -> BTreeMap<String, Vec<String>> {
        BTreeMap::from([
            ("docs".to_string(), vec!["readers".into(), "staff".into()]),
            ("team".to_string(), vec!["team-a".into()]),
        ])
    }

    fn g(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A mapped group admits its KB only; an unmapped group, another KB's
    /// group, a group differing in case, and no groups admit nothing.
    #[test]
    fn a_group_admits_only_the_kbs_it_is_mapped_to() {
        let kbs = kbs();
        assert!(granted(&kbs, "docs", &g(&["staff"])));
        assert!(granted(&kbs, "team", &g(&["x", "team-a"])));
        assert!(!granted(&kbs, "team", &g(&["staff"])), "another KB's group");
        assert!(!granted(&kbs, "docs", &g(&["Readers"])), "matched exactly");
        assert!(!granted(&kbs, "docs", &g(&[])));
        assert!(!granted(&kbs, "unmapped", &g(&["readers"])));
    }

    /// `source = "claims"` needs KBs and reads no file: a file, an interval
    /// or a source age alongside it is refused, so an operator never thinks a
    /// file is in force when it is not.
    #[test]
    fn a_claims_source_needs_kbs_and_refuses_file_settings() {
        use crate::directory::{DirectorySettings, ReaderSource};
        let ok = DirectorySettings {
            source: ReaderSource::Claims,
            kbs: kbs(),
            ..Default::default()
        };
        assert!(ok.configured());
        assert!(ok.issues().is_empty(), "{:?}", ok.issues());
        let no_kbs = DirectorySettings {
            source: ReaderSource::Claims,
            ..Default::default()
        };
        assert!(no_kbs.issues().iter().any(|i| i.contains("names no KB")));
        let with_file = DirectorySettings {
            file: Some("/etc/readers.json".into()),
            interval_secs: Some(60),
            ..ok.clone()
        };
        let issues = with_file.issues();
        assert!(
            issues.iter().any(|i| i.starts_with("[directory] file ")),
            "{issues:?}"
        );
        assert!(
            issues.iter().any(|i| i.contains("interval_secs")),
            "{issues:?}"
        );
        let parsed: DirectorySettings =
            toml::from_str("source = \"claims\"\n[kbs]\ndocs = [\"readers\"]\n").unwrap();
        assert_eq!(parsed.source, ReaderSource::Claims);
        assert!(toml::from_str::<DirectorySettings>("source = \"Claims\"").is_err());
        // No `source`: the file, as before this amendment.
        let unset: DirectorySettings = toml::from_str("file = \"/etc/r.json\"").unwrap();
        assert_eq!(unset.source, ReaderSource::File);
        assert!(toml::from_str::<DirectorySettings>("").unwrap().source == ReaderSource::File);
    }

    /// Outside a scope nothing reads; inside one, only its own subject does.
    #[tokio::test]
    async fn only_the_scoped_subject_reads_and_only_inside_its_scope() {
        let kbs = kbs();
        assert!(!reads(&kbs, "docs", "iss", "alice"), "no scope");
        let c = Claimed {
            issuer: "iss".into(),
            subject: "alice".into(),
            groups: g(&["readers"]),
        };
        CLAIMED
            .scope(c, async {
                assert!(reads(&kbs, "docs", "iss", "alice"));
                assert!(!reads(&kbs, "docs", "iss", "bob"), "another subject");
                assert!(!reads(&kbs, "docs", "other-iss", "alice"), "another issuer");
                assert!(!reads(&kbs, "team", "iss", "alice"), "an unmapped KB");
                let spawned =
                    tokio::spawn(async { reads(&super::tests::kbs(), "docs", "iss", "alice") });
                assert!(
                    !spawned.await.unwrap(),
                    "a spawned task is outside the scope"
                );
            })
            .await;
    }
}
