//! R7RS §6.2 numbers, and the SRFI 151 bitwise subset: every numeric
//! procedure, registered over the one tower in [`crate::numeric`].
//!
//! ## mae-scheme spec stances (§6.2)
//! - **Exact integers** have unlimited size: an `i64` fixnum, promoted to a
//!   bignum when it does not fit. Exact arithmetic never becomes a float.
//! - **Exact rationals**: `(/ 6 4)` is `3/2`. Only an inexact operand makes a
//!   result inexact.
//! - **Inexact reals**: `f64` IEEE 754 double precision.
//! - **Complex numbers**: not supported; `complex?` is `#t` for every number
//!   (R7RS §6.2.1). `(sqrt -4)` is `+nan.0`, as before.
//! - **`exact`** of a float is its exact value: `(exact 1.5)` is `3/2`, and
//!   `(exact +inf.0)` is an error.
//! - **Implementation restriction**: an exact result past
//!   [`numeric::MAX_EXACT_BITS`] (from `expt` or `arithmetic-shift`) is an
//!   error, not an allocation.
//! - **Division by zero** is an error, exact or inexact.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::lisp_error::{Arity, LispError};
use crate::numeric::{self, BitOp, IntDiv, Num, Rounding};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

pub fn register(vm: &mut Vm) {
    register_operations(vm);
    register_comparisons(vm);
    register_integer_division(vm);
    register_rounding(vm);
    register_exactness(vm);
    register_predicates(vm);
    register_powers(vm);
    register_text(vm);
    register_bitwise(vm);
}

type Prim = fn(&[Value]) -> Result<Value, LispError>;

fn pure(vm: &mut Vm, name: &str, doc: &str, arity: Arity, f: Prim) {
    vm.register_fn(name, doc, arity, tier::PURE, f);
}

fn nums(args: &[Value]) -> Result<Vec<Num<'_>>, LispError> {
    args.iter().map(numeric::require).collect()
}

/// Fold a variadic operation left to right from `init`.
///
/// Fixnums are combined natively (`fix`, a checked i64 operation) until one
/// overflows or a non-fixnum argument appears, and only then does the tower
/// take over, from the value reached so far. A loop's `(+ i 1)` never leaves
/// the native part: through the tower it cost several times the instructions
/// and made a text-scanning checker about 25% slower than before the tower.
///
/// Generic over the operations so each primitive gets its own copy with the
/// checked i64 operation inlined: through a function pointer it was an
/// indirect call per argument.
#[inline(always)]
fn fold(
    args: &[Value],
    init: Value,
    fix: impl Fn(i64, i64) -> Option<i64>,
    op: impl Fn(Num, Num) -> Value,
) -> Result<Value, LispError> {
    // Two fixnums, the usual call, with no setup at all.
    if let (Value::Int(n), [Value::Int(m)]) = (&init, args) {
        if let Some(r) = fix(*n, *m) {
            return Ok(Value::Int(r));
        }
    }
    let mut rest = args;
    let mut acc = init;
    if let Value::Int(mut n) = acc {
        while let [Value::Int(m), tail @ ..] = rest {
            match fix(n, *m) {
                Some(r) => n = r,
                None => break,
            }
            rest = tail;
        }
        acc = Value::Int(n);
    }
    for a in rest {
        let b = numeric::require(a)?;
        acc = op(numeric::require(&acc)?, b);
    }
    Ok(acc)
}

pub(crate) fn add(args: &[Value]) -> Result<Value, LispError> {
    fold(args, Value::Int(0), i64::checked_add, numeric::add)
}

pub(crate) fn mul(args: &[Value]) -> Result<Value, LispError> {
    fold(args, Value::Int(1), i64::checked_mul, numeric::mul)
}

pub(crate) fn sub(args: &[Value]) -> Result<Value, LispError> {
    let first = numeric::require(&args[0])?;
    if args.len() == 1 {
        return Ok(numeric::neg(first));
    }
    fold(&args[1..], args[0].clone(), i64::checked_sub, numeric::sub)
}

