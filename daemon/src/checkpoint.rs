//! KB checkpoint — a content-hashed capture of a KB's full CRDT state (ADR-032 A3).
//!
//! A KB is one `kbc:{kb_id}` collection doc plus N `kb:{node_id}` node docs. A
//! checkpoint captures the collection state plus every node doc the collection's
//! manifest references, with a deterministic content hash over the whole set. It is
//! the trusted **rebuild root** for the cozo projection (ADR-029) and the unit of
//! backup/restore (ADR-032 A4).
//!
//! Consistency: the node list is derived from the *captured* collection state (not a
//! live re-read), so the checkpoint contains exactly the collection plus its listed
//! nodes — a self-consistent set. A globally-atomic instant across docs is neither
//! achievable nor meaningful for a distributed CRDT; each doc is captured at a valid
//! state, and any combination of valid per-doc states is itself a valid, mergeable KB
//! state to restore or rebuild from.

use sha2::{Digest, Sha256};

use crate::doc_store::DocStore;
use mae_sync::kb::KbCollectionDoc;

/// A captured, content-hashed snapshot of a KB's full CRDT state.
#[derive(Debug, Clone)]
pub struct KbCheckpoint {
    pub kb_id: String,
    /// Full yrs state of the `kbc:{kb_id}` collection doc.
    pub collection_state: Vec<u8>,
    /// `(node_id, full yrs state)` for every node in the collection manifest,
    /// sorted by `node_id` for determinism.
    pub nodes: Vec<(String, Vec<u8>)>,
    /// SHA-256 over the canonical serialization of the capture (stable across runs
    /// for identical content). The integrity commitment + restore/rebuild identity.
    pub content_hash: String,
}

/// Magic + version header for the portable checkpoint artifact.
const CHECKPOINT_MAGIC: &[u8] = b"MAEKB1\n";

impl KbCheckpoint {
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Serialize to a portable, self-describing artifact (length-prefixed binary).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(CHECKPOINT_MAGIC);
        write_bytes(&mut out, self.kb_id.as_bytes());
        write_bytes(&mut out, self.content_hash.as_bytes());
        write_bytes(&mut out, &self.collection_state);
        out.extend_from_slice(&(self.nodes.len() as u64).to_le_bytes());
        for (id, state) in &self.nodes {
            write_bytes(&mut out, id.as_bytes());
            write_bytes(&mut out, state);
        }
        out
    }

    /// Parse an artifact and **verify integrity** (recomputed hash must match the
    /// stored one — ADR-032 A5). Errors on bad magic, truncation, or hash mismatch.
    pub fn from_bytes(buf: &[u8]) -> Result<KbCheckpoint, String> {
        let mut r = Reader::new(buf);
        if r.take(CHECKPOINT_MAGIC.len())? != CHECKPOINT_MAGIC {
            return Err("not a MAE KB checkpoint (bad magic)".to_string());
        }
        let kb_id = r.read_string()?;
        let content_hash = r.read_string()?;
        let collection_state = r.read_bytes()?;
        let n = r.read_u64()? as usize;
        let mut nodes = Vec::with_capacity(n);
        for _ in 0..n {
            let id = r.read_string()?;
            let state = r.read_bytes()?;
            nodes.push((id, state));
        }
        let recomputed = checkpoint_hash(&kb_id, &collection_state, &nodes);
        if recomputed != content_hash {
            return Err(format!(
                "checkpoint integrity check failed: content hash mismatch for '{kb_id}'"
            ));
        }
        Ok(KbCheckpoint {
            kb_id,
            collection_state,
            nodes,
            content_hash,
        })
    }
}

/// Export `kb_id` as a portable, content-hashed checkpoint artifact (backup / migration).
pub async fn export_kb(doc_store: &DocStore, kb_id: &str) -> Result<Vec<u8>, String> {
    Ok(checkpoint_kb(doc_store, kb_id).await?.to_bytes())
}

