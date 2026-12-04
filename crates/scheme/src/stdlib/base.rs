//! R7RS §6.1, §6.3-6.5, §6.10-6.12: Core primitives.
//!
//! Equivalence predicates, booleans, pairs/lists, symbols, control flow,
//! exceptions, and eval. Numbers (§6.2) live in `numbers.rs`, over the one
//! tower in `crate::numeric`.
//!
//! ## mae-scheme spec stances
//!
//! Where R7RS leaves behavior implementation-defined, mae-scheme makes the
//! following choices. Each is documented at the point of implementation and
//! here for reference.
//!
//! ### Numbers (§6.2)
//! - See the stances in `numbers.rs`.
//!
//! ### Pairs and lists (§6.4)
//! - **Immutable pairs** (ADR-009): pairs are shared `Rc` cells, so
//!   `set-car!`, `set-cdr!` and `list-set!` are registered only to raise an
//!   "immutable" error with a hint. Build new lists, or keep mutable state in
//!   a vector or a hash table.
//!
//! ### Multiple values (§6.10)
//! - **Values representation**: `(values x)` returns `x` directly.
//!   `(values x y z)` returns a list `(x y z)`. This is a pragmatic choice —
//!   true multi-value return would require VM-level support for a separate
//!   values type. `call-with-values` and `receive` work correctly with
//!   this representation via compiler-level desugaring.
//!
//! ### Eval (§6.12)
//! - **`eval`** is a compiler special form that emits an `Op::Eval` opcode.
//!   The VM converts the datum to string, re-parses, and evaluates it.
//!   This is correct for quoted data `(eval '(+ 1 2))` which is the
//!   standard use case. The environment argument is accepted but ignored —
//!   all eval happens in the interaction environment.
//!
//! ### Tail calls (§3.5)
//! - **Proper tail calls**: Guaranteed via `TAIL_CALL` opcode. Includes
//!   tail position in `if`, `cond`, `case`, `and`, `or`, `when`, `unless`,
//!   `let`, `let*`, `letrec`, `begin`, `do`, `guard`, and named `let`.
//!
//! ### Continuations (§6.10)
//! - **Full call/cc**: Captures entire VM state (stack + frames). One-shot
//!   and multi-shot invocation supported. `dynamic-wind` is implemented
//!   in Scheme (bootstrap) using `guard` for exception safety.
//!
//! @ai-caution: [architecture-debt] long-standing accepted size debt in
//! `docs/AUDIT_BASELINE.json`; the numeric section moved out to `numbers.rs`.
//! See ROADMAP.md, "Architecture Debt".

use std::cell::RefCell;
use std::rc::Rc;

use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

/// Check if a value is an error object (tagged vector starting with 'error-object).
fn is_error_object(v: &Value) -> bool {
    get_error_object_fields(v).is_some()
}

/// Extract error object fields if value is a tagged error vector.
fn get_error_object_fields(v: &Value) -> Option<Vec<Value>> {
    if let Value::Vector(rc) = v {
        let fields = rc.borrow();
        if fields.len() == 4 {
            if let Value::Symbol(s) = &fields[0] {
                if s.name() == "error-object" {
                    return Some(fields.to_vec());
                }
            }
        }
    }
    None
}

/// Apply a sequence of car/cdr operations encoded as bytes (b'a' or b'd').
/// The path is applied right-to-left: "addr" means cdr(cdr(car(x))).
fn apply_cxr_path(path: &[u8], val: &Value) -> Result<Value, LispError> {
    let mut result = val.clone();
    // Path is read right-to-left (innermost operation first)
    for &ch in path.iter().rev() {
        result = match ch {
            b'a' => result.car()?,
            b'd' => result.cdr()?,
            _ => unreachable!(),
        };
    }
    Ok(result)
}

/// Register all cXr accessors (2-deep through 4-deep).
/// R7RS §6.4 defines caar..cddr; (scheme cxr) adds 3-deep and 4-deep.
fn register_cxr_accessors(vm: &mut Vm) {
    // Generate all a/d combinations for depths 2, 3, 4
    for depth in 2..=4 {
        let count = 1usize << depth; // 4, 8, 16 combinations per depth
        for i in 0..count {
            let mut name = String::with_capacity(depth + 2);
            name.push('c');
            let mut path = Vec::with_capacity(depth);
            for bit in (0..depth).rev() {
                let ch = if (i >> bit) & 1 == 0 { b'a' } else { b'd' };
                name.push(ch as char);
                path.push(ch);
            }
            name.push('r');

            let doc = format!("Composition of {depth} car/cdr operations");
            vm.register_fn(&name, &doc, Arity::Fixed(1), tier::PURE, move |args| {
                apply_cxr_path(&path, &args[0])
            });
        }
    }
}

pub fn register(vm: &mut Vm) {
    register_equivalence(vm);
    register_booleans(vm);
    register_pairs_lists(vm);
    register_symbols(vm);
    register_control(vm);
    register_exceptions(vm);
    register_type_predicates(vm);
    register_list_ops(vm);
}

// -- §6.1 Equivalence predicates --

fn register_equivalence(vm: &mut Vm) {
    vm.register_fn(
        "eq?",
        "Identity equality",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].is_eq(&args[1]))),
    );

    vm.register_fn(
        "eqv?",
        "Equivalent values (same as eq? for atoms)",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].is_eqv(&args[1]))),
    );

    vm.register_fn(
        "equal?",
        "Recursive structural equality",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].is_equal(&args[1]))),
    );
}

