//! Tests for [`super`] — the shared inotify watcher.
//!
//! Extracted under CLAUDE.md's file-ceiling remedy (910 lines, ~321 of them
//! inline tests) after the one-instance-per-process rework. `#[path]` adds a
//! module level, so the inner `mod tests` uses `use super::super::*`.

#[cfg(test)]
mod tests {
    use super::super::*;
    use tempfile::TempDir;

    const SAMPLE: &str = ":PROPERTIES:\n:ID: abc-123\n:END:\n#+title: Test\nbody [[id:xyz]]\n";

    /// A registration time past [`SETTLE`].
    fn settled() -> Instant {
        Instant::now().checked_sub(SETTLE * 2).unwrap()
    }

    /// Build a routing table directly, without touching the OS — the routing
    /// decision is pure logic and deserves coverage that doesn't depend on
    /// scarce kernel resources (and that runs identically on macOS, where the
    /// `/proc`-based instance oracle can't).
    fn routes_over(roots: &[(&str, RegId)]) -> Routes {
        let mut routes = Routes::default();
        for (root, id) in roots {
            let root = PathBuf::from(root);
            routes.regs.insert(
                *id,
                Registration {
                    depth: root.components().count(),
                    root,
                    queue: VecDeque::new(),
                    rescan: false,
                    registered: settled(),
                    errors: 0,
                },
            );
        }
        routes
    }

    fn inbox(bound: usize) -> (Inbox, mpsc::Receiver<notify::Result<Event>>) {
        let (tx, rx) = mpsc::sync_channel(bound);
        let inbox = Inbox {
            tx,
            lost: Arc::new(LossTime::default()),
            stores: Arc::new(StoreNames::default()),
        };
        (inbox, rx)
    }

    fn event(kind: EventKind, path: &str) -> Event {
        Event::new(kind).add_path(PathBuf::from(path))
    }

    fn lost(inbox: &Inbox) -> bool {
        inbox.lost.lock().unwrap().is_some()
    }

