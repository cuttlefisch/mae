//! Tests for the numeric tower. The oracles are independent of the code under
//! test: `i128`/`BigInt`/`BigRational` arithmetic done directly, and the
//! exactness of an `f64 -> i128` cast for integral floats.

use super::*;
use num_traits::{One, Signed, ToPrimitive};
use proptest::prelude::*;

/// The canonical-form invariant: a BigInt never fits in i64, and a
/// Rational is in lowest terms with a denominator greater than 1.
fn canonical(v: &Value) -> bool {
    match v {
        Value::BigInt(b) => b.to_i64().is_none(),
        Value::Rational(r) => r.denom() > &BigInt::one() && r.numer().gcd(r.denom()).is_one(),
        _ => true,
    }
}

fn int(x: i128) -> Value {
    from_bigint(BigInt::from(x))
}

fn ratio(n: i128, d: i128) -> Value {
    from_ratio(BigRational::new(BigInt::from(n), BigInt::from(d)))
}

fn n(v: &Value) -> Num<'_> {
    num(v).expect("a number")
}

/// The exact value of an exact number, as a BigRational.
fn exact(v: &Value) -> BigRational {
    n(v).exact_ratio().expect("exact")
}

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

/// Exact integers on both sides of the fixnum boundary.
fn edge_int() -> impl Strategy<Value = i128> {
    prop_oneof![
        edge_i64().prop_map(i128::from),
        any::<i128>(),
        Just(i128::from(i64::MAX) + 1),
        Just(i128::from(i64::MIN) - 1),
    ]
}

