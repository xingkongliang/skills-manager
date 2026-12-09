//! Global mode: every agent's home directory, grouped by the physical
//! directory it writes into.

use std::path::PathBuf;
use std::sync::Arc;

use app_lib::core::skill_store::SkillStore;
use app_lib::core::sync_engine;
use app_lib::core::tool_service::{self, ToolInfo};
use app_lib::core::workspace_ops;

use super::{
    conflicts_of, global_write_mode, home_label, library_rows, load_last_targets, presets,
    save_last_targets, settings_key, sync_mode, unavailable, Backend, Batch, BatchPreview,
    ExecutePlan, ModeInfo, Outcome, PlannedRemoval, Preview,
};
use crate::model::{Cell, DeployedCell, LinkKind, Snapshot, TargetRow};

pub struct GlobalBackend {
    store: Arc<SkillStore>,
    home: PathBuf,
    mode: ModeInfo,
}

impl GlobalBackend {
    pub fn new(store: Arc<SkillStore>, home: PathBuf) -> Self {
        let mode = ModeInfo::Global { home: home.clone() };
        Self { store, home, mode }
    }
}

impl Backend for GlobalBackend {
    fn mode(&self) -> &ModeInfo {
        &self.mode
    }

    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        let store = self.store.as_ref();
        let infos = tool_service::list_tool_info(store);

        // Cline and Warp share `~/.agents/skills`, Amp and Replit share
        // `~/.config/agents/skills`. One row per physical directory: two rows
        // for one directory would read as if each could be controlled on its
        // own, which is not what a deployment does.
        let mut groups: Vec<(PathBuf, Vec<&ToolInfo>)> = Vec::new();
        for info in &infos {
            let dir = PathBuf::from(&info.skills_dir);
            let key = dunce::canonicalize(&dir).unwrap_or(dir);
            match groups.iter_mut().find(|(existing, _)| *existing == key) {
                Some((_, members)) => members.push(info),
                None => groups.push((key, vec![info])),
            }
        }

        let mut targets = Vec::new();
        for (dir, members) in groups {
            let Some(first) = members.first() else {
                continue;
            };
            let deploy_keys: Vec<String> = members
                .iter()
                .filter(|member| member.installed && member.enabled)
                .map(|member| member.key.clone())
                .collect();
            let installed = members.iter().any(|member| member.installed);
            let enabled = members
                .iter()
                .any(|member| member.installed && member.enabled);
            targets.push(TargetRow {
                id: first.key.clone(),
                dir_label: home_label(&dir, &self.home),
                dir,
                member_keys: members.iter().map(|member| member.key.clone()).collect(),
                member_names: members
                    .iter()
                    .map(|member| member.display_name.clone())
                    .collect(),
                selectable: !deploy_keys.is_empty(),
                deploy_keys,
                installed,
                enabled,
                unavailable: unavailable(installed, enabled),
                is_universal: false,
                extra_readers: Vec::new(),
                category: first.category,
            });
        }

        let library = store.get_all_skills()?;
        let tags = store.get_tags_map()?;
        let records = store.get_all_targets()?;
        let skills = library_rows(&library, &tags, &targets, |skill, target| {
            records
                .iter()
                .find(|record| {
                    record.skill_id == skill.id
                        && record.status == "ok"
                        && target.member_keys.contains(&record.tool)
                })
                .map(|record| DeployedCell {
                    path: PathBuf::from(&record.target_path),
                    // Nothing to compare a home copy against.
                    sync_status: None,
                    enabled: true,
                    link: LinkKind::from_recorded_mode(&record.mode),
                })
        });

        Ok(Snapshot {
            sync_mode: sync_mode(store)?,
            targets,
            skills,
            project_only: Vec::new(),
            presets: presets(store)?,
        })
    }

    fn preview(&self, batches: &[Batch]) -> Preview {
        let store = self.store.as_ref();
        // A failed snapshot is reported per batch, like any other error: the
        // batches that can still be planned are.
        let snapshot = self.snapshot().ok();
        let configured = store.get_setting("sync_mode").ok().flatten();
        Preview {
            batches: batches
                .iter()
                .map(|batch| preview_batch(store, batch, snapshot.as_ref(), configured.as_deref()))
                .collect(),
        }
    }

    fn execute(&self, plan: &ExecutePlan) -> Outcome {
        let store = self.store.as_ref();
        let mut done: Vec<(String, String)> = Vec::new();
        let mut preserved: Vec<String> = Vec::new();
        for batch in &plan.batches {
            if !batch.remove.is_empty() {
                // Every member key, so records of members that are no longer
                // installed are cleaned up as well.
                match workspace_ops::run_skill_deployment(
                    store,
                    &batch.remove,
                    &batch.member_keys,
                    false,
                    false,
                ) {
                    Ok(report) => {
                        preserved.extend(report.preserved);
                        done.extend(
                            batch
                                .remove
                                .iter()
                                .map(|id| (batch.target_id.clone(), id.clone())),
                        );
                    }
                    Err(err) => return failed(done, preserved, batch, err),
                }
            }
            if !batch.add.is_empty() {
                match workspace_ops::run_skill_deployment(
                    store,
                    &batch.add,
                    &batch.deploy_keys,
                    true,
                    false,
                ) {
                    Ok(_) => done.extend(
                        batch
                            .add
                            .iter()
                            .map(|id| (batch.target_id.clone(), id.clone())),
                    ),
                    Err(err) => return failed(done, preserved, batch, err),
                }
            }
        }
        Outcome {
            done,
            failed: None,
            preserved,
        }
    }

    fn load_last_targets(&self) -> Vec<String> {
        load_last_targets(self.store.as_ref(), &settings_key(&self.mode))
    }

    fn save_last_targets(&self, target_ids: &[String]) {
        save_last_targets(self.store.as_ref(), &settings_key(&self.mode), target_ids);
    }
}

