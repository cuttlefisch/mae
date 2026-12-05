//! `(mae verify)` library: certified verdicts over typed system models
//! (ADR-123), from Scheme.
//!
//! Snapshots, catalogues and certificates are passed as JSON text, so Scheme
//! can build them with `json-encode` or read them from files. `json-encode`
//! cannot produce an empty object; leave out `attrs` or `closed` instead of
//! passing an empty one.
//!
//! - `(verify-run SNAPSHOT CATALOGUE [LEVEL])` → the report, as JSON text.
//! - `(verify-check SNAPSHOT FORMULA CLAIM CERTIFICATE MAX-CLOSURE-AGE)` →
//!   `#t` when the kernel accepts the certificate, else `#f`.
//! - `(verify-check-reason …)`, same arguments → `#f` when accepted, else
//!   why the kernel refused it.
//! - `(verify-formula-hash SNAPSHOT FORMULA)` → the SHA-256 a report binds.
//!
//! An input that cannot be read raises an error; a refused certificate does
//! not. All four are pure: no I/O, no editor state.
//!
//! @stability: experimental

use std::collections::HashMap;

use crate::library::{Library, LibraryName};
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

const EXPORTS: &[&str] = &[
    "verify-run",
    "verify-check",
    "verify-check-reason",
    "verify-formula-hash",
];

fn fail(name: &str, e: String) -> LispError {
    LispError::user(format!("{name}: {e}"), vec![])
}

fn check_args(name: &str, args: &[Value]) -> Result<Result<(), String>, LispError> {
    let claim = match &args[2] {
        Value::Bool(b) => *b,
        other => return Err(LispError::type_error("boolean", other.type_name())),
    };
    let max_age = match &args[4] {
        Value::Int(n) => *n,
        other => return Err(LispError::type_error("integer", other.type_name())),
    };
    mae_verify::api::check_json(
        args[0].as_str()?,
        args[1].as_str()?,
        claim,
        args[3].as_str()?,
        max_age,
    )
    .map_err(|e| fail(name, e))
}

