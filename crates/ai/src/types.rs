use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Re-exported from `mae-core`, which now owns the tier so that
/// `Editor::set_option` can validate `ai_tier` against the SAME vocabulary this
/// crate enforces. It lived here until the option's set arm grew a second,
/// CamelCase-only spelling list and the two drifted (#640). Every existing
/// `mae_ai::PermissionTier` path is unchanged by the move.
pub use mae_core::PermissionTier;

/// A tool definition sent to the LLM provider.
/// Format is provider-agnostic — serialized into Claude/OpenAI format by each provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: ToolParameters,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionTier>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolParameters {
    #[serde(rename = "type")]
    pub schema_type: String,
    #[serde(default)]
    pub properties: HashMap<String, ToolProperty>,
    #[serde(default)]
    pub required: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolProperty {
    #[serde(rename = "type")]
    pub prop_type: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "enum")]
    pub enum_values: Option<Vec<String>>,
    /// Element schema for `"array"`-typed properties (JSON Schema `items`).
    /// `None` for every existing flat tool def — omitted entirely on
    /// serialization, so nothing that doesn't opt in changes shape on the
    /// wire (K2's L1: a real gap, not speculative — several existing tools
    /// like `propose_changes` declare `"array"` params with no `items`
    /// schema, giving an external MCP client zero information about what
    /// belongs inside the array).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<ToolProperty>>,
    /// Nested field schema for `"object"`-typed properties (JSON Schema
    /// `properties`) — used both for a top-level `"object"` property and
    /// for the element shape of an array-of-objects `items`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<HashMap<String, ToolProperty>>,
    /// Required field names for `"object"`-typed properties (JSON Schema
    /// `required`, scoped to this object — distinct from
    /// `ToolParameters::required`, the top-level tool's required params).
    #[serde(skip_serializing_if = "Option::is_none", rename = "required")]
    pub object_required: Option<Vec<String>>,
}

/// A tool call requested by the AI model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Result of executing a tool call, sent back to the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub tool_name: String,
    pub success: bool,
    pub output: String,
}

/// A message in the conversation history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: MessageContent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
    Tool,
}

/// Content of a message — text, tool calls, or a tool result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    ToolCalls(Vec<ToolCall>),
    /// Assistant returned both reasoning text and tool calls in the same turn.
    /// Reasoning models (DeepSeek, etc.) commonly do this — the text must be
    /// preserved in message history so the model can track its own progress.
    TextWithToolCalls {
        text: String,
        tool_calls: Vec<ToolCall>,
    },
    ToolResult(ToolResult),
}