fn register_operations(vm: &mut Vm) {
    pure(vm, "+", "Add numbers", Arity::Variadic(0), add);
    pure(vm, "*", "Multiply numbers", Arity::Variadic(0), mul);
    pure(vm, "-", "Subtract numbers", Arity::Variadic(1), sub);
    pure(vm, "/", "Divide numbers", Arity::Variadic(1), |args| {
        if args.len() == 1 {
            return numeric::div(Num::Fix(1), numeric::require(&args[0])?);
        }
        let mut acc = args[0].clone();
        numeric::require(&acc)?;
        for a in &args[1..] {
            acc = numeric::div(numeric::require(&acc)?, numeric::require(a)?)?;
        }
        Ok(acc)
    });
    pure(vm, "abs", "Absolute value", Arity::Fixed(1), |args| {
        Ok(numeric::abs(numeric::require(&args[0])?))
    });
    pure(vm, "square", "Square a number", Arity::Fixed(1), |args| {
        let n = numeric::require(&args[0])?;
        Ok(numeric::mul(n, n))
    });
    pure(
        vm,
        "min",
        "Minimum of numbers",
        Arity::Variadic(1),
        |args| extremum(args, Ordering::Less),
    );
    pure(
        vm,
        "max",
        "Maximum of numbers",
        Arity::Variadic(1),
        |args| extremum(args, Ordering::Greater),
    );
}

/// `min`/`max`: the extreme argument, inexact if any argument is (§6.2.6).
/// A NaN argument makes the result NaN.
fn extremum(args: &[Value], want: Ordering) -> Result<Value, LispError> {
    let ns = nums(args)?;
    let mut best = ns[0];
    for &n in &ns[1..] {
        match numeric::compare(n, best) {
            None => return Ok(Value::Float(f64::NAN)),
            Some(o) if o == want => best = n,
            Some(_) => {}
        }
    }
    if ns.iter().any(|n| !n.is_exact()) {
        return Ok(numeric::to_inexact(best));
    }
    Ok(numeric::to_value(best))
}

fn register_comparisons(vm: &mut Vm) {
    let ops: [(&str, &str, Prim); 5] = [
        ("=", "Numeric equality", |a| {
            chain(a, |o| o == Ordering::Equal)
        }),
        ("<", "Less than", |a| chain(a, |o| o == Ordering::Less)),
        (">", "Greater than", |a| {
            chain(a, |o| o == Ordering::Greater)
        }),
        ("<=", "Less or equal", |a| {
            chain(a, |o| o != Ordering::Greater)
        }),
        (">=", "Greater or equal", |a| {
            chain(a, |o| o != Ordering::Less)
        }),
    ];
    for (name, doc, f) in ops {
        pure(vm, name, doc, Arity::Variadic(2), f);
    }
}

/// Each adjacent pair satisfies `ok`; any NaN makes the chain false. Every
/// argument must be a number, even past a pair that already fails. Nothing
/// is allocated (this answers every `(< i n)` of a loop), and two fixnums,
/// the usual case, are compared directly.
pub(crate) fn chain(args: &[Value], ok: fn(Ordering) -> bool) -> Result<Value, LispError> {
    if let [Value::Int(a), Value::Int(b)] = args {
        return Ok(Value::Bool(ok(a.cmp(b))));
    }
    for a in args {
        numeric::require(a)?;
    }
    let mut holds = true;
    for w in args.windows(2) {
        let (a, b) = (numeric::require(&w[0])?, numeric::require(&w[1])?);
        if !numeric::compare(a, b).is_some_and(ok) {
            holds = false;
            break;
        }
    }
    Ok(Value::Bool(holds))
}

fn register_integer_division(vm: &mut Vm) {
    let ops: [(&str, &str, IntDiv); 7] = [
        ("quotient", "Integer division, truncated", IntDiv::TruncQuot),
        (
            "remainder",
            "Remainder of truncated division",
            IntDiv::TruncRem,
        ),
        ("modulo", "Remainder of floor division", IntDiv::FloorRem),
        (
            "truncate-quotient",
            "Truncated division quotient",
            IntDiv::TruncQuot,
        ),
        (
            "truncate-remainder",
            "Truncated division remainder",
            IntDiv::TruncRem,
        ),
        (
            "floor-quotient",
            "Floor division quotient",
            IntDiv::FloorQuot,
        ),
        (
            "floor-remainder",
            "Floor division remainder",
            IntDiv::FloorRem,
        ),
    ];
    for (name, doc, kind) in ops {
        vm.register_fn(name, doc, Arity::Fixed(2), tier::PURE, move |args| {
            two_ints(name, args, kind)
        });
    }
    // Multiple values are a list in this runtime (see base.rs, §6.10).
    pure(
        vm,
        "floor/",
        "Floor division: quotient and remainder",
        Arity::Fixed(2),
        |args| {
            let q = two_ints("floor/", args, IntDiv::FloorQuot)?;
            Ok(Value::list(vec![
                q,
                two_ints("floor/", args, IntDiv::FloorRem)?,
            ]))
        },
    );
    pure(
        vm,
        "truncate/",
        "Truncated division: quotient and remainder",
        Arity::Fixed(2),
        |args| {
            let q = two_ints("truncate/", args, IntDiv::TruncQuot)?;
            Ok(Value::list(vec![
                q,
                two_ints("truncate/", args, IntDiv::TruncRem)?,
            ]))
        },
    );
    pure(
        vm,
        "gcd",
        "Greatest common divisor",
        Arity::Variadic(0),
        |args| numeric::gcd_lcm("gcd", &nums(args)?, false),
    );
    pure(
        vm,
        "lcm",
        "Least common multiple",
        Arity::Variadic(0),
        |args| numeric::gcd_lcm("lcm", &nums(args)?, true),
    );
}

