//! Measured (not merely structural) proof that `handler.rs`'s
//! snapshot-then-drop-then-`spawn_blocking` rewrite (ADR-054) actually
//! removes serialization: N concurrent real Unix-socket clients issuing
//! `kb/search` calls across TWO distinct KB stores must complete in close to
//! 1x a fixed artificial delay, not N x it. Before the rewrite, every read
//! arm held `DaemonState`'s single `Arc<Mutex<..>>` across the synchronous
//! query, so this would have measured ~N x the delay instead.

use super::*;
use mae_kb::query::KbQueryLayer;
use mae_kb::store::{HealthReport, KbStoreError, Link, SearchHit, SubGraph};

/// Holds every `get`/`search` until `parties` of them are inside the query
/// layer at once (the real call path runs them in `spawn_blocking`). Callers
/// that are serialized never get there: the first one waits out [`HANG_BOUND`]
/// alone and `met` stays false.
struct Rendezvous {
    parties: usize,
    state: std::sync::Mutex<(usize, bool)>,
    arrived: std::sync::Condvar,
}

impl Rendezvous {
    fn arrive(&self) {
        let mut st = self.state.lock().unwrap();
        st.0 += 1;
        if st.0 >= self.parties {
            st.1 = true;
            self.arrived.notify_all();
        }
        let (mut st, _) = self
            .arrived
            .wait_timeout_while(st, HANG_BOUND, |st| !st.1)
            .unwrap();
        st.0 -= 1;
    }

    fn met(&self) -> bool {
        self.state.lock().unwrap().1
    }
}

/// Only a failing run waits this long.
const HANG_BOUND: Duration = Duration::from_secs(30);

struct RendezvousQueryLayer {
    inner: Arc<dyn KbQueryLayer>,
    meet: Arc<Rendezvous>,
}

impl KbQueryLayer for RendezvousQueryLayer {
    fn get(&self, id: &str) -> Option<Node> {
        self.meet.arrive();
        self.inner.get(id)
    }
    fn contains(&self, id: &str) -> bool {
        self.inner.contains(id)
    }
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, KbStoreError> {
        self.meet.arrive();
        self.inner.search(query, limit)
    }
    fn links_from(&self, id: &str) -> Result<Vec<Link>, KbStoreError> {
        self.inner.links_from(id)
    }
    fn links_to(&self, id: &str) -> Result<Vec<Link>, KbStoreError> {
        self.inner.links_to(id)
    }
    fn list_ids(&self, prefix: Option<&str>) -> Result<Vec<String>, KbStoreError> {
        self.inner.list_ids(prefix)
    }
    fn id_title_pairs(&self, prefix: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        self.inner.id_title_pairs(prefix)
    }
    fn health_report(&self) -> Result<Option<HealthReport>, KbStoreError> {
        self.inner.health_report()
    }
    fn neighborhood(&self, id: &str, depth: u32) -> Result<Option<SubGraph>, KbStoreError> {
        self.inner.neighborhood(id, depth)
    }
}

#[tokio::test]
async fn concurrent_reads_across_different_kbs_do_not_serialize() {
    let mut st = seeded_two_store_state();
    let inner = st.query_layer.take().expect("query layer built by seeding");
    const N: usize = 8;
    let meet = Arc::new(Rendezvous {
        parties: N,
        state: Default::default(),
        arrived: Default::default(),
    });
    st.query_layer = Some(Arc::new(RendezvousQueryLayer {
        inner,
        meet: Arc::clone(&meet),
    }));
    let state = Arc::new(Mutex::new(st));

    // No connection cap, no idle timeout — isolating the thing under test
    // (lock contention on the query path), not connection admission.
    let socket = spawn_kb_socket(Arc::clone(&state), 0, Duration::ZERO).await;

    // N=8 (>= 3 per principle #14), genuinely distinct queries spanning BOTH
    // the primary and the secondary store — the "different KBs" axis
    // `FederatedQuery` fans out across.
    let queries = [
        "alpha", "beta", "gamma", "delta", "epsilon", "rust", "scheme", "mesh",
    ];

    let mut handles = Vec::with_capacity(N);
    for query in queries.iter().take(N) {
        let path = socket.path.clone();
        let query = query.to_string();
        handles.push(tokio::spawn(async move {
            let mut stream = UnixStream::connect(&path).await.expect("connect");
            let resp = call(
                &mut stream,
                "kb/search",
                json!({"query": query, "limit": 10}),
            )
            .await;
            assert!(resp.get("error").is_none(), "search failed: {resp:?}");
        }));
    }
    for h in handles {
        h.await.expect("client task panicked");
    }
    assert!(
        meet.met(),
        "{N} concurrent kb/search calls across 2 KBs were never all inside the query layer \
         at once: they are serializing behind DaemonState's lock instead of running \
         concurrently on the blocking pool — the ADR-054 regression this test exists to catch."
    );
}