/// Import (restore) a KB from an artifact: verify integrity, then write the collection +
/// node docs into the doc_store. Restore semantics — replaces `kb_id` if it exists.
///
/// ADR-113 D3: the artifact carries content, not who wrote it, so every doc is
/// written with `restore_doc`, which RESETS its record origin to the restore:
/// a cutoff before the restore reads as incomplete, never as "the restorer".
///
/// The KB's incarnation is replaced first, before any document is written, so
/// every member authors under a client id it has never used once the KB's
/// history has gone back (`doc_store_incarnation.rs`), and every document the
/// import writes, also when it stops part way, is served under the new one.
///
/// A KB its transport policy exposes over the P2P mesh, in the artefact or in
/// the store now, is refused before anything changes ([`refuse_mesh_exposed`]):
/// the incarnation is this daemon's own, and the mesh peers that relay the
/// KB's ops derive their fence from theirs.
///
/// ADR-125: the collection is replaced like any other collection write, so a
/// node listed now and absent from the artefact is unlisted into the bin, its
/// document kept and restorable; a binned node the artefact lists is listed
/// again.
pub async fn import_kb(doc_store: &DocStore, artifact: &[u8]) -> Result<KbCheckpoint, String> {
    let cp = KbCheckpoint::from_bytes(artifact)?;
    refuse_mesh_exposed(doc_store, &cp).await?;
    doc_store
        .rotate_kb_incarnation(
            &cp.kb_id,
            crate::doc_editors::InternalWriter::CheckpointRestore.as_str(),
            &format!("checkpoint restore {}", cp.content_hash),
        )
        .await
        .map_err(|e| format!("replace the incarnation of '{}': {e}", cp.kb_id))?;
    doc_store
        .restore_doc(
            &format!("kbc:{}", cp.kb_id),
            &cp.collection_state,
            crate::doc_editors::Attribution::Internal(
                crate::doc_editors::InternalWriter::CheckpointRestore,
            ),
        )
        .await
        .map_err(|e| format!("restore collection '{}': {e}", cp.kb_id))?;
    for (id, state) in &cp.nodes {
        doc_store
            .restore_doc(
                &mae_sync::kb_node_doc_name(&cp.kb_id, id),
                state,
                crate::doc_editors::Attribution::Internal(
                    crate::doc_editors::InternalWriter::CheckpointRestore,
                ),
            )
            .await
            .map_err(|e| format!("restore node '{id}': {e}"))?;
    }
    Ok(cp)
}

/// Refuse to restore a KB whose transport policy, in the artefact or in the
/// store now, exposes it over the P2P mesh or cannot be shown not to. A
/// restore gives the KB a new incarnation on this daemon only, and a mesh peer
/// fences relayed ops with the incarnation it holds, so the two would refuse
/// each other's members. Telling the peers the new incarnation is phase 2 of
/// the incarnation work; until it is built such a KB is not restored.
///
/// Fails closed: a collection that does not decode, a store that cannot say
/// whether it holds the collection or cannot load it, and a policy value this
/// daemon does not know ([`mesh_exposure`]) each refuse.
async fn refuse_mesh_exposed(doc_store: &DocStore, cp: &KbCheckpoint) -> Result<(), String> {
    let kb = &cp.kb_id;
    let refused = |e: String| format!("{e}; nothing was restored");
    let in_artefact = KbCollectionDoc::from_bytes(&cp.collection_state).map_err(|e| {
        refused(format!(
            "parse the collection of '{kb}' in the checkpoint: {e}"
        ))
    })?;
    let name = format!("kbc:{kb}");
    let held = doc_store.try_has_durable_doc(&name).await.map_err(|e| {
        refused(format!(
            "cannot tell whether the store holds the collection of '{kb}': {e}"
        ))
    })?;
    let in_store = if held {
        let (state, _sv) = doc_store
            .encode_state_and_sv(&name)
            .await
            .map_err(|e| refused(format!("load the collection of '{kb}': {e}")))?;
        let coll = KbCollectionDoc::from_bytes(&state)
            .map_err(|e| refused(format!("parse the collection of '{kb}': {e}")))?;
        Some(coll)
    } else {
        None
    };
    let exposed = [
        ("checkpoint", Some(&in_artefact)),
        ("store", in_store.as_ref()),
    ]
    .into_iter()
    .filter_map(|(at, coll)| Some((at, mesh_exposure(coll?)?)))
    .map(|(at, why)| format!("{why} in the {at}"))
    .collect::<Vec<_>>();
    if exposed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "KB '{kb}' is, or may be, shared over the P2P mesh ({}); nothing was restored. A \
         restore gives the KB a new incarnation on this daemon only, and its mesh peers would \
         then refuse its members' ops, and this daemon theirs. Restoring a mesh-shared KB waits \
         for peers to learn a restored KB's incarnation (phase 2 of the incarnation work)",
        exposed.join(", ")
    ))
}

