//! The upgrade check's own tests: it passes every event on this build, and
//! its oracle can see a missing node. A declared mutant (the `Sync` fix
//! removed) makes `the_upgrade_check_passes_every_event` fail.

use mae_kb::store::KbStore as _;
use mae_kb::upgrade_probe::{self, Event};

fn seeded() -> (tempfile::TempDir, std::path::PathBuf, mae_kb::CozoKbStore) {
    let tmp = tempfile::TempDir::new().unwrap();
    let dir = tmp.path().join("kb");
    upgrade_probe::fixture(&dir).unwrap();
    let store = mae_kb::CozoKbStore::open(tmp.path().join("kb.sqlite")).unwrap();
    let seed = upgrade_probe::seed(&dir, &store).unwrap();
    assert!(seed.nodes >= upgrade_probe::NOTES, "{seed:?}");
    (tmp, dir, store)
}

#[test]
fn the_upgrade_check_passes_every_event() {
    for event in Event::ALL {
        let (_tmp, dir, store) = seeded();
        let r = upgrade_probe::check(&dir, &store, event).unwrap();
        assert!(r.ok, "{event:?}: {r:#?}");
        assert!(r.after_event.declared >= upgrade_probe::NOTES, "{r:#?}");
        assert!(r.shape_before_event > 0 || event == Event::None, "{r:#?}");
    }
}

/// The oracle itself: a declared node deleted behind the ingest's back is
/// reported, and fails the check.
#[test]
fn the_check_reports_a_declared_node_the_store_lost() {
    let (_tmp, dir, store) = seeded();
    assert!(upgrade_probe::missing(&dir, &store).unwrap().is_empty());
    store.delete_node("fx-0001").unwrap();
    assert_eq!(upgrade_probe::missing(&dir, &store).unwrap(), ["fx-0001"]);
}

/// The oracle sees a survivor holding text no listed file has for it.
#[test]
fn the_check_reports_a_survivor_with_text_no_file_declares() {
    let (_tmp, dir, store) = seeded();
    assert_eq!(upgrade_probe::stale_content(&dir, &store).unwrap(), 0);
    let mut node = store.get_node("fx-0002").unwrap().expect("seeded");
    node.body = "Text a deleted copy had.".into();
    store.insert_node(&node).unwrap();
    assert_eq!(upgrade_probe::stale_content(&dir, &store).unwrap(), 1);
}

fn counts(missing: usize, errors: usize) -> upgrade_probe::PassCounts {
    upgrade_probe::PassCounts {
        mode: "Sync".into(),
        removed: 0,
        unchanged: 1,
        errors,
        declared: 1,
        stored: 1,
        missing,
        missing_sample: vec![],
        lost_notes: 0,
        stale_content: 0,
    }
}

/// Each way a check goes wrong fails it on its own.
#[test]
fn the_verdict_fails_on_each_condition_alone() {
    use upgrade_probe::verdict;
    assert!(verdict(&counts(0, 0), &counts(0, 0), true));
    assert!(
        !verdict(&counts(1, 0), &counts(0, 0), true),
        "missing after the first pass"
    );
    assert!(
        !verdict(&counts(0, 0), &counts(1, 0), true),
        "missing after the event"
    );
    assert!(
        !verdict(&counts(0, 1), &counts(0, 0), true),
        "an error in the first pass"
    );
    assert!(
        !verdict(&counts(0, 0), &counts(0, 1), true),
        "an error after the event"
    );
    assert!(
        !verdict(&counts(0, 0), &counts(0, 0), false),
        "the fast path never ran"
    );
    let lost = upgrade_probe::PassCounts {
        lost_notes: 1,
        ..counts(0, 0)
    };
    assert!(!verdict(&counts(0, 0), &lost, true), "a fixture note lost");
    let stale = upgrade_probe::PassCounts {
        stale_content: 1,
        ..counts(0, 0)
    };
    assert!(
        !verdict(&counts(0, 0), &stale, true),
        "a survivor with a deleted copy's text"
    );
}
