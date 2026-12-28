// Test modules split from monolithic kb_ops_tests.rs (2,987 lines, ~98 tests).

pub(crate) use super::*;
pub(crate) use tempfile::TempDir;

mod kb_ops_activity_tests;
mod kb_ops_anchor_tests;
mod kb_ops_attach_tests;
mod kb_ops_civil_date_tests;
mod kb_ops_collab_sync_tests;
mod kb_ops_concurrency_tests;
mod kb_ops_crud_tests;
mod kb_ops_daemon_tests;
mod kb_ops_daily_backing_tests;
mod kb_ops_durability_tests;
mod kb_ops_human_archive_tests;
mod kb_ops_import_audit_tests;
mod kb_ops_ingest_policy_tests;
mod kb_ops_instance_matching_tests;
mod kb_ops_literal_guard_tests;
mod kb_ops_native_kb_tests;
mod kb_ops_node_buffer_drawer_tests;
mod kb_ops_node_buffer_tests;
mod kb_ops_node_size_tests;
mod kb_ops_orphan_property_tests;
mod kb_ops_primary_naming_tests;
mod kb_ops_project_identity_tests;
mod kb_ops_provenance_tests;
mod kb_ops_read_clobber_tests;
mod kb_ops_registry_failure_tests;
mod kb_ops_registry_tests;
mod kb_ops_reimport_guard_tests;
mod kb_ops_reimport_mode_tests;
mod kb_ops_reimport_report_tests;
mod kb_ops_remote_hub_tests;
mod kb_ops_retire_tests;
mod kb_ops_retired_origin_tests;
mod kb_ops_retract_tests;
mod kb_ops_search_federation_tests;
mod kb_ops_sole_mutator_tests;
mod kb_ops_system_kb_tests;
mod kb_ops_vector_blend_tests;
mod kb_ops_watch_backlog_tests;
mod kb_ops_watcher_misc_tests;

// Shared test helpers used across multiple test modules

pub(crate) fn create_test_org_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    // File with :ID:
    std::fs::write(
        dir.path().join("note1.org"),
        ":PROPERTIES:\n:ID: test-note-1\n:END:\n#+title: Note One\n\nBody of note one.\n",
    )
    .unwrap();
    // File with :ID: in subdir
    let sub = dir.path().join("subdir");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(
            sub.join("note2.org"),
            ":PROPERTIES:\n:ID: test-note-2\n:END:\n#+title: Note Two\n\nLinks to [[id:test-note-1][Note One]].\n",
        )
        .unwrap();
    // File without :ID: (should be skipped)
    std::fs::write(
        dir.path().join("no-id.org"),
        "#+title: No ID\n\nJust a note without an ID property.\n",
    )
    .unwrap();
    dir
}

/// Set config/data dir overrides to a tempdir so tests never touch
/// real user directories (~/.config/mae, ~/.local/share/mae).
pub(crate) fn with_test_dirs(editor: &mut Editor) -> TempDir {
    let tmp = TempDir::new().unwrap();
    editor.config_dir_override = Some(tmp.path().join("config"));
    editor.data_dir_override = Some(tmp.path().join("data"));
    tmp
}

/// Lay KB stores out as production does: `kb/local/{name-slug}/kb.sqlite`.
///
/// Without it a registered KB's store is `{data}/{uuid}.db` — unique per uuid,
/// so two KBs can NEVER share a store in a test, while in production (bootstrap
/// sets `kb.data_dir`) the path derives from the NAME and two same-named KBs
/// did. A test whose oracle is "these do not share a store" is vacuous without
/// this; one was, until a falsification pass showed it passing against the bug.
pub(crate) fn with_production_kb_layout(editor: &mut Editor) {
    let data = editor.mae_data_dir().expect("with_test_dirs first");
    editor.kb.data_dir = Some(mae_kb::data_dir::KbDataDir::new(&data).expect("kb data dir"));
}

/// How long a test waits for a file-watcher event before calling it lost. A
/// wait returns as soon as its event lands, so this bound costs a passing run
/// nothing: it decides only how long a failing one takes, and it must tell a
/// late event from a lost one. 3 and 5 s failed on a loaded Windows runner
/// (22/12: the same job ran another test for 379 s) with the event only late.
pub(super) const WATCHER_EVENT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);