/// Why `coll`'s transport policy exposes its KB over the P2P mesh, or may:
/// `p2p` or `both`, or a value this daemon does not know (a later version
/// may write one that does). `None` for `hub`, and for a collection that
/// states no policy, which is exposed over the hub only: that is
/// `TransportPolicy`'s documented default ("absent ⇒ Hub",
/// `mae_sync::kb::TransportPolicy`, ADR-018/025), the one every transport
/// gate reads (`KbCollectionDoc::transport_policy`).
pub fn mesh_exposure(coll: &KbCollectionDoc) -> Option<String> {
    use mae_sync::kb::Transport;
    match coll.transport_policy_stored()? {
        Ok(p) if p.allows(Transport::P2p) => Some(format!("transport policy {}", p.as_str())),
        Ok(_) => None,
        Err(v) => Some(format!(
            "transport policy '{v}', a value this daemon does not know"
        )),
    }
}

fn write_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u64).to_le_bytes());
    out.extend_from_slice(b);
}

/// Minimal bounds-checked cursor for parsing the checkpoint artifact.
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or("checkpoint length overflow")?;
        if end > self.buf.len() {
            return Err("truncated checkpoint artifact".to_string());
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn read_u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn read_bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.read_u64()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn read_string(&mut self) -> Result<String, String> {
        String::from_utf8(self.read_bytes()?).map_err(|_| "invalid utf8 in checkpoint".to_string())
    }
}

/// Capture a content-hashed checkpoint of `kb_id` from the doc_store.
pub async fn checkpoint_kb(doc_store: &DocStore, kb_id: &str) -> Result<KbCheckpoint, String> {
    let collection_doc = format!("kbc:{kb_id}");
    let (collection_state, _sv) = doc_store
        .encode_state_and_sv(&collection_doc)
        .await
        .map_err(|e| format!("load collection '{kb_id}': {e}"))?;
    let coll = mae_sync::kb::KbCollectionDoc::from_bytes(&collection_state)
        .map_err(|e| format!("parse collection '{kb_id}': {e}"))?;

    // Derive the node set from the CAPTURED collection (self-consistent).
    let mut node_ids: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    node_ids.sort();

    let mut nodes = Vec::with_capacity(node_ids.len());
    for node_id in &node_ids {
        let (state, _sv) = doc_store
            .encode_state_and_sv(&mae_sync::kb_node_doc_name(kb_id, node_id))
            .await
            .map_err(|e| format!("load node '{node_id}': {e}"))?;
        nodes.push((node_id.clone(), state));
    }

    let content_hash = checkpoint_hash(kb_id, &collection_state, &nodes);
    Ok(KbCheckpoint {
        kb_id: kb_id.to_string(),
        collection_state,
        nodes,
        content_hash,
    })
}