    /// The leak: reading a watched tree made an event per open, kept until a
    /// drain. An open is not kept, not even of an org file; nor is any event
    /// of a file no handle follows. None of them counts as lost.
    #[test]
    fn an_event_no_handle_uses_is_not_kept() {
        use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
        let (inbox, rx) = inbox(8);
        let open = EventKind::Access(AccessKind::Open(AccessMode::Any));
        let write = EventKind::Modify(ModifyKind::Any);
        inbox.offer(Ok(event(open, "/kb/a.org")));
        inbox.offer(Ok(event(open, "/kb/target/x.o")));
        inbox.offer(Ok(event(write, "/kb/target/x.o")));
        inbox.offer(Ok(event(
            EventKind::Remove(RemoveKind::File),
            "/kb/x.org.tmp",
        )));
        assert!(rx.try_recv().is_err(), "nothing above is usable");
        assert!(!lost(&inbox));

        // The controls: what the handles act on does get through, a file that
        // is already gone included (none of these paths exists).
        for kind in [
            write,
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::File),
        ] {
            inbox.offer(Ok(event(kind, "/kb/a.org")));
            assert_eq!(rx.try_recv().unwrap().unwrap().kind, kind);
        }
        // A rename out of a non-org name names both paths.
        let rename = event(write, "/kb/a.org.tmp").add_path("/kb/a.org".into());
        inbox.offer(Ok(rename));
        assert!(rx.try_recv().is_ok());
    }

    /// A store is not an org file, so the filter knows the watched ones by
    /// name: the store and its sidecars pass while it is watched, only.
    #[test]
    fn a_watched_stores_events_are_kept_while_it_is_watched() {
        use notify::event::ModifyKind;
        let (inbox, rx) = inbox(8);
        let write = |p: &str| inbox.offer(Ok(event(EventKind::Modify(ModifyKind::Any), p)));
        write("/data/kb.sqlite-wal");
        assert!(rx.try_recv().is_err(), "not watched yet");
        inbox.stores.lock().unwrap().insert("kb.sqlite".into(), 1);
        write("/data/kb.sqlite-wal");
        write("/data/kb.sqlite");
        write("/data/kb.sqlite.bak");
        assert_eq!(rx.try_iter().count(), 2, "the store and its sidecar");
    }

    /// Past the bound an event is dropped and remembered as lost; the events
    /// before it are still there. A lost event is never silent.
    #[test]
    fn events_past_the_bound_are_dropped_and_counted_as_lost() {
        use notify::event::ModifyKind;
        let (inbox, rx) = inbox(3);
        for i in 0..3 {
            let p = format!("/kb/{i}.org");
            inbox.offer(Ok(event(EventKind::Modify(ModifyKind::Any), &p)));
        }
        assert!(!lost(&inbox), "exactly at the bound nothing is lost");
        inbox.offer(Ok(event(EventKind::Modify(ModifyKind::Any), "/kb/3.org")));
        assert!(lost(&inbox));
        assert_eq!(rx.try_iter().count(), 3);
    }

    /// The OS overflowing its own queue says so in an event with no path. It
    /// used to be routed to nobody.
    #[test]
    fn the_os_losing_events_counts_as_lost() {
        let (inbox, rx) = inbox(8);
        inbox.offer(Ok(
            Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)
        ));
        assert!(lost(&inbox));
        assert!(rx.try_recv().is_err());
    }

    /// One handle that is never drained while another is (every drain pumps
    /// for all): its queue stays bounded, and a full one asks for a rescan.
    #[test]
    fn an_undrained_registration_stays_bounded_and_asks_for_a_rescan() {
        use notify::event::ModifyKind;
        let mut routes = routes_over(&[("/kb", 1)]);
        let reg = routes.regs.get_mut(&1).unwrap();
        let ev = event(EventKind::Modify(ModifyKind::Any), "/kb/a.org");
        for _ in 0..MAX_PENDING_EVENTS {
            reg.hold(ev.clone());
        }
        assert!(!reg.rescan, "exactly at the bound nothing is lost");
        for _ in 0..(MAX_PENDING_EVENTS * 2) {
            reg.hold(ev.clone());
            assert!(reg.queue.len() <= MAX_PENDING_EVENTS);
        }
        assert!(reg.rescan);
    }

    /// Back-date the registrations of `ids`, so that a loss now is not put
    /// down to them.
    fn settle(core: &SharedDirWatcher, ids: &[RegId]) {
        let mut routes = core.routes.lock().unwrap();
        for id in ids {
            routes.regs.get_mut(id).unwrap().registered = settled();
        }
    }

    /// A handle hears of lost events once, and can put the mark back. A store
    /// handle reads a loss as "changed": it may have been this store's.
    #[test]
    fn a_loss_reaches_every_handle_once() {
        let tmp = TempDir::new().unwrap();
        let org = OrgDirWatcher::new(tmp.path()).unwrap();
        let store = StoreWatcher::new(tmp.path().join("kb.sqlite")).unwrap();
        settle(&org.core, &[org.id, store.id]);
        *org.core.lost.lock().unwrap() = Some(Instant::now());
        assert!(org.take_rescan_needed());
        assert!(store.drain_changed());
        org.mark_rescan_needed();
        assert!(org.take_rescan_needed());
    }

    /// A reload reads the whole store, so a run of losses causes one, not one
    /// each. The loss that has to wait is kept until it is due.
    #[test]
    fn repeated_losses_do_not_reload_a_store_each_time() {
        let tmp = TempDir::new().unwrap();
        let store = StoreWatcher::new(tmp.path().join("kb.sqlite")).unwrap();
        store.core.mark_rescan(store.id);
        assert!(store.loss_due());
        store.core.mark_rescan(store.id);
        assert!(!store.loss_due(), "a second reload at once");
        *store.loss_reported.lock().unwrap() =
            Some(Instant::now().checked_sub(RESCAN_MIN_INTERVAL).unwrap());
        assert!(store.loss_due(), "the waiting loss was forgotten");
    }

    /// Adding a large tree's watches overflows the OS's queue by itself. That
    /// loss is not a change to the new registration, but it is one for the
    /// registrations beside it, whose events shared the queue. What counts is
    /// when it happened: both registrations are old by the time of the pump.
    #[test]
    fn a_loss_from_registering_is_not_the_new_registrations() {
        let at = settled();
        let mut routes = routes_over(&[("/old", 1), ("/new", 2)]);
        routes.regs.get_mut(&1).unwrap().registered = at.checked_sub(SETTLE).unwrap();
        routes.regs.get_mut(&2).unwrap().registered = at;
        let mut lose = |at: Instant| {
            for reg in routes.regs.values_mut() {
                reg.on_loss(at);
            }
            (routes.regs[&1].rescan, routes.regs[&2].rescan)
        };
        assert_eq!(lose(at + SETTLE / 100), (true, false));
        // The same registration, a loss once it has settled.
        assert_eq!(lose(at + SETTLE), (true, true));
    }

    /// Several losses before one pump: the latest counts, so one caused by a
    /// registration does not hide a real one after it.
    #[test]
    fn the_latest_loss_is_the_one_remembered() {
        let (inbox, _rx) = inbox(1);
        let early = settled();
        *inbox.lost.lock().unwrap() = Some(early);
        inbox.lose();
        assert!(inbox.lost.lock().unwrap().unwrap() > early);
    }

    /// End to end on the real OS watcher: reading files under a watched
    /// directory leaves nothing held. Writing one org file afterwards is the
    /// control, and shows the reads' events had arrived by then.
    #[test]
    fn reading_a_watched_tree_holds_nothing() {
        let tmp = TempDir::new().unwrap();
        let (a, other) = (tmp.path().join("a.org"), tmp.path().join("b.org"));
        std::fs::write(&a, SAMPLE).unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        for _ in 0..200 {
            std::fs::read(&a).unwrap();
        }
        std::fs::write(&other, SAMPLE).unwrap();
        let mut seen = Vec::new();
        let arrived = wait_for(|| {
            seen.extend(w.core.take_events(w.id));
            seen.iter()
                .any(|e| e.paths.iter().any(|p| p.ends_with("b.org")))
        });
        assert!(arrived, "the control write was never seen");
        assert!(
            seen.iter().all(|e| is_change(&e.kind)),
            "an access event was held: {seen:?}"
        );
    }

    /// Does reading a large watched tree (what a rescan does) overflow the
    /// OS's queue, and so ask for another rescan? Prints; asserts nothing.
    /// `cargo test -p mae-kb --release --lib walking_a_large -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement: watches 50,000 directories"]
    fn walking_a_large_watched_tree() {
        let tmp = TempDir::new().unwrap();
        for i in 0..50_000 {
            let d = tmp.path().join(format!("{}/{i}", i % 250));
            std::fs::create_dir_all(&d).unwrap();
            if i % 20 == 0 {
                std::fs::write(d.join("a.org"), SAMPLE).unwrap();
            }
        }
        let started = Instant::now();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        let took = started.elapsed();
        std::thread::sleep(Duration::from_secs(2));
        let registered = w.core.routes.lock().unwrap().regs[&w.id].registered;
        let lost = *w.core.lost.lock().unwrap();
        println!(
            "walk none: registering took {took:?}; its loss came {:?} after it returned",
            lost.map(|at| at.saturating_duration_since(registered))
        );
        println!("walk none: rescan asked {}", w.take_rescan_needed());
        settle(&w.core, &[w.id]);
        for round in 0..5 {
            let started = std::time::Instant::now();
            let mut read = 0usize;
            for e in walkdir::WalkDir::new(tmp.path()).into_iter().flatten() {
                if is_org(e.path()) {
                    read += std::fs::read(e.path()).unwrap().len();
                }
            }
            let walked = started.elapsed();
            std::thread::sleep(std::time::Duration::from_secs(2));
            println!(
                "walk {round}: {walked:?}, {read} bytes, changes {}, rescan asked {}",
                w.drain().len(),
                w.take_rescan_needed()
            );
        }
    }

    /// Deleting a directory reaches the KB through its files' own events: the
    /// directory has no org extension and is not followed by name.
    #[test]
    fn deleting_a_directory_reports_its_files_ids() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("sub");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("a.org");
        std::fs::write(&file, SAMPLE).unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        w.seed([(file.clone(), vec!["abc-123".to_string()])]);
        std::fs::remove_dir_all(&dir).unwrap();
        let mut seen = Vec::new();
        assert!(
            wait_for(|| {
                seen.extend(w.drain());
                seen.contains(&OrgChange::Removed(vec!["abc-123".into()]))
            }),
            "{seen:?}; missed: {:?}",
            w.missed_removals()
        );
    }

    /// Longest-prefix routing, adversarially: a nested registration must WIN
    /// over its ancestor (not merely also-receive), a sibling whose name
    /// shares a prefix must not match at all, and two registrations on the
    /// same root must both receive — the three ways first-match or naive
    /// string-prefix routing would misdeliver.
    #[test]
    fn routing_resolves_longest_prefix_not_first_match() {
        // /kb, /kb/inner, /kb/inn (a sibling whose name is a string prefix of
        // "inner"), and a second registration on /kb/inner (a tie).
        let routes = routes_over(&[
            ("/kb", 1),
            ("/kb/inner", 2),
            ("/kb/inn", 3),
            ("/kb/inner", 4),
        ]);
        // Sanity: ids 2 and 4 both registered /kb/inner (a tie, not an
        // overwrite) — otherwise the tie assertion below would be vacuous.
        assert_eq!(routes.regs.len(), 4);

        let mut deep = SharedDirWatcher::targets(&routes, &[PathBuf::from("/kb/inner/a.org")]);
        deep.sort_unstable();
        assert_eq!(
            deep,
            vec![2, 4],
            "a file under the inner root belongs to BOTH inner registrations \
             and to neither the ancestor (/kb) nor the string-prefix sibling (/kb/inn)"
        );

        let shallow = SharedDirWatcher::targets(&routes, &[PathBuf::from("/kb/top.org")]);
        assert_eq!(shallow, vec![1], "a file only under /kb stays with /kb");

        let sibling = SharedDirWatcher::targets(&routes, &[PathBuf::from("/kb/inn/x.org")]);
        assert_eq!(sibling, vec![3], "/kb/inn owns its own file");

        let outside = SharedDirWatcher::targets(&routes, &[PathBuf::from("/elsewhere/x.org")]);
        assert!(outside.is_empty(), "unwatched paths route nowhere");
    }

    /// A rename event carries two paths that can belong to two different
    /// registrations; both must be notified, each resolved independently.
    #[test]
    fn routing_unions_targets_across_an_events_paths() {
        let routes = routes_over(&[("/a", 1), ("/b", 2), ("/b/deep", 3)]);
        let mut t = SharedDirWatcher::targets(
            &routes,
            &[
                PathBuf::from("/a/from.org"),
                PathBuf::from("/b/deep/to.org"),
            ],
        );
        t.sort_unstable();
        assert_eq!(t, vec![1, 3]);
    }

    /// A watched file (`StoreWatcher`) inside a watched directory must keep
    /// its own events: the exact path is a strictly longer prefix match. This
    /// is what makes folding the store/registry watchers onto the same
    /// instance safe.
    #[test]
    fn an_exact_file_registration_beats_a_containing_directory() {
        let routes = routes_over(&[("/data", 1), ("/data/kb-registry.toml", 2)]);
        assert_eq!(
            SharedDirWatcher::targets(&routes, &[PathBuf::from("/data/kb-registry.toml")]),
            vec![2]
        );
        assert_eq!(
            SharedDirWatcher::targets(&routes, &[PathBuf::from("/data/other.org")]),
            vec![1]
        );
    }

    #[test]
    fn component_wise_prefix_never_matches_a_partial_name() {
        assert!(is_prefix_of(Path::new("/a/bc"), Path::new("/a/bc/d.org")));
        assert!(is_prefix_of(Path::new("/a/bc"), Path::new("/a/bc")));
        assert!(!is_prefix_of(Path::new("/a/bc"), Path::new("/a/bcd/e.org")));
        assert!(!is_prefix_of(Path::new("/a/bc/d"), Path::new("/a/bc")));
    }

    #[test]
    fn store_watcher_detects_external_modification() {
        // The basis of cross-instance freshness: another process modifying the shared
        // store file must be observable via drain_changed().
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("primary.cozo");
        std::fs::write(&path, b"v1").unwrap();
        let w = StoreWatcher::new(&path).unwrap();

        // Simulate another process committing to the store.
        std::fs::write(&path, b"v2-committed-by-another-process").unwrap();
        assert!(
            wait_for(|| w.drain_changed()),
            "store watcher must detect an external modification of the store file"
        );
    }

    #[test]
    fn watcher_reports_upsert_on_file_create() {
        let tmp = TempDir::new().unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();

        let path = tmp.path().join("a.org");
        std::fs::write(&path, SAMPLE).unwrap();
        // The watcher emits normalized (canonical) paths so they match across
        // the /var → /private/var symlink on macOS; compare against canonical.
        let expected = path.canonicalize().unwrap();

        let got = wait_for(|| {
            w.drain()
                .iter()
                .any(|c| matches!(c, OrgChange::Upserted(p) if p == &expected))
        });
        assert!(got, "did not observe upsert for newly-created file");
    }

    /// The diagnostic event buffer keeps org events only: a burst of other
    /// files (a checkout, build output) must neither be formatted nor push
    /// the org events a missed removal is diagnosed from out of the buffer.
    /// The other files are written first, so their events are queued before
    /// the org file's and have arrived once its upsert has.
    #[test]
    fn the_event_buffer_keeps_org_events_only() {
        let tmp = TempDir::new().unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        // Named like a watched store's sidecars, the only other files whose
        // events are kept at all (`Inbox::usable`).
        let _store = StoreWatcher::new(tmp.path().join("build")).unwrap();
        for i in 0..(RECENT_EVENTS_KEPT * 2) {
            std::fs::write(tmp.path().join(format!("build-{i}.txt")), "x").unwrap();
        }
        let path = tmp.path().join("a.org");
        std::fs::write(&path, SAMPLE).unwrap();
        let expected = path.canonicalize().unwrap();
        let got = wait_for(|| {
            w.drain()
                .iter()
                .any(|c| matches!(c, OrgChange::Upserted(p) if p == &expected))
        });
        assert!(got, "did not observe upsert for the org file");
        let recent = w.recent_events();
        assert!(
            recent.iter().all(|e| !e.contains("build-")),
            "a non-org event entered the buffer: {recent:?}"
        );
        assert!(
            recent.iter().any(|e| e.contains("a.org")),
            "the org event is missing from the buffer: {recent:?}"
        );
    }

    #[test]
    fn watcher_ignores_non_org_files() {
        let tmp = TempDir::new().unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        std::fs::write(tmp.path().join("notes.txt"), "ignore me").unwrap();
        // Kept: a negative window. The test asserts an event does NOT arrive,
        // so it gives the watcher time to (wrongly) deliver one.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let changes = w.drain();
        assert!(
            changes
                .iter()
                .all(|c| !matches!(c, OrgChange::Upserted(p) if p.extension().and_then(|e| e.to_str()) != Some("org"))),
            "non-org change leaked through: {changes:?}"
        );
    }

    /// The defect in `docs/INOTIFY_INSTANCE_EXHAUSTION.md`, pinned empirically:
    /// N watched directories must cost O(1) inotify *instances*, not N. Measured
    /// as a delta so a watcher some other test in this process already holds
    /// can't mask (or manufacture) a failure. Skipped where instances aren't a
    /// concept (macOS/FSEvents) rather than asserted blindly — cross-platform
    /// parity means "no false claim on the other OS", not "assert the Linux
    /// number everywhere".
    #[test]
    fn many_watched_dirs_cost_one_inotify_instance() {
        let Some(before) = inotify_instance_count() else {
            return; // not Linux: no per-user instance cap to exhaust
        };
        let dirs: Vec<TempDir> = (0..8).map(|_| TempDir::new().unwrap()).collect();
        let watchers: Vec<OrgDirWatcher> = dirs
            .iter()
            .map(|d| OrgDirWatcher::new(d.path()).unwrap())
            .collect();
        let after = inotify_instance_count().unwrap();
        let spent = after.saturating_sub(before);
        // The design bound is 1. The assertion allows 2 only to absorb a
        // concurrent test in this same binary dropping the last handle and
        // re-creating the shared watcher while this one measures — never to
        // tolerate per-directory growth, which starts at 8 here.
        assert!(
            spent <= 2,
            "8 watched directories must cost ~1 inotify instance, not one each \
             (before={before}, after={after}, spent={spent})"
        );
        drop(watchers);
    }

    /// The failure mode that collapsing onto one instance could silently
    /// introduce: events delivered for the first registered directory only.
    /// Adversarial oracle — every one of the N watchers must see ITS OWN file
    /// and no other's, so neither "only the first works" nor "everyone gets
    /// everything" passes.
    #[test]
    fn every_watched_dir_still_receives_only_its_own_events() {
        let dirs: Vec<TempDir> = (0..4).map(|_| TempDir::new().unwrap()).collect();
        let watchers: Vec<OrgDirWatcher> = dirs
            .iter()
            .map(|d| OrgDirWatcher::new(d.path()).unwrap())
            .collect();
        let expected: Vec<PathBuf> = dirs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let p = d.path().join(format!("note-{i}.org"));
                std::fs::write(&p, SAMPLE).unwrap();
                p.canonicalize().unwrap()
            })
            .collect();

        let mut seen: Vec<std::collections::HashSet<PathBuf>> =
            vec![Default::default(); watchers.len()];
        let all = wait_for(|| {
            for (i, w) in watchers.iter().enumerate() {
                for c in w.drain() {
                    if let OrgChange::Upserted(p) = c {
                        seen[i].insert(p);
                    }
                }
            }
            seen.iter()
                .enumerate()
                .all(|(i, s)| s.contains(&expected[i]))
        });
        assert!(
            all,
            "each watcher must observe its own directory's file: {seen:?}"
        );
        for (i, s) in seen.iter().enumerate() {
            for (j, other) in expected.iter().enumerate() {
                if i != j {
                    assert!(
                        !s.contains(other),
                        "watcher {i} must not receive watcher {j}'s event ({other:?})"
                    );
                }
            }
        }
    }

    /// Nested registrations: a file under the INNER directory belongs to the
    /// inner watcher, not the outer one — longest-prefix routing, not
    /// first-match. The outer watcher still owns files that are only under it.
    #[test]
    fn nested_dirs_route_by_longest_prefix() {
        let outer = TempDir::new().unwrap();
        let inner_path = outer.path().join("inner");
        std::fs::create_dir(&inner_path).unwrap();
        let w_outer = OrgDirWatcher::new(outer.path()).unwrap();
        let w_inner = OrgDirWatcher::new(&inner_path).unwrap();

        let inner_file = inner_path.join("deep.org");
        let outer_file = outer.path().join("shallow.org");
        std::fs::write(&inner_file, SAMPLE).unwrap();
        std::fs::write(&outer_file, SAMPLE).unwrap();
        let inner_file = inner_file.canonicalize().unwrap();
        let outer_file = outer_file.canonicalize().unwrap();

        let mut outer_seen: std::collections::HashSet<PathBuf> = Default::default();
        let mut inner_seen: std::collections::HashSet<PathBuf> = Default::default();
        let ok = wait_for(|| {
            for c in w_outer.drain() {
                if let OrgChange::Upserted(p) = c {
                    outer_seen.insert(p);
                }
            }
            for c in w_inner.drain() {
                if let OrgChange::Upserted(p) = c {
                    inner_seen.insert(p);
                }
            }
            outer_seen.contains(&outer_file) && inner_seen.contains(&inner_file)
        });
        assert!(ok, "outer={outer_seen:?} inner={inner_seen:?}");
        assert!(
            !outer_seen.contains(&inner_file),
            "the inner directory's file must route to the inner watcher only"
        );
        assert!(
            !inner_seen.contains(&outer_file),
            "the outer directory's file must not reach the inner watcher"
        );
    }

    /// A dropped handle must stop receiving — otherwise the shared instance
    /// would leak routing state (and keep an unwatch pending forever).
    #[test]
    fn dropping_one_watcher_leaves_the_others_working() {
        let a = TempDir::new().unwrap();
        let b = TempDir::new().unwrap();
        let wa = OrgDirWatcher::new(a.path()).unwrap();
        let wb = OrgDirWatcher::new(b.path()).unwrap();
        drop(wa);
        let f = b.path().join("still-live.org");
        std::fs::write(&f, SAMPLE).unwrap();
        let expected = f.canonicalize().unwrap();
        assert!(
            wait_for(|| wb
                .drain()
                .iter()
                .any(|c| matches!(c, OrgChange::Upserted(p) if p == &expected))),
            "dropping one watcher must not stop delivery to the rest"
        );
    }

    /// A removed file keeps the key it was recorded under. Before, its
    /// directory went unresolved once the file was gone, so through a
    /// symlinked directory (and on Windows, through `\\?\`) the `Remove`
    /// event missed the seeded ids: the deletion was never reported.
    #[cfg(unix)]
    #[test]
    fn a_removed_file_keeps_the_key_it_was_recorded_under() {
        let tmp = TempDir::new().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let path = link.join("a.org");
        std::fs::write(&path, SAMPLE).unwrap();
        let recorded = super::super::normalize_path(&path);
        assert_eq!(recorded, real.canonicalize().unwrap().join("a.org"));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(super::super::normalize_path(&path), recorded);
    }

    #[test]
    fn watcher_reports_removed_with_ids_from_seed() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("a.org");
        std::fs::write(&path, SAMPLE).unwrap();
        let w = OrgDirWatcher::new(tmp.path()).unwrap();
        w.seed([(path.clone(), vec!["abc-123".to_string()])]);
        std::fs::remove_file(&path).unwrap();
        let got = wait_for(|| {
            w.drain().iter().any(
                |c| matches!(c, OrgChange::Removed(ids) if ids.contains(&"abc-123".to_string())),
            )
        });
        assert!(got, "did not observe Removed event with seeded id");
    }
}