// -- §6.3 Booleans --

fn register_booleans(vm: &mut Vm) {
    vm.register_fn("not", "Boolean not", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Bool(args[0].is_false()))
    });

    vm.register_fn(
        "boolean=?",
        "Boolean equality",
        Arity::Variadic(2),
        tier::PURE,
        |args| {
            let first = args[0].is_true();
            Ok(Value::Bool(args[1..].iter().all(|a| a.is_true() == first)))
        },
    );
}

// -- §6.4 Pairs and lists --

fn register_pairs_lists(vm: &mut Vm) {
    vm.register_fn(
        "cons",
        "Construct pair",
        Arity::Fixed(2),
        tier::PURE,
        |args| Ok(Value::cons(args[0].clone(), args[1].clone())),
    );

    vm.register_fn(
        "car",
        "First of pair",
        Arity::Fixed(1),
        tier::PURE,
        |args| args[0].car(),
    );

    vm.register_fn("cdr", "Rest of pair", Arity::Fixed(1), tier::PURE, |args| {
        args[0].cdr()
    });

    vm.register_fn(
        "set-car!",
        "Set car of pair",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            if matches!(&args[0], Value::Pair(_)) {
                Err(LispError::immutable("pair (set-car!)"))
            } else {
                Err(LispError::type_error("pair", format!("{}", args[0])))
            }
        },
    );

    vm.register_fn(
        "set-cdr!",
        "Set cdr of pair",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            if matches!(&args[0], Value::Pair(_)) {
                Err(LispError::immutable("pair (set-cdr!)"))
            } else {
                Err(LispError::type_error("pair", format!("{}", args[0])))
            }
        },
    );

    // mae-scheme: pairs are immutable (Rc-based). list-set! is registered
    // with a helpful error message rather than being absent.
    vm.register_fn(
        "list-set!",
        "Set element of list. Error: mae-scheme pairs are immutable. Build new lists with cons/append.",
        Arity::Fixed(3), tier::PURE,
        |_args| Err(LispError::user(
            "list-set!: mae-scheme pairs are immutable. Use (append (list-head lst k) (cons new-val (list-tail lst (+ k 1)))) to construct a modified list.",
            vec![],
        )),
    );

    vm.register_fn(
        "list",
        "Construct list",
        Arity::Variadic(0),
        tier::PURE,
        |args| Ok(Value::list(args.to_vec())),
    );

    vm.register_fn(
        "length",
        "Length of list",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let mut len = 0i64;
            let mut current = args[0].clone();
            loop {
                match current {
                    Value::Null => return Ok(Value::Int(len)),
                    Value::Pair(p) => {
                        len += 1;
                        current = p.1.clone();
                    }
                    _ => return Err(LispError::type_error("proper list", format!("{}", args[0]))),
                }
            }
        },
    );

    vm.register_fn(
        "append",
        "Append lists",
        Arity::Variadic(0),
        tier::PURE,
        |args| {
            if args.is_empty() {
                return Ok(Value::Null);
            }
            if args.len() == 1 {
                return Ok(args[0].clone());
            }
            let mut elems = Vec::new();
            for a in &args[..args.len() - 1] {
                let mut cur = a.clone();
                loop {
                    match cur {
                        Value::Null => break,
                        Value::Pair(p) => {
                            elems.push(p.0.clone());
                            cur = p.1.clone();
                        }
                        _ => return Err(LispError::type_error("list", format!("{a}"))),
                    }
                }
            }
            let mut result = args.last().unwrap().clone();
            for elem in elems.into_iter().rev() {
                result = Value::cons(elem, result);
            }
            Ok(result)
        },
    );

    vm.register_fn(
        "reverse",
        "Reverse a list",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let v = args[0]
                .to_vec()
                .map_err(|_| LispError::type_error("list", format!("{}", args[0])))?;
            let reversed: Vec<Value> = v.into_iter().rev().collect();
            Ok(Value::list(reversed))
        },
    );

    vm.register_fn(
        "list-tail",
        "Return sublist after k elements",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let k = args[1].as_int()? as usize;
            let mut cur = args[0].clone();
            for _ in 0..k {
                cur = match cur {
                    Value::Pair(p) => p.1.clone(),
                    _ => return Err(LispError::user("list-tail: index out of range", vec![])),
                };
            }
            Ok(cur)
        },
    );

    vm.register_fn(
        "list-ref",
        "Return k-th element",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let k = args[1].as_int()? as usize;
            let mut cur = args[0].clone();
            for _ in 0..k {
                cur = match cur {
                    Value::Pair(p) => p.1.clone(),
                    _ => return Err(LispError::user("list-ref: index out of range", vec![])),
                };
            }
            cur.car()
        },
    );

    vm.register_fn(
        "list?",
        "Is a proper list?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(args[0].is_list())),
    );

    // R7RS §6.4 + (scheme cxr): generic cXr accessor registration.
    // Parses the a/d path from the name and applies car/cdr right-to-left.
    // Generates all 2-deep, 3-deep, and 4-deep combinations (28 functions).
    register_cxr_accessors(vm);

    // Association lists
    // assoc is defined in Scheme bootstrap (supports optional comparator)

    vm.register_fn(
        "assv",
        "Find in alist by eqv?",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let key = &args[0];
            let mut cur = args[1].clone();
            loop {
                match cur {
                    Value::Null => return Ok(Value::Bool(false)),
                    Value::Pair(p) => {
                        if let Value::Pair(entry) = &p.0 {
                            if entry.0.is_eqv(key) {
                                return Ok(p.0.clone());
                            }
                        }
                        cur = p.1.clone();
                    }
                    _ => return Err(LispError::type_error("list", format!("{}", args[1]))),
                }
            }
        },
    );

    vm.register_fn(
        "assq",
        "Find in alist by eq?",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let key = &args[0];
            let mut cur = args[1].clone();
            loop {
                match cur {
                    Value::Null => return Ok(Value::Bool(false)),
                    Value::Pair(p) => {
                        if let Value::Pair(entry) = &p.0 {
                            if entry.0.is_eq(key) {
                                return Ok(p.0.clone());
                            }
                        }
                        cur = p.1.clone();
                    }
                    _ => return Err(LispError::type_error("list", format!("{}", args[1]))),
                }
            }
        },
    );

    // member is defined in Scheme bootstrap (supports optional comparator)

    vm.register_fn(
        "memv",
        "Find in list by eqv?",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let key = &args[0];
            let mut cur = args[1].clone();
            loop {
                match cur {
                    Value::Null => return Ok(Value::Bool(false)),
                    Value::Pair(ref p) => {
                        if p.0.is_eqv(key) {
                            return Ok(cur);
                        }
                        cur = p.1.clone();
                    }
                    _ => return Err(LispError::type_error("list", format!("{}", args[1]))),
                }
            }
        },
    );

    vm.register_fn(
        "memq",
        "Find in list by eq?",
        Arity::Fixed(2),
        tier::PURE,
        |args| {
            let key = &args[0];
            let mut cur = args[1].clone();
            loop {
                match cur {
                    Value::Null => return Ok(Value::Bool(false)),
                    Value::Pair(ref p) => {
                        if p.0.is_eq(key) {
                            return Ok(cur);
                        }
                        cur = p.1.clone();
                    }
                    _ => return Err(LispError::type_error("list", format!("{}", args[1]))),
                }
            }
        },
    );

    // make-list, list-set!, list-copy
    vm.register_fn(
        "make-list",
        "Create list of k elements",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            let k = args[0].as_int()? as usize;
            let fill = if args.len() > 1 {
                args[1].clone()
            } else {
                Value::Undefined
            };
            Ok(Value::list(vec![fill; k]))
        },
    );

    vm.register_fn(
        "list-copy",
        "Shallow copy a list",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let elems = args[0]
                .to_vec()
                .map_err(|_| LispError::type_error("list", format!("{}", args[0])))?;
            Ok(Value::list(elems))
        },
    );

    vm.register_fn(
        "symbol=?",
        "Compare symbols",
        Arity::Variadic(2),
        tier::PURE,
        |args| {
            for arg in args {
                if !matches!(arg, Value::Symbol(_)) {
                    return Err(LispError::type_error("symbol", format!("{arg}")));
                }
            }
            for i in 0..args.len() - 1 {
                if !args[i].is_eq(&args[i + 1]) {
                    return Ok(Value::Bool(false));
                }
            }
            Ok(Value::Bool(true))
        },
    );
}