fn preview_batch(
    store: &SkillStore,
    batch: &Batch,
    snapshot: Option<&Snapshot>,
    configured_mode: Option<&str>,
) -> BatchPreview {
    let target = snapshot.and_then(|snapshot| snapshot.target(&batch.target_id));
    let mut preview = BatchPreview {
        target_id: batch.target_id.clone(),
        target_label: target
            .map(|target| {
                format!(
                    "{}  ({})",
                    target.dir_label,
                    target.member_names.join(" / ")
                )
            })
            .unwrap_or_else(|| batch.target_id.clone()),
        write_mode: global_write_mode(&batch.member_keys, configured_mode),
        ..BatchPreview::default()
    };

    let Some(snapshot) = snapshot else {
        preview.error = Some("could not read the current state".to_string());
        return preview;
    };

    // What is already there, and what a removal would take away, both come
    // from the snapshot: the global API has no dry run that reports paths.
    for id in &batch.add {
        let Some(row) = snapshot.skills.iter().find(|skill| &skill.id == id) else {
            continue;
        };
        match row.cells.get(&batch.target_id).and_then(Cell::deployed) {
            Some(_) => preview.already.push(row.name.clone()),
            None => {
                let Some(target) = target else { continue };
                preview.creates.push((
                    row.name.clone(),
                    target
                        .dir
                        .join(sync_engine::target_dir_name(&row.central_path, &row.name)),
                ));
            }
        }
    }

    if !batch.add.is_empty() {
        // The dry run is what checks ownership of the target paths; a refusal
        // here is the same one the real deployment would hit.
        if let Err(err) =
            workspace_ops::run_skill_deployment(store, &batch.add, &batch.deploy_keys, true, true)
        {
            match conflicts_of(&err) {
                Some(conflicts) => preview.conflicts.extend(conflicts),
                None => preview.error = Some(format!("{err:#}")),
            }
        }
    }

    for id in &batch.remove {
        let Some(row) = snapshot.skills.iter().find(|skill| &skill.id == id) else {
            continue;
        };
        match row.cells.get(&batch.target_id).and_then(Cell::deployed) {
            Some(cell) => preview.removes.push(PlannedRemoval {
                skill_id: row.id.clone(),
                skill: row.name.clone(),
                path: cell.path.clone(),
                sync_status: cell.sync_status.clone(),
                safe: true,
            }),
            None => preview.not_deployed.push(row.name.clone()),
        }
    }
    if !preview.removes.is_empty() {
        preview.notes.push(
            "Content that no longer matches the recorded deployment is not deleted; it is preserved."
                .to_string(),
        );
    }

    preview
}

