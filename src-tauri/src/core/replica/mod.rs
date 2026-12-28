//! Keeping a replica's library in step with its source.

pub mod apply;
pub mod files;
pub mod package;
pub mod plan;
pub mod remote;
pub mod state;

#[cfg(test)]
pub(crate) mod test_support {
    use std::path::{Path, PathBuf};
    use std::sync::MutexGuard;

    use tempfile::TempDir;

    use crate::core::{
        app_state, central_repo, skill_store::SkillRecord, skill_store::SkillStore, sync_metadata,
        tool_adapters::CustomToolDef,
    };

    /// Writes `body` to `root/relative`, creating the folders above it.
    pub(crate) fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// Two libraries, "source" and "replica", each with custom agents "alpha"
    /// and "beta", all inside one temporary folder.
    pub(crate) struct Pair {
        tmp: TempDir,
        _lock: MutexGuard<'static, ()>,
    }

    /// Puts the overrides back when [`Pair::on`] ends, by return or by panic.
    struct Restore(Option<PathBuf>);

    impl Drop for Restore {
        fn drop(&mut self) {
            central_repo::set_test_base_dir_override(self.0.take());
            central_repo::set_test_home_dir_override(None);
        }
    }

    impl Pair {
        pub(crate) fn new() -> Self {
            let lock = central_repo::test_base_dir_lock();
            let pair = Self {
                tmp: tempfile::tempdir().unwrap(),
                _lock: lock,
            };
            for machine in ["source", "replica"] {
                let agents = ["alpha", "beta"].map(|key| CustomToolDef {
                    key: key.to_string(),
                    display_name: key.to_string(),
                    skills_dir: pair.agent(machine, key).to_string_lossy().into_owned(),
                    project_relative_skills_dir: None,
                    category: Default::default(),
                    icon: None,
                });
                pair.on(machine, |store| {
                    let agents = serde_json::to_string(&agents).unwrap();
                    store.set_setting("custom_tools", &agents).unwrap();
                });
            }
            pair
        }

        /// Runs `f` as `machine`, after what a launch does.
        pub(crate) fn on<T>(&self, machine: &str, f: impl FnOnce(&SkillStore) -> T) -> T {
            let _restore = Restore(central_repo::test_base_dir_override());
            central_repo::set_test_home_dir_override(Some(self.tmp.path().join(machine)));
            central_repo::set_test_base_dir_override(Some(self.base(machine)));
            std::fs::create_dir_all(central_repo::skills_dir()).unwrap();
            let store = SkillStore::new(&central_repo::db_path()).unwrap();
            app_state::prepare_store(&store, false, false, &mut Default::default()).unwrap();
            f(&store)
        }

        /// Adds a skill to `machine`'s library and returns its id.
        pub(crate) fn skill(&self, machine: &str, name: &str, files: &[(&str, &str)]) -> String {
            self.on(machine, |store| {
                let dir = self.library(machine).join(name);
                for (relative, body) in files {
                    write(&dir, relative, body);
                }
                let id = uuid::Uuid::new_v4().to_string();
                let path = dir.to_string_lossy().into_owned();
                store
                    .insert_skill(&SkillRecord {
                        id: id.clone(),
                        name: name.to_string(),
                        description: None,
                        source_type: "import".to_string(),
                        source_ref: Some(path.clone()),
                        source_ref_resolved: None,
                        source_subpath: None,
                        source_branch: None,
                        source_revision: None,
                        remote_revision: None,
                        central_path: path,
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
                sync_metadata::write_all_from_db(store).unwrap();
                id
            })
        }

        /// Makes "beta" read the folder of "alpha" on the replica.
        pub(crate) fn share_agent_folder(&self) {
            self.on("replica", |store| {
                let agents = store.get_setting("custom_tools").unwrap().unwrap();
                let mut agents: Vec<CustomToolDef> = serde_json::from_str(&agents).unwrap();
                agents[1].skills_dir = agents[0].skills_dir.clone();
                let agents = serde_json::to_string(&agents).unwrap();
                store.set_setting("custom_tools", &agents).unwrap();
            });
        }

        /// Packs "source".
        pub(crate) fn package(&self) -> PathBuf {
            let out = self.tmp.path().join("package.zip");
            self.on("source", |store| {
                crate::core::replica::package::pack(store, &out).unwrap();
            });
            out
        }

        fn base(&self, machine: &str) -> PathBuf {
            self.tmp.path().join(machine).join("base")
        }

        pub(crate) fn library(&self, machine: &str) -> PathBuf {
            self.base(machine).join("skills")
        }

        pub(crate) fn agent(&self, machine: &str, key: &str) -> PathBuf {
            self.tmp.path().join(machine).join("agents").join(key)
        }
    }

    #[test]
    fn a_panic_on_a_machine_restores_the_override() {
        let pair = Pair::new();
        let before = central_repo::test_base_dir_override();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pair.on("source", |_| panic!("boom"))
        }));
        assert!(caught.is_err());
        assert_eq!(central_repo::test_base_dir_override(), before);
    }
}