fn nonzero() -> impl Strategy<Value = i128> {
    edge_int().prop_filter("nonzero", |d| *d != 0)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn exact_integer_ops_match_bigint(a in edge_int(), b in edge_int()) {
        let (va, vb) = (int(a), int(b));
        let (ba, bb) = (BigInt::from(a), BigInt::from(b));
        for (got, want) in [
            (add(n(&va), n(&vb)), &ba + &bb),
            (sub(n(&va), n(&vb)), &ba - &bb),
            (mul(n(&va), n(&vb)), &ba * &bb),
        ] {
            prop_assert!(canonical(&got), "not canonical: {got:?}");
            prop_assert!(got.is_exact());
            prop_assert_eq!(exact(&got), BigRational::from_integer(want));
        }
    }

    #[test]
    fn exact_division_matches_bigrational(a in edge_int(), b in nonzero()) {
        let got = div(n(&int(a)), n(&int(b))).unwrap();
        prop_assert!(canonical(&got));
        prop_assert_eq!(exact(&got), BigRational::new(a.into(), b.into()));
    }

    #[test]
    fn rational_ops_match_bigrational(
        a in edge_int(), b in nonzero(), c in edge_int(), d in nonzero()
    ) {
        let (x, y) = (ratio(a, b), ratio(c, d));
        let (rx, ry) = (exact(&x), exact(&y));
        prop_assert!(canonical(&x) && canonical(&y));
        prop_assert_eq!(exact(&add(n(&x), n(&y))), &rx + &ry);
        prop_assert_eq!(exact(&sub(n(&x), n(&y))), &rx - &ry);
        prop_assert_eq!(exact(&mul(n(&x), n(&y))), &rx * &ry);
        prop_assert_eq!(compare(n(&x), n(&y)), Some(rx.cmp(&ry)));
        prop_assert_eq!(num_eq(n(&x), n(&y)), rx == ry);
    }

    #[test]
    fn integer_division_matches_i128(a in edge_i64(), b in edge_i64()) {
        prop_assume!(b != 0);
        let (a, b) = (i128::from(a), i128::from(b));
        let floor_q = a.div_euclid(b) - if b < 0 && a.rem_euclid(b) != 0 { 1 } else { 0 };
        let floor_r = a - b * floor_q;
        for (kind, want) in [
            (IntDiv::TruncQuot, a / b),
            (IntDiv::TruncRem, a % b),
            (IntDiv::FloorQuot, floor_q),
            (IntDiv::FloorRem, floor_r),
        ] {
            let got = int_div("t", n(&int(a)), n(&int(b)), kind).unwrap();
            prop_assert!(canonical(&got));
            prop_assert_eq!(exact(&got), BigRational::from_integer(want.into()), "{:?}", kind);
        }
    }

    /// `=` between an exact integer and a float is exact, so it agrees with
    /// the exact cast of the (integral) float, including past 2^53 where
    /// comparing through f64 says 2^53+1 = 2^53.
    #[test]
    fn exact_float_equality_is_exact(a in edge_i64(), off in -2i64..=2) {
        let f = a as f64;
        let k = a.saturating_add(off);
        let exact_equal = f.is_finite() && (f as i128) == i128::from(k) && f < 9.3e18;
        prop_assert_eq!(num_eq(Num::Fix(k), Num::Flo(f)), exact_equal);
    }

    /// Mixed comparison is transitive: if a <= f and f <= b then a <= b.
    #[test]
    fn mixed_comparison_is_transitive(a in edge_int(), b in edge_int(), f in any::<f64>()) {
        prop_assume!(f.is_finite());
        let (va, vb) = (int(a), int(b));
        let ab = compare(n(&va), n(&vb)).unwrap();
        let af = compare(n(&va), Num::Flo(f)).unwrap();
        let fb = compare(Num::Flo(f), n(&vb)).unwrap();
        if af != Ordering::Greater && fb != Ordering::Greater {
            prop_assert_ne!(ab, Ordering::Greater);
        }
    }

    #[test]
    fn print_parse_round_trips(a in edge_int(), b in nonzero(), f in any::<f64>()) {
        for v in [int(a), ratio(a, b), Value::Float(f)] {
            let text = to_string_radix(n(&v), 10).unwrap();
            let back = parse(&text, 10).unwrap_or_else(|| panic!("unparsable: {text}"));
            if f.is_nan() && matches!(v, Value::Float(_)) {
                prop_assert!(matches!(back, Value::Float(x) if x.is_nan()));
            } else {
                prop_assert!(back.is_eqv(&v), "{text} read back as {back:?}");
            }
        }
    }

    #[test]
    fn radix_round_trips(a in edge_int(), radix in 2u32..=36) {
        let v = int(a);
        let text = to_string_radix(n(&v), radix).unwrap();
        prop_assert!(parse(&text, radix).unwrap().is_eqv(&v));
    }

    #[test]
    fn bitwise_matches_i128(a in edge_i64(), b in edge_i64(), s in -70i64..=70) {
        let (a, b) = (i128::from(a), i128::from(b));
        let (ba, bb) = (BigInt::from(a), BigInt::from(b));
        let pair = [ba.clone(), bb.clone()];
        prop_assert_eq!(exact(&bitwise(BitOp::And, &pair)), BigRational::from_integer((a & b).into()));
        prop_assert_eq!(exact(&bitwise(BitOp::Or, &pair)), BigRational::from_integer((a | b).into()));
        prop_assert_eq!(exact(&bitwise(BitOp::Xor, &pair)), BigRational::from_integer((a ^ b).into()));
        prop_assert_eq!(exact(&bitwise_not(&ba)), BigRational::from_integer((!a).into()));
        // An i64 shifted at most 70 bits left fits in i128 (63 + 70 > 127 is
        // impossible only for |a| < 2^57, so compare through BigInt).
        let shifted = arithmetic_shift(&ba, &BigInt::from(s)).unwrap();
        let want = if s >= 0 { &ba << (s as usize) } else { &ba >> ((-s) as usize) };
        prop_assert!(canonical(&shifted));
        prop_assert_eq!(exact(&shifted), BigRational::from_integer(want));
        let ones = if a >= 0 { a.count_ones() } else { (!a).count_ones() };
        prop_assert_eq!(bit_count(&ba), Value::Int(i64::from(ones)));
        let len = if a >= 0 { 128 - a.leading_zeros() } else { 128 - (!a).leading_zeros() };
        prop_assert_eq!(integer_length(&ba), Value::Int(i64::from(len)));
        let _ = bb;
    }

    #[test]
    fn exact_of_a_float_is_its_exact_value(f in any::<f64>()) {
        prop_assume!(f.is_finite());
        let e = to_exact(Num::Flo(f)).unwrap();
        prop_assert!(canonical(&e));
        prop_assert_eq!(n(&e).to_f64(), f);
        prop_assert_eq!(Some(exact(&e)), BigRational::from_float(f));
    }

    #[test]
    fn rounding_rationals_matches_reference(a in edge_int(), b in nonzero()) {
        let v = ratio(a, b);
        let r = exact(&v);
        prop_assert_eq!(exact(&round(n(&v), Rounding::Floor)), r.floor());
        prop_assert_eq!(exact(&round(n(&v), Rounding::Ceiling)), r.ceil());
        prop_assert_eq!(exact(&round(n(&v), Rounding::Truncate)), r.trunc());
        // Ties to even: the result is within 1/2, and on a tie it is even.
        let got = exact(&round(n(&v), Rounding::Round));
        let dist = (&got - &r).abs();
        let half = BigRational::new(1.into(), 2.into());
        prop_assert!(dist <= half);
        if dist == half {
            prop_assert!(got.to_integer().is_even());
        }
    }
}

#[test]
fn the_probe_cases() {
    // G1, G8, G9: overflow promotes, never becomes a float.
    let g1 = mul(Num::Fix(1 << 62), Num::Fix(4));
    assert_eq!(g1.to_string(), "18446744073709551616");
    assert!(g1.is_exact());
    let g8 = add(Num::Fix(i64::MAX), Num::Fix(1));
    assert_eq!(g8.to_string(), "9223372036854775808");
    let g9 = mul(Num::Fix(3_037_000_500), Num::Fix(3_037_000_500));
    assert_eq!(g9.to_string(), "9223372037000250000");
    // G2: a big literal reads exact.
    assert!(parse("18446744073709551616", 10).unwrap().is_exact());
    // G3: (/ 6 4) is 3/2.
    assert_eq!(div(Num::Fix(6), Num::Fix(4)).unwrap().to_string(), "3/2");
}

