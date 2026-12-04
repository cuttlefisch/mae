//! KB types read against a KB's nodes (ADR-121). The type reader itself is
//! `mae_kbtypes` (pure, no I/O); what needs a KB's nodes, edges and the one
//! resolver lives here.

pub mod floor_model;
pub mod record_table;

pub use floor_model::{
    floor_model, Audience, FloorModel, KbNodes, MapNote, MapRefusal, PortAttr, PortConflict,
    PortEnd, PortLink, PortRow, FLOOR_MODEL_SCHEMA,
};
pub use record_table::{
    record_table, CellLink, RecordCell, RecordRow, RecordTable, RecordTableError,
};
