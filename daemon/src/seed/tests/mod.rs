//! Tests for the seed planner. Every fixture is synthetic text written here.

mod anchor_tests;
mod apply_tests;
mod attach_tests;
mod attest_tests;
mod export_new_pages_tests;
mod export_tests;
mod floor_inventory_tests;
mod git_tests;
mod glob_tests;
mod hardening_tests;
mod integrity_tests;
mod manifest_tests;
mod member_tests;
mod merge_tests;
mod modified_source_tests;
mod object_tests;
mod plan_tests;
mod prop_tests;
mod query_links_tests;
mod resolve_tests;
mod revision_guard_tests;
mod search_tests;
mod split_tests;
mod update_adopt_tests;
mod update_edit_tests;
mod update_prop_tests;
mod update_tests;
mod vector_tests;

use super::*;

/// A page in the canonical form `regen` writes.
pub(super) fn page(
    props: &[(&str, &str)],
    title: Option<&str>,
    tags: Option<&[&str]>,
    body: &str,
) -> String {
    let f = SplitFile {
        id: String::new(),
        properties: props
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        title: title.map(str::to_string),
        filetags: tags.map(|t| t.iter().map(|s| s.to_string()).collect()),
        body: body.to_string(),
        anchors: Vec::new(),
    };
    regen(&f)
}

/// The kinds of the problems `split` reports for `text` (empty when it splits).
pub(super) fn problem_kinds(text: &str) -> Vec<ProblemKind> {
    match split(text) {
        Ok(_) => Vec::new(),
        Err(ps) => ps.into_iter().map(|p| p.kind).collect(),
    }
}

/// Default options for planning `rev` of the repository at `repo`.
pub(super) fn plan_opts(repo: &std::path::Path, rev: &str) -> PlanOptions {
    PlanOptions {
        repo: repo.to_path_buf(),
        rev: rev.into(),
        include: Vec::new(),
        exclude: Vec::new(),
        max_body_bytes: DEFAULT_MAX_BODY_BYTES,
        require_canonical: false,
        code_property: None,
        allow_received_times: false,
        attachment_limits: AttachmentLimits::default(),
        attachments_manifest: None,
    }
}
