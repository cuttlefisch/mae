//! ADR-127 M1: `kb-impact`, `kb-claim-hash`, `kb-suggestions`, read-only, over
//! the primary KB's store.
//!
//! Each returns the payload the matching MCP tool returns (`kb_impact`,
//! `kb_claim_hash`, `kb_suggestions`), built once in `mae_kb::propagation`
//! and converted by the `(json-decode)` conversion: objects become alists,
//! arrays vectors (principle #3: one data model, two surfaces). A missing
//! store, node or bad spec is an error, never an empty answer.
//!
//! Residency: these are KB-reading primitives with no per-call filter, so
//! `eval_scheme` refuses code naming them while any KB is restricted
//! (`SENSITIVE_SCHEME_KB_PRIMITIVES` in `crates/mae/src/ai_residency.rs`).

use std::sync::Arc;

use parking_lot::Mutex;

use crate::ffi::{arg_int, arg_string};
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::stdlib::json::json_to_value;
use crate::value::Value;
use crate::vm::Vm;

use super::SharedState;

fn store(s: &Arc<Mutex<SharedState>>, name: &str) -> Result<Arc<dyn mae_kb::KbStore>, LispError> {
    s.lock()
        .kb_store
        .clone()
        .ok_or_else(|| LispError::internal(format!("{name}: no KB store")))
}

/// Optional argument `i` as a string; omitted and `#f` are the same.
fn opt_string(args: &[Value], i: usize, name: &str) -> Result<Option<String>, LispError> {
    match args.get(i) {
        None | Some(Value::Bool(false)) => Ok(None),
        Some(_) => arg_string(args, i, name).map(Some),
    }
}

fn opt_count(args: &[Value], i: usize, name: &str) -> Result<Option<usize>, LispError> {
    match args.get(i) {
        None | Some(Value::Bool(false)) => Ok(None),
        Some(_) => {
            let n = arg_int(args, i, name)?;
            usize::try_from(n)
                .map(Some)
                .map_err(|_| LispError::internal(format!("{name}: a count is not negative")))
        }
    }
}

pub(super) fn register_kb_propagation_fns(vm: &mut Vm, shared: &Arc<Mutex<SharedState>>) {
    let s = shared.clone();
    vm.register_fn(
        "kb-impact",
        "(kb-impact ID SPEC [MAX-NODES]) — who rests on node ID in the primary KB: the bounded \
         reverse closure over the relations SPEC names (`over REL {, REL} [inverse] [depth N]`). \
         Returns the kb_impact payload as an alist: id, spec, relations, depth, max_nodes, \
         reached (a vector of alists id/hops), paths, cycles, truncated, links_kept_as_written.",
        Arity::Variadic(2),
        tier::READ,
        move |args: &[Value]| {
            let id = arg_string(args, 0, "kb-impact")?;
            let spec = arg_string(args, 1, "kb-impact")?;
            let max = opt_count(args, 2, "kb-impact")?;
            let store = store(&s, "kb-impact")?;
            let q = mae_kb::propagation::ImpactQuery::new(&id, &spec, max)
                .map_err(|e| LispError::internal(format!("kb-impact: {e}")))?;
            let walk = q
                .run(store.as_ref())
                .map_err(|e| LispError::internal(format!("kb-impact: {e}")))?;
            let mut out = q
                .to_json(store.as_ref(), &walk)
                .map_err(|e| LispError::internal(format!("kb-impact: {e}")))?;
            out["withheld"] = serde_json::json!(0);
            Ok(json_to_value(&out))
        },
    );

    let s = shared.clone();
    vm.register_fn(
        "kb-claim-hash",
        "(kb-claim-hash ID) — node ID's claim hash and state hash in the primary KB (ADR-127): \
         what a dependent stamps and compares against, and, apart, the item's state. Returns the \
         kb_claim_hash payload as an alist: id, claim_hash, scheme, state_hash, state_scheme, \
         kind, claim_keys, state_key.",
        Arity::Fixed(1),
        tier::READ,
        move |args: &[Value]| {
            let id = arg_string(args, 0, "kb-claim-hash")?;
            let store = store(&s, "kb-claim-hash")?;
            let c = mae_kb::claim::claim_hash_in(store.as_ref(), &id)
                .map_err(|e| LispError::internal(format!("kb-claim-hash: {e}")))?;
            Ok(json_to_value(&mae_kb::propagation::claim_json(&c)))
        },
    );

    let s = shared.clone();
    vm.register_fn(
        "kb-suggestions",
        "(kb-suggestions [CATEGORY [STATUS [LIMIT]]]) — the primary KB's suggestion queue, \
         read-only. STATUS defaults to pending, LIMIT to 100 (at most 1000). Returns the \
         kb_suggestions payload as an alist: status, category, total, withheld, truncated, \
         suggestions, links_kept_as_written.",
        Arity::Variadic(0),
        tier::READ,
        move |args: &[Value]| {
            let category = opt_string(args, 0, "kb-suggestions")?;
            let status = opt_string(args, 1, "kb-suggestions")?;
            let limit = opt_count(args, 2, "kb-suggestions")?;
            let store = store(&s, "kb-suggestions")?;
            let out = mae_kb::propagation::suggestions_json(
                store.as_ref(),
                category.as_deref(),
                status.as_deref(),
                limit,
                |_| true,
            )
            .map_err(|e| LispError::internal(format!("kb-suggestions: {e}")))?;
            Ok(json_to_value(&out))
        },
    );
}

#[cfg(test)]
#[path = "kb_propagation_tests.rs"]
mod tests;