#[test]
fn fixnum_edges_do_not_wrap() {
    assert_eq!(abs(Num::Fix(i64::MIN)).to_string(), "9223372036854775808");
    assert_eq!(neg(Num::Fix(i64::MIN)).to_string(), "9223372036854775808");
    let q = int_div("q", Num::Fix(i64::MIN), Num::Fix(-1), IntDiv::TruncQuot).unwrap();
    assert_eq!(q.to_string(), "9223372036854775808");
    // And back down: (- (+ max 1) 1) is the fixnum max again.
    let up = add(Num::Fix(i64::MAX), Num::Fix(1));
    assert_eq!(sub(n(&up), Num::Fix(1)), Value::Int(i64::MAX));
}

#[test]
fn contagion_is_only_from_an_inexact_operand() {
    assert_eq!(div(Num::Flo(4.0), Num::Fix(2)).unwrap(), Value::Float(2.0));
    assert_eq!(add(Num::Fix(1), Num::Flo(0.5)), Value::Float(1.5));
    let third = ratio(1, 3);
    assert!(matches!(mul(n(&third), Num::Fix(3)), Value::Int(1)));
}

#[test]
fn comparison_past_2_pow_53_is_exact() {
    let p = 1i64 << 53;
    assert!(!num_eq(Num::Fix(p + 1), Num::Fix(p)));
    assert!(!num_eq(Num::Fix(p + 1), Num::Flo(p as f64)));
    assert_eq!(
        compare(Num::Fix(p + 1), Num::Flo(p as f64)),
        Some(Ordering::Greater)
    );
    assert_eq!(compare(Num::Fix(1), Num::Flo(f64::NAN)), None);
}

#[test]
fn errors_instead_of_wrong_answers() {
    assert!(div(Num::Fix(1), Num::Fix(0)).is_err());
    assert!(div(Num::Flo(1.0), Num::Fix(0)).is_err());
    assert!(to_exact(Num::Flo(f64::INFINITY)).is_err());
    assert!(to_exact(Num::Flo(f64::NAN)).is_err());
    assert!(int_div("q", Num::Fix(1), Num::Fix(0), IntDiv::TruncQuot).is_err());
    // The implementation restriction refuses, rather than allocates.
    assert!(expt(Num::Fix(2), Num::Fix(1 << 40)).is_err());
    let huge = BigInt::from(1u64 << 40);
    assert!(arithmetic_shift(&BigInt::from(1), &huge).is_err());
    // ...but a right shift of any size is fine.
    assert_eq!(
        arithmetic_shift(&BigInt::from(-5), &-huge).unwrap(),
        Value::Int(-1)
    );
}

#[test]
fn exact_decimal_reading() {
    assert_eq!(parse("#e0.1", 10).unwrap().to_string(), "1/10");
    assert_eq!(parse("#e1.25", 10).unwrap().to_string(), "5/4");
    assert_eq!(parse("#e1e3", 10).unwrap(), Value::Int(1000));
    assert_eq!(parse("#e-5.", 10).unwrap(), Value::Int(-5));
    assert!(parse("#e1e999999999", 10).is_none());
    assert!(parse("1/0", 10).is_none());
    assert!(parse("inf", 10).is_none());
    assert!(parse("1_0", 10).is_none());
    assert!(parse("#x#x1", 10).is_none());
}

#[test]
fn expt_and_roots_stay_exact() {
    assert_eq!(
        expt(Num::Fix(2), Num::Fix(100)).unwrap().to_string(),
        "1267650600228229401496703205376"
    );
    assert_eq!(expt(Num::Fix(2), Num::Fix(-2)).unwrap().to_string(), "1/4");
    assert_eq!(
        expt(n(&ratio(2, 3)), Num::Fix(3)).unwrap().to_string(),
        "8/27"
    );
    assert_eq!(sqrt(n(&ratio(9, 4))).to_string(), "3/2");
    assert!(matches!(sqrt(Num::Fix(2)), Value::Float(_)));
    let big = expt(Num::Fix(10), Num::Fix(40)).unwrap();
    let (s, r) = exact_integer_sqrt(n(&big)).unwrap();
    assert_eq!(s.to_string(), "100000000000000000000");
    assert_eq!(r, Value::Int(0));
}

#[test]
fn rationalize_finds_the_simplest() {
    // R7RS §6.2.6 examples.
    let r = rationalize(n(&to_exact(Num::Flo(0.3)).unwrap()), n(&ratio(1, 10)));
    assert_eq!(r.to_string(), "1/3");
    assert!(
        matches!(rationalize(Num::Flo(0.3), n(&ratio(1, 10))), Value::Float(x) if (x - 1.0 / 3.0).abs() < 1e-15)
    );
    assert_eq!(rationalize(n(&ratio(-7, 2)), Num::Fix(1)).to_string(), "-3");
}