fn failed(
    done: Vec<(String, String)>,
    preserved: Vec<String>,
    batch: &Batch,
    err: anyhow::Error,
) -> Outcome {
    Outcome {
        done,
        failed: Some((batch.target_id.clone(), format!("{err:#}"))),
        preserved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{CustomToolDef, ToolCategory};
    use app_lib::core::workspace_ops;
    use tempfile::{tempdir, TempDir};

    use crate::model::Cell;

    struct Fx {
        _tmp: TempDir,
        store: Arc<SkillStore>,
        home: PathBuf,
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\n---\n# {name}\n"),
        )
        .unwrap();
    }

    /// Two custom agents that write into one directory, and one library
    /// skill `demo`.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        let shared = home.join(".agents/skills");
        fs::create_dir_all(&shared).unwrap();

        let agent = |key: &str, display_name: &str| CustomToolDef {
            key: key.to_string(),
            display_name: display_name.to_string(),
            skills_dir: shared.to_string_lossy().to_string(),
            project_relative_skills_dir: None,
            category: ToolCategory::Coding,
            icon: None,
        };
        tool_service::set_custom_tools(
            &store,
            &[agent("agent_a", "Agent A"), agent("agent_b", "Agent B")],
        )
        .unwrap();
        // Copy mode keeps the test off symlink privileges on Windows.
        store.set_setting("sync_mode", "copy").unwrap();

        let central = tmp.path().join("central/demo");
        write_skill(&central, "demo");
        store
            .insert_skill(&SkillRecord {
                id: "skill-demo".to_string(),
                name: "demo".to_string(),
                description: None,
                source_type: "local".to_string(),
                source_ref: None,
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: central.to_string_lossy().to_string(),
                content_hash: None,
                enabled: true,
                created_at: 1,
                updated_at: 1,
                status: "ok".to_string(),
                update_status: "local_only".to_string(),
                last_checked_at: None,
                last_check_error: None,
            })
            .unwrap();

        Fx {
            _tmp: tmp,
            store,
            home,
        }
    }

    #[test]
    fn agents_sharing_a_directory_become_one_selectable_row() {
        let fx = fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["agent_a".to_string(), "agent_b".to_string()],
            true,
            false,
        )
        .unwrap();

        let snapshot = GlobalBackend::new(fx.store.clone(), fx.home.clone())
            .snapshot()
            .unwrap();

        let shared = snapshot
            .targets
            .iter()
            .find(|target| target.dir_label == "~/.agents/skills")
            .expect("the shared directory row");
        assert!(shared.selectable);
        assert_eq!(shared.unavailable, None);
        assert_eq!(shared.member_keys.len(), 2);
        assert!(shared.deploy_keys.contains(&"agent_a".to_string()));
        assert!(shared.deploy_keys.contains(&"agent_b".to_string()));

        let demo = snapshot
            .skills
            .iter()
            .find(|skill| skill.name == "demo")
            .expect("the library skill");
        let cell = demo
            .cells
            .get(&shared.id)
            .and_then(Cell::deployed)
            .expect("demo is deployed");
        assert_eq!(cell.sync_status, None);
        assert!(cell.enabled);
        assert_eq!(cell.link, LinkKind::Copy);
    }

    // ── M4: preview and execute ────────────────────────────────────────────

    fn backend(fx: &Fx) -> GlobalBackend {
        GlobalBackend::new(fx.store.clone(), fx.home.clone())
    }

    /// The one target this fixture has: the directory both agents share.
    fn shared_batch(add: &[&str], remove: &[&str]) -> Batch {
        Batch {
            target_id: "agent_a".to_string(),
            deploy_keys: vec!["agent_a".to_string(), "agent_b".to_string()],
            member_keys: vec!["agent_a".to_string(), "agent_b".to_string()],
            add: add.iter().map(|id| id.to_string()).collect(),
            remove: remove.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// G1: one directory, one entry on disk, a record for every member.
    #[test]
    fn deploying_records_every_member_and_writes_the_directory_once() {
        let fx = fixture();
        let backend = backend(&fx);
        let batch = shared_batch(&["skill-demo"], &[]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        assert!(!preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert_eq!(preview.batches[0].creates.len(), 1);

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        let records = fx.store.get_all_targets().unwrap();
        for key in ["agent_a", "agent_b"] {
            assert!(
                records
                    .iter()
                    .any(|record| record.tool == key && record.status == "ok"),
                "no ok record for {key}: {records:?}"
            );
        }
        let entries: Vec<_> = fs::read_dir(fx.home.join(".agents/skills"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(entries, vec![fx.home.join(".agents/skills/demo")]);
    }

    /// G2: removing takes the records and the directory entry with it.
    #[test]
    fn removing_deletes_every_record_and_the_directory_entry() {
        let fx = fixture();
        workspace_ops::run_skill_deployment(
            &fx.store,
            &["demo".to_string()],
            &["agent_a".to_string(), "agent_b".to_string()],
            true,
            false,
        )
        .unwrap();
        let backend = backend(&fx);
        let batch = shared_batch(&[], &["skill-demo"]);

        let preview = backend.preview(std::slice::from_ref(&batch));
        assert_eq!(preview.batches[0].removes.len(), 1);
        assert!(preview.batches[0].removes[0].safe);
        assert!(!preview.batches[0].notes.is_empty(), "the preserved note");

        let outcome = backend.execute(&ExecutePlan {
            batches: vec![batch],
            force_remove_targets: Default::default(),
        });

        assert_eq!(outcome.failed, None);
        assert!(fx.store.get_all_targets().unwrap().is_empty());
        assert!(!fx.home.join(".agents/skills/demo").exists());
    }

    /// G3: something else in the way blocks the plan.
    #[test]
    fn a_foreign_directory_blocks_the_preview() {
        let fx = fixture();
        let occupied = fx.home.join(".agents/skills/demo");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join("notes.txt"), "someone else's files").unwrap();
        let backend = backend(&fx);

        let preview = backend.preview(&[shared_batch(&["skill-demo"], &[])]);

        assert!(preview.batches[0].is_blocked(), "{:?}", preview.batches[0]);
        assert!(!preview.batches[0].conflicts.is_empty());
    }
}
