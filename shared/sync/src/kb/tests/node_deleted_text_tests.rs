//! Deleted text does not travel in a node's encoded state.
//!
//! Every document is built by `text::new_doc`, which keeps yrs's default
//! `skip_gc: false`: a deleted item's content is collected when the
//! transaction that deleted it commits. A served state (`encode`,
//! `encode_diff`, the daemon's relay copy and its reload) therefore carries
//! the length of deleted text, not its bytes. Turning garbage collection off,
//! or keeping deleted items for an undo manager, would make every deleted
//! section travel inside the base64 a client is sent, where the plain-text
//! view no longer shows it: these tests are what would fail.
//!
//! What this does NOT cover, and stays true: the update that inserted the
//! text carries it, so a peer that received that update live has it, and a
//! write-ahead log holds it until compaction.

use crate::kb::KbNodeDoc;
use crate::text::TextSync;

/// Distinct markers, ASCII and not, each found by a byte search of a v1
/// update (yrs encodes strings as UTF-8).
const CANARIES: [&str; 3] = [
    "canary-7f3a91c2-private-section",
    "sección privada ñandú 9b1e",
    "секрет-4d22",
];

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn body_with(secret: &str) -> String {
    format!("* Public\nVisible text.\n* Private\n{secret}\n* Tail\nMore text.\n")
}

const BODY_WITHOUT: &str = "* Public\nVisible text.\n* Tail\nMore text.\n";

#[test]
fn a_deleted_section_is_not_in_the_state_a_reader_is_sent() {
    for secret in CANARIES {
        let mut author = KbNodeDoc::new("n1", "Title", &body_with(secret), &[]);
        // The control: before the deletion the state carries it.
        assert!(holds(&author.encode(), secret), "{secret}: the control");
        let insert = author.encode();
        let delete = author.set_body(BODY_WITHOUT);
        assert!(!author.body().contains(secret));

        // The author's own copy.
        assert!(!holds(&author.encode(), secret), "{secret}: author state");
        let empty_sv = yrs::updates::encoder::Encode::encode_v1(&yrs::StateVector::default());
        assert!(!holds(&author.encode_diff(&empty_sv).unwrap(), secret));

        // The daemon's relay copy: the insert and the delete arrive as two
        // updates, each applied and committed on its own.
        let mut relay = TextSync::empty_relay();
        relay.apply_update(&insert).unwrap();
        assert!(
            holds(&relay.encode_state(), secret),
            "{secret}: relay control"
        );
        relay.apply_update(&delete).unwrap();
        let served = relay.encode_state();
        assert!(!holds(&served, secret), "{secret}: relay state");

        // Reloaded from what it persisted, as after a restart.
        let reloaded = TextSync::from_state(&served).unwrap();
        assert!(!holds(&reloaded.encode_state(), secret), "{secret}: reload");

        // And the update that inserted it still carries it: that is the
        // stated limit, checked so the comment above stays true.
        assert!(holds(&insert, secret), "{secret}: the insert carries it");
    }
}

#[test]
fn a_replaced_title_and_a_removed_tag_are_not_in_the_served_state() {
    for secret in CANARIES {
        let tags = vec![secret.to_string(), "kept".to_string()];
        let mut author = KbNodeDoc::new("n1", secret, "body", &tags);
        let insert = author.encode();
        assert!(holds(&insert, secret), "{secret}: the control");
        let mut relay = TextSync::empty_relay();
        relay.apply_update(&insert).unwrap();
        relay.apply_update(&author.set_title("Plain")).unwrap();
        relay.apply_update(&author.remove_tag(secret)).unwrap();
        assert!(!holds(&author.encode(), secret), "{secret}: author");
        assert!(!holds(&relay.encode_state(), secret), "{secret}: relay");
        assert_eq!(author.tags(), vec!["kept".to_string()]);
    }
}
