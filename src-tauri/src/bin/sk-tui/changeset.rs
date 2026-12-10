//! What the user has toggled but not yet executed: one entry per
//! (target, skill) pair, saying whether the pair is to be added or removed.
//! Pure logic — nothing here touches the filesystem, the database or the
//! terminal, so the whole file is testable without a fixture.

use std::collections::BTreeMap;

use crate::model::{Cell, SkillRow, Snapshot, TargetRow};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Add,
    Remove,
}

/// One target's share of the changeset, in the shape the backends call the
/// deployment API with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub target_id: String,
    /// Keys to pass when deploying.
    pub deploy_keys: Vec<String>,
    /// Every agent that reads the directory; global undeploy passes all of
    /// them so stale records of uninstalled members are cleaned up too.
    pub member_keys: Vec<String>,
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

#[derive(Default)]
pub struct Changeset {
    items: BTreeMap<(String, String), Op>,
}

impl Changeset {
    pub fn pending(&self, target: &str, skill: &str) -> Option<Op> {
        self.items
            .get(&(target.to_string(), skill.to_string()))
            .copied()
    }

    /// The pending operation if there is one, otherwise what the snapshot
    /// says. A deployed copy in a disabled slot counts as deployed.
    pub fn effective(&self, row: &SkillRow, target: &str) -> bool {
        match self.pending(target, &row.id) {
            Some(Op::Add) => true,
            Some(Op::Remove) => false,
            None => row.cells.get(target).is_some_and(Cell::is_deployed),
        }
    }

    /// Toggle between "all selected targets have it" and "none of them has
    /// it", keeping the number of pending entries as small as possible: a
    /// cell that already says what we want loses its pending entry instead of
    /// gaining a cancelling one.
    pub fn toggle(&mut self, row: &SkillRow, targets: &[&TargetRow]) {
        if targets.is_empty() {
            return;
        }
        let all_on = targets.iter().all(|target| self.effective(row, &target.id));
        for target in targets {
            let key = (target.id.clone(), row.id.clone());
            let deployed = row.cells.get(&target.id).is_some_and(Cell::is_deployed);
            if all_on {
                if deployed {
                    self.items.insert(key, Op::Remove);
                } else {
                    // Only a pending Add was holding this cell on.
                    self.items.remove(&key);
                }
                continue;
            }
            if self.effective(row, &target.id) {
                // Already on, and stays on.
                continue;
            }
            if deployed {
                // A pending Remove on a deployed cell: cancelling it is what
                // puts the copy back.
                self.items.remove(&key);
            } else {
                self.items.insert(key, Op::Add);
            }
        }
    }

    /// Switch one cell off with the smallest entry, the way `toggle` does:
    /// a deployed copy gets a `Remove`, a cell that only a pending `Add` was
    /// holding on loses that entry.
    pub fn set_off(&mut self, row: &SkillRow, target: &str) {
        let key = (target.to_string(), row.id.clone());
        if row.cells.get(target).is_some_and(Cell::is_deployed) {
            self.items.insert(key, Op::Remove);
        } else {
            self.items.remove(&key);
        }
    }

    /// One batch per target that has something to do, in snapshot order.
    /// Targets the snapshot no longer has, and skills it no longer lists, are
    /// left out: there is nothing to call the API with.
    pub fn batches(&self, snapshot: &Snapshot) -> Vec<Batch> {
        let mut batches = Vec::new();
        for target in &snapshot.targets {
            let mut add = Vec::new();
            let mut remove = Vec::new();
            for ((target_id, skill_id), op) in &self.items {
                if target_id != &target.id {
                    continue;
                }
                if !snapshot.skills.iter().any(|skill| &skill.id == skill_id) {
                    continue;
                }
                match op {
                    Op::Add => add.push(skill_id.clone()),
                    Op::Remove => remove.push(skill_id.clone()),
                }
            }
            if add.is_empty() && remove.is_empty() {
                continue;
            }
            add.sort();
            remove.sort();
            batches.push(Batch {
                target_id: target.id.clone(),
                deploy_keys: target.deploy_keys.clone(),
                member_keys: target.member_keys.clone(),
                add,
                remove,
            });
        }
        batches
    }

