//! ADR-121 D2: a KB type note as an association list, and `define-kb-type`.
//!
//! - `(kb-type NAME)` reads the note `type:NAME` and returns it as written,
//!   with its read errors under `errors` (never dropped), or `#f` when the KB
//!   has no such note. It is the raw note, not the composed schema: writing a
//!   composed view back would copy inherited declarations into the note.
//! - `(define-kb-type NAME ALIST)` writes the note `type:NAME` from ALIST, the
//!   same shape, through the write path (`Editor::kb_write_node_source`): it is
//!   created, or updated when it exists, never duplicated. It returns the
//!   written note's read errors, exactly a hand-written note's. A note holding
//!   prose or lines a type note does not keep is refused rather than rewritten
//!   (`mae_kbtypes::tree::rewrite_keeps_text`), when the write is applied.
//!
//! The shape is `mae_kbtypes::tree::Tree`: an alist's keys are symbols, and a
//! list whose every element is a pair headed by a symbol is an alist; any other
//! list is a list, so a table's rows (lists of strings) are never one.

use std::sync::Arc;

use parking_lot::Mutex;

use mae_kbtypes::tree::{self, Tree};

use super::kb_crud::{lookup_node, KbNodeOp};
use super::SharedState;
use crate::ffi::arg_string;
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

pub(super) fn register_kb_type_fns(vm: &mut Vm, shared: &Arc<Mutex<SharedState>>) {
    let s = shared.clone();
    vm.register_fn(
        "kb-type",
        "The KB type note `type:NAME` as written, an association list (ADR-121 D2): id, \
         version, title, props, kinds, relations, checks, views, tests, and errors (every \
         read error, with code, message, start and end). #f when the KB has no such note. \
         The raw note, not the composed schema.",
        Arity::Fixed(1),
        tier::READ,
        move |args: &[Value]| {
            let name = arg_string(args, 0, "kb-type")?;
            let id = note_id(&name, "kb-type")?;
            let state = s.lock();
            let Some(node) = lookup_node(&state, &id)? else {
                return Ok(Value::Bool(false));
            };
            let text = mae_kb::export::node_to_org(&node);
            Ok(tree_to_value(&tree::reading_to_tree(&mae_kbtypes::read(
                &text,
            ))))
        },
    );

    let s = shared.clone();
    vm.register_fn(
        "define-kb-type",
        "Write the KB type note `type:NAME` from ALIST, the shape `kb-type` returns (ADR-121 \
         D2): created, or updated when it exists. A missing title is NAME. Returns the note's \
         read errors (a list, empty when it reads cleanly). ALIST that would not read back as \
         written is an error naming where. The write is applied on the next editor tick, \
         through the KB write path; a note holding prose or lines a type note does not keep \
         is refused then, on the status line, rather than rewritten.",
        Arity::Fixed(2),
        tier::WRITE,
        move |args: &[Value]| {
            let name = arg_string(args, 0, "define-kb-type")?;
            let id = note_id(&name, "define-kb-type")?;
            let tree = with_identity(value_to_tree(&args[1], "")?, &id, &name)?;
            let text = tree::tree_to_org(&tree)
                .map_err(|e| LispError::internal(format!("define-kb-type: {e}")))?;
            let reading = mae_kbtypes::read(&text);
            let errors = match tree::reading_to_tree(&reading) {
                Tree::Assoc(entries) => entries
                    .into_iter()
                    .find(|(k, _)| k == "errors")
                    .map_or(Tree::List(Vec::new()), |(_, v)| v),
                _ => Tree::List(Vec::new()),
            };
            s.lock()
                .pending_kb_node_ops
                .push(KbNodeOp::SetSource { id, text, kb: None });
            Ok(tree_to_value(&errors))
        },
    );
}

fn note_id(name: &str, who: &str) -> Result<String, LispError> {
    tree::type_note_id(name).map_err(|e| LispError::internal(format!("{who}: {e}")))
}

/// ALIST as the note `id`: its `id` is the one NAME gives (a different one is
/// refused, since writing it would make another note), and a missing title
/// is NAME.
fn with_identity(t: Tree, id: &str, name: &str) -> Result<Tree, LispError> {
    let Tree::Assoc(mut entries) = t else {
        return Err(LispError::internal(
            "define-kb-type: ALIST must be an association list".to_string(),
        ));
    };
    // `errors` is what `kb-type` reports, not part of the note, so a value
    // read with `kb-type` can be written back as it is.
    entries.retain(|(k, _)| k != "errors");
    match entries.iter().find(|(k, _)| k == "id") {
        Some((_, Tree::Str(given))) if given != id => {
            return Err(LispError::internal(format!(
                "define-kb-type: ALIST's id is {given:?}, but NAME {name:?} writes {id:?}"
            )));
        }
        Some(_) => {}
        None => entries.insert(0, ("id".to_string(), Tree::Str(id.to_string()))),
    }
    if !entries.iter().any(|(k, _)| k == "title") {
        entries.push(("title".to_string(), Tree::Str(name.to_string())));
    }
    Ok(Tree::Assoc(entries))
}

/// A tree as Scheme data: an alist's keys are symbols.
pub(crate) fn tree_to_value(t: &Tree) -> Value {
    match t {
        Tree::Str(s) => Value::string(s.clone()),
        Tree::Int(n) => Value::Int(*n),
        Tree::Bool(b) => Value::Bool(*b),
        Tree::List(items) => Value::list(items.iter().map(tree_to_value)),
        Tree::Assoc(entries) => Value::list(
            entries
                .iter()
                .map(|(k, v)| Value::cons(Value::symbol(k), tree_to_value(v))),
        ),
    }
}

/// Scheme data as a tree, the inverse of [`tree_to_value`]. `path` names
/// where a value is, for an error.
pub(crate) fn value_to_tree(v: &Value, path: &str) -> Result<Tree, LispError> {
    let bad = |what: &str| {
        let at = if path.is_empty() { "ALIST" } else { path };
        LispError::internal(format!("define-kb-type: {at}: {what}"))
    };
    match v {
        Value::String(s) => Ok(Tree::Str(s.to_string())),
        Value::Int(n) => Ok(Tree::Int(*n)),
        Value::Bool(b) => Ok(Tree::Bool(*b)),
        _ if v.is_null() => Ok(Tree::List(Vec::new())),
        _ => {
            let items = v
                .to_list()
                .ok_or_else(|| bad("not a string, number, boolean or list"))?;
            let entry = |i: &Value| match i {
                Value::Pair(p) => match &p.0 {
                    Value::Symbol(k) => Some((k.name().to_string(), p.1.clone())),
                    _ => None,
                },
                _ => None,
            };
            let entries: Option<Vec<(String, Value)>> = items.iter().map(entry).collect();
            match entries {
                Some(entries) => entries
                    .into_iter()
                    .map(|(k, v)| {
                        let sub = format!("{}{}{k}", path, if path.is_empty() { "" } else { "." });
                        value_to_tree(&v, &sub).map(|t| (k, t))
                    })
                    .collect::<Result<_, _>>()
                    .map(Tree::Assoc),
                None => items
                    .iter()
                    .enumerate()
                    .map(|(i, x)| value_to_tree(x, &format!("{path}[{i}]")))
                    .collect::<Result<_, _>>()
                    .map(Tree::List),
            }
        }
    }
}

#[cfg(test)]
#[path = "kb_types_tests.rs"]
mod tests;
