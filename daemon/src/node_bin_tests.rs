//! The restore rule, writer naming (ADR-125 D4) and the list cursor (D6), as data.

use super::*;
use crate::doc_editors::InternalWriter;

fn row(by: &str, at: u64) -> BinRow {
    BinRow {
        kb_id: "kb".into(),
        node_id: "n".into(),
        title: "t".into(),
        version: None,
        deleted_by: by.into(),
        deleted_at: at,
        incoming_links: None,
    }
}

fn member(p: &str, owner: bool) -> Restorer<'_> {
    Restorer::Member {
        principal: p,
        owner,
    }
}

#[test]
fn the_deleter_may_undo_through_the_last_second_of_the_window_and_not_after() {
    let p = BinPolicy {
        undo_secs: 600,
        purge_after_secs: 86_400,
    };
    // varied deletion times, not one hand-picked instant
    for at in [0u64, 1, 1_765_100_000, u64::MAX - 600] {
        let r = row("alice", at);
        assert_eq!(p.undo_until(&r), at + 600);
        assert!(p.may_restore(&r, &member("alice", false), at));
        assert!(p.may_restore(&r, &member("alice", false), at + 600));
        if let Some(after) = at.checked_add(601) {
            assert!(!p.may_restore(&r, &member("alice", false), after));
        }
    }
}

#[test]
fn another_editor_never_restores_even_inside_the_window() {
    let p = BinPolicy::default();
    let r = row("alice", 1_000);
    assert!(!p.may_restore(&r, &member("bob", false), 1_000));
    // a principal that merely contains the deleter's name is someone else
    assert!(!p.may_restore(&r, &member("alice2", false), 1_000));
    assert!(!p.may_restore(&r, &member("", false), 1_000));
}

#[test]
fn the_owner_restores_at_any_time_and_trusted_writers_are_not_subject() {
    let p = BinPolicy::default();
    let r = row("alice", 1_000);
    for now in [1_000, 1_000 + p.undo_secs + 1, u64::MAX] {
        assert!(p.may_restore(&r, &member("carol", true), now));
        assert!(p.may_restore(&r, &Restorer::Trusted, now));
    }
}

#[test]
fn windows_saturate_rather_than_wrap() {
    let p = BinPolicy {
        undo_secs: u64::MAX,
        purge_after_secs: u64::MAX,
    };
    let r = row("alice", u64::MAX - 5);
    assert_eq!(p.undo_until(&r), u64::MAX);
    assert_eq!(p.purgeable_after(&r), u64::MAX);
}

#[test]
fn a_write_is_recorded_under_its_verified_signer_first() {
    let session = Attribution::Principal("session-key");
    let signed = Writer::signed(session, Some("author-key"));
    assert_eq!(writer_principal(&signed), Some("author-key"));
    assert_eq!(deleted_by(&signed), "author-key");
    let unsigned: Writer<'_> = session.into();
    assert_eq!(writer_principal(&unsigned), Some("session-key"));
    // an empty signer is no signer
    assert_eq!(
        writer_principal(&Writer::signed(session, Some(""))),
        Some("session-key")
    );
}

#[test]
fn a_writer_that_is_no_principal_is_named_but_decides_nothing() {
    let internal: Writer<'_> = Attribution::Internal(InternalWriter::CollectionMigration).into();
    assert_eq!(writer_principal(&internal), None);
    assert_eq!(deleted_by(&internal), "collection-migration");
    let anon: Writer<'_> = Attribution::Unauthenticated.into();
    assert_eq!(writer_principal(&anon), None);
    assert_eq!(deleted_by(&anon), "unauthenticated");
    let mesh: Writer<'_> = Attribution::MeshPeer("peer-fp").into();
    assert_eq!(writer_principal(&mesh), Some("peer-fp"));
}

#[test]
fn a_cursor_reads_back_what_it_wrote_and_nothing_else() {
    // ids as daemons mint them, and one holding the separator itself
    for (at, id) in [
        (0u64, "a"),
        (1_765_100_000, "5f0c2a9e-8d1b-4c3e-9a7f-2b6d4e8c1a03"),
        (u64::MAX, "x:y"),
    ] {
        let c = BinCursor {
            deleted_at: at,
            node_id: id.to_string(),
        };
        assert_eq!(BinCursor::parse(&c.to_string()), Some(c));
    }
    for bad in [
        "",
        "b",
        ":b",
        "12:",
        "-1:b",
        "1x:b",
        "18446744073709551616:b",
        " 1:b",
    ] {
        assert_eq!(BinCursor::parse(bad), None, "{bad:?}");
    }
}
