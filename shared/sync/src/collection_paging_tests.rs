use super::*;
use crate::kb::{KbCollectionDoc, Role};
use proptest::prelude::*;

/// Every part a client receives for `state` at a fixed `room`, page after
/// page, until one completes it; panics if that takes more pages than bytes.
fn parts_for(state: &[u8], room: usize) -> Vec<CollectionPart> {
    let mut asm = CollectionAssembly::default();
    let mut parts = Vec::new();
    loop {
        let part = collection_part(state, asm.cursor().as_ref(), room, true).expect("progress");
        asm.accept(part.clone()).unwrap();
        let done = part.completes();
        parts.push(part);
        if done {
            return parts;
        }
        assert!(parts.len() <= state.len() + 1, "no progress");
    }
}

fn varied_collection(nodes: usize, seed: u64) -> KbCollectionDoc {
    let mut coll = KbCollectionDoc::new_owned("kp", "SHA256:owner", "owner");
    let mut rng = seed;
    for i in 0..nodes {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let title = "t".repeat(10 + (rng >> 40) as usize % 300);
        let _ = coll.add_node(&format!("n{i:04}"), &format!("{i}{title}"));
    }
    coll
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Parts reassemble exactly the state, at any room: each part within the
    /// room (or the progress floor), contiguous, and the last one completing.
    #[test]
    fn parts_reassemble_the_state_at_any_room(
        state in proptest::collection::vec(any::<u8>(), 0..12_000),
        room in 0usize..6_000,
    ) {
        let parts = parts_for(&state, room);
        let cap = (room / 4 * 3).max(MIN_PART_BYTES);
        let mut next = 0;
        for p in &parts {
            prop_assert!(p.data.len() <= cap, "{} > {cap}", p.data.len());
            prop_assert_eq!(p.offset, next);
            prop_assert_eq!(p.total, state.len());
            prop_assert_eq!(&p.digest, &digest(&state));
            next += p.data.len();
        }
        let mut asm = CollectionAssembly::default();
        for p in parts {
            asm.accept(p).unwrap();
        }
        prop_assert_eq!(asm.finish().unwrap(), state);
    }

    /// The daemon re-reads the collection on every page. Edits land between
    /// pages at random; the client ends holding the state as of its last
    /// page, never a mix of two states.
    #[test]
    fn edits_between_pages_end_on_the_state_of_the_last_page(
        nodes in 20usize..120,
        seed in any::<u64>(),
        room in 600usize..4_000,
        edits in proptest::collection::vec((0u8..3, 0usize..400), 1..12),
    ) {
        let mut coll = varied_collection(nodes, seed);
        let mut asm = CollectionAssembly::default();
        let mut edits = edits.into_iter();
        let mut pending = edits.next();
        for page in 0.. {
            prop_assert!(page < 10_000, "no end");
            let state = coll.encode_state();
            let part = collection_part(&state, asm.cursor().as_ref(), room, true).unwrap();
            let done = part.completes();
            asm.accept(part).unwrap();
            if done {
                prop_assert_eq!(asm.finish().unwrap(), coll.encode_state());
                break;
            }
            // Edits land after the page they follow, one every few pages.
            if let Some((kind, at)) = pending {
                if page % 3 == 0 {
                    match kind {
                        0 => { let _ = coll.add_node(&format!("x{at}"), &"x".repeat(at)); }
                        1 => { let _ = coll.remove_node(&format!("n{:04}", at % nodes)); }
                        _ => { let _ = coll.upsert_member(&format!("SHA256:m{at}"), "m", Role::Viewer); }
                    }
                    pending = edits.next();
                }
            }
        }
    }
}

/// The protocol relies on this: an unchanged collection encodes to the same
/// bytes every time it is read, or a cursor would never follow on.
#[test]
fn an_unchanged_collection_encodes_the_same_on_every_read() {
    let mut coll = varied_collection(200, 7);
    let _ = coll.remove_node("n0003");
    let _ = coll.upsert_member("SHA256:m", "m", Role::Editor);
    let first = coll.encode_state();
    for _ in 0..5 {
        assert_eq!(coll.encode_state(), first);
    }
}