    /// `(adds, removes)` over every pending entry.
    pub fn counts(&self) -> (usize, usize) {
        let adds = self.items.values().filter(|op| **op == Op::Add).count();
        (adds, self.items.len() - adds)
    }

    /// Drop the entries the new snapshot already reflects: an Add on a cell
    /// that is now deployed, a Remove on a cell that is now absent. What is
    /// left stays pending, so a failed execution can be retried.
    pub fn reconcile(&mut self, snapshot: &Snapshot) {
        self.items.retain(|(target_id, skill_id), op| {
            let deployed = snapshot
                .skills
                .iter()
                .find(|skill| &skill.id == skill_id)
                .and_then(|skill| skill.cells.get(target_id))
                .is_some_and(Cell::is_deployed);
            match op {
                Op::Add => !deployed,
                Op::Remove => deployed,
            }
        });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;
    use crate::model::{DeployedCell, LinkKind};
    use std::path::PathBuf;

    fn target(id: &str) -> TargetRow {
        fake::target(id, &format!(".{id}/skills"), true)
    }

    fn skill(id: &str, cells: &[(&str, bool)]) -> SkillRow {
        SkillRow {
            id: id.to_string(),
            name: id.to_string(),
            description: None,
            tags: Vec::new(),
            source_type: "local".to_string(),
            source_ref: None,
            central_path: PathBuf::from(format!("/library/{id}")),
            cells: cells
                .iter()
                .map(|(target_id, deployed)| {
                    let cell = if *deployed {
                        Cell::Deployed(DeployedCell {
                            path: PathBuf::from(format!("/repo/{target_id}/{id}")),
                            relative_path: Some(id.to_string()),
                            sync_status: Some("in_sync".to_string()),
                            enabled: true,
                            link: LinkKind::Link,
                        })
                    } else {
                        Cell::Absent
                    };
                    (target_id.to_string(), cell)
                })
                .collect(),
        }
    }

    fn snapshot(targets: &[&str], skills: &[SkillRow]) -> Snapshot {
        let mut snapshot = fake::snapshot();
        snapshot.targets = targets.iter().map(|id| target(id)).collect();
        snapshot.skills = skills.to_vec();
        snapshot
    }

    #[test]
    fn an_absent_cell_toggles_to_add_and_back_to_nothing() {
        let row = skill("demo", &[("a", false)]);
        let target = target("a");
        let mut changeset = Changeset::default();

        changeset.toggle(&row, &[&target]);
        assert_eq!(changeset.pending("a", "demo"), Some(Op::Add));
        assert!(changeset.effective(&row, "a"));

        changeset.toggle(&row, &[&target]);
        assert_eq!(changeset.pending("a", "demo"), None, "no cancelling entry");
        assert!(changeset.is_empty());
        assert!(!changeset.effective(&row, "a"));
    }

    #[test]
    fn a_half_deployed_skill_only_adds_where_it_is_missing() {
        let row = skill("demo", &[("a", true), ("b", false)]);
        let a = target("a");
        let b = target("b");
        let mut changeset = Changeset::default();

        changeset.toggle(&row, &[&a, &b]);
        assert_eq!(changeset.pending("a", "demo"), None);
        assert_eq!(changeset.pending("b", "demo"), Some(Op::Add));

        // Now both are on, so the second toggle asks for neither.
        changeset.toggle(&row, &[&a, &b]);
        assert_eq!(changeset.pending("a", "demo"), Some(Op::Remove));
        assert_eq!(changeset.pending("b", "demo"), None, "the Add was dropped");
        assert!(!changeset.effective(&row, "a"));
        assert!(!changeset.effective(&row, "b"));
    }

    #[test]
    fn a_pending_remove_is_cancelled_by_toggling_again() {
        let row = skill("demo", &[("a", true)]);
        let a = target("a");
        let mut changeset = Changeset::default();

        changeset.toggle(&row, &[&a]);
        assert_eq!(changeset.pending("a", "demo"), Some(Op::Remove));

        changeset.toggle(&row, &[&a]);
        assert_eq!(changeset.pending("a", "demo"), None);
        assert!(changeset.effective(&row, "a"), "the copy is back");
    }

    #[test]
    fn batches_group_by_target_and_leave_untouched_targets_out() {
        let row = skill("demo", &[("a", false), ("b", false)]);
        let a = target("a");
        let b = target("b");
        let mut changeset = Changeset::default();
        changeset.toggle(&row, &[&a]);
        changeset.toggle(&row, &[&b]);
        let snapshot = snapshot(&["a", "b", "c"], std::slice::from_ref(&row));

        let batches = changeset.batches(&snapshot);

        assert_eq!(batches.len(), 2, "c has nothing to do");
        assert_eq!(batches[0].target_id, "a");
        assert_eq!(batches[0].add, vec!["demo".to_string()]);
        assert!(batches[0].remove.is_empty());
        assert_eq!(batches[1].target_id, "b");
    }

    #[test]
    fn batches_sort_their_skill_ids() {
        let first = skill("zeta", &[("a", false)]);
        let second = skill("alpha", &[("a", true)]);
        let a = target("a");
        let mut changeset = Changeset::default();
        changeset.toggle(&first, &[&a]);
        changeset.toggle(&second, &[&a]);
        let snapshot = snapshot(&["a"], &[first, second]);

        let batches = changeset.batches(&snapshot);

        assert_eq!(batches[0].add, vec!["zeta".to_string()]);
        assert_eq!(batches[0].remove, vec!["alpha".to_string()]);
    }

    #[test]
    fn reconcile_drops_what_the_snapshot_already_reflects() {
        let a = target("a");
        let mut changeset = Changeset::default();
        changeset.toggle(&skill("add-me", &[("a", false)]), &[&a]);
        changeset.toggle(&skill("remove-me", &[("a", true)]), &[&a]);
        changeset.toggle(&skill("still-pending", &[("a", false)]), &[&a]);

        // The first two took effect; the third did not.
        let after = snapshot(
            &["a"],
            &[
                skill("add-me", &[("a", true)]),
                skill("remove-me", &[("a", false)]),
                skill("still-pending", &[("a", false)]),
            ],
        );
        changeset.reconcile(&after);

        assert_eq!(changeset.pending("a", "add-me"), None);
        assert_eq!(changeset.pending("a", "remove-me"), None);
        assert_eq!(changeset.pending("a", "still-pending"), Some(Op::Add));
    }

    #[test]
    fn counts_report_adds_and_removes_separately() {
        let a = target("a");
        let mut changeset = Changeset::default();
        changeset.toggle(&skill("one", &[("a", false)]), &[&a]);
        changeset.toggle(&skill("two", &[("a", false)]), &[&a]);
        changeset.toggle(&skill("three", &[("a", true)]), &[&a]);

        assert_eq!(changeset.counts(), (2, 1));
    }

    /// `D` in a global preview: a reader's own copy goes, a copy the same
    /// changeset was only about to add there is simply no longer added.
    #[test]
    fn set_off_removes_a_deployed_copy_and_drops_a_pending_add() {
        let a = target("a");
        let deployed = skill("deployed", &[("a", true)]);
        let pending = skill("pending", &[("a", false)]);
        let mut changeset = Changeset::default();
        changeset.toggle(&pending, &[&a]);
        assert_eq!(changeset.pending("a", "pending"), Some(Op::Add));

        changeset.set_off(&deployed, "a");
        changeset.set_off(&pending, "a");

        assert_eq!(changeset.pending("a", "deployed"), Some(Op::Remove));
        assert_eq!(changeset.pending("a", "pending"), None);
    }
}
