//! ADR-036 Amendment 3, the owner side: a mesh peer's `kb/join` reply carries
//! a checkpoint the KB's anchor signed, which a joiner verifies; a hub
//! session's reply carries none.

use super::collab_handler_hub_verify_tests::{hv, KB};
use super::*;

#[tokio::test]
async fn a_mesh_join_reply_carries_a_checkpoint_the_anchor_signed_and_a_hub_one_does_not() {
    let (mut h, k) = hv(false, true, true).await;
    let hub = h.call(k.bob.bearer(), kb_join_msg(KB)).await;
    let hub = hub.result.expect("hub join");
    assert!(hub.get("checkpoint").is_none(), "{hub}");

    let mesh = h.call(k.bob.mesh(), kb_join_msg(KB)).await;
    let mesh = mesh.result.expect("mesh join");
    assert!(mesh.get("checkpoint").is_some(), "{mesh}");

    let joiner = test_doc_store();
    joiner.set_kb_anchor(KB, k.owner.pk).await.unwrap();
    let checked = crate::join_checkpoint::check(&joiner, KB, &k.bob.fp, &mesh).await;
    assert!(
        matches!(
            checked,
            Ok(crate::join_checkpoint::Checked::Verified { .. })
        ),
        "{checked:?}"
    );
    let stranger = test_doc_store();
    stranger
        .set_kb_anchor(
            KB,
            mae_mcp::identity::Identity::generate("x")
                .public()
                .to_bytes(),
        )
        .await
        .unwrap();
    assert!(
        crate::join_checkpoint::check(&stranger, KB, &k.bob.fp, &mesh)
            .await
            .is_err()
    );
}
