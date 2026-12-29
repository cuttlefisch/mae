//! KB types read against a KB's nodes (ADR-121). The type reader itself is
//! `mae_kbtypes` (pure, no I/O); what needs a KB's nodes, edges and the one
//! resolver lives here.

pub mod floor_model;
pub mod record_table;

pub use floor_model::{
    floor_model, AddressConflict, Audience, Evidence, FloorModel, IfType, InventoryError, KbNodes,
    LinkKind, MapNote, MapRefusal, ModuleRow, ModuleState, NodeState, PanelUse, PortAttr,
    PortConflict, PortEnd, PortLink, PortRow, RowStatus, SourceInfo, Use, FLOOR_MODEL_SCHEMA,
};
pub use record_table::{
    record_table, CellLink, RecordCell, RecordRow, RecordTable, RecordTableError,
};

/// `node` read as a type note (ADR-121 D2), when its kind is `kb-type`: its
/// text is its org source as the editor writes it
/// ([`crate::export::node_to_org`], ADR-092's edit surface), with `id` and
/// `kind` written as properties dropped first, so neither is written twice.
/// One reading for every reader of a KB's types (the daemon's floor model,
/// the claim hash).
pub fn type_note_reading(node: &crate::Node) -> Option<mae_kbtypes::Reading> {
    if !node.kind_str().trim().eq_ignore_ascii_case(TYPE_KIND) {
        return None;
    }
    let mut n = node.clone();
    n.properties
        .retain(|k, _| !k.eq_ignore_ascii_case("id") && !k.eq_ignore_ascii_case("kind"));
    Some(mae_kbtypes::read(&crate::export::node_to_org(&n)))
}

/// The kind a type note is written with (ADR-121).
pub const TYPE_KIND: &str = "kb-type";
