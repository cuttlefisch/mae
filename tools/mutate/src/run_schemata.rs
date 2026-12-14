//! The schemata half of a run (#1247): per cargo runner, every mutant that
//! wraps is applied at once, built once per target set, checked inert with
//! every switch off, then judged by its tests alone. What does not wrap, or
//! whose wrapper does not compile, is returned to be built alone.

use super::{Restore, Run};
use crate::config::Mutant;
use crate::exec::{self, Stop};
use crate::journal;
use crate::results;
use crate::schemata::{self, Plan};
use std::collections::{BTreeMap, BTreeSet};

/// How a schemata session ended.
enum Served {
    /// Every wrapped mutant judged.
    Judged,
    /// These wrappers did not compile: build again without them.
    Excluded(Vec<String>),
    /// Nothing judged; every mutant of the session runs alone.
    Abandoned(String),
}

/// Builds a session may take before it gives up and runs every mutant alone.
const ROUNDS: usize = 3;

impl Run<'_> {
    /// Judge every mutant in `todo` that schemata can serve, and return the
    /// rest, in their order, to be built alone.
    pub(super) fn schemata<'m>(&mut self, todo: &[&'m Mutant]) -> Result<Vec<&'m Mutant>, Stop> {
        let mut groups: BTreeMap<&str, Vec<&'m Mutant>> = BTreeMap::new();
        for m in todo {
            // A runner that recompiles nothing (the Scheme one) gains nothing.
            if !self.runner(m).rebuilt.is_empty() {
                groups.entry(m.runner.as_str()).or_default().push(m);
            }
        }
        let mut judged = BTreeSet::new();
        for group in groups.values() {
            judged.extend(self.session(group)?);
        }
        Ok(todo
            .iter()
            .copied()
            .filter(|m| !judged.contains(&m.id))
            .collect())
    }

    /// One runner's mutants; returns the ids it judged.
    fn session(&mut self, group: &[&Mutant]) -> Result<Vec<String>, Stop> {
        let switch = self.state.join(schemata::SWITCH_FILE);
        let mut exclude: BTreeMap<String, String> = BTreeMap::new();
        for _ in 0..ROUNDS {
            let plan = schemata::plan(self.root, group, &switch, &exclude);
            if plan.wrapped.len() < 2 {
                return Ok(Vec::new());
            }
            journal::write_file(&switch, "")?;
            journal::record(&self.state, self.root, &plan.files)?;
            let state = self.state.clone();
            let mut guard = Restore {
                state: &state,
                armed: true,
            };
            for (path, _, text) in &plan.files {
                journal::write_file(&self.root.join(path), text)?;
            }
            let served = self.serve(&plan, group, &switch);
            guard.finish()?;
            drop(guard);
            let _ = std::fs::remove_file(&switch);
            match served? {
                Served::Judged => {
                    return Ok(plan.wrapped.into_iter().map(|(id, _)| id).collect());
                }
                Served::Excluded(ids) => {
                    for id in ids {
                        println!("schemata: {id}'s wrapper did not compile; it runs alone");
                        exclude.insert(id, "its wrapper did not compile".into());
                    }
                }
                Served::Abandoned(why) => {
                    println!("schemata: {why}; these mutants run alone");
                    return Ok(Vec::new());
                }
            }
        }
        println!("schemata: still not compiling after {ROUNDS} builds; these mutants run alone");
        Ok(Vec::new())
    }

    /// Build, check inert, judge. Runs with the schemata text on disk.
    fn serve(
        &mut self,
        plan: &Plan,
        group: &[&Mutant],
        switch: &std::path::Path,
    ) -> Result<Served, Stop> {
        let ids: BTreeSet<&str> = plan.wrapped.iter().map(|(id, _)| id.as_str()).collect();
        let wrapped: Vec<&Mutant> = group
            .iter()
            .copied()
            .filter(|m| ids.contains(m.id.as_str()))
            .collect();
        let mut build_secs = 0.0;
        let mut built = BTreeSet::new();
        for m in &wrapped {
            if !built.insert(m.targets(self.runner(m)).to_vec()) {
                continue;
            }
            let (result, secs) =
                self.build_step_as(m, &plan.files, "schemata", "schemata-build")?;
            build_secs += secs;
            let Err((verdict, done)) = result else {
                continue;
            };
            let Some(d) = done else {
                return Ok(Served::Abandoned("the build gave no result".into()));
            };
            if verdict != results::UNVIABLE {
                return Ok(Served::Abandoned(format!(
                    "the build gave no result (log: {})",
                    d.log.display()
                )));
            }
            let cwd = self.root.join(&self.runner(m).workspace);
            let placed = schemata::error_locations(&d.output, &cwd)
                .and_then(|errors| schemata::culprits(plan, self.root, &errors));
            return Ok(match placed {
                Some(culprits) if !culprits.is_empty() => Served::Excluded(culprits),
                _ => Served::Abandoned(format!(
                    "the build failed outside every wrapper (log: {})",
                    d.log.display()
                )),
            });
        }
        if let Some(why) = self.inert(&wrapped)? {
            return Ok(Served::Abandoned(why));
        }
        let n = wrapped.len();
        println!("schemata: {n} mutants built once, in {:.0}s", build_secs);
        let share = build_secs / n as f64;
        for (i, m) in wrapped.iter().enumerate() {
            journal::write_file(switch, &m.id)?;
            let (verdict, test, done) = self.test_step(m)?;
            println!(
                "{verdict}\t{}\tbuild {share:.0}s (shared)\ttest {test:.0}s\t[{}/{n}]",
                m.id,
                i + 1
            );
            if verdict != results::CAUGHT && verdict != results::SURVIVED {
                if let Some(d) = done {
                    println!("{}\nlog: {}", exec::tail(&d.output, 15), d.log.display());
                }
            }
            let fp = self.fingerprint(m);
            self.record(verdict, &m.id, (share, test), fp)?;
        }
        journal::write_file(switch, "")?;
        Ok(Served::Judged)
    }

    /// With every switch off, each (targets, filter) must still pass and run
    /// a test: the wrappers changed nothing those tests see. Otherwise the
    /// reason, and nothing is judged.
    fn inert(&self, wrapped: &[&Mutant]) -> Result<Option<String>, Stop> {
        let mut seen = BTreeSet::new();
        for m in wrapped {
            let runner = self.runner(m);
            if !seen.insert((m.targets(runner).to_vec(), m.filter.clone())) {
                continue;
            }
            let d = self.exec(m, &runner.test, "schemata-off", "schemata-off")?;
            let ran = exec::count_tests(&runner.count, &d.output);
            if !d.success || ran == 0 {
                return Ok(Some(format!(
                    "with every mutant off, the tests {:?} {} ({ran} run; log: {})",
                    m.filter,
                    if d.success { "passed" } else { "failed" },
                    d.log.display()
                )));
            }
        }
        Ok(None)
    }
}
