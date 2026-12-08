//! Global mode: every agent's home directory, grouped by the physical
//! directory it writes into.

use std::path::PathBuf;
use std::sync::Arc;

use app_lib::core::skill_store::SkillStore;
use app_lib::core::tool_service::{self, ToolInfo};

use super::{home_label, library_rows, presets, sync_mode, unavailable, Backend, ModeInfo};
use crate::model::{DeployedCell, LinkKind, Snapshot, TargetRow};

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
}
