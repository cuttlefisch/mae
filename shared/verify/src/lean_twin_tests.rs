//! The Lean twin accepts exactly what this kernel accepts (ADR-123 V3).
//!
//! `lean/` proves its kernel sound. That proof covers this kernel only if
//! the two accept the same certificates, so this test runs both on the same
//! cases, one by one: the prover's certificates, their mutants and the
//! forger's, each for both claims and under three closure policies. The
//! cases are seeded, so a disagreement reproduces.
//!
//! It needs the twin's executable, so it is ignored by default; the Lean CI
//! job builds the twin and runs it:
//!
//! ```text
//! (cd lean && lake build maeverify-check)
//! MAE_VERIFY_LEAN=lean/.lake/build/bin/maeverify-check \
//!   cargo test -p mae-verify lean_twin -- --ignored
//! ```

use crate::cert::Cert;
use crate::forge::Forger;
use crate::formula::{parse, Formula};
use crate::kernel::{check, Policy};
use crate::lean::{case, Answer, LeanChecker};
use crate::model::Snapshot;
use crate::oracle::Rng;
use crate::prove::{prove, Outcome};
use crate::tests::{mutate, random_formula, random_snapshot, POLICY};

/// The certificates to try on one formula: the prover's, its mutants, and
/// forgeries for either claim.
fn certificates(rng: &mut Rng, s: &Snapshot, f: &Formula) -> Vec<Cert> {
    let mut out = Vec::new();
    if let Outcome::True(c) | Outcome::False(c) = prove(s, POLICY, f) {
        let ids: Vec<String> = s.objects.iter().map(|o| o.id.clone()).collect();
        for _ in 0..4 {
            let mut j = serde_json::to_value(&c).expect("a certificate serializes");
            if mutate(rng, &mut j, &ids) {
                if let Ok(m) = serde_json::from_value::<Cert>(j) {
                    out.push(m);
                }
            }
        }
        out.push(c);
    }
    for _ in 0..6 {
        let claim = rng.chance(50);
        out.push(Forger { rng, snap: s }.forge(f, claim));
    }
    out
}

/// Perturb the closure claims, so `closure_ok`'s every branch is reached:
/// an empty basis, a basis object missing, the claim dated at the instant,
/// after it, or so long before that the age overflows.
fn perturb_closures(rng: &mut Rng, s: &mut Snapshot) {
    for c in s.closed.values_mut() {
        match rng.below(6) {
            0 => c.basis.clear(),
            1 => c.basis.push("missing".to_string()),
            _ => {}
        }
        c.as_of = match rng.below(6) {
            0 => s.instant,
            1 => s.instant + 1,
            2 => i64::MIN,
            _ => c.as_of,
        };
    }
}

/// Every case, and whether this kernel accepts it. The policies straddle
/// the random snapshots' usual closure age (10).
fn cases() -> Vec<(String, bool)> {
    let policies = [
        POLICY,
        Policy { max_closure_age: 0 },
        Policy { max_closure_age: 9 },
        Policy {
            max_closure_age: 10,
        },
        Policy {
            max_closure_age: 11,
        },
        Policy {
            max_closure_age: i64::MAX,
        },
    ];
    let mut out = Vec::new();
    for seed in 0..900u64 {
        let mut rng = Rng::new(seed ^ 0x1ea2_7a1e);
        let mut s = random_snapshot(&mut rng);
        if rng.chance(40) {
            perturb_closures(&mut rng, &mut s);
        }
        let text = random_formula(&mut rng, 3);
        let f = parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        let policy = policies[rng.below(policies.len())];
        for c in certificates(&mut rng, &s, &f) {
            for claim in [true, false] {
                let ok = check(&s, policy, &f, claim, &c).is_ok();
                out.push((case(&s, policy, &f, claim, &c), ok));
            }
        }
    }
    out
}

#[test]
#[ignore = "needs the Lean twin: MAE_VERIFY_LEAN=lean/.lake/build/bin/maeverify-check"]
fn the_lean_twin_accepts_exactly_what_the_kernel_accepts() {
    let exe =
        std::env::var("MAE_VERIFY_LEAN").expect("MAE_VERIFY_LEAN names the Lean twin's executable");
    let cases = cases();
    let lines: Vec<String> = cases.iter().map(|(l, _)| l.clone()).collect();
    let answers = LeanChecker::open(std::path::Path::new(&exe))
        .and_then(|l| l.answers(&lines))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(answers.len(), cases.len(), "one answer per case");

    let mut disagree = Vec::new();
    let (mut accepted, mut refused) = (0usize, 0usize);
    for ((line, rust), lean) in cases.iter().zip(&answers) {
        // A refusal must be a plain `reject`: an `error: …` on a case this
        // kernel loaded means the twin read it differently.
        let same = matches!(
            (rust, lean),
            (true, Answer::Accept) | (false, Answer::Refuse(_))
        ) && !matches!(lean, Answer::Refuse(l) if l != "reject");
        if !same {
            disagree.push(format!("rust {rust}, lean {lean:?}: {line}"));
        }
        if *rust {
            accepted += 1;
        } else {
            refused += 1;
        }
    }
    eprintln!(
        "{} cases: {accepted} accepted, {refused} refused, {} disagreements",
        cases.len(),
        disagree.len()
    );
    assert!(
        disagree.is_empty(),
        "{} disagreements; first:\n{}",
        disagree.len(),
        disagree
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Both outcomes must be exercised, or agreement proves little.
    assert!(accepted >= 1_000, "only {accepted} accepted cases");
    assert!(refused >= 1_000, "only {refused} refused cases");
}
