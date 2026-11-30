//! Node ids by kind, through the `nodes:kind_key` index (ADR-114's caseless
//! key), so finding a KB's few declaration nodes is a lookup, not a scan.

use super::util::{btree_params, cozo_err, dv_str};
use super::*;

impl CozoKbStore {
    /// The ids of the nodes whose kind matches `kind` (caselessly), sorted.
    pub fn ids_of_kind(&self, kind: &str) -> Result<Vec<String>, KbStoreError> {
        let key = mae_sync::portable_name::fold_key(kind.trim());
        let rows = self
            .run_immut_params(
                "?[id] := *nodes:kind_key{kind_key: $k, id}",
                btree_params([("k", dv_str(&key))]),
            )
            .map_err(cozo_err)?
            .rows;
        let mut ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.first().and_then(|v| v.get_str()).map(str::to_string))
            .collect();
        ids.sort();
        Ok(ids)
    }
}