/// Deterministic content hash over the capture: length-prefixed kb_id, collection
/// state, then each `(node_id, state)` in the order given (callers pass sorted nodes).
fn checkpoint_hash(kb_id: &str, collection_state: &[u8], nodes: &[(String, Vec<u8>)]) -> String {
    let mut h = Sha256::new();
    let field = |bytes: &[u8], hasher: &mut Sha256| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    field(kb_id.as_bytes(), &mut h);
    field(collection_state, &mut h);
    h.update((nodes.len() as u64).to_le_bytes());
    for (id, state) in nodes {
        field(id.as_bytes(), &mut h);
        field(state, &mut h);
    }
    hex::encode(h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every test write is attributed; the editor-record tests use their own.
    const TEST_BY: crate::doc_editors::Attribution<'static> =
        crate::doc_editors::Attribution::Principal("test-editor");
    use crate::storage::SqliteBackend;
    use std::sync::Arc;

    async fn seed_kb(store: &DocStore) {
        let mut coll = mae_sync::kb::KbCollectionDoc::new("kb1", "owner");
        coll.add_node("n1", "Node 1");
        coll.add_node("n2", "Node 2");
        store
            .share_doc("kbc:kb1", &coll.encode_state(), TEST_BY)
            .await
            .unwrap();

        let n1 = mae_sync::kb::KbNodeDoc::new("n1", "Node 1", "body one", &[]);
        store
            .share_doc("kbn:kb1:n1", &n1.encode(), TEST_BY)
            .await
            .unwrap();
        let n2 = mae_sync::kb::KbNodeDoc::new("n2", "Node 2", "body two", &[]);
        store
            .share_doc("kbn:kb1:n2", &n2.encode(), TEST_BY)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn checkpoint_captures_collection_and_nodes() {
        let store = DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500);
        seed_kb(&store).await;

        let cp = checkpoint_kb(&store, "kb1").await.unwrap();
        assert_eq!(cp.kb_id, "kb1");
        assert_eq!(cp.node_count(), 2);
        assert_eq!(cp.nodes[0].0, "n1");
        assert_eq!(cp.nodes[1].0, "n2");
        assert!(!cp.collection_state.is_empty());
        assert!(!cp.content_hash.is_empty());
    }

    #[tokio::test]
    async fn checkpoint_hash_is_deterministic_and_content_sensitive() {
        let store = DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500);
        seed_kb(&store).await;

        let a = checkpoint_kb(&store, "kb1").await.unwrap();
        let b = checkpoint_kb(&store, "kb1").await.unwrap();
        assert_eq!(a.content_hash, b.content_hash, "same content ⇒ same hash");

        // A node-content change moves the hash.
        let n1 = mae_sync::kb::KbNodeDoc::new("n1", "Node 1", "EDITED", &[]);
        store
            .apply_update("kbn:kb1:n1", &n1.encode(), None, TEST_BY)
            .await
            .unwrap();
        let c = checkpoint_kb(&store, "kb1").await.unwrap();
        assert_ne!(
            a.content_hash, c.content_hash,
            "edited content ⇒ different hash"
        );
    }

    #[tokio::test]
    async fn export_import_round_trips_a_kb() {
        // Export from a source store, import into a FRESH store, assert the KB restored.
        let src = DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500);
        seed_kb(&src).await;
        let artifact = export_kb(&src, "kb1").await.unwrap();

        let dst = DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500);
        let cp = import_kb(&dst, &artifact).await.unwrap();
        assert_eq!(cp.node_count(), 2);

        // ADR-113 D3: a restore installs content whose authors were never
        // recorded, so it resets each doc's record origin: a cutoff before the
        // restore is Incomplete — never "the restorer", never "nobody".
        use crate::doc_editors::{Authors, EditorsSince};
        for doc in ["kbc:kb1", "kbn:kb1:n1", "kbn:kb1:n2"] {
            let (_, hw) = dst.state_with_high_water(doc).await.unwrap();
            let since = dst.editors_since_wal(doc, 0).await.unwrap();
            let want = EditorsSince::Incomplete {
                recorded_after_wal_id: hw,
            };
            assert_eq!(since, want, "{doc}");
            assert!(matches!(since.authors(), Authors::Unknown(_)), "{doc}");
        }

        // Collection manifest restored.
        let (coll_state, _) = dst.encode_state_and_sv("kbc:kb1").await.unwrap();
        let coll = mae_sync::kb::KbCollectionDoc::from_bytes(&coll_state).unwrap();
        assert_eq!(coll.list_nodes().len(), 2);

        // Node bodies restored (semantic round-trip — the docs are KbNodeDoc maps,
        // not plain text, so check the structured state, not doc_store.content()).
        let (n1s, _) = dst.encode_state_and_sv("kbn:kb1:n1").await.unwrap();
        assert_eq!(
            mae_sync::kb::KbNodeDoc::from_bytes(&n1s).unwrap().body(),
            "body one"
        );
        let (n2s, _) = dst.encode_state_and_sv("kbn:kb1:n2").await.unwrap();
        assert_eq!(
            mae_sync::kb::KbNodeDoc::from_bytes(&n2s).unwrap().body(),
            "body two"
        );
    }

    #[tokio::test]
    async fn corrupt_artifact_fails_integrity() {
        let src = DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500);
        seed_kb(&src).await;
        let mut artifact = export_kb(&src, "kb1").await.unwrap();

        // Flip the last payload byte → recomputed hash won't match (or parse fails).
        let last = artifact.len() - 1;
        artifact[last] ^= 0xff;
        let err = KbCheckpoint::from_bytes(&artifact).unwrap_err();
        assert!(
            err.contains("integrity") || err.contains("truncated") || err.contains("mismatch"),
            "expected an integrity/parse failure, got: {err}"
        );
    }
}

