//! The arithmetic and comparison primitives' fixnum fast paths, checked
//! against the tower's general path. The oracle folds with the two-operand
//! `numeric` operations, which `numeric_tests.rs` checks against BigInt and
//! BigRational directly, so the fast path must give exactly what the slow
//! path gives, on both sides of the fixnum boundary.

use super::*;
use num_bigint::BigInt;
use proptest::prelude::*;

/// i64 values weighted toward the edges where fixnum arithmetic overflows.
fn edge_i64() -> impl Strategy<Value = i64> {
    prop_oneof![
        any::<i64>(),
        -3i64..=3,
        (i64::MAX - 3)..=i64::MAX,
        i64::MIN..=(i64::MIN + 3),
        Just(3_037_000_500),
        Just(-3_037_000_500),
    ]
}

/// Mostly fixnums, sometimes a bignum, a ratio or a float, so a fold can
/// leave the native path part way through.
fn arg() -> impl Strategy<Value = Value> {
    prop_oneof![
        8 => edge_i64().prop_map(Value::Int),
        1 => any::<i64>().prop_map(|n| numeric::from_bigint(BigInt::from(n) * BigInt::from(1u64 << 63))),
        1 => (edge_i64(), 2i64..=9).prop_map(|(n, d)| numeric::div(Num::Fix(n), Num::Fix(d)).unwrap()),
        1 => (-1e6f64..1e6).prop_map(Value::Float),
    ]
}

/// The general path: every step through the tower's binary operation.
fn slow_fold(args: &[Value], init: Value, op: fn(Num, Num) -> Value) -> Value {
    args.iter().fold(init, |acc, a| {
        op(
            numeric::require(&acc).unwrap(),
            numeric::require(a).unwrap(),
        )
    })
}

fn slow_chain(args: &[Value], ok: fn(Ordering) -> bool) -> bool {
    args.windows(2).all(|w| {
        numeric::compare(
            numeric::require(&w[0]).unwrap(),
            numeric::require(&w[1]).unwrap(),
        )
        .is_some_and(ok)
    })
}

/// Same value and same representation (a float compares by its bits, so
/// -0.0 and NaN are told apart; exact values by their canonical form).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        _ => {
            a.to_string() == b.to_string() && std::mem::discriminant(a) == std::mem::discriminant(b)
        }
    }
}

const ORDERS: [fn(Ordering) -> bool; 5] = [
    |o| o == Ordering::Equal,
    |o| o == Ordering::Less,
    |o| o == Ordering::Greater,
    |o| o != Ordering::Greater,
    |o| o != Ordering::Less,
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn variadic_arithmetic_matches_the_general_path(args in prop::collection::vec(arg(), 0..6)) {
        let got = add(&args).unwrap();
        let want = slow_fold(&args, Value::Int(0), numeric::add);
        prop_assert!(same(&got, &want), "+ {:?}: {} vs {}", args, got, want);
        let got = mul(&args).unwrap();
        let want = slow_fold(&args, Value::Int(1), numeric::mul);
        prop_assert!(same(&got, &want), "* {:?}: {} vs {}", args, got, want);
        if let Some((first, rest)) = args.split_first() {
            let got = sub(&args).unwrap();
            let want = if rest.is_empty() {
                numeric::neg(numeric::require(first).unwrap())
            } else {
                slow_fold(rest, first.clone(), numeric::sub)
            };
            prop_assert!(same(&got, &want), "- {:?}: {} vs {}", args, got, want);
        }
    }

    #[test]
    fn comparison_chains_match_the_general_path(args in prop::collection::vec(arg(), 2..5)) {
        for ok in ORDERS {
            prop_assert_eq!(chain(&args, ok).unwrap(), Value::Bool(slow_chain(&args, ok)));
        }
    }
}

#[test]
fn overflow_part_way_through_a_fold_carries_on_exactly() {
    let max = Value::Int(i64::MAX);
    // 1 + max overflows at the second argument; the tower finishes the sum.
    let sum = add(&[Value::Int(1), max.clone(), Value::Int(-5)]).unwrap();
    assert_eq!(sum, Value::Int(i64::MAX - 4));
    let sum = add(&[max.clone(), Value::Int(1)]).unwrap();
    assert_eq!(sum.to_string(), "9223372036854775808");
    let diff = sub(&[Value::Int(i64::MIN), Value::Int(1), Value::Int(-1)]).unwrap();
    assert_eq!(diff, Value::Int(i64::MIN));
    let prod = mul(&[Value::Int(1 << 62), Value::Int(4), Value::Int(0)]).unwrap();
    assert_eq!(prod, Value::Int(0));
    // A float part way through makes the rest inexact, as before.
    assert_eq!(
        add(&[Value::Int(1), Value::Float(0.5), Value::Int(1)]).unwrap(),
        Value::Float(2.5)
    );
}

#[test]
fn every_argument_is_checked() {
    let sym = Value::symbol("a");
    assert!(add(&[Value::Int(1), sym.clone()]).is_err());
    assert!(sub(&[Value::Int(1), Value::Int(2), sym.clone()]).is_err());
    // The chain fails at its first pair, and still the symbol is an error.
    assert!(chain(&[Value::Int(2), Value::Int(1), sym], |o| o
        == Ordering::Less)
    .is_err());
    assert_eq!(
        chain(&[Value::Int(1), Value::Float(f64::NAN)], |o| o
            != Ordering::Greater)
        .unwrap(),
        Value::Bool(false)
    );
}
