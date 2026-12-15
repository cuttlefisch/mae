//! The MCP servers' end of the privacy guard: every tool result an external
//! client asked for passes `mae_core::privacy_guard::PrivacyGuard` on its way
//! out (`mae_mcp::ToolResultGuard`). The locality rule and the matching live
//! in mae-core; this only says who asked.

use mae_core::privacy_guard::{client_is_local, PrivacyGuard};
use std::sync::Arc;

pub struct PrivacyResultGuard(pub Arc<PrivacyGuard>);

impl mae_mcp::ToolResultGuard for PrivacyResultGuard {
    fn withhold(
        &self,
        requester: &mae_mcp::RequesterContext,
        _tool: &str,
        output: &str,
    ) -> Option<String> {
        let local = client_is_local(
            requester.psk_authenticated,
            requester.declared_provider.as_deref(),
        );
        self.0.withhold(local, output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mae_core::privacy_guard::GuardedStore;
    use mae_kb::{KbStore, Node, NodeKind};
    use mae_mcp::{RequesterContext, ToolResultGuard};

    const BODY: &str = "A private body long enough to be matched by its windows, \
        as a tool result would carry it after a search.";

    /// What each kind of client is sent for a result carrying a private
    /// note: only a proven local provider gets it.
    #[test]
    fn only_a_proven_local_client_gets_a_private_note() {
        let store = Arc::new(mae_kb::CozoKbStore::open_mem().unwrap());
        let mut n = Node::new("guard-note-0001", "Guard note", NodeKind::Note, BODY);
        mae_kb::privacy::mark(&mut n);
        store.insert_node(&n).unwrap();
        let guard = Arc::new(PrivacyGuard::default());
        guard.set_stores(vec![GuardedStore {
            name: "t".into(),
            store,
            org_dir: None,
        }]);
        let g = PrivacyResultGuard(guard);
        let ask = |psk: bool, provider: Option<&str>| {
            let r = RequesterContext {
                psk_authenticated: psk,
                declared_provider: provider.map(String::from),
                ..Default::default()
            };
            g.withhold(&r, "kb_get", BODY)
        };
        assert_eq!(ask(true, Some("ollama")), None);
        for (psk, provider) in [
            (false, None),
            (false, Some("ollama")),
            (true, Some("claude")),
            (true, None),
        ] {
            let sent = ask(psk, provider).expect("withheld");
            assert!(!sent.contains("private body"), "{sent}");
        }
        // A result without the note goes to anyone.
        let r = RequesterContext::default();
        assert_eq!(g.withhold(&r, "kb_get", "public text only"), None);
    }
}