/// Register the procedures as globals and as the `(mae verify)` library.
pub fn register(vm: &mut Vm) {
    vm.register_fn(
        "verify-run",
        "Decide a catalogue against a snapshot (both JSON text), at LEVEL when given; return the report as JSON text. Every pass or fail in it carries a certificate the kernel checked.",
        Arity::Multi(vec![2, 3]),
        tier::PURE,
        |args: &[Value]| {
            let level = match args.get(2) {
                Some(l) => Some(l.as_str()?.to_string()),
                None => None,
            };
            mae_verify::api::run_json(args[0].as_str()?, args[1].as_str()?, level.as_deref())
                .map(Value::string)
                .map_err(|e| fail("verify-run", e))
        },
    );
    vm.register_fn(
        "verify-check",
        "Check a certificate (JSON text) for CLAIM (#t or #f) about FORMULA (S-expression text) against a snapshot (JSON text); #t when the kernel accepts it.",
        Arity::Fixed(5),
        tier::PURE,
        |args: &[Value]| Ok(Value::Bool(check_args("verify-check", args)?.is_ok())),
    );
    vm.register_fn(
        "verify-check-reason",
        "Like verify-check, but return #f when the certificate is accepted and the kernel's reason when it is refused.",
        Arity::Fixed(5),
        tier::PURE,
        |args: &[Value]| {
            Ok(match check_args("verify-check-reason", args)? {
                Ok(()) => Value::Bool(false),
                Err(why) => Value::string(why),
            })
        },
    );
    vm.register_fn(
        "verify-formula-hash",
        "The SHA-256 a verification report binds FORMULA (S-expression text) to, after type checking it against the snapshot's schema.",
        Arity::Fixed(2),
        tier::PURE,
        |args: &[Value]| {
            mae_verify::api::formula_hash(args[0].as_str()?, args[1].as_str()?)
                .map(Value::string)
                .map_err(|e| fail("verify-formula-hash", e))
        },
    );

    let mut exports = HashMap::new();
    for name in EXPORTS {
        if let Some(val) = vm.globals.get(name) {
            exports.insert(name.to_string(), val.clone());
        }
    }
    vm.libraries.register(Library {
        name: LibraryName(vec!["mae".to_string(), "verify".to_string()]),
        exports,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib;

    const SNAP: &str = r#"{"format":"maeverify/1","instant":100,
      "schema":{"kinds":{"host":{"attrs":{"mfa":"bool"}},"ev":{"attrs":{"ok":"bool"}}}},
      "closed":[{"kind":"host","basis":["r"],"as_of":90}],
      "objects":[{"id":"h1","kind":"host","attrs":{"mfa":true}},
                 {"id":"h2","kind":"host","attrs":{"mfa":false}},
                 {"id":"r","kind":"ev"}]}"#;
    const CAT: &str = r#"{"format":"maeverify-catalogue/1","max_closure_age":100,
      "requirements":[{"id":"mfa","formula":"(forall (h host) (= (attr h mfa) #t))"},
                      {"id":"any","formula":"(exists (h host) (= (attr h mfa) #t))"},
                      {"id":"ev","formula":"(forall (e ev) (= (attr e ok) #t))"}]}"#;

    fn vm() -> Vm {
        let mut vm = Vm::new();
        stdlib::register_stdlib(&mut vm);
        register(&mut vm);
        vm.globals.define("snap".into(), Value::string(SNAP));
        vm.globals.define("cat".into(), Value::string(CAT));
        vm
    }

    fn report(vm: &mut Vm, call: &str) -> serde_json::Value {
        let v = vm.eval(call).unwrap();
        serde_json::from_str(v.as_str().unwrap()).unwrap()
    }

    #[test]
    fn a_catalogue_is_decided_from_scheme() {
        let r = report(&mut vm(), "(verify-run snap cat)");
        let verdicts: Vec<&str> = r["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["verdict"].as_str().unwrap())
            .collect();
        // ev is open: "every evidence is ok" is unknown, never a pass.
        assert_eq!(verdicts, ["fail", "pass", "unknown"]);
        assert_eq!(r["counts"]["unknown"], 1);
    }

    #[test]
    fn a_certificate_is_checked_and_a_forged_one_refused() {
        let mut vm = vm();
        let r = report(&mut vm, "(verify-run snap cat)");
        let cert = serde_json::to_string(&r["results"][0]["certificate"]).unwrap();
        vm.globals.define("cert".into(), Value::string(cert));
        let formula = "\"(forall (h host) (= (attr h mfa) #t))\"";
        assert_eq!(
            vm.eval(&format!("(verify-check snap {formula} #f cert 100)"))
                .unwrap(),
            Value::Bool(true)
        );
        // The same certificate does not prove the opposite.
        assert_eq!(
            vm.eval(&format!("(verify-check snap {formula} #t cert 100)"))
                .unwrap(),
            Value::Bool(false)
        );
        let why = vm
            .eval(&format!("(verify-check-reason snap {formula} #t cert 100)"))
            .unwrap();
        assert!(why.as_str().is_ok(), "a reason: {why}");
        assert_eq!(
            vm.eval(&format!("(verify-check-reason snap {formula} #f cert 100)"))
                .unwrap(),
            Value::Bool(false)
        );
    }

    #[test]
    fn unreadable_inputs_raise() {
        let mut vm = vm();
        assert!(vm.eval("(verify-run \"{\" cat)").is_err());
        assert!(vm.eval("(verify-run snap cat \"no-such-level\")").is_err());
        assert!(vm
            .eval("(verify-formula-hash snap \"(< (attr h mfa) 1)\")")
            .is_err());
        let h = vm
            .eval("(verify-formula-hash snap \"(forall (h host) (has h mfa))\")")
            .unwrap();
        assert_eq!(h.as_str().unwrap().len(), 64);
    }
}