#[test]
fn a_cursor_for_another_state_or_past_the_end_starts_over() {
    let state: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let real = digest(&state);
    for from in [
        CollectionCursor {
            digest: digest(b"other"),
            offset: 100,
        },
        CollectionCursor {
            digest: real.clone(),
            offset: state.len() + 1,
        },
        CollectionCursor {
            digest: real.clone(),
            offset: usize::MAX,
        },
    ] {
        let p = collection_part(&state, Some(&from), 4000, true).unwrap();
        assert_eq!(p.offset, 0, "{from:?}");
        assert_eq!(p.data, state[..p.data.len()]);
    }
    let p = collection_part(
        &state,
        Some(&CollectionCursor {
            digest: real,
            offset: 1200,
        }),
        4000,
        true,
    )
    .unwrap();
    assert_eq!(
        (p.offset, p.data.as_slice()),
        (1200, &state[1200..1200 + 3000])
    );
}

#[test]
fn a_page_with_nodes_and_no_room_leaves_the_collection_to_the_next() {
    let state = vec![9u8; 5000];
    assert_eq!(collection_part(&state, None, 100, false), None);
    let floor = collection_part(&state, None, 100, true).unwrap();
    assert_eq!(
        floor.data.len(),
        MIN_PART_BYTES,
        "a node-less page still progresses"
    );
    // Room for at least the floor: the page takes what fits.
    let fits = collection_part(&state, None, 2000, false).unwrap();
    assert_eq!(fits.data.len(), 1500);
}

#[test]
fn a_client_holding_the_current_state_gets_an_empty_part_that_completes_it() {
    let state = vec![1u8; 3000];
    let cursor = CollectionCursor {
        digest: digest(&state),
        offset: state.len(),
    };
    let p = collection_part(&state, Some(&cursor), 0, false).unwrap();
    assert!(p.data.is_empty() && p.completes(), "{p:?}");
    // A state that is small and fits completes on its first part.
    let small = collection_part(b"abc", None, 8, false).unwrap();
    assert!(small.completes());
}

#[test]
fn assembly_refuses_parts_that_do_not_follow_on() {
    let state: Vec<u8> = (0..4000u32).map(|i| (i * 7 % 256) as u8).collect();
    let parts = parts_for(&state, 1400);
    assert!(parts.len() >= 3);

    // A gap: the third part before the second.
    let mut asm = CollectionAssembly::default();
    asm.accept(parts[0].clone()).unwrap();
    let err = asm.accept(parts[2].clone()).unwrap_err();
    assert!(matches!(err, AssemblyError::OutOfOrder { .. }), "{err:?}");

    // A follow-on part of a different state at the right offset.
    let mut asm = CollectionAssembly::default();
    asm.accept(parts[0].clone()).unwrap();
    let mut foreign = parts[1].clone();
    foreign.digest = digest(b"another state");
    assert!(matches!(
        asm.accept(foreign),
        Err(AssemblyError::OutOfOrder { .. })
    ));

    // A part that runs past its total.
    let mut asm = CollectionAssembly::default();
    let mut long = parts[0].clone();
    long.data = vec![0; long.total + 1];
    assert!(matches!(
        asm.accept(long),
        Err(AssemblyError::Overrun { .. })
    ));

    // Ending early, and ending with bytes the digest does not name.
    let mut asm = CollectionAssembly::default();
    asm.accept(parts[0].clone()).unwrap();
    assert!(matches!(
        asm.finish(),
        Err(AssemblyError::Incomplete { .. })
    ));
    assert!(matches!(
        CollectionAssembly::default().finish(),
        Err(AssemblyError::Incomplete { .. })
    ));
    let mut asm = CollectionAssembly::default();
    for (k, p) in parts.iter().enumerate() {
        let mut p = p.clone();
        if k == 1 {
            p.data[0] ^= 1;
        }
        asm.accept(p).unwrap();
    }
    assert_eq!(asm.finish(), Err(AssemblyError::DigestMismatch));
}

#[test]
fn parts_and_cursors_round_trip_through_json_and_refuse_malformed_ones() {
    let p = collection_part(&[5u8; 2000], None, 1000, true).unwrap();
    assert_eq!(CollectionPart::from_json(&p.to_json()), Some(p));
    let c = CollectionCursor {
        digest: "ab".into(),
        offset: 17,
    };
    assert_eq!(CollectionCursor::from_json(&c.to_json()), Some(c));
    for bad in [
        json!({"digest": 1, "offset": 2}),
        json!({"digest": "a", "offset": -1}),
        json!({"digest": "a"}),
        json!("x"),
    ] {
        assert_eq!(CollectionCursor::from_json(&bad), None, "{bad}");
    }
    assert_eq!(
        CollectionPart::from_json(&json!({"digest": "a", "total": 1, "offset": 0, "data": "!!"})),
        None
    );
}
