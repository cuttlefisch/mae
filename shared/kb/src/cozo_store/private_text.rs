//! The text of every private node a store holds, for the guard that keeps it
//! from leaving the machine (`crate::privacy::PrivateIndex`).
//!
//! Read straight from the rows rather than through `load_all`: the guard
//! rebuilds whenever the store changes, and only private nodes' rows are
//! decoded. A continuation is read whatever body it was written beside:
//! stale text of a private node is still that node's text, and withholding
//! more fails closed.

use super::util::cozo_err;
use super::*;

/// What a private node could put into a result: everything a reader of it
/// sees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrivateText {
    pub id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub body: String,
    pub continuation: String,
}

impl CozoKbStore {
    /// Every private node, with its text. The mark or the tag is matched
    /// without case in the stored JSON first, then decoded and checked by the
    /// one rule (`privacy::fields_private`), so a key or a tag that merely
    /// mentions the word is not taken for it.
    pub fn private_texts(&self) -> Result<Vec<PrivateText>, KbStoreError> {
        let rows = self
            .run_immut(
                r#"?[id, title, body, aliases_json, properties_json, tags_json] :=
                    *nodes{id, title, body, aliases_json, properties_json, tags_json},
                    or(str_includes(lowercase(properties_json), "mae_visibility"),
                       str_includes(lowercase(tags_json), "private"))"#,
            )
            .map_err(cozo_err)?
            .rows;
        let mut out = Vec::new();
        for r in rows {
            let s = |i: usize| r.get(i).and_then(|v| v.get_str()).unwrap_or("").to_string();
            let props: std::collections::HashMap<String, String> =
                serde_json::from_str(&s(4)).unwrap_or_default();
            let tags: Vec<String> = serde_json::from_str(&s(5)).unwrap_or_default();
            if !crate::privacy::fields_private(&props, &tags) {
                continue;
            }
            out.push(PrivateText {
                id: s(0),
                title: s(1),
                aliases: serde_json::from_str(&s(3)).unwrap_or_default(),
                body: s(2),
                continuation: String::new(),
            });
        }
        if out.is_empty() {
            return Ok(out);
        }
        let conts = self
            .run_immut("?[id, text] := *node_continuations{id, text}")
            .map_err(cozo_err)?
            .rows;
        let at: std::collections::HashMap<String, usize> = out
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect();
        for r in &conts {
            let id = r.first().and_then(|v| v.get_str());
            let text = r.get(1).and_then(|v| v.get_str());
            if let (Some(i), Some(text)) = (id.and_then(|id| at.get(id)), text) {
                out[*i].continuation = text.to_string();
            }
        }
        Ok(out)
    }
}
