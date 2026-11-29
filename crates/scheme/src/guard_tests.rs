//! `guard` wherever it appears: as an argument of a call, at top level, in a
//! tail call, and with clauses that read and set the enclosing variables.
//! Until the handler ran as its own lambda, a guard that caught while it was
//! an operand overwrote a pending operand or underflowed the stack (reported
//! against v0.14.228; see `mutants/scheme-guard.toml`).

use crate::runtime::SchemeRuntime;

fn ev(rt: &mut SchemeRuntime, code: &str) -> String {
    rt.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn a_guard_that_catches_as_an_argument_returns_its_value() {
    let mut rt = SchemeRuntime::new().unwrap();
    for (code, want) in [
        (
            r#"(list (guard (e (#t 'caught)) (error "boom")))"#,
            "(caught)",
        ),
        (
            r#"(list 1 (guard (e (#t 'caught)) (error "boom")))"#,
            "(1 caught)",
        ),
        (
            r#"(list 1 2 (guard (e (#t 'caught)) (raise 'x)) 4)"#,
            "(1 2 caught 4)",
        ),
        (
            r#"(list (guard (e (#t 'caught)) (raise-continuable 'x)))"#,
            "(caught)",
        ),
        (r#"(list (guard (e (else 'caught)) (car 1)))"#, "(caught)"),
        (r#"(+ 1 (guard (e ((symbol? e) 10)) (raise 'x)))"#, "11"),
        (r#"(list (guard (e (#t 'caught)) 42))"#, "(42)"),
    ] {
        assert_eq!(ev(&mut rt, code), want, "{code}");
    }
    ev(
        &mut rt,
        r#"(define (f) (list (guard (e (#t 'caught)) (error "boom"))))"#,
    );
    assert_eq!(ev(&mut rt, "(f)"), "(caught)");
}

#[test]
fn a_guard_at_top_level_binds_no_global() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(
        ev(&mut rt, "(guard (guard-var-xyz (#t 'caught)) (raise 'x))"),
        "caught"
    );
    assert!(
        rt.eval("guard-var-xyz").is_err(),
        "the guard variable leaked as a global"
    );
}

#[test]
fn an_unmatched_clause_still_reaches_the_outer_guard() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(
        ev(
            &mut rt,
            "(guard (o (#t (list 'outer o))) (list 1 (guard (i ((string? i) 'inner)) (raise 'sym))))"
        ),
        "(outer sym)"
    );
}

#[test]
fn the_clauses_see_and_set_the_enclosing_variables() {
    let mut rt = SchemeRuntime::new().unwrap();
    ev(
        &mut rt,
        "(define (f a) (list (guard (e (#t (+ a 1))) (raise 'x))))",
    );
    assert_eq!(ev(&mut rt, "(f 41)"), "(42)");
    assert_eq!(
        ev(
            &mut rt,
            "(let ((n 0)) (guard (e (#t (set! n 5))) (raise 'x)) n)"
        ),
        "5"
    );
    // The guard variable shadows an outer one, inside the clauses only.
    assert_eq!(
        ev(
            &mut rt,
            "(let ((e 'outer)) (list (guard (e (#t e)) (raise 'inner)) e))"
        ),
        "(inner outer)"
    );
}

#[test]
fn a_guard_in_tail_position_does_not_grow_the_stack() {
    let mut rt = SchemeRuntime::new().unwrap();
    ev(
        &mut rt,
        "(define (spin n) (if (= n 0) 'done (guard (e (#t (spin (- n 1)))) (raise 'x))))",
    );
    assert_eq!(ev(&mut rt, "(spin 10000)"), "done");
}

/// Referring to an unbound variable raises a condition a guard catches, as
/// any other error does.
#[test]
fn a_guard_catches_an_unbound_variable() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(
        ev(&mut rt, "(guard (e (#t 'caught)) no-such-variable-xyz)"),
        "caught"
    );
    assert_eq!(
        ev(
            &mut rt,
            "(list (guard (e (#t 'caught)) no-such-variable-xyz))"
        ),
        "(caught)"
    );
}
