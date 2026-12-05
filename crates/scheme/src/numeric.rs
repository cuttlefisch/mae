//! The exact numeric tower (R7RS §6.2): exact integers of unlimited size,
//! exact rationals, and inexact reals, with every operation defined once here.
//!
//! Representation, in [`Value`]:
//! - `Int(i64)`: an exact integer that fits in 64 bits (the fast path);
//! - `BigInt`: an exact integer that does **not** fit in 64 bits;
//! - `Rational`: an exact non-integer ratio, reduced, denominator > 1;
//! - `Float(f64)`: an inexact real.
//!
//! @ai-caution: [numeric-tower] The canonical form above is an invariant the
//! rest of the runtime relies on: `eqv?`, `equal?` and hash-table keys compare
//! numbers variant by variant, so a `BigInt` holding 5 or a `Rational` holding
//! 4/2 would make equal numbers compare unequal. Build exact results only
//! through [`from_bigint`] and [`from_ratio`], never by constructing the
//! variants directly.
//!
//! Exact arithmetic never silently becomes inexact. R7RS §6.2.3 permits an
//! implementation to coerce an unrepresentable exact result to a float; this
//! one does not, because a checker that compares a coerced value is wrong
//! without saying so. Only an inexact operand makes a result inexact.

use std::cmp::Ordering;
use std::rc::Rc;

use num_bigint::BigInt;
use num_integer::Integer;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::lisp_error::LispError;
use crate::value::Value;

/// The largest result, in bits, `expt` will build exactly. An exact power
/// past it is an implementation restriction, reported as an error rather
/// than allocated (2^24 bits is 2 MiB of digits).
pub const MAX_EXACT_BITS: u64 = 1 << 24;

/// 2^53: every integer of at most this magnitude is exactly an `f64`.
const F64_EXACT_INT: u64 = 1 << 53;

/// A borrowed view of a numeric [`Value`].
#[derive(Clone, Copy, Debug)]
pub enum Num<'a> {
    Fix(i64),
    Big(&'a BigInt),
    Rat(&'a BigRational),
    Flo(f64),
}

/// The numeric view of `v`, or `None` for a non-number.
#[inline]
pub fn num(v: &Value) -> Option<Num<'_>> {
    match v {
        Value::Int(n) => Some(Num::Fix(*n)),
        Value::BigInt(b) => Some(Num::Big(b)),
        Value::Rational(r) => Some(Num::Rat(r)),
        Value::Float(f) => Some(Num::Flo(*f)),
        _ => None,
    }
}

/// The numeric view of `v`, or a type error naming it.
#[inline]
pub fn require(v: &Value) -> Result<Num<'_>, LispError> {
    num(v).ok_or_else(|| LispError::type_error("number", format!("{v}")))
}

/// An exact integer in canonical form: `Int` when it fits in 64 bits.
pub fn from_bigint(b: BigInt) -> Value {
    match b.to_i64() {
        Some(n) => Value::Int(n),
        None => Value::BigInt(Rc::new(b)),
    }
}

/// An exact ratio in canonical form: an integer when the denominator is 1.
/// `BigRational` arithmetic keeps ratios reduced with a positive denominator.
pub fn from_ratio(r: BigRational) -> Value {
    if r.is_integer() {
        from_bigint(r.to_integer())
    } else {
        Value::Rational(Rc::new(r))
    }
}