// -- §6.5 Symbols --

fn register_symbols(vm: &mut Vm) {
    vm.register_fn(
        "symbol->string",
        "Convert symbol to string",
        Arity::Fixed(1),
        tier::PURE,
        |args| match &args[0] {
            Value::Symbol(s) => Ok(Value::String(Rc::from(s.name()))),
            _ => Err(LispError::type_error("symbol", format!("{}", args[0]))),
        },
    );

    vm.register_fn(
        "string->symbol",
        "Convert string to symbol",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let s = args[0].as_str()?;
            Ok(Value::symbol(s))
        },
    );
}

// -- §6.10 Control --

fn register_control(vm: &mut Vm) {
    // `apply`, `call/cc` are compiled as special forms.
    // Register placeholders for dynamic lookups.

    vm.register_fn(
        "apply",
        "Apply procedure to list of arguments",
        Arity::Variadic(2),
        tier::PURE,
        |_args| {
            Err(LispError::internal(
                "apply must be compiled as a special form (use Op::Apply)",
            ))
        },
    );

    vm.register_fn(
        "call-with-current-continuation",
        "Capture current continuation",
        Arity::Fixed(1),
        tier::PURE,
        |_args| {
            Err(LispError::internal(
                "call/cc must be compiled as a special form",
            ))
        },
    );

    vm.register_fn(
        "call/cc",
        "Capture current continuation (alias)",
        Arity::Fixed(1),
        tier::PURE,
        |_args| {
            Err(LispError::internal(
                "call/cc must be compiled as a special form",
            ))
        },
    );

    vm.register_fn(
        "values",
        "Return multiple values",
        Arity::Variadic(0),
        tier::PURE,
        |args| {
            if args.len() == 1 {
                Ok(args[0].clone())
            } else {
                Ok(Value::list(args.to_vec()))
            }
        },
    );

    // call-with-values: since our `values` returns a list for multiple values,
    // we apply the consumer to the list elements.
    vm.register_fn(
        "call-with-values",
        "Call consumer with values from producer",
        Arity::Fixed(2),
        tier::PURE,
        |_args| {
            Err(LispError::internal(
                "call-with-values requires VM-level implementation",
            ))
        },
    );

    // R7RS §6.12 eval and environment specifiers
    vm.register_fn(
        "eval",
        "Evaluate expression in environment (stub)",
        Arity::Variadic(1),
        tier::PURE,
        |_args| {
            Err(LispError::user(
                "eval: not yet implemented (requires VM access at runtime)",
                vec![],
            ))
        },
    );

    vm.register_fn(
        "interaction-environment",
        "Return the interaction environment",
        Arity::Fixed(0),
        tier::PURE,
        |_args| Ok(Value::symbol("interaction")),
    );

    vm.register_fn(
        "scheme-report-environment",
        "Return the R7RS environment",
        Arity::Fixed(1),
        tier::PURE,
        |_args| Ok(Value::symbol("r7rs")),
    );
}