/// Events sent from the AI task to the main thread via mpsc channel.
#[derive(Debug)]
pub enum AiEvent {
    /// AI wants to execute a tool — main thread runs it and replies via oneshot.
    ToolCallRequest {
        call: ToolCall,
        reply: tokio::sync::oneshot::Sender<ToolResult>,
        /// ADR-090: `Some(tier)` when a human was shown this exact call at
        /// this exact tier and approved it, so the main thread dispatches
        /// under `PermissionPolicy::with_one_time_approval(tier)`.
        ///
        /// @ai-caution: [security] This is a *presentation* result being
        /// carried back to the enforcement point, not a second decision.
        /// `with_one_time_approval` raises only the auto-approval ceiling, so
        /// a forged value here still cannot cross a hard ceiling (ADR-051) or
        /// a category restriction (ADR-056) — the enforcement point re-decides
        /// either way.
        approved_tier: Option<PermissionTier>,
    },
    /// ADR-090 D3: the AI wants to run a tool above the auto-approval ceiling
    /// and a human must answer. The embedded editor's implementation of `Ask`.
    ConfirmToolCall {
        tool_name: String,
        arguments: serde_json::Value,
        tier: PermissionTier,
        /// The ceiling that was exceeded, for the prompt text.
        auto_approve_up_to: PermissionTier,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// AI produced a text response.
    TextResponse {
        text: String,
        target_buffer: Option<String>,
    },
    /// UI Notification: AI has started executing a tool.
    ToolCallStarted { name: String },
    /// UI Notification: AI has finished executing a tool.
    ToolCallFinished { success: bool, output: String },
    /// Partial streaming token for real-time display.
    StreamChunk {
        text: String,
        target_buffer: Option<String>,
    },
    /// AI session completed (final response).
    SessionComplete {
        text: String,
        target_buffer: Option<String>,
        transcript_path: Option<String>,
    },
    /// AI wants to ask the user a clarifying question.
    AskUser {
        question: String,
        reply: tokio::sync::oneshot::Sender<String>,
    },
    /// AI proposed file changes for approval.
    ProposeChanges {
        /// Array of {file_path, new_content}
        changes: serde_json::Value,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// AI wants to spawn a sub-agent.
    Delegate {
        profile: String,
        objective: String,
        reply: tokio::sync::oneshot::Sender<ToolResult>,
    },
    /// Metadata about the session/event (e.g. session_id, agent_name).
    EventMeta {
        session_id: String,
        agent_name: String,
    },
    /// Result of network connectivity check.
    NetworkDiagnostic(crate::connectivity::ConnectivityResult),
    /// An error occurred in the AI transport.
    Error(String, Option<String>),
    /// Incremental cost tally after a successful provider round. The
    /// main thread uses this to keep the status-line spend counter
    /// fresh without having to inspect the provider response itself.
    /// A `None` price means the model isn't in the pricing table
    /// (e.g. local Ollama) — callers should still surface token counts
    /// but treat the session cost as effectively zero.
    CostUpdate {
        session_usd: f64,
        last_call_usd: f64,
        tokens_in: u64,
        tokens_out: u64,
        cache_read_tokens: u64,
        cache_creation_tokens: u64,
        context_window: u64,
        context_used_tokens: u64,
        /// Per-turn token counts (for per-message display).
        turn_tokens_in: u64,
        turn_tokens_out: u64,
        turn_cache_read: u64,
        /// Latency of this API call in milliseconds.
        latency_ms: u64,
    },
    /// Fired once the first time cumulative session cost crosses the
    /// configured warning threshold. The editor posts this to
    /// *Messages* so users see a heads-up while they still have budget
    /// to act on.
    BudgetWarning {
        session_usd: f64,
        threshold_usd: f64,
    },
    /// Fired when the session would exceed its configured hard cap.
    /// The session aborts the in-flight prompt after emitting this.
    /// Separate from `Error` so consumers can treat cost-refusal
    /// distinctly from transport/API errors (e.g. for telemetry or
    /// retry policies).
    BudgetExceeded { session_usd: f64, cap_usd: f64 },
    /// Update on the current round and transaction status.
    RoundUpdate {
        round: usize,
        transaction_start_idx: Option<usize>,
    },
    /// AI session wants to change the editor's AI operating mode.
    UpdateMode(String),
    /// AI session wants to change the active prompt profile.
    UpdateProfile(String),
}

/// Commands sent from the main thread to the AI task.
#[derive(Debug)]
pub enum AiCommand {
    /// Start a new conversation turn.
    Prompt(String),
    /// Direct delegate to sub-agent (bypasses LLM round-trip).
    /// Used by `:verify` and similar commands.
    Delegate { profile: String, objective: String },
    /// Network connectivity check — HTTP HEAD, no LLM call.
    PingNetwork { base_url: Option<String> },
    /// Cancel the current operation.
    Cancel,
    /// Shut down the AI task.
    Shutdown,
}

/// A tool whose schema nests: an array of objects, one field of which has an
/// `enum`. Shared by the per-provider serialisation tests, which must all keep
/// every keyword of it.
#[cfg(test)]
pub(crate) fn nested_schema_tool() -> ToolDefinition {
    serde_json::from_value(serde_json::json!({
        "name": "propose_changes",
        "description": "nested",
        "parameters": {
            "type": "object",
            "properties": {
                "mode": {"type": "string", "description": "m", "enum": ["a", "b"]},
                "changes": {
                    "type": "array",
                    "description": "c",
                    "items": {
                        "type": "object",
                        "description": "one change",
                        "properties": {
                            "kind": {"type": "string", "description": "k", "enum": ["add", "del"]},
                            "lines": {
                                "type": "array",
                                "description": "l",
                                "items": {"type": "integer", "description": "n"}
                            }
                        },
                        "required": ["kind"]
                    }
                }
            },
            "required": ["changes"]
        }
    }))
    .expect("fixture parses")
}

#[cfg(test)]
pub(crate) fn assert_nested_schema_intact(schema: &serde_json::Value) {
    assert_eq!(schema["properties"]["mode"]["enum"][1], "b", "{schema}");
    let item = &schema["properties"]["changes"]["items"];
    assert_eq!(item["type"], "object", "{schema}");
    assert_eq!(item["properties"]["kind"]["enum"][0], "add", "{schema}");
    assert_eq!(
        item["properties"]["lines"]["items"]["type"], "integer",
        "{schema}"
    );
    assert_eq!(item["required"][0], "kind", "{schema}");
    assert_eq!(schema["required"][0], "changes", "{schema}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_tier_ordering() {
        assert!(PermissionTier::ReadOnly < PermissionTier::Write);
        assert!(PermissionTier::Write < PermissionTier::Shell);
        assert!(PermissionTier::Shell < PermissionTier::Privileged);
    }

    #[test]
    fn tool_definition_serde_round_trip() {
        let tool = ToolDefinition {
            name: "buffer_read".into(),
            description: "Read buffer contents".into(),
            parameters: ToolParameters {
                schema_type: "object".into(),
                properties: HashMap::from([(
                    "start_line".into(),
                    ToolProperty {
                        prop_type: "integer".into(),
                        description: "First line (1-indexed)".into(),
                        enum_values: None,
                        items: None,
                        properties: None,
                        object_required: None,
                    },
                )]),
                required: vec!["start_line".into()],
            },
            permission: Some(PermissionTier::ReadOnly),
        };
        let json = serde_json::to_string(&tool).unwrap();
        let parsed: ToolDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.name, "buffer_read");
        assert_eq!(parsed.parameters.required, vec!["start_line"]);
    }

    #[test]
    fn tool_call_serde_round_trip() {
        let call = ToolCall {
            id: "call_123".into(),
            name: "buffer_read".into(),
            arguments: serde_json::json!({"start_line": 1}),
        };
        let json = serde_json::to_string(&call).unwrap();
        let parsed: ToolCall = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, "call_123");
        assert_eq!(parsed.arguments["start_line"], 1);
    }

    #[test]
    fn tool_result_serde_round_trip() {
        let result = ToolResult {
            tool_call_id: "call_123".into(),
            tool_name: "buffer_read".into(),
            success: true,
            output: "Hello world".into(),
        };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: ToolResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.tool_call_id, "call_123");
        assert_eq!(parsed.tool_name, "buffer_read");
        assert!(parsed.success);
    }

    #[test]
    fn message_text_serde_round_trip() {
        let msg = Message {
            role: Role::User,
            content: MessageContent::Text("hello".into()),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let parsed: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.role, Role::User);
        match parsed.content {
            MessageContent::Text(t) => assert_eq!(t, "hello"),
            _ => panic!("expected Text"),
        }
    }

    #[test]
    fn message_tool_calls_serde_round_trip() {
        let msg = Message {
            role: Role::Assistant,
            content: MessageContent::ToolCalls(vec![ToolCall {
                id: "call_1".into(),
                name: "buffer_read".into(),
                arguments: serde_json::json!({}),
            }]),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let parsed: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.role, Role::Assistant);
        match parsed.content {
            MessageContent::ToolCalls(calls) => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].name, "buffer_read");
            }
            _ => panic!("expected ToolCalls"),
        }
    }
}