impl Num<'_> {
    pub fn is_exact(self) -> bool {
        !matches!(self, Num::Flo(_))
    }

    /// The nearest `f64`. Exact values beyond the float range become ±inf.
    pub fn to_f64(self) -> f64 {
        match self {
            Num::Fix(n) => n as f64,
            Num::Big(b) => b.to_f64().unwrap_or(if b.is_negative() {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }),
            Num::Rat(r) => r.to_f64().unwrap_or(f64::NAN),
            Num::Flo(f) => f,
        }
    }

    /// The value as an exact integer, when it is one.
    pub fn exact_integer(self) -> Option<BigInt> {
        match self {
            Num::Fix(n) => Some(BigInt::from(n)),
            Num::Big(b) => Some(b.clone()),
            _ => None,
        }
    }

    /// The value as an exact ratio, when it is exact.
    pub fn exact_ratio(self) -> Option<BigRational> {
        match self {
            Num::Fix(n) => Some(BigRational::from_integer(BigInt::from(n))),
            Num::Big(b) => Some(BigRational::from_integer(b.clone())),
            Num::Rat(r) => Some(r.clone()),
            Num::Flo(_) => None,
        }
    }

    /// R7RS `integer?`: an exact integer, or a finite float with no fraction.
    pub fn is_integer(self) -> bool {
        match self {
            Num::Fix(_) | Num::Big(_) => true,
            Num::Rat(_) => false,
            Num::Flo(f) => f.is_finite() && f.fract() == 0.0,
        }
    }

    pub fn is_zero(self) -> bool {
        match self {
            Num::Fix(n) => n == 0,
            Num::Big(_) | Num::Rat(_) => false, // canonical: never zero
            Num::Flo(f) => f == 0.0,
        }
    }

    /// -1, 0 or 1; `None` for NaN.
    pub fn signum(self) -> Option<i32> {
        match self {
            Num::Fix(n) => Some(n.signum() as i32),
            Num::Big(b) => Some(if b.is_negative() { -1 } else { 1 }),
            Num::Rat(r) => Some(if r.is_negative() { -1 } else { 1 }),
            Num::Flo(f) if f.is_nan() => None,
            Num::Flo(f) => Some(if f > 0.0 {
                1
            } else if f < 0.0 {
                -1
            } else {
                0
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// The four operations
// ---------------------------------------------------------------------------

/// The operation on each level of the tower.
struct BinOp {
    fix: fn(i64, i64) -> Option<i64>,
    int: fn(&BigInt, &BigInt) -> BigInt,
    rat: fn(&BigRational, &BigRational) -> BigRational,
    flo: fn(f64, f64) -> f64,
}

fn binop(a: Num, b: Num, op: &BinOp) -> Value {
    if let (Num::Fix(x), Num::Fix(y)) = (a, b) {
        if let Some(r) = (op.fix)(x, y) {
            return Value::Int(r);
        }
    }
    if !a.is_exact() || !b.is_exact() {
        return Value::Float((op.flo)(a.to_f64(), b.to_f64()));
    }
    match (a.exact_integer(), b.exact_integer()) {
        (Some(x), Some(y)) => from_bigint((op.int)(&x, &y)),
        _ => {
            let (x, y) = (a.exact_ratio(), b.exact_ratio());
            from_ratio((op.rat)(&x.unwrap_or_default(), &y.unwrap_or_default()))
        }
    }
}

const ADD: BinOp = BinOp {
    fix: i64::checked_add,
    int: |x, y| x + y,
    rat: |x, y| x + y,
    flo: |x, y| x + y,
};
const SUB: BinOp = BinOp {
    fix: i64::checked_sub,
    int: |x, y| x - y,
    rat: |x, y| x - y,
    flo: |x, y| x - y,
};
const MUL: BinOp = BinOp {
    fix: i64::checked_mul,
    int: |x, y| x * y,
    rat: |x, y| x * y,
    flo: |x, y| x * y,
};

pub fn add(a: Num, b: Num) -> Value {
    binop(a, b, &ADD)
}

pub fn sub(a: Num, b: Num) -> Value {
    binop(a, b, &SUB)
}

pub fn mul(a: Num, b: Num) -> Value {
    binop(a, b, &MUL)
}

/// Division. Exact operands give an exact result (a ratio when it does not
/// divide); a zero divisor is an error, exact or not.
pub fn div(a: Num, b: Num) -> Result<Value, LispError> {
    if b.is_zero() {
        return Err(LispError::division_by_zero());
    }
    if let (Num::Fix(x), Num::Fix(y)) = (a, b) {
        if let (Some(q), Some(0)) = (x.checked_div(y), x.checked_rem(y)) {
            return Ok(Value::Int(q));
        }
    }
    match (a.exact_ratio(), b.exact_ratio()) {
        (Some(x), Some(y)) => Ok(from_ratio(x / y)),
        _ => Ok(Value::Float(a.to_f64() / b.to_f64())),
    }
}

pub fn neg(a: Num) -> Value {
    match a {
        Num::Fix(n) => n
            .checked_neg()
            .map_or_else(|| from_bigint(-BigInt::from(n)), Value::Int),
        Num::Big(b) => from_bigint(-b.clone()),
        Num::Rat(r) => from_ratio(-r.clone()),
        Num::Flo(f) => Value::Float(-f),
    }
}

pub fn abs(a: Num) -> Value {
    match a.signum() {
        Some(-1) => neg(a),
        _ => match a {
            Num::Flo(f) => Value::Float(f.abs()),
            _ => to_value(a),
        },
    }
}

/// The view back as a value (exact views are already canonical).
pub fn to_value(a: Num) -> Value {
    match a {
        Num::Fix(n) => Value::Int(n),
        Num::Big(b) => Value::BigInt(Rc::new(b.clone())),
        Num::Rat(r) => Value::Rational(Rc::new(r.clone())),
        Num::Flo(f) => Value::Float(f),
    }
}

// ---------------------------------------------------------------------------
// Comparison
// ---------------------------------------------------------------------------

/// Numeric order; `None` when either side is NaN. Exact against inexact is
/// compared exactly (a finite float converts to its exact value), so `=`
/// and `<` stay transitive across the tower.
pub fn compare(a: Num, b: Num) -> Option<Ordering> {
    match (a, b) {
        (Num::Fix(x), Num::Fix(y)) => Some(x.cmp(&y)),
        (Num::Flo(x), Num::Flo(y)) => x.partial_cmp(&y),
        // Every i64 within ±2^53 is exactly an f64, so this compare is exact.
        (Num::Fix(x), Num::Flo(y)) if x.unsigned_abs() <= F64_EXACT_INT => {
            (x as f64).partial_cmp(&y)
        }
        (Num::Flo(x), Num::Fix(y)) if y.unsigned_abs() <= F64_EXACT_INT => {
            x.partial_cmp(&(y as f64))
        }
        (Num::Flo(x), _) => compare_float_exact(x, b),
        (_, Num::Flo(y)) => compare_float_exact(y, a).map(Ordering::reverse),
        _ => match (a.exact_integer(), b.exact_integer()) {
            (Some(x), Some(y)) => Some(x.cmp(&y)),
            _ => Some(a.exact_ratio()?.cmp(&b.exact_ratio()?)),
        },
    }
}

/// `f` against an exact `e`.
fn compare_float_exact(f: f64, e: Num) -> Option<Ordering> {
    if f.is_nan() {
        return None;
    }
    if f.is_infinite() {
        return Some(if f > 0.0 {
            Ordering::Greater
        } else {
            Ordering::Less
        });
    }
    let exact = BigRational::from_float(f)?;
    Some(exact.cmp(&e.exact_ratio()?))
}

pub fn num_eq(a: Num, b: Num) -> bool {
    compare(a, b) == Some(Ordering::Equal)
}

// ---------------------------------------------------------------------------
// Exactness
// ---------------------------------------------------------------------------

/// R7RS `exact`: the exact value of a finite float (1.5 is 3/2, not 1).
pub fn to_exact(a: Num) -> Result<Value, LispError> {
    match a {
        Num::Flo(f) => BigRational::from_float(f).map(from_ratio).ok_or_else(|| {
            LispError::user(
                format!("exact: {} has no exact value", Value::Float(f)),
                vec![],
            )
        }),
        _ => Ok(to_value(a)),
    }
}

pub fn to_inexact(a: Num) -> Value {
    Value::Float(a.to_f64())
}

// ---------------------------------------------------------------------------
// Integer division (R7RS §6.2.6)
// ---------------------------------------------------------------------------

/// Which integer division.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntDiv {
    TruncQuot,
    TruncRem,
    FloorQuot,
    FloorRem,
}

/// An integer division of `a` by `b`. Both must be integers (exact, or
/// inexact with no fraction); the result is inexact if either is.
pub fn int_div(who: &str, a: Num, b: Num, kind: IntDiv) -> Result<Value, LispError> {
    for x in [a, b] {
        if !x.is_integer() {
            return Err(LispError::type_error(
                format!("integer ({who})"),
                format!("{}", to_value(x)),
            ));
        }
    }
    if b.is_zero() {
        return Err(LispError::division_by_zero());
    }
    if !a.is_exact() || !b.is_exact() {
        return Ok(Value::Float(float_int_div(a.to_f64(), b.to_f64(), kind)));
    }
    let (x, y) = (
        a.exact_integer().unwrap_or_default(),
        b.exact_integer().unwrap_or_default(),
    );
    Ok(from_bigint(match kind {
        IntDiv::TruncQuot => &x / &y,
        IntDiv::TruncRem => &x % &y,
        IntDiv::FloorQuot => x.div_floor(&y),
        IntDiv::FloorRem => x.mod_floor(&y),
    }))
}

fn float_int_div(x: f64, y: f64, kind: IntDiv) -> f64 {
    match kind {
        IntDiv::TruncQuot => (x / y).trunc(),
        IntDiv::TruncRem => x % y,
        IntDiv::FloorQuot => (x / y).floor(),
        IntDiv::FloorRem => {
            let r = x % y;
            if r != 0.0 && (r < 0.0) != (y < 0.0) {
                r + y
            } else {
                r
            }
        }
    }
}

/// `gcd` (`lcm` when `lcm`) of integers; inexact if any argument is.
pub fn gcd_lcm(who: &str, args: &[Num], lcm: bool) -> Result<Value, LispError> {
    let mut acc = BigInt::from(if lcm { 1 } else { 0 });
    let mut inexact = false;
    for &a in args {
        if !a.is_integer() {
            return Err(LispError::type_error(
                format!("integer ({who})"),
                format!("{}", to_value(a)),
            ));
        }
        inexact |= !a.is_exact();
        let n = match a {
            Num::Flo(f) => BigRational::from_float(f)
                .map(|r| r.to_integer())
                .unwrap_or_default(),
            _ => a.exact_integer().unwrap_or_default(),
        };
        acc = if lcm { acc.lcm(&n) } else { acc.gcd(&n) };
    }
    let v = from_bigint(acc);
    Ok(if inexact { to_inexact(require(&v)?) } else { v })
}

// ---------------------------------------------------------------------------
// Rounding
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rounding {
    Floor,
    Ceiling,
    Truncate,
    /// To nearest, ties to even (R7RS `round`).
    Round,
}

pub fn round(a: Num, mode: Rounding) -> Value {
    match a {
        Num::Fix(_) | Num::Big(_) => to_value(a),
        Num::Flo(f) => Value::Float(match mode {
            Rounding::Floor => f.floor(),
            Rounding::Ceiling => f.ceil(),
            Rounding::Truncate => f.trunc(),
            Rounding::Round => f.round_ties_even(),
        }),
        Num::Rat(r) => from_bigint(match mode {
            Rounding::Floor => r.floor().to_integer(),
            Rounding::Ceiling => r.ceil().to_integer(),
            Rounding::Truncate => r.trunc().to_integer(),
            Rounding::Round => round_half_even(r),
        }),
    }
}

/// `BigRational::round` rounds half away from zero; R7RS wants half to even.
fn round_half_even(r: &BigRational) -> BigInt {
    let fl = r.floor().to_integer();
    let frac = r - BigRational::from_integer(fl.clone());
    let half = BigRational::new(BigInt::one(), BigInt::from(2));
    match frac.cmp(&half) {
        Ordering::Less => fl,
        Ordering::Greater => fl + 1,
        Ordering::Equal if fl.is_even() => fl,
        Ordering::Equal => fl + 1,
    }
}

/// R7RS `numerator` / `denominator` (of the exact value, for a float).
pub fn numerator_denominator(a: Num, denominator: bool) -> Result<Value, LispError> {
    let pick = |r: &BigRational| {
        if denominator {
            r.denom().clone()
        } else {
            r.numer().clone()
        }
    };
    match a {
        Num::Flo(f) => {
            let r = BigRational::from_float(f).ok_or_else(|| {
                LispError::user(format!("{} has no exact value", Value::Float(f)), vec![])
            })?;
            Ok(Value::Float(Num::Big(&pick(&r)).to_f64()))
        }
        _ => Ok(from_bigint(pick(&a.exact_ratio().unwrap_or_default()))),
    }
}

// ---------------------------------------------------------------------------
// Powers and roots
// ---------------------------------------------------------------------------

/// R7RS `expt`. An exact base to an exact integer power is exact (a negative
/// power gives a ratio); anything else is inexact.
pub fn expt(base: Num, exp: Num) -> Result<Value, LispError> {
    let (Some(b), Some(e)) = (base.exact_ratio(), exp.exact_integer()) else {
        return Ok(Value::Float(base.to_f64().powf(exp.to_f64())));
    };
    if e.is_zero() {
        return Ok(Value::Int(1));
    }
    // ±1 to any power is ±1, however large the exponent.
    if b.denom().is_one() && b.numer().abs().is_one() {
        let odd = e.is_odd();
        return Ok(Value::Int(if b.is_negative() && odd { -1 } else { 1 }));
    }
    if b.is_zero() {
        return if e.is_negative() {
            Err(LispError::division_by_zero())
        } else {
            Ok(Value::Int(0))
        };
    }
    let n = exact_exponent(&b, &e)?;
    let p = BigRational::new(b.numer().pow(n), b.denom().pow(n));
    Ok(from_ratio(if e.is_negative() { p.recip() } else { p }))
}

/// `|e|` as a `u32` when the power stays within [`MAX_EXACT_BITS`].
fn exact_exponent(b: &BigRational, e: &BigInt) -> Result<u32, LispError> {
    let bits = b.numer().bits().max(b.denom().bits());
    let too_big = || {
        LispError::user(
            format!("expt: an exact result would exceed {MAX_EXACT_BITS} bits"),
            vec![],
        )
    };
    let n = e.abs().to_u32().ok_or_else(too_big)?;
    if bits.saturating_mul(u64::from(n)) > MAX_EXACT_BITS {
        return Err(too_big());
    }
    Ok(n)
}

/// R7RS `exact-integer-sqrt`: `(s r)` with s² + r = n, for an exact n ≥ 0.
pub fn exact_integer_sqrt(a: Num) -> Result<(Value, Value), LispError> {
    let n = match a.exact_integer() {
        Some(n) if !n.is_negative() => n,
        _ => {
            return Err(LispError::type_error(
                "exact non-negative integer (exact-integer-sqrt)",
                format!("{}", to_value(a)),
            ))
        }
    };
    let s = n.sqrt();
    let r = &n - &s * &s;
    Ok((from_bigint(s), from_bigint(r)))
}

/// R7RS `sqrt`: exact for an exact perfect square (or ratio of them),
/// inexact otherwise. The square root of a negative number is NaN, as
/// before: this runtime has no complex numbers.
pub fn sqrt(a: Num) -> Value {
    if let Some(r) = a.exact_ratio() {
        if !r.is_negative() {
            let (n, d) = (r.numer().sqrt(), r.denom().sqrt());
            if &(&n * &n) == r.numer() && &(&d * &d) == r.denom() {
                return from_ratio(BigRational::new(n, d));
            }
        }
    }
    Value::Float(a.to_f64().sqrt())
}

/// R7RS `rationalize`: the simplest rational within `y` of `x` (smallest
/// denominator). Exact when both are exact; inexact otherwise.
pub fn rationalize(x: Num, y: Num) -> Value {
    let inexact = !x.is_exact() || !y.is_exact();
    let (xf, yf) = (x.to_f64(), y.to_f64());
    if inexact && (xf.is_nan() || yf.is_nan() || (xf.is_infinite() && yf.is_infinite())) {
        return Value::Float(f64::NAN);
    }
    if inexact && yf.is_infinite() {
        return Value::Float(0.0);
    }
    if inexact && xf.is_infinite() {
        return Value::Float(xf);
    }
    let exact = |n: Num, f: f64| n.exact_ratio().or_else(|| BigRational::from_float(f));
    let (Some(x), Some(y)) = (exact(x, xf), exact(y, yf)) else {
        return Value::Float(f64::NAN);
    };
    let y = y.abs();
    let r = from_ratio(simplest_between(&(&x - &y), &(&x + &y)));
    if inexact {
        to_inexact(require(&r).unwrap_or(Num::Fix(0)))
    } else {
        r
    }
}

/// The simplest rational in `[lo, hi]`, by continued fractions.
fn simplest_between(lo: &BigRational, hi: &BigRational) -> BigRational {
    if !lo.is_positive() && !hi.is_negative() {
        return BigRational::zero();
    }
    if hi.is_negative() {
        return -simplest_positive(&-hi, &-lo);
    }
    simplest_positive(lo, hi)
}

/// `0 < lo <= hi`. Iterative: each step peels one continued-fraction term,
/// so the depth is bounded by the operands' size, not by the native stack.
fn simplest_positive(lo: &BigRational, hi: &BigRational) -> BigRational {
    let (mut lo, mut hi) = (lo.clone(), hi.clone());
    let mut terms: Vec<BigInt> = Vec::new();
    let last = loop {
        let fl = lo.floor();
        if fl == lo || fl < hi.floor() {
            break if fl == lo {
                fl
            } else {
                fl + BigRational::one()
            };
        }
        terms.push(fl.to_integer());
        let (l, h) = (&lo - &fl, &hi - &fl);
        (lo, hi) = (h.recip(), l.recip());
    };
    terms
        .into_iter()
        .rev()
        .fold(last, |acc, t| BigRational::from_integer(t) + acc.recip())
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

/// `number->string`. Exact numbers print in any radix 2–36; a float only in 10.
pub fn to_string_radix(a: Num, radix: u32) -> Result<String, LispError> {
    match a {
        Num::Fix(n) if radix == 10 => Ok(n.to_string()),
        Num::Fix(n) => Ok(BigInt::from(n).to_str_radix(radix)),
        Num::Big(b) => Ok(b.to_str_radix(radix)),
        Num::Rat(r) => Ok(format!(
            "{}/{}",
            r.numer().to_str_radix(radix),
            r.denom().to_str_radix(radix)
        )),
        Num::Flo(f) if radix == 10 => Ok(format!("{}", Value::Float(f))),
        Num::Flo(_) => Err(LispError::user(
            "number->string: an inexact number prints only in radix 10",
            vec![],
        )),
    }
}

/// Parse R7RS number syntax, prefixes included (`#x`, `#e`, `#i#b`, …), in
/// `radix` unless a prefix says otherwise. `None` when `s` is not a number:
/// the reader then reads a symbol and `string->number` returns `#f`.
pub fn parse(s: &str, radix: u32) -> Option<Value> {
    let (body, radix, exactness) = parse_prefixes(s, radix)?;
    let v = parse_real(body, radix)?;
    match exactness {
        Some(true) => match &v {
            Value::Float(_) => parse_exact_decimal(body, radix),
            _ => Some(v),
        },
        Some(false) => num(&v).map(to_inexact),
        None => Some(v),
    }
}

/// Strip up to one radix and one exactness prefix, in either order.
fn parse_prefixes(mut s: &str, mut radix: u32) -> Option<(&str, u32, Option<bool>)> {
    let (mut seen_radix, mut exactness) = (false, None);
    while let Some(rest) = s.strip_prefix('#') {
        let mut chars = rest.chars();
        let c = chars.next()?.to_ascii_lowercase();
        match c {
            'e' | 'i' if exactness.is_none() => exactness = Some(c == 'e'),
            'b' | 'o' | 'd' | 'x' if !seen_radix => {
                seen_radix = true;
                radix = match c {
                    'b' => 2,
                    'o' => 8,
                    'd' => 10,
                    _ => 16,
                };
            }
            _ => return None,
        }
        s = chars.as_str();
    }
    Some((s, radix, exactness))
}

/// An exact integer, a ratio `n/d`, a decimal, or ±inf.0 / ±nan.0.
fn parse_real(s: &str, radix: u32) -> Option<Value> {
    match s {
        "+inf.0" => return Some(Value::Float(f64::INFINITY)),
        "-inf.0" => return Some(Value::Float(f64::NEG_INFINITY)),
        "+nan.0" | "-nan.0" => return Some(Value::Float(f64::NAN)),
        _ => {}
    }
    if let Some((n, d)) = s.split_once('/') {
        let n = parse_integer(n, radix)?;
        let d = parse_unsigned(d, radix)?;
        return (!d.is_zero()).then(|| from_ratio(BigRational::new(n, d)));
    }
    if let Some(n) = parse_integer(s, radix) {
        return Some(from_bigint(n));
    }
    if radix != 10 || !is_decimal(s) {
        return None;
    }
    s.parse::<f64>().ok().map(Value::Float)
}

/// `[+-]digits`, with at least one digit valid in `radix`.
fn parse_integer(s: &str, radix: u32) -> Option<BigInt> {
    let (neg, digits) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let n = parse_unsigned(digits, radix)?;
    Some(if neg { -n } else { n })
}

fn parse_unsigned(s: &str, radix: u32) -> Option<BigInt> {
    if s.is_empty() || !s.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    BigInt::parse_bytes(s.as_bytes(), radix)
}

/// R7RS decimal syntax: digits with at most one '.', at least one digit,
/// and an optional exponent `e[+-]digits`. Rust's float parser alone would
/// also accept `inf`, `NaN` and `1_0`-like forms that are symbols in Scheme.
fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mantissa, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let digits = mantissa.chars().filter(char::is_ascii_digit).count();
    let dots = mantissa.chars().filter(|&c| c == '.').count();
    let mantissa_ok = digits > 0 && dots <= 1 && digits + dots == mantissa.len();
    let exp_ok = exp.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && e.chars().all(|c| c.is_ascii_digit())
    });
    mantissa_ok && exp_ok
}

/// The largest decimal exponent `#e` will expand exactly (10^4000 is about
/// 13,300 bits), so `#e1e999999999` is refused instead of allocated.
const MAX_EXACT_DECIMAL_EXP: i64 = 4000;

/// `#e1.25` is exactly 5/4 and `#e0.1` exactly 1/10, read from the digits,
/// not from the nearest binary float.
fn parse_exact_decimal(s: &str, radix: u32) -> Option<Value> {
    if radix != 10 || !is_decimal(s) {
        return None;
    }
    let (neg, s) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let (mantissa, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], s[i + 1..].parse::<i64>().ok()?),
        None => (s, 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    // A trailing 0 (and one more power of ten) keeps the digit string
    // non-empty for "5." and ".5" alike.
    let digits: BigInt = format!("{int_part}{frac_part}0").parse().ok()?;
    let scale = exp - frac_part.len() as i64 - 1;
    if scale.abs() > MAX_EXACT_DECIMAL_EXP {
        return None;
    }
    let ten = BigInt::from(10).pow(scale.unsigned_abs() as u32);
    let mut r = if scale < 0 {
        BigRational::new(digits, ten)
    } else {
        BigRational::from_integer(digits * ten)
    };
    if neg {
        r = -r;
    }
    Some(from_ratio(r))
}

// ---------------------------------------------------------------------------
// Bitwise operations (SRFI 151 subset), on exact integers as infinite
// two's-complement bit strings.
// ---------------------------------------------------------------------------

/// The exact integer `a`, or a type error for `who`.
pub fn require_exact_integer(who: &str, v: &Value) -> Result<BigInt, LispError> {
    num(v)
        .and_then(Num::exact_integer)
        .ok_or_else(|| LispError::type_error(format!("exact integer ({who})"), format!("{v}")))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BitOp {
    And,
    Or,
    Xor,
}

pub fn bitwise(op: BitOp, args: &[BigInt]) -> Value {
    let identity = match op {
        BitOp::And => BigInt::from(-1),
        BitOp::Or | BitOp::Xor => BigInt::zero(),
    };
    from_bigint(args.iter().fold(identity, |acc, x| match op {
        BitOp::And => acc & x,
        BitOp::Or => acc | x,
        BitOp::Xor => acc ^ x,
    }))
}

pub fn bitwise_not(n: &BigInt) -> Value {
    from_bigint(-n - 1)
}

/// `arithmetic-shift`: left for a positive count, right (flooring) for a
/// negative one. A left shift past [`MAX_EXACT_BITS`] is refused.
pub fn arithmetic_shift(n: &BigInt, count: &BigInt) -> Result<Value, LispError> {
    let c = count.to_i64().ok_or_else(|| shift_too_big(count))?;
    if c >= 0 {
        let bits = n.bits().saturating_add(c.unsigned_abs());
        if !n.is_zero() && bits > MAX_EXACT_BITS {
            return Err(shift_too_big(count));
        }
        Ok(from_bigint(n << c.unsigned_abs()))
    } else {
        // `>>` on a negative BigInt rounds toward negative infinity, which is
        // the arithmetic shift R7RS-era libraries define.
        let shift = c.unsigned_abs().min(n.bits() + 1);
        Ok(from_bigint(n >> shift))
    }
}

fn shift_too_big(count: &BigInt) -> LispError {
    LispError::user(
        format!("arithmetic-shift: shifting by {count} exceeds {MAX_EXACT_BITS} bits"),
        vec![],
    )
}

/// SRFI 151 `bit-count`: the number of 1 bits of a non-negative n, or of 0
/// bits of a negative one.
pub fn bit_count(n: &BigInt) -> Value {
    let m = if n.is_negative() { -n - 1 } else { n.clone() };
    let ones: u64 = m
        .magnitude()
        .iter_u64_digits()
        .map(|d| u64::from(d.count_ones()))
        .sum();
    from_bigint(BigInt::from(ones))
}

/// SRFI 151 `integer-length`: the bits needed, excluding the sign.
pub fn integer_length(n: &BigInt) -> Value {
    let m = if n.is_negative() { -n - 1 } else { n.clone() };
    from_bigint(BigInt::from(m.bits()))
}

#[cfg(test)]
#[path = "numeric_tests.rs"]
mod tests;
