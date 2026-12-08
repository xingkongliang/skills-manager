//! Project mode: one workspace's directory groups, and the copies that live
//! in them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_lib::commands::projects::{self as project_cmd, ProjectAgentTargetDto};
use app_lib::core::skill_store::{ProjectRecord, SkillStore};
use app_lib::core::tool_service::{self, ToolInfo};

use super::{display_path, library_rows, presets, sync_mode, unavailable, Backend, ModeInfo};
use crate::model::{DeployedCell, LinkKind, ProjectOnlyRow, Snapshot, TargetRow};

pub struct ProjectBackend {
    store: Arc<SkillStore>,
    record: ProjectRecord,
    mode: ModeInfo,
}

impl ProjectBackend {
    pub fn new(store: Arc<SkillStore>, record: ProjectRecord, via_ancestor: bool) -> Self {
        let mode = ModeInfo::Project {
            record: record.clone(),
            via_ancestor,
        };
        Self {
            store,
            record,
            mode,
        }
    }
}

impl Backend for ProjectBackend {
    fn mode(&self) -> &ModeInfo {
        &self.mode
    }

    fn snapshot(&self) -> anyhow::Result<Snapshot> {
        let store = self.store.as_ref();
        let record = &self.record;

        let groups = project_cmd::project_agent_groups(store, record);
        let rows = project_cmd::get_project_agent_targets_internal(store, record.id.clone())?;
        let infos = tool_service::list_tool_info(store);
        // One entry per copy, including the ones in a `*-disabled` slot.
        let variants = project_cmd::get_project_skills_internal(store, record.id.clone())?;

        let targets: Vec<TargetRow> = groups
            .iter()
            .map(|group| {
                let row = rows.iter().find(|row| row.key == group.key);
                let installed = row.is_some_and(|row| row.installed);
                let enabled = row.is_some_and(|row| row.enabled);
                let dir = PathBuf::from(&group.skills_root);
                TargetRow {
                    id: group.key.clone(),
                    dir_label: dir_label(&dir, Path::new(&record.path)),
                    dir,
                    member_keys: group.shared_by.clone(),
                    member_names: group
                        .shared_by
                        .iter()
                        .map(|key| member_name(key, &infos, row))
                        .collect(),
                    // The project API folds every agent of a directory into
                    // the group, so one key deploys for all of them.
                    deploy_keys: vec![group.key.clone()],
                    installed,
                    enabled,
                    selectable: installed && enabled,
                    unavailable: unavailable(installed, enabled),
                    is_universal: false,
                    extra_readers: Vec::new(),
                    category: category_of(&group.key, &infos),
                }
            })
            .collect();

        let library = store.get_all_skills()?;
        let tags = store.get_tags_map()?;
        let skills = library_rows(&library, &tags, &targets, |skill, target| {
            variants
                .iter()
                .find(|variant| {
                    variant.agent == target.id
                        && variant.center_skill_id.as_deref() == Some(skill.id.as_str())
                })
                .map(|variant| DeployedCell {
                    path: PathBuf::from(&variant.path),
                    sync_status: Some(variant.sync_status.clone()),
                    enabled: variant.enabled,
                    link: LinkKind::classify(
                        Path::new(&variant.path),
                        Path::new(&skill.central_path),
                    ),
                })
        });

        let project_only = variants
            .iter()
            .filter(|variant| !variant.in_center)
            .map(|variant| ProjectOnlyRow {
                name: variant.name.clone(),
                relative_path: variant.relative_path.clone(),
                target_id: variant.agent.clone(),
                path: PathBuf::from(&variant.path),
            })
            .collect();

        Ok(Snapshot {
            sync_mode: sync_mode(store)?,
            targets,
            skills,
            project_only,
            presets: presets(store)?,
        })
    }
}

/// The directory relative to the workspace; a linked workspace's root is the
/// workspace itself, which has no relative form worth showing.
fn dir_label(dir: &Path, workspace: &Path) -> String {
    match dir.strip_prefix(workspace) {
        Ok(relative) if !relative.as_os_str().is_empty() => display_path(relative),
        _ => display_path(dir),
    }
}

