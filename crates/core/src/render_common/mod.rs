//! Shared rendering logic used by both GUI (Skia) and TUI (ratatui) backends.
//!
//! This module contains pure-data types and functions that compute *what* to
//! render without depending on *how* to render it.  Backend-specific code
//! converts these shared types into Skia draw calls or ratatui Spans.

pub mod agenda;
pub mod anchored_popup;
pub mod collab_colors;
pub mod collab_cursor;
pub mod color;
pub mod debug;
pub mod diagnostics;
pub mod dialog;
pub mod file_tree;
pub mod git_status;
pub mod gutter;
pub mod hover;
pub mod kb;
pub mod kb_sharing;
pub mod line_columns;
pub mod line_kind_spans;
pub mod messages;
pub mod notifications;
pub mod overlay;
pub mod screen_row;
pub mod shell;
pub mod spans;
pub mod splash;
pub mod status;
pub mod which_key;