/// #632 — rollback practised, not assumed.
///
/// These live beside the existing unit tests deliberately. Those assert the
/// artifact round-trips and its hash verifies; that is necessary and it is not
/// the thing anyone actually needs to know. The question a backup has to answer
/// is *"if I restore this, do I get my content back?"* — which is only settled by
/// destroying content, restoring, and comparing against a census taken before.
///
/// ADR-032 names its target use case as a real user-corpus onboarding —
/// thousands of nodes of genuine work. Until this file was wired to a CLI
/// surface it had **zero production callers**, so the restore path had never
/// executed outside a unit test. A rollback mechanism that has never run is an
/// assumption.
#[cfg(test)]
mod rollback_tests {
    use super::*;
    /// Every test write is attributed; the editor-record tests use their own.
    const TEST_BY: crate::doc_editors::Attribution<'static> =
        crate::doc_editors::Attribution::Principal("test-editor");
    use crate::storage::SqliteBackend;

    async fn store() -> std::sync::Arc<DocStore> {
        std::sync::Arc::new(DocStore::new(
            std::sync::Arc::new(SqliteBackend::open_memory().unwrap()),
            500,
        ))
    }

    /// A census of what a KB actually contains, taken through the same surface a
    /// reader would use. Compared before and after, so the assertion is about
    /// CONTENT, not about bytes or hashes agreeing with themselves.
    async fn census(doc_store: &DocStore, kb_id: &str, ids: &[&str]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for id in ids {
            let name = mae_sync::kb_node_doc_name(kb_id, id);
            let body = match doc_store.encode_state_and_sv(&name).await {
                Ok((state, _)) => mae_sync::kb::KbNodeDoc::from_bytes(&state)
                    .map(|d| d.body())
                    .unwrap_or_else(|_| "<unparseable>".into()),
                Err(_) => "<missing>".into(),
            };
            out.push(((*id).to_string(), body));
        }
        out
    }

    async fn seed(doc_store: &DocStore, kb_id: &str, nodes: &[(&str, &str)]) {
        let mut coll = mae_sync::kb::KbCollectionDoc::new(kb_id, "owner");
        for (id, body) in nodes {
            let n = mae_sync::kb::KbNodeDoc::new(id, id, body, &[]);
            doc_store
                .apply_update(
                    &mae_sync::kb_node_doc_name(kb_id, id),
                    &n.encode(),
                    None,
                    TEST_BY,
                )
                .await
                .unwrap();
            coll.add_node(id, id);
        }
        doc_store
            .apply_update(&format!("kbc:{kb_id}"), &coll.encode_state(), None, TEST_BY)
            .await
            .unwrap();
    }

    /// The actual rollback claim: destroy content, restore, get it back.
    #[tokio::test]
    async fn a_checkpoint_restores_content_that_was_destroyed_after_it_was_taken() {
        let doc_store = store().await;
        let kb = "kb-rollback";
        let ids = ["n1", "n2", "n3"];
        seed(
            &doc_store,
            kb,
            &[("n1", "first"), ("n2", "second"), ("n3", "third")],
        )
        .await;

        let before = census(&doc_store, kb, &ids).await;
        let artifact = export_kb(&doc_store, kb).await.unwrap();

        // Destroy content the way an ingest clobber would: overwrite bodies with
        // something else entirely.
        for id in ids {
            let name = mae_sync::kb_node_doc_name(kb, id);
            let (state, _) = doc_store.encode_state_and_sv(&name).await.unwrap();
            let mut doc = mae_sync::kb::KbNodeDoc::from_bytes(&state).unwrap();
            let update = doc.set_body("CLOBBERED");
            doc_store
                .apply_update(&name, &update, None, TEST_BY)
                .await
                .unwrap();
        }
        let damaged = census(&doc_store, kb, &ids).await;
        assert_ne!(
            damaged, before,
            "precondition: the damage must be real, or the restore proves nothing"
        );

        import_kb(&doc_store, &artifact).await.unwrap();

        assert_eq!(
            census(&doc_store, kb, &ids).await,
            before,
            "restoring a checkpoint must reproduce the exact content it captured"
        );
    }

    /// Set `kb_id`'s transport policy, as `kb/share` does.
    async fn expose(doc_store: &DocStore, kb_id: &str, policy: mae_sync::kb::TransportPolicy) {
        let name = format!("kbc:{kb_id}");
        let (state, _) = doc_store.encode_state_and_sv(&name).await.unwrap();
        let mut coll = mae_sync::kb::KbCollectionDoc::from_bytes(&state).unwrap();
        let update = coll.set_transport_policy(policy);
        doc_store
            .apply_update(&name, &update, None, TEST_BY)
            .await
            .unwrap();
    }