fn two_ints(who: &str, args: &[Value], kind: IntDiv) -> Result<Value, LispError> {
    let a = numeric::require(&args[0])?;
    numeric::int_div(who, a, numeric::require(&args[1])?, kind)
}

fn register_rounding(vm: &mut Vm) {
    let ops: [(&str, &str, Rounding); 4] = [
        (
            "floor",
            "Largest integer not greater than x",
            Rounding::Floor,
        ),
        (
            "ceiling",
            "Smallest integer not less than x",
            Rounding::Ceiling,
        ),
        ("truncate", "Truncate toward zero", Rounding::Truncate),
        (
            "round",
            "Round to nearest integer, ties to even",
            Rounding::Round,
        ),
    ];
    for (name, doc, mode) in ops {
        vm.register_fn(name, doc, Arity::Fixed(1), tier::PURE, move |args| {
            Ok(numeric::round(numeric::require(&args[0])?, mode))
        });
    }
    pure(
        vm,
        "numerator",
        "Numerator of a rational",
        Arity::Fixed(1),
        |args| numeric::numerator_denominator(numeric::require(&args[0])?, false),
    );
    pure(
        vm,
        "denominator",
        "Denominator of a rational",
        Arity::Fixed(1),
        |args| numeric::numerator_denominator(numeric::require(&args[0])?, true),
    );
    pure(
        vm,
        "rationalize",
        "Simplest rational within tolerance",
        Arity::Fixed(2),
        |args| {
            let x = numeric::require(&args[0])?;
            Ok(numeric::rationalize(x, numeric::require(&args[1])?))
        },
    );
}

fn register_exactness(vm: &mut Vm) {
    for name in ["exact", "inexact->exact"] {
        pure(vm, name, "Convert to exact", Arity::Fixed(1), |args| {
            numeric::to_exact(numeric::require(&args[0])?)
        });
    }
    for name in ["inexact", "exact->inexact"] {
        pure(vm, name, "Convert to inexact", Arity::Fixed(1), |args| {
            Ok(numeric::to_inexact(numeric::require(&args[0])?))
        });
    }
}

/// A predicate over a number; a non-number is a type error.
fn num_pred(vm: &mut Vm, name: &str, doc: &str, p: fn(Num) -> bool) {
    vm.register_fn(name, doc, Arity::Fixed(1), tier::PURE, move |args| {
        Ok(Value::Bool(p(numeric::require(&args[0])?)))
    });
}

/// A type predicate: any value, never an error.
fn type_pred(vm: &mut Vm, name: &str, doc: &str, p: fn(Option<Num>) -> bool) {
    vm.register_fn(name, doc, Arity::Fixed(1), tier::PURE, move |args| {
        Ok(Value::Bool(p(numeric::num(&args[0]))))
    });
}

fn register_predicates(vm: &mut Vm) {
    num_pred(vm, "zero?", "Is zero?", |n| n.is_zero());
    num_pred(vm, "positive?", "Is positive?", |n| n.signum() == Some(1));
    num_pred(vm, "negative?", "Is negative?", |n| n.signum() == Some(-1));
    num_pred(vm, "exact?", "Is exact?", |n| n.is_exact());
    num_pred(vm, "inexact?", "Is inexact?", |n| !n.is_exact());
    num_pred(vm, "nan?", "Is NaN?", |n| n.signum().is_none());
    num_pred(vm, "infinite?", "Is infinite?", |n| {
        n.to_f64().is_infinite() && !n.is_exact()
    });
    num_pred(vm, "finite?", "Is finite?", |n| {
        n.is_exact() || n.to_f64().is_finite()
    });
    type_pred(vm, "number?", "Is number?", |n| n.is_some());
    type_pred(vm, "complex?", "Is complex? (every number)", |n| {
        n.is_some()
    });
    type_pred(vm, "real?", "Is real? (every number)", |n| n.is_some());
    type_pred(vm, "rational?", "Is rational?", |n| {
        n.is_some_and(|n| n.is_exact() || n.to_f64().is_finite())
    });
    type_pred(vm, "integer?", "Is integer?", |n| {
        n.is_some_and(Num::is_integer)
    });
    type_pred(vm, "exact-integer?", "Is exact integer?", |n| {
        matches!(n, Some(Num::Fix(_) | Num::Big(_)))
    });
    type_pred(vm, "exact-rational?", "Is exact rational?", |n| {
        n.is_some_and(Num::is_exact)
    });
    for (name, odd) in [("odd?", true), ("even?", false)] {
        vm.register_fn(
            name,
            "Parity of an integer",
            Arity::Fixed(1),
            tier::PURE,
            move |args| {
                let r = two_ints_with(name, &args[0], 2)?;
                Ok(Value::Bool(numeric::require(&r)?.is_zero() != odd))
            },
        );
    }
}

