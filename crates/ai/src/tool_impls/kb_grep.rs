//! `kb_search` with `mode=exact|regex`: every match, not the top of a ranking
//! (R4 of docs/research/126-agent-tool-usage-study.md).
//!
//! Ranked search answers "which node is about X?". Agents also asked "where is
//! every mention of X?", which a ranking capped at a few results cannot answer,
//! so they used grep on the files. This scans every node in scope, line by
//! line, and returns each matching line with its node, its file and its
//! context, the shape grep gives, plus the node id grep cannot.
//!
//! Two properties are load-bearing:
//!
//! - **The AI-residency filter is applied to every scanned node** through the
//!   same `filter_residency_exempt_by` ranked mode uses, before the node is
//!   read, so a restricted KB contributes no match and is not counted.
//! - **A partial answer says so.** Hitting the match cap returns
//!   `truncated: true`; a source in scope that was not scanned (a remote hub,
//!   a failed read) returns `partial: true` with its name. Never a silently
//!   partial array.

use mae_core::Editor;

/// Matches returned when the caller gives no `limit`. Enough for a whole
/// "every mention" answer in a KB of thousands of notes, small enough that an
/// accidental one-letter query does not flood the caller's context.
pub(super) const DEFAULT_MATCH_LIMIT: usize = 200;

/// Lines of context on each side when the caller gives no `context`.
const DEFAULT_CONTEXT_LINES: usize = 1;

/// How a line is tested.
enum Matcher {
    /// Case-sensitive substring.
    Exact(String),
    Regex(regex::Regex),
}

impl Matcher {
    fn new(editor: &Editor, mode: &str, query: &str) -> Result<Matcher, String> {
        if query.is_empty() {
            return Err(format!("kb_search mode={mode} needs a non-empty `query`"));
        }
        match mode {
            "exact" => Ok(Matcher::Exact(query.to_string())),
            "regex" => {
                let limit = editor.scheme_limits.regex_size_limit;
                regex::RegexBuilder::new(query)
                    .size_limit(limit)
                    .build()
                    .map(Matcher::Regex)
                    .map_err(|e| {
                        format!(
                            "Invalid regex for kb_search (Rust regex syntax; compiled size \
                             limited by scheme_regex_size_limit = {limit}): {e}"
                        )
                    })
            }
            other => Err(format!(
                "Unknown kb_search mode '{other}': use 'ranked' (default), 'exact' or 'regex'"
            )),
        }
    }

    fn is_match(&self, line: &str) -> bool {
        match self {
            Matcher::Exact(s) => line.contains(s.as_str()),
            Matcher::Regex(r) => r.is_match(line),
        }
    }
}

/// Run an exhaustive `kb_search` over `scope`. `mode` is `exact` or `regex`.
pub(super) fn execute(
    editor: &Editor,
    args: &serde_json::Value,
    mode: &str,
    scope: &mae_kb::KbScope,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let matcher = Matcher::new(editor, mode, query)?;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map_or(DEFAULT_MATCH_LIMIT, |n| n as usize);
    let context = args
        .get("context")
        .and_then(|v| v.as_u64())
        .map_or(DEFAULT_CONTEXT_LINES, |n| n as usize);

    let mut matches: Vec<serde_json::Value> = Vec::new();
    let mut truncated = false;
    let mut scanned = 0usize;
    let unscanned = editor.kb_scan_scoped(scope, |instance, node| {
        // The same filter ranked mode applies to its hits, here applied to
        // every node before it is read.
        let kept = mae_core::ai_residency::filter_residency_exempt_by(
            editor,
            requester_provider,
            vec![(instance, node)],
            |(instance, _)| *instance,
            |(_, node)| mae_core::ai_residency::is_residency_exempt(node),
        );
        if kept.is_empty() {
            return true;
        }
        scanned += 1;
        let mut found = node_matches(&matcher, node, context);
        if found.is_empty() {
            return true;
        }
        let source_file = super::kb::source_file_json(editor, &node.id, instance);
        for m in &mut found {
            m["instance"] = serde_json::json!(instance);
            m["source_file"] = source_file.clone();
        }
        for m in found {
            if matches.len() == limit {
                truncated = true;
                return false;
            }
            matches.push(m);
        }
        true
    });

    let out = if !truncated && unscanned.is_empty() {
        serde_json::Value::Array(matches)
    } else {
        let mut o = serde_json::json!({
            "matches": matches,
            "truncated": truncated,
            "total_scanned_nodes": scanned,
        });
        if !unscanned.is_empty() {
            o["partial"] = serde_json::json!(true);
            o["incomplete"] = serde_json::json!(unscanned);
        }
        o
    };
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// Every match in one node: its title (as `field: "title"`), then each
/// matching body line with `context` lines either side.
fn node_matches(matcher: &Matcher, node: &mae_kb::Node, context: usize) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    if matcher.is_match(&node.title) {
        out.push(serde_json::json!({
            "id": node.id,
            "title": node.title,
            "field": "title",
            "line": null,
            "text": node.title,
            "context_before": [],
            "context_after": [],
        }));
    }
    let lines: Vec<&str> = node.body.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !matcher.is_match(line) {
            continue;
        }
        let before = &lines[i.saturating_sub(context)..i];
        let after = &lines[(i + 1).min(lines.len())..(i + 1 + context).min(lines.len())];
        out.push(serde_json::json!({
            "id": node.id,
            "title": node.title,
            "field": "body",
            "line": i + 1,
            "text": line,
            "context_before": before,
            "context_after": after,
        }));
    }
    out
}