    async fn set_body(doc_store: &DocStore, kb_id: &str, id: &str, body: &str) {
        let name = mae_sync::kb_node_doc_name(kb_id, id);
        let (state, _) = doc_store.encode_state_and_sv(&name).await.unwrap();
        let mut doc = mae_sync::kb::KbNodeDoc::from_bytes(&state).unwrap();
        let update = doc.set_body(body);
        doc_store
            .apply_update(&name, &update, None, TEST_BY)
            .await
            .unwrap();
    }

    /// A KB whose transport policy exposes it over the P2P mesh, in the
    /// artefact or in the store now, is not restored: a KB's incarnation is
    /// this daemon's own, and its mesh peers learn a new one only in a later
    /// phase. The refusal says why, and the import changes nothing: not the
    /// incarnation or its log, not the collection, not a node.
    #[tokio::test]
    async fn a_kb_exposed_over_the_mesh_is_not_restored_and_nothing_changes() {
        use mae_sync::kb::TransportPolicy;
        let kb = "kb-mesh";
        for policy in [TransportPolicy::P2p, TransportPolicy::Both] {
            for in_artefact in [true, false] {
                let case = format!(
                    "{} in the {}",
                    policy.as_str(),
                    if in_artefact { "artefact" } else { "store" }
                );
                let doc_store = store().await;
                seed(&doc_store, kb, &[("n1", "first"), ("n2", "second")]).await;
                if in_artefact {
                    expose(&doc_store, kb, policy).await;
                }
                let artifact = export_kb(&doc_store, kb).await.unwrap();
                let now = if in_artefact {
                    TransportPolicy::Hub
                } else {
                    policy
                };
                expose(&doc_store, kb, now).await;
                set_body(&doc_store, kb, "n1", "after the checkpoint").await;
                let before = census(&doc_store, kb, &["n1", "n2"]).await;
                let coll_before = doc_store.encode_state(&format!("kbc:{kb}")).await.unwrap();

                let e = import_kb(&doc_store, &artifact).await.unwrap_err();
                assert!(
                    e.contains("mesh") && e.contains(policy.as_str()),
                    "{case}: {e}"
                );
                assert_eq!(doc_store.kb_incarnation(kb).await.unwrap(), 0, "{case}");
                assert!(
                    doc_store.kb_incarnation_log(kb).await.unwrap().is_empty(),
                    "{case}"
                );
                assert_eq!(
                    census(&doc_store, kb, &["n1", "n2"]).await,
                    before,
                    "{case}"
                );
                let coll_after = doc_store.encode_state(&format!("kbc:{kb}")).await.unwrap();
                assert_eq!(coll_after, coll_before, "{case}");
            }
        }
    }

    /// A KB exposed over the hub only, stated in its collection, is restored
    /// and given a new incarnation.
    #[tokio::test]
    async fn a_kb_exposed_over_the_hub_only_is_restored_with_a_new_incarnation() {
        let doc_store = store().await;
        let kb = "kb-hub";
        seed(&doc_store, kb, &[("n1", "first")]).await;
        expose(&doc_store, kb, mae_sync::kb::TransportPolicy::Hub).await;
        let artifact = export_kb(&doc_store, kb).await.unwrap();
        let before = census(&doc_store, kb, &["n1"]).await;
        set_body(&doc_store, kb, "n1", "after the checkpoint").await;

        import_kb(&doc_store, &artifact).await.unwrap();
        assert_eq!(census(&doc_store, kb, &["n1"]).await, before);
        assert_ne!(doc_store.kb_incarnation(kb).await.unwrap(), 0);
    }

    /// A checkpoint of a KB with no nodes must be recognisable as such rather
    /// than succeeding quietly. An empty artifact that restores "successfully"
    /// is the failure mode most likely to be discovered during a real rollback.
    #[tokio::test]
    async fn an_empty_kb_checkpoints_to_a_visibly_empty_artifact() {
        let doc_store = store().await;
        seed(&doc_store, "kb-empty", &[]).await;

        let cp = checkpoint_kb(&doc_store, "kb-empty").await.unwrap();
        assert_eq!(
            cp.node_count(),
            0,
            "an empty KB must report zero nodes, so the CLI can say so out loud"
        );
    }