/// `n` modulo the fixnum `m`, as an integer division (so the type checks
/// and inexact integers behave as `modulo` does).
fn two_ints_with(who: &str, n: &Value, m: i64) -> Result<Value, LispError> {
    numeric::int_div(who, numeric::require(n)?, Num::Fix(m), IntDiv::FloorRem)
}

fn register_powers(vm: &mut Vm) {
    pure(vm, "expt", "Raise to power", Arity::Fixed(2), |args| {
        numeric::expt(numeric::require(&args[0])?, numeric::require(&args[1])?)
    });
    pure(vm, "sqrt", "Square root", Arity::Fixed(1), |args| {
        Ok(numeric::sqrt(numeric::require(&args[0])?))
    });
    pure(
        vm,
        "exact-integer-sqrt",
        "Integer square root: (s r)",
        Arity::Fixed(1),
        |args| {
            let (s, r) = numeric::exact_integer_sqrt(numeric::require(&args[0])?)?;
            Ok(Value::list(vec![s, r]))
        },
    );
}

fn register_text(vm: &mut Vm) {
    pure(
        vm,
        "number->string",
        "Convert number to string",
        Arity::Variadic(1),
        |args| {
            let radix = radix_arg(args, "number->string")?;
            let s = numeric::to_string_radix(numeric::require(&args[0])?, radix)?;
            Ok(Value::String(Rc::from(s.as_str())))
        },
    );
    pure(
        vm,
        "string->number",
        "Parse string to number",
        Arity::Variadic(1),
        |args| {
            let radix = radix_arg(args, "string->number")?;
            Ok(numeric::parse(args[0].as_str()?, radix).unwrap_or(Value::Bool(false)))
        },
    );
}

fn radix_arg(args: &[Value], who: &str) -> Result<u32, LispError> {
    let Some(r) = args.get(1) else {
        return Ok(10);
    };
    match r.as_int()? {
        n @ 2..=36 => Ok(n as u32),
        _ => Err(LispError::user(
            format!("{who}: radix must be 2..36"),
            vec![],
        )),
    }
}

fn register_bitwise(vm: &mut Vm) {
    let ops: [(&str, &str, BitOp); 3] = [
        ("bitwise-and", "Bitwise AND (SRFI 151)", BitOp::And),
        ("bitwise-ior", "Bitwise inclusive OR (SRFI 151)", BitOp::Or),
        ("bitwise-xor", "Bitwise exclusive OR (SRFI 151)", BitOp::Xor),
    ];
    for (name, doc, op) in ops {
        vm.register_fn(name, doc, Arity::Variadic(0), tier::PURE, move |args| {
            let ns = args
                .iter()
                .map(|a| numeric::require_exact_integer(name, a))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(numeric::bitwise(op, &ns))
        });
    }
    pure(
        vm,
        "bitwise-not",
        "Bitwise NOT (SRFI 151)",
        Arity::Fixed(1),
        |args| {
            Ok(numeric::bitwise_not(&numeric::require_exact_integer(
                "bitwise-not",
                &args[0],
            )?))
        },
    );
    pure(
        vm,
        "arithmetic-shift",
        "Shift left (count > 0) or right (SRFI 151)",
        Arity::Fixed(2),
        |args| {
            let n = numeric::require_exact_integer("arithmetic-shift", &args[0])?;
            let c = numeric::require_exact_integer("arithmetic-shift", &args[1])?;
            numeric::arithmetic_shift(&n, &c)
        },
    );
    pure(
        vm,
        "bit-count",
        "Number of 1 bits, or 0 bits if negative (SRFI 151)",
        Arity::Fixed(1),
        |args| {
            Ok(numeric::bit_count(&numeric::require_exact_integer(
                "bit-count",
                &args[0],
            )?))
        },
    );
    pure(
        vm,
        "integer-length",
        "Bits needed, excluding sign (SRFI 151)",
        Arity::Fixed(1),
        |args| {
            Ok(numeric::integer_length(&numeric::require_exact_integer(
                "integer-length",
                &args[0],
            )?))
        },
    );
}

#[cfg(test)]
#[path = "numbers_tests.rs"]
mod tests;