fn member_name(key: &str, infos: &[ToolInfo], row: Option<&ProjectAgentTargetDto>) -> String {
    if let Some(info) = infos.iter().find(|info| info.key == key) {
        return info.display_name.clone();
    }
    // A linked workspace is filed under an agent the adapter list may not
    // carry; its row still knows the name.
    row.filter(|row| row.key == key)
        .map(|row| row.display_name.clone())
        .unwrap_or_else(|| key.to_string())
}

fn category_of(key: &str, infos: &[ToolInfo]) -> app_lib::core::tool_adapters::ToolCategory {
    infos
        .iter()
        .find(|info| info.key == key)
        .map(|info| info.category)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{CustomToolDef, ToolCategory};
    use app_lib::core::workspace_ops;
    use tempfile::{tempdir, TempDir};

    use crate::model::Cell;

    struct Fx {
        _tmp: TempDir,
        store: Arc<SkillStore>,
        record: ProjectRecord,
        repo: PathBuf,
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\n---\n# {name}\n"),
        )
        .unwrap();
    }

    /// A store with a custom agent whose project directory is `.test/skills`,
    /// one library skill `demo`, and one registered workspace.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = Arc::new(SkillStore::new(&tmp.path().join("skills.db")).unwrap());
        tool_service::set_custom_tools(
            &store,
            &[CustomToolDef {
                key: "test_agent".to_string(),
                display_name: "Test Agent".to_string(),
                skills_dir: tmp
                    .path()
                    .join("agent-skills")
                    .to_string_lossy()
                    .to_string(),
                project_relative_skills_dir: Some(".test/skills".to_string()),
                category: ToolCategory::Coding,
                icon: None,
            }],
        )
        .unwrap();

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

        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        project_cmd::add_project_internal(&store, repo.to_string_lossy().to_string()).unwrap();
        let repo = dunce::canonicalize(&repo).unwrap();
        let record = store.get_all_projects().unwrap().remove(0);
        Fx {
            _tmp: tmp,
            store,
            record,
            repo,
        }
    }

    fn deploy(fx: &Fx) {
        workspace_ops::deploy_to_project(
            &fx.store,
            &fx.record.id,
            &["demo".to_string()],
            None,
            &["test_agent".to_string()],
            false,
        )
        .unwrap();
    }

    fn snapshot(fx: &Fx) -> Snapshot {
        ProjectBackend::new(fx.store.clone(), fx.record.clone(), false)
            .snapshot()
            .unwrap()
    }

    #[test]
    fn a_deployed_skill_is_an_in_sync_cell_on_a_selectable_target() {
        let fx = fixture();
        deploy(&fx);

        let snapshot = snapshot(&fx);

        let target = snapshot
            .targets
            .iter()
            .find(|target| target.dir_label == ".test/skills")
            .expect("the .test/skills row");
        assert!(target.selectable);
        assert_eq!(target.unavailable, None);
        assert_eq!(target.deploy_keys, vec!["test_agent".to_string()]);
        assert_eq!(target.member_names, vec!["Test Agent".to_string()]);

        let demo = snapshot
            .skills
            .iter()
            .find(|skill| skill.name == "demo")
            .expect("the library skill");
        let cell = demo
            .cells
            .get(&target.id)
            .and_then(Cell::deployed)
            .expect("demo is deployed");
        assert_eq!(cell.sync_status.as_deref(), Some("in_sync"));
        assert!(cell.enabled);
        assert_eq!(snapshot.deployed_count(&target.id), 1);
    }

    #[test]
    fn a_workspace_skill_outside_the_library_is_listed_on_its_own() {
        let fx = fixture();
        deploy(&fx);
        write_skill(&fx.repo.join(".test/skills/local-only"), "local-only");

        let snapshot = snapshot(&fx);

        let local = snapshot
            .project_only
            .iter()
            .find(|row| row.name == "local-only")
            .expect("the workspace-only skill");
        assert_eq!(local.target_id, "test_agent");
        assert_eq!(local.relative_path, "local-only");
        assert_eq!(snapshot.project_only.len(), 1);
    }

    #[test]
    fn building_a_snapshot_writes_nothing() {
        let fx = fixture();
        deploy(&fx);
        let skills_dir = fx.repo.join(".test/skills");
        let before = fs::read_dir(&skills_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        let projects = fx.store.get_all_projects().unwrap().len();

        let _ = snapshot(&fx);

        let after = fs::read_dir(&skills_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(after, before);
        assert_eq!(fx.store.get_all_projects().unwrap().len(), projects);
    }
}
