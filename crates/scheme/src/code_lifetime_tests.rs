//! Compiled code lives as long as something can still run it, and no longer.
//!
//! Every `eval` compiles new code objects. Before, the VM appended them to a
//! pool that was never cleared, so a long-lived editor grew by roughly a
//! kilobyte per evaluation. Now closures, frames, continuations, handlers and
//! parent code hold their code by reference count, so code nothing can reach
//! is freed, and code something can reach stays: these tests check both
//! directions.

use super::*;

fn vm() -> Vm {
    let mut vm = Vm::new();
    crate::stdlib::register_stdlib(&mut vm);
    crate::stdlib::register_r7rs_libraries(&mut vm);
    vm
}

fn int(v: Value) -> i64 {
    match v {
        Value::Int(n) => n,
        other => panic!("expected an integer, got {other:?}"),
    }
}

/// Evaluate `n` throwaway expressions, each compiling a lambda and a top
/// level, and return how many code objects the VM holds afterwards.
fn churn(vm: &mut Vm, n: usize) -> usize {
    for i in 0..n {
        let v = vm.eval(&format!("((lambda (x) (+ x {i})) 1)")).unwrap();
        assert_eq!(int(v), 1 + i as i64);
    }
    vm.code_objects()
}

#[test]
fn code_from_finished_evals_is_freed() {
    let mut vm = vm();
    let before = churn(&mut vm, 10);
    let after = churn(&mut vm, 5_000);
    // Each eval made two code objects; none of them can run again.
    assert!(
        after <= before,
        "code objects grew from {before} to {after} over 5,000 evals"
    );
}

#[test]
fn a_closure_keeps_its_code_and_its_children() {
    let mut vm = vm();
    // `make-adder`'s code holds the inner lambda's code, which is only
    // turned into a closure later, after many unrelated evals.
    vm.eval("(define (make-adder n) (lambda (x) (+ x n)))")
        .unwrap();
    churn(&mut vm, 2_000);
    assert_eq!(int(vm.eval("((make-adder 40) 2)").unwrap()), 42);
    let held = vm.code_objects();
    vm.eval("(set! make-adder #f)").unwrap();
    churn(&mut vm, 10);
    assert!(
        vm.code_objects() < held,
        "dropping the only closure must free its code"
    );
}

#[test]
fn a_continuation_keeps_the_top_level_code_it_captured() {
    let mut vm = vm();
    // The continuation's frame is the top-level code of this eval, which no
    // closure refers to: only the continuation keeps it.
    vm.eval("(define k #f)").unwrap();
    assert_eq!(
        int(vm
            .eval("(define r (+ 100 (call/cc (lambda (c) (set! k c) 1)))) r")
            .unwrap()),
        101
    );
    churn(&mut vm, 2_000);
    vm.eval("(k 5)").unwrap();
    assert_eq!(int(vm.eval("r").unwrap()), 105);
}

#[test]
fn a_guard_handler_survives_evals_inside_its_body() {
    let mut vm = vm();
    let v = vm
        .eval(
            "(guard (e (#t 7))
               (eval '((lambda (x) (+ x 1)) 1) (interaction-environment))
               (raise 'boom))",
        )
        .unwrap();
    assert_eq!(int(v), 7);
}

#[test]
fn a_library_procedure_runs_after_its_load_finished() {
    let mut vm = vm();
    vm.eval(
        "(define-library (lifetime test)
           (export twice)
           (import (scheme base))
           (begin (define (helper x) (* x 2))
                  (define (twice x) (helper x))))",
    )
    .unwrap();
    vm.eval("(import (lifetime test))").unwrap();
    churn(&mut vm, 2_000);
    assert_eq!(int(vm.eval("(twice 21)").unwrap()), 42);
}

#[test]
fn nested_eval_code_is_kept_while_its_closure_is() {
    let mut vm = vm();
    vm.eval("(define g (eval '(lambda (x) (* x 3)) (interaction-environment)))")
        .unwrap();
    churn(&mut vm, 2_000);
    assert_eq!(int(vm.eval("(g 14)").unwrap()), 42);
}

#[test]
fn a_procedure_can_still_name_its_source_after_churn() {
    let mut vm = vm();
    vm.eval_with_file("(define (located x) x)", "located.scm")
        .unwrap();
    churn(&mut vm, 500);
    let Value::Closure(c) = vm.eval("located").unwrap() else {
        panic!("located is not a closure");
    };
    let (file, _) = crate::introspect::closure_source(&c);
    assert_eq!(file.as_deref(), Some("located.scm"));
}