// -- §6.10 Higher-order list operations --

fn register_list_ops(vm: &mut Vm) {
    // Higher-order list ops and R7RS features implemented as Scheme code.
    // This follows the Chibi-Scheme pattern (init-7.scm).
    let bootstrap = r#"
        ;; List operations build in reverse and `reverse` once, so they run
        ;; in constant stack: a recursive (cons (f x) (map f rest)) overflows
        ;; the VM's frame limit on a list of a few thousand elements.
        ;; The loops are global %helpers, not named lets: a named let's
        ;; closure holds a cell holding itself, an Rc cycle that leaked the
        ;; closure and everything it captured (here: f) on every call.
        ;; R7RS §6.10 map — single-list only; multi-list via internal helpers
        (define (%map1 f l acc)
          (if (null? l)
              (reverse acc)
              (%map1 f (cdr l) (cons (f (car l)) acc))))

        (define (map1 f lst) (%map1 f lst '()))

        ;; Check if any list in the list-of-lists is null
        (define (any-null? lsts)
          (if (null? lsts) #f
              (if (null? (car lsts)) #t
                  (any-null? (cdr lsts)))))

        (define (map f . lsts)
          (if (null? (cdr lsts))
              (map1 f (car lsts))
              ;; Multi-list: stop at shortest list
              (%map-n f lsts '())))

        (define (%map-n f ls acc)
          (if (any-null? ls)
              (reverse acc)
              (%map-n f (map1 cdr ls) (cons (apply f (map1 car ls)) acc))))

        ;; R7RS §6.10 for-each — single and multi-list
        (define (for-each1 f lst)
          (if (null? lst)
              (void)
              (begin (f (car lst)) (for-each1 f (cdr lst)))))

        (define (for-each f . lsts)
          (if (null? (cdr lsts))
              (for-each1 f (car lsts))
              (%for-each-n f lsts)))

        (define (%for-each-n f ls)
          (if (any-null? ls)
              (void)
              (begin
                (apply f (map1 car ls))
                (%for-each-n f (map1 cdr ls)))))

        (define (%filter pred l acc)
          (cond ((null? l) (reverse acc))
                ((pred (car l)) (%filter pred (cdr l) (cons (car l) acc)))
                (else (%filter pred (cdr l) acc))))

        (define (filter pred lst) (%filter pred lst '()))

        (define (fold-left f init lst)
          (if (null? lst)
              init
              (fold-left f (f init (car lst)) (cdr lst))))

        (define (fold-right f init lst)
          (fold-left (lambda (acc x) (f x acc)) init (reverse lst)))

        (define (call-with-values producer consumer)
          (let ((vals (producer)))
            (if (list? vals)
                (apply consumer vals)
                (consumer vals))))

        ;; R7RS §6.4 + (scheme cxr): cXr accessors are registered
        ;; programmatically in Rust via register_cxr_accessors().
        ;; All 2-deep through 4-deep combinations (28 functions) are generated
        ;; from a/d path encoding. No depth limit beyond stack size.

        ;; R7RS §4.2.6 make-parameter — parameter objects as closures.
        ;; A parameter is a closure wrapping a mutable cell.
        ;; (param) → current value, (param v) → set value, returns void.
        (define (make-parameter init . args)
          (let ((value init)
                (converter (if (null? args) (lambda (x) x) (car args))))
            (lambda rest
              (if (null? rest)
                  value
                  (begin (set! value (converter (car rest))) (void))))))

        ;; R7RS §6.10 dynamic-wind — implemented as a compiler special form.
        ;; The compiler emits PushWinder/PopWinder opcodes that interact with
        ;; the VM's wind stack for proper call/cc semantics.

        ;; R7RS §6.7 string-for-each and string-map (multi-string)
        (define (string-for-each f . strs)
          (apply for-each f (map string->list strs)))

        (define (string-map f . strs)
          (list->string (apply map f (map string->list strs))))

        ;; R7RS §6.8 vector-for-each and vector-map (multi-vector)
        (define (vector-for-each f . vecs)
          (apply for-each f (map vector->list vecs)))

        (define (vector-map f . vecs)
          (list->vector (apply map f (map vector->list vecs))))

        ;; R7RS §6.13 call-with-port and file convenience functions
        (define (call-with-port port proc)
          (let ((result (proc port)))
            (close-port port)
            result))

        (define (call-with-input-file filename proc)
          (call-with-port (open-input-file filename) proc))

        (define (call-with-output-file filename proc)
          (call-with-port (open-output-file filename) proc))

        ;; R7RS §6.13.1 with-input-from-file / with-output-to-file
        ;; Uses dynamic-wind to ensure port is properly restored.
        (define (with-input-from-file filename thunk)
          (let ((port (open-input-file filename))
                (old-port (%current-input-port)))
            (dynamic-wind
              (lambda () (%set-current-input-port! port))
              (lambda () (let ((result (thunk)))
                           (close-input-port port)
                           result))
              (lambda () (%set-current-input-port! old-port)))))

        (define (with-output-to-file filename thunk)
          (let ((port (open-output-file filename))
                (old-port (%current-output-port)))
            (dynamic-wind
              (lambda () (%set-current-output-port! port))
              (lambda () (let ((result (thunk)))
                           (close-output-port port)
                           result))
              (lambda () (%set-current-output-port! old-port)))))

        ;; R7RS §4.2.5 Promises (delay/force)
        ;; Uses a mutable vector #(promise done? value/thunk)
        ;; Internal constructor
        (define (%make-promise-internal done? value)
          (vector 'promise done? value))

        ;; R7RS make-promise: wraps value in already-forced promise
        (define (make-promise obj)
          (if (and (vector? obj)
                   (> (vector-length obj) 0)
                   (eq? (vector-ref obj 0) 'promise))
              obj
              (%make-promise-internal #t obj)))

        (define (promise? obj)
          (and (vector? obj)
               (> (vector-length obj) 0)
               (eq? (vector-ref obj 0) 'promise)))

        (define-syntax delay
          (syntax-rules ()
            ((delay expr)
             (%make-promise-internal #f (lambda () expr)))))

        (define-syntax delay-force
          (syntax-rules ()
            ((delay-force expr)
             (%make-promise-internal #f (lambda () expr)))))

        ;; R7RS §4.2.5: force must iteratively force promises returned by
        ;; delay-force, enabling iterative lazy algorithms without stack growth.
        (define (force promise)
          (if (not (promise? promise))
              promise
              (if (vector-ref promise 1)
                  (vector-ref promise 2)
                  (let ((val ((vector-ref promise 2))))
                    (if (promise? val)
                        ;; delay-force case: the thunk returned another promise.
                        ;; Transfer its contents into this promise and force again.
                        (begin
                          (vector-set! promise 1 (vector-ref val 1))
                          (vector-set! promise 2 (vector-ref val 2))
                          (vector-set! val 1 #t)
                          (vector-set! val 2 promise)
                          (force promise))
                        ;; Normal delay case: memoize and return.
                        (begin
                          (vector-set! promise 1 #t)
                          (vector-set! promise 2 val)
                          val))))))

        ;; R7RS §6.4: member with optional comparator
        ;; Global helpers, not named lets: see %map1.
        (define (%member obj l compare)
          (cond ((null? l) #f)
                ((compare obj (car l)) l)
                (else (%member obj (cdr l) compare))))

        (define (member obj lst . rest)
          (%member obj lst (if (null? rest) equal? (car rest))))

        ;; R7RS §6.4: assoc with optional comparator
        (define (%assoc obj l compare)
          (cond ((null? l) #f)
                ((compare obj (caar l)) (car l))
                (else (%assoc obj (cdr l) compare))))

        (define (assoc obj alist . rest)
          (%assoc obj alist (if (null? rest) equal? (car rest))))

        ;; R7RS §5.5 define-record-type
        ;; Implemented as a Rust-side function (registered below) because:
        ;; 1. syntax-rules can't do arithmetic on field indices
        ;; 2. define-macro doesn't support rest args (dotted pairs)
        ;; The Rust implementation is registered in register_record_type().
    "#;
    vm.eval(bootstrap)
        .unwrap_or_else(|e| panic!("failed to bootstrap list ops: {e}"));
}

/// Register `(scheme inexact)` library functions.
pub fn register_inexact(vm: &mut Vm) {
    vm.register_fn("sin", "Sine", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Float(args[0].as_float()?.sin()))
    });
    vm.register_fn("cos", "Cosine", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Float(args[0].as_float()?.cos()))
    });
    vm.register_fn("tan", "Tangent", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Float(args[0].as_float()?.tan()))
    });
    vm.register_fn("asin", "Arc sine", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Float(args[0].as_float()?.asin()))
    });
    vm.register_fn("acos", "Arc cosine", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Float(args[0].as_float()?.acos()))
    });
    vm.register_fn(
        "atan",
        "Arc tangent (1 or 2 args)",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            if args.len() == 1 {
                Ok(Value::Float(args[0].as_float()?.atan()))
            } else {
                Ok(Value::Float(args[0].as_float()?.atan2(args[1].as_float()?)))
            }
        },
    );
    vm.register_fn(
        "exp",
        "Exponential (e^x)",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Float(args[0].as_float()?.exp())),
    );
    vm.register_fn(
        "log",
        "Natural logarithm (1 arg) or log base (2 args)",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            if args.len() == 1 {
                Ok(Value::Float(args[0].as_float()?.ln()))
            } else {
                let x = args[0].as_float()?;
                let base = args[1].as_float()?;
                Ok(Value::Float(x.ln() / base.ln()))
            }
        },
    );
}

// -- §6.11 Exceptions --

fn register_exceptions(vm: &mut Vm) {
    // error: Creates a tagged error object vector and raises it.
    // The error object is #(error-object message type irritants-list)
    vm.register_fn(
        "error",
        "Raise an error",
        Arity::Variadic(1),
        tier::PURE,
        |args| {
            let msg = match &args[0] {
                Value::String(s) => Value::String(s.clone()),
                other => Value::string(format!("{other}")),
            };
            let irritants = Value::list(args[1..].to_vec());
            // Build error object as tagged vector: #(error-object msg "error" irritants)
            let err_obj = Value::Vector(Rc::new(RefCell::new(vec![
                Value::symbol("error-object"),
                msg.clone(),
                Value::string("error"),
                irritants,
            ])));
            // Store display form in LispError for Rust-side reporting
            let display_msg = match &args[0] {
                Value::String(s) => s.to_string(),
                other => format!("{other}"),
            };
            let irritant_strs: Vec<String> = args[1..].iter().map(|v| format!("{v}")).collect();
            let mut err = LispError::user(display_msg, irritant_strs);
            // Stash the error object value so handle_exception can use it
            err.error_value = Some(Box::new(err_obj));
            Err(err)
        },
    );

    vm.register_fn(
        "error-object?",
        "Is error object?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(is_error_object(&args[0]))),
    );

    vm.register_fn(
        "error-object-message",
        "Get error message",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            if let Some(fields) = get_error_object_fields(&args[0]) {
                Ok(fields[1].clone()) // message field
            } else {
                // Fallback: treat string as error message
                match &args[0] {
                    Value::String(s) => Ok(Value::String(s.clone())),
                    _ => Err(LispError::type_error(
                        "error-object",
                        format!("{}", args[0]),
                    )),
                }
            }
        },
    );

    vm.register_fn(
        "raise",
        "Raise exception value",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            let mut err = LispError::user(format!("{}", args[0]), vec![]);
            err.error_value = Some(Box::new(args[0].clone()));
            Err(err)
        },
    );

    // raise-continuable is compiled as a special form in the compiler.
    // It wraps the exception as #(continuable <exn>) and raises it.

    vm.register_fn(
        "error-object-irritants",
        "Get error irritants",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            if let Some(fields) = get_error_object_fields(&args[0]) {
                Ok(fields[3].clone()) // irritants field
            } else {
                Ok(Value::Null)
            }
        },
    );

    vm.register_fn(
        "error-object-type",
        "Get error type",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            if let Some(fields) = get_error_object_fields(&args[0]) {
                Ok(fields[2].clone()) // type field
            } else {
                Ok(Value::string("error"))
            }
        },
    );

    vm.register_fn(
        "file-error?",
        "Is file error?",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            if let Some(fields) = get_error_object_fields(&args[0]) {
                if let Value::String(s) = &fields[2] {
                    return Ok(Value::Bool(s.as_ref() == "file-error"));
                }
            }
            Ok(Value::Bool(false))
        },
    );

    vm.register_fn(
        "read-error?",
        "Is read error?",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            if let Some(fields) = get_error_object_fields(&args[0]) {
                if let Value::String(s) = &fields[2] {
                    return Ok(Value::Bool(s.as_ref() == "read-error"));
                }
            }
            Ok(Value::Bool(false))
        },
    );
}

// -- Type predicates --

fn register_type_predicates(vm: &mut Vm) {
    vm.register_fn(
        "string?",
        "Is string?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::String(_)))),
    );

    vm.register_fn(
        "symbol?",
        "Is symbol?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Symbol(_)))),
    );

    vm.register_fn(
        "char?",
        "Is character?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Char(_)))),
    );

    vm.register_fn(
        "procedure?",
        "Is procedure?",
        Arity::Fixed(1),
        tier::PURE,
        |args| {
            Ok(Value::Bool(matches!(
                args[0],
                Value::Closure(_) | Value::Foreign(_) | Value::Continuation(_)
            )))
        },
    );

    vm.register_fn(
        "boolean?",
        "Is boolean?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Bool(_)))),
    );

    vm.register_fn("pair?", "Is pair?", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Bool(matches!(args[0], Value::Pair(_))))
    });

    vm.register_fn("null?", "Is null?", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Bool(matches!(args[0], Value::Null)))
    });

    vm.register_fn(
        "vector?",
        "Is vector?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Vector(_)))),
    );

    vm.register_fn(
        "bytevector?",
        "Is bytevector?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Bytevector(_)))),
    );

    vm.register_fn("port?", "Is port?", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Bool(matches!(args[0], Value::Port(_))))
    });

    vm.register_fn(
        "eof-object?",
        "Is EOF?",
        Arity::Fixed(1),
        tier::PURE,
        |args| Ok(Value::Bool(matches!(args[0], Value::Eof))),
    );

    vm.register_fn("void?", "Is void?", Arity::Fixed(1), tier::PURE, |args| {
        Ok(Value::Bool(matches!(args[0], Value::Void)))
    });

    vm.register_fn(
        "void",
        "Return void",
        Arity::Fixed(0),
        tier::PURE,
        |_args| Ok(Value::Void),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(code: &str) -> Value {
        let mut vm = Vm::new();
        crate::stdlib::register_stdlib(&mut vm);
        vm.eval(code).unwrap()
    }

    fn eval_err(code: &str) -> LispError {
        let mut vm = Vm::new();
        crate::stdlib::register_stdlib(&mut vm);
        vm.eval(code).unwrap_err()
    }

    // -- Arithmetic --

    #[test]
    fn test_add() {
        assert_eq!(eval("(+ 1 2 3)"), Value::Int(6));
        assert_eq!(eval("(+)"), Value::Int(0));
        assert_eq!(eval("(+ 1 2.0)"), Value::Float(3.0));
    }

    #[test]
    fn test_subtract() {
        assert_eq!(eval("(- 10 3)"), Value::Int(7));
        assert_eq!(eval("(- 5)"), Value::Int(-5));
        assert_eq!(eval("(- 10 3 2)"), Value::Int(5));
    }

    #[test]
    fn test_multiply() {
        assert_eq!(eval("(* 2 3 4)"), Value::Int(24));
        assert_eq!(eval("(*)"), Value::Int(1));
    }

    #[test]
    fn test_divide() {
        assert_eq!(eval("(/ 10 2)"), Value::Int(5));
        assert_eq!(eval("(/ 10 3)").to_string(), "10/3");
        assert_eq!(eval("(/ 10.0 4)"), Value::Float(2.5));
        let _ = eval_err("(/ 1 0)");
    }

    #[test]
    fn test_integer_arithmetic() {
        assert_eq!(eval("(quotient 10 3)"), Value::Int(3));
        assert_eq!(eval("(remainder 10 3)"), Value::Int(1));
        assert_eq!(eval("(modulo -10 3)"), Value::Int(2));
    }

    #[test]
    fn test_comparison() {
        assert_eq!(eval("(= 1 1 1)"), Value::Bool(true));
        assert_eq!(eval("(< 1 2 3)"), Value::Bool(true));
        assert_eq!(eval("(> 3 2 1)"), Value::Bool(true));
        assert_eq!(eval("(<= 1 1 2)"), Value::Bool(true));
        assert_eq!(eval("(>= 2 1 1)"), Value::Bool(true));
    }

    #[test]
    fn test_min_max() {
        assert_eq!(eval("(min 3 1 2)"), Value::Int(1));
        assert_eq!(eval("(max 3 1 2)"), Value::Int(3));
    }

    #[test]
    fn test_numeric_predicates() {
        assert_eq!(eval("(zero? 0)"), Value::Bool(true));
        assert_eq!(eval("(positive? 5)"), Value::Bool(true));
        assert_eq!(eval("(negative? -1)"), Value::Bool(true));
        assert_eq!(eval("(odd? 3)"), Value::Bool(true));
        assert_eq!(eval("(even? 4)"), Value::Bool(true));
        assert_eq!(eval("(exact? 42)"), Value::Bool(true));
        assert_eq!(eval("(inexact? 1.5)"), Value::Bool(true));
    }

    #[test]
    fn test_number_conversion() {
        assert_eq!(eval("(number->string 42)"), Value::String(Rc::from("42")));
        assert_eq!(
            eval("(number->string 255 16)"),
            Value::String(Rc::from("ff"))
        );
        assert_eq!(eval("(string->number \"42\")"), Value::Int(42));
        assert_eq!(eval("(string->number \"nope\")"), Value::Bool(false));
    }

    #[test]
    fn test_rounding() {
        // R7RS: floor/ceiling/round/truncate return inexact when given inexact
        assert_eq!(eval("(floor 2.7)"), Value::Float(2.0));
        assert_eq!(eval("(ceiling 2.3)"), Value::Float(3.0));
        assert_eq!(eval("(round 2.5)"), Value::Float(2.0)); // banker's rounding (R7RS)
        assert_eq!(eval("(truncate -2.7)"), Value::Float(-2.0));
        // Exact inputs return exact
        assert_eq!(eval("(floor 5)"), Value::Int(5));
        assert_eq!(eval("(ceiling 5)"), Value::Int(5));
        assert_eq!(eval("(round 5)"), Value::Int(5));
        assert_eq!(eval("(truncate 5)"), Value::Int(5));
    }

    // -- Equivalence --

    #[test]
    fn test_eq() {
        assert_eq!(eval("(eq? 'a 'a)"), Value::Bool(true));
        assert_eq!(eval("(eq? 1 1)"), Value::Bool(true));
    }

    #[test]
    fn test_equal() {
        assert_eq!(eval("(equal? '(1 2) '(1 2))"), Value::Bool(true));
        assert_eq!(eval("(equal? \"abc\" \"abc\")"), Value::Bool(true));
    }

    // -- Booleans --

    #[test]
    fn test_not() {
        assert_eq!(eval("(not #f)"), Value::Bool(true));
        assert_eq!(eval("(not #t)"), Value::Bool(false));
        assert_eq!(eval("(not 0)"), Value::Bool(false));
    }

    // -- Lists --

    #[test]
    fn test_cons_car_cdr() {
        assert_eq!(eval("(car (cons 1 2))"), Value::Int(1));
        assert_eq!(eval("(cdr (cons 1 2))"), Value::Int(2));
    }

    #[test]
    fn test_list_ops() {
        assert_eq!(eval("(length '(1 2 3))"), Value::Int(3));
        assert_eq!(eval("(length '())"), Value::Int(0));
    }

    #[test]
    fn test_append() {
        assert_eq!(eval("(length (append '(1 2) '(3 4)))"), Value::Int(4));
        assert_eq!(eval("(car (append '(1) '(2)))"), Value::Int(1));
    }

    #[test]
    fn test_reverse() {
        assert_eq!(eval("(car (reverse '(1 2 3)))"), Value::Int(3));
    }

    #[test]
    fn test_list_ref_tail() {
        assert_eq!(eval("(list-ref '(a b c) 1)"), Value::symbol("b"));
        assert_eq!(eval("(car (list-tail '(a b c) 2))"), Value::symbol("c"));
    }

    #[test]
    fn test_list_predicate() {
        assert_eq!(eval("(list? '(1 2 3))"), Value::Bool(true));
        assert_eq!(eval("(list? '())"), Value::Bool(true));
        assert_eq!(eval("(list? (cons 1 2))"), Value::Bool(false));
    }

    #[test]
    fn test_assoc() {
        assert_eq!(
            eval("(car (assoc 'b '((a 1) (b 2) (c 3))))"),
            Value::symbol("b")
        );
        assert_eq!(eval("(assoc 'z '((a 1) (b 2)))"), Value::Bool(false));
    }

    #[test]
    fn test_member() {
        assert_eq!(eval("(car (member 2 '(1 2 3)))"), Value::Int(2));
        assert_eq!(eval("(member 5 '(1 2 3))"), Value::Bool(false));
    }

    // -- Symbols --

    #[test]
    fn test_symbol_conversion() {
        assert_eq!(
            eval("(symbol->string 'hello)"),
            Value::String(Rc::from("hello"))
        );
        assert_eq!(eval("(string->symbol \"world\")"), Value::symbol("world"));
    }

    // -- Type predicates --

    #[test]
    fn test_predicates() {
        assert_eq!(eval("(number? 42)"), Value::Bool(true));
        assert_eq!(eval("(number? \"hi\")"), Value::Bool(false));
        assert_eq!(eval("(string? \"hi\")"), Value::Bool(true));
        assert_eq!(eval("(symbol? 'x)"), Value::Bool(true));
        assert_eq!(eval("(boolean? #t)"), Value::Bool(true));
        assert_eq!(eval("(pair? '(1))"), Value::Bool(true));
        assert_eq!(eval("(null? '())"), Value::Bool(true));
        assert_eq!(eval("(procedure? car)"), Value::Bool(true));
        assert_eq!(eval("(integer? 42)"), Value::Bool(true));
        assert_eq!(eval("(integer? 1.5)"), Value::Bool(false));
    }

    // -- Exceptions --

    #[test]
    fn test_error() {
        let e = eval_err("(error \"boom\" 1 2)");
        assert!(e.to_string().contains("boom"));
    }

    // -- Dynamic-wind --

    #[test]
    fn test_dynamic_wind_basic() {
        // Simple test: before/thunk/after all execute
        let val = eval(
            "(let ((x '()))
               (dynamic-wind
                 (lambda () (set! x (cons 'in x)))
                 (lambda () (set! x (cons 'body x)))
                 (lambda () (set! x (cons 'out x))))
               x)",
        );
        let list = val.to_list().unwrap();
        assert_eq!(list.len(), 3, "dynamic-wind result: {val}");
    }

    #[test]
    fn test_dynamic_wind_debug() {
        // Even simpler: just test closure mutation with set!
        let val = eval(
            "(let ((x '()))
               (let ((f (lambda () (set! x (cons 'a x)))))
                 (f)
                 (f)
                 x))",
        );
        let list = val.to_list().unwrap();
        assert_eq!(list.len(), 2, "closure mutation: {val}");
    }

    // -- Make-parameter --

    #[test]
    fn test_make_parameter() {
        assert_eq!(eval("(let ((p (make-parameter 10))) (p))"), Value::Int(10));
        assert_eq!(
            eval("(let ((p (make-parameter 10))) (p 20) (p))"),
            Value::Int(20)
        );
    }

    // -- Quasiquote --

    #[test]
    fn test_quasiquote_basic() {
        // Basic unquote
        assert_eq!(eval("`42"), Value::Int(42));
        assert_eq!(eval("(let ((x 10)) `,x)"), Value::Int(10));
    }

    #[test]
    fn test_quasiquote_list() {
        // Simple list — no unquotes
        assert_eq!(eval("(equal? `(a) '(a))"), Value::Bool(true));
        assert_eq!(eval("(equal? `(a b) '(a b))"), Value::Bool(true));
        // With unquote variable
        assert_eq!(eval("(equal? (let ((x 1)) `(,x)) '(1))"), Value::Bool(true),);
        assert_eq!(
            eval("(equal? (let ((x 1)) `(a ,x c)) '(a 1 c))"),
            Value::Bool(true),
        );
    }

    #[test]
    fn test_quasiquote_splicing() {
        // Splicing
        assert_eq!(
            eval("(equal? (let ((xs '(1 2 3))) `(a ,@xs b)) '(a 1 2 3 b))"),
            Value::Bool(true)
        );
    }

    // -- Case --

    #[test]
    fn test_case() {
        assert_eq!(
            eval("(case (+ 1 1) ((1) 'one) ((2) 'two) ((3) 'three))"),
            Value::symbol("two")
        );
        assert_eq!(
            eval("(case 5 ((1 2 3) 'small) (else 'big))"),
            Value::symbol("big")
        );
    }

    // -- Case-lambda --

    #[test]
    fn test_case_lambda() {
        assert_eq!(
            eval("(let ((f (case-lambda ((x) x) ((x y) (+ x y))))) (f 5))"),
            Value::Int(5)
        );
        assert_eq!(
            eval("(let ((f (case-lambda ((x) x) ((x y) (+ x y))))) (f 3 4))"),
            Value::Int(7)
        );
    }

    // -- Do --

    #[test]
    fn test_do() {
        assert_eq!(
            eval("(do ((i 0 (+ i 1)) (sum 0 (+ sum i))) ((= i 5) sum))"),
            Value::Int(10)
        );
    }

    // -- Delay/Force --

    #[test]
    fn test_delay_force() {
        assert_eq!(eval("(force (delay (+ 1 2)))"), Value::Int(3));
        // Test memoization
        assert_eq!(
            eval("(let ((p (delay (+ 1 2)))) (force p) (force p))"),
            Value::Int(3)
        );
    }
}