    /// A checkpoint for a KB that does not exist must fail, not produce an empty
    /// artifact named after it — otherwise a typo in the kb_id yields a
    /// plausible-looking backup of nothing.
    #[tokio::test]
    async fn checkpointing_an_unknown_kb_fails_rather_than_writing_an_empty_artifact() {
        let doc_store = store().await;
        assert!(
            export_kb(&doc_store, "no-such-kb").await.is_err(),
            "a typo'd kb_id must fail loudly, not back up nothing"
        );
    }

    /// Restore must reject a corrupted artifact rather than writing partial
    /// content — a half-restored KB is worse than a failed restore.
    #[tokio::test]
    async fn a_corrupted_artifact_is_rejected_before_anything_is_written() {
        let doc_store = store().await;
        let kb = "kb-corrupt";
        seed(&doc_store, kb, &[("n1", "original")]).await;
        let mut artifact = export_kb(&doc_store, kb).await.unwrap();

        // Flip a byte in the payload, past the magic header.
        let idx = artifact.len() / 2;
        artifact[idx] ^= 0xFF;

        assert!(
            import_kb(&doc_store, &artifact).await.is_err(),
            "a corrupted artifact must be refused"
        );
        assert_eq!(
            census(&doc_store, kb, &["n1"]).await,
            vec![("n1".to_string(), "original".to_string())],
            "a refused restore must leave existing content untouched"
        );
    }

    /// Store a transport policy no version of this daemon writes.
    async fn set_unknown_policy(doc_store: &DocStore, kb_id: &str) {
        use mae_sync::yrs::{Map, ReadTxn, Transact};
        let name = format!("kbc:{kb_id}");
        let state = doc_store.encode_state(&name).await.unwrap();
        let coll = mae_sync::kb::KbCollectionDoc::from_bytes(&state).unwrap();
        let sv = coll.doc().transact().state_vector();
        let map = coll.doc().get_or_insert_map("collection");
        map.insert(
            &mut coll.doc().transact_mut(),
            "transport_policy",
            "mesh-v2",
        );
        let update = coll.doc().transact().encode_diff_v1(&sv);
        doc_store
            .apply_update(&name, &update, None, TEST_BY)
            .await
            .unwrap();
    }

    /// A transport policy no version of this daemon wrote, in the artefact or
    /// in the store now, may expose the KB over the mesh, so the KB is not
    /// restored and nothing changes. A KB that states no policy is hub-only
    /// (`TransportPolicy`'s documented default) and is restored.
    #[tokio::test]
    async fn a_kb_whose_transport_policy_is_unknown_is_not_restored() {
        let kb = "kb-odd";
        for in_artefact in [true, false] {
            let at = if in_artefact { "checkpoint" } else { "store" };
            let doc_store = store().await;
            seed(&doc_store, kb, &[("n1", "first")]).await;
            if in_artefact {
                set_unknown_policy(&doc_store, kb).await;
            }
            let artifact = export_kb(&doc_store, kb).await.unwrap();
            if !in_artefact {
                set_unknown_policy(&doc_store, kb).await;
            }
            set_body(&doc_store, kb, "n1", "after the checkpoint").await;
            let before = census(&doc_store, kb, &["n1"]).await;
            let e = import_kb(&doc_store, &artifact).await.unwrap_err();
            let named = format!(
                "transport policy 'mesh-v2', a value this daemon does not know in the {at}"
            );
            assert!(e.contains(&named), "{at}: {e}");
            assert_eq!(doc_store.kb_incarnation(kb).await.unwrap(), 0, "{at}");
            assert_eq!(census(&doc_store, kb, &["n1"]).await, before, "{at}");
        }

        let doc_store = store().await;
        seed(&doc_store, "kb-plain", &[("n1", "first")]).await;
        let state = doc_store.encode_state("kbc:kb-plain").await.unwrap();
        let coll = mae_sync::kb::KbCollectionDoc::from_bytes(&state).unwrap();
        assert_eq!(coll.transport_policy_raw(), None, "precondition");
        let artifact = export_kb(&doc_store, "kb-plain").await.unwrap();
        import_kb(&doc_store, &artifact).await.unwrap();
        assert_ne!(doc_store.kb_incarnation("kb-plain").await.unwrap(), 0);
    }
}
