//! The `.agents/skills` directory, which several agents read by convention:
//! which target stands for it, who else reads it, and which copies it makes
//! redundant. Pure logic over facts the backends hand in — nothing here
//! touches the store, and the filesystem is only asked what a path spells.

use std::path::{Path, PathBuf};

use app_lib::core::tool_adapters::UNIVERSAL_SKILLS_DIR;

use crate::model::TargetRow;

/// What the global backend knows about one agent, taken from its adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentFacts {
    pub key: String,
    pub display_name: String,
    /// The agent's own global skills directory, resolved.
    pub skills_dir: PathBuf,
    /// The home-relative directory the adapter is defined with.
    pub relative_skills_dir: String,
    /// Whether a path override replaces `relative_skills_dir`.
    pub has_path_override: bool,
    /// Further directories it scans for skills, relative to the home
    /// directory (`adapter.additional_scan_dirs`).
    pub additional_scan_dirs: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
}

/// An agent that reads `~/.agents/skills` besides a directory of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraReader {
    pub key: String,
    pub name: String,
    /// The target the agent's own directory is filed under.
    pub own_target_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateWarning {
    pub skill_id: String,
    pub reader_key: String,
    pub reader_name: String,
    pub own_target_id: String,
}

/// Global mode: which target id is `~/.agents/skills`, and who else reads it
/// (display names, in adapter order). `None` when no target is that
/// directory.
///
/// The directory is found by its path, against the home directory the app
/// was started with; and failing that, as the directory an adapter defined
/// with `.agents/skills` and no path override resolves to — the same
/// directory, spelled the way the adapter's home spells it. That is what
/// makes it recognisable before it exists, and on a machine whose home is
/// reached through a symlink.
pub fn global_universal(
    home: &Path,
    targets: &[TargetRow],
    agents: &[AgentFacts],
) -> Option<(
    String,      /*target id*/
    Vec<String>, /*extra reader display names*/
)> {
    let universal = universal_target(&home.join(UNIVERSAL_SKILLS_DIR), targets).or_else(|| {
        targets.iter().find(|target| {
            target.member_keys.iter().any(|key| {
                agents.iter().any(|agent| {
                    &agent.key == key
                        && !agent.has_path_override
                        && agent.relative_skills_dir == UNIVERSAL_SKILLS_DIR
                        && same_dir(&agent.skills_dir, &target.dir)
                })
            })
        })
    })?;
    let readers = extra_readers(universal, targets, agents);
    Some((
        universal.id.clone(),
        readers.into_iter().map(|reader| reader.name).collect(),
    ))
}

/// Project mode: the target whose dir is `<project>/.agents/skills`.
pub fn project_universal(project: &Path, targets: &[TargetRow]) -> Option<String> {
    universal_target(&project.join(UNIVERSAL_SKILLS_DIR), targets).map(|target| target.id.clone())
}

fn universal_target<'a>(dir: &Path, targets: &'a [TargetRow]) -> Option<&'a TargetRow> {
    targets.iter().find(|target| same_dir(&target.dir, dir))
}

/// The agents that read `universal` as an extra directory: installed,
/// enabled, and not filed under it themselves. Cline and Warp have it as
/// their own directory, so they read it once and are no one's duplicate.
pub fn extra_readers(
    universal: &TargetRow,
    targets: &[TargetRow],
    agents: &[AgentFacts],
) -> Vec<ExtraReader> {
    agents
        .iter()
        .filter(|agent| {
            agent.installed
                && agent.enabled
                && agent
                    .additional_scan_dirs
                    .iter()
                    .any(|dir| dir == UNIVERSAL_SKILLS_DIR)
                && !universal.member_keys.contains(&agent.key)
        })
        .filter_map(|agent| {
            let own = own_target(agent, targets)?;
            (own.id != universal.id).then(|| ExtraReader {
                key: agent.key.clone(),
                name: agent.display_name.clone(),
                own_target_id: own.id.clone(),
            })
        })
        .collect()
}

/// The target an agent's own skills directory is filed under: by membership,
/// and failing that by the directory itself.
fn own_target<'a>(agent: &AgentFacts, targets: &'a [TargetRow]) -> Option<&'a TargetRow> {
    targets
        .iter()
        .find(|target| target.member_keys.contains(&agent.key))
        .or_else(|| {
            targets
                .iter()
                .find(|target| same_dir(&target.dir, &agent.skills_dir))
        })
}

/// Global mode only. After the planned change, a skill would sit in both
/// `~/.agents/skills` and the own directory of an agent that reads both, so
/// that agent would load it twice. `readers` are `(key, name, own target id)`
/// from [`extra_readers`]; `effective_after(target, skill)` says whether the
/// plan leaves `skill` on `target` — the snapshot plus the changeset.
pub fn duplicate_warnings(
    universal_id: &str,
    readers: &[(
        String, /*key*/
        String, /*name*/
        String, /*own target id*/
    )],
    effective_after: impl Fn(&str /*target*/, &str /*skill*/) -> bool,
    touched_skills: &[String],
) -> Vec<DuplicateWarning> {
    let mut warnings = Vec::new();
    for (key, name, own_target_id) in readers {
        // A reader whose own directory is the universal one loads once.
        if own_target_id == universal_id {
            continue;
        }
        for skill in touched_skills {
            if effective_after(universal_id, skill) && effective_after(own_target_id, skill) {
                warnings.push(DuplicateWarning {
                    skill_id: skill.clone(),
                    reader_key: key.clone(),
                    reader_name: name.clone(),
                    own_target_id: own_target_id.clone(),
                });
            }
        }
    }
    warnings
}

/// Whether two paths name one directory, whatever their spelling: as
/// absolute paths first, then canonicalized once both exist, so a home that
/// is reached through a symlink still matches.
// `std::path::absolute` needs 1.79, above the `rust-version` this package
// declares; the crate already relies on it (`commands::projects`).
#[allow(clippy::incompatible_msrv)]
fn same_dir(a: &Path, b: &Path) -> bool {
    let absolute = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let (a, b) = (absolute(a), absolute(b));
    if a == b {
        return true;
    }
    match (dunce::canonicalize(&a), dunce::canonicalize(&b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;

    fn agent(key: &str, name: &str, dir: PathBuf, extra: &[&str]) -> AgentFacts {
        AgentFacts {
            key: key.to_string(),
            display_name: name.to_string(),
            skills_dir: dir,
            relative_skills_dir: format!(".{key}/skills"),
            has_path_override: false,
            additional_scan_dirs: extra.iter().map(|dir| dir.to_string()).collect(),
            installed: true,
            enabled: true,
        }
    }

    fn target(id: &str, dir: PathBuf, members: &[&str]) -> TargetRow {
        TargetRow {
            dir,
            member_keys: members.iter().map(|key| key.to_string()).collect(),
            ..fake::target(id, id, true)
        }
    }

    /// Cline and Warp share `~/.agents/skills`; Codex has `.agents/skills` as
    /// an extra directory and its own `~/.codex/skills`.
    fn setup() -> (PathBuf, Vec<TargetRow>, Vec<AgentFacts>) {
        let home = PathBuf::from("/home/me");
        let shared = home.join(".agents/skills");
        let targets = vec![
            target("cline", shared.clone(), &["cline", "warp"]),
            target("codex", home.join(".codex/skills"), &["codex"]),
        ];
        let agents = vec![
            agent("cline", "Cline", shared.clone(), &[]),
            agent("warp", "Warp", shared, &[]),
            agent(
                "codex",
                "Codex",
                home.join(".codex/skills"),
                &[".agents/skills"],
            ),
        ];
        (home, targets, agents)
    }

    /// U1: the shared directory is recognised by where it is, and the agents
    /// that read it as an extra one are named.
    #[test]
    fn global_universal_names_the_shared_directory_and_its_extra_readers() {
        let (home, targets, agents) = setup();

        let found = global_universal(&home, &targets, &agents);

        assert_eq!(
            found,
            Some(("cline".to_string(), vec!["Codex".to_string()]))
        );
    }

    /// The directory is also recognised when the home it is spelled with is
    /// not the one the app was started with (a symlinked `$HOME`, before the
    /// directory exists): by the adapter that is defined with it. An adapter
    /// whose path was overridden points somewhere else, and is no evidence.
    #[test]
    fn the_shared_directory_is_recognised_by_its_adapter_when_the_home_differs() {
        let (home, targets, mut agents) = setup();
        let elsewhere = PathBuf::from("/elsewhere");
        // Nothing says `.agents/skills` yet: the path comparison finds nothing.
        assert_eq!(global_universal(&elsewhere, &targets, &agents), None);

        // With Cline and Warp defined as reading `.agents/skills`, their row is it.
        agents[0].relative_skills_dir = UNIVERSAL_SKILLS_DIR.to_string();
        agents[1].relative_skills_dir = UNIVERSAL_SKILLS_DIR.to_string();
        let found = global_universal(&elsewhere, &targets, &agents).unwrap();
        assert_eq!(found, ("cline".to_string(), vec!["Codex".to_string()]));

        // Overridden: the adapter says nothing about `~/.agents/skills` any more.
        agents[0].has_path_override = true;
        agents[1].has_path_override = true;
        assert_eq!(global_universal(&elsewhere, &targets, &agents), None);
        // The path still speaks for itself.
        assert_eq!(
            global_universal(&home, &targets, &agents).map(|(id, _)| id),
            Some("cline".to_string())
        );
    }

    #[test]
    fn extra_readers_are_installed_and_enabled_and_read_that_directory() {
        let (home, mut targets, mut agents) = setup();
        let mut more = vec![
            // Not installed: its own directory is not even a target.
            AgentFacts {
                installed: false,
                ..agent(
                    "pi",
                    "Pi",
                    home.join(".pi/agent/skills"),
                    &[".agents/skills"],
                )
            },
            // Disabled.
            AgentFacts {
                enabled: false,
                ..agent(
                    "kilo_code",
                    "Kilo Code",
                    home.join(".kilocode/skills"),
                    &[".agents/skills"],
                )
            },
            // Reads some other extra directory.
            agent(
                "kimi",
                "Kimi Code CLI",
                home.join(".kimi-code/skills"),
                &[".claude/skills"],
            ),
        ];
        agents.append(&mut more);
        targets.push(target(
            "kilo_code",
            home.join(".kilocode/skills"),
            &["kilo_code"],
        ));
        targets.push(target("kimi", home.join(".kimi-code/skills"), &["kimi"]));
        let universal = targets.iter().find(|target| target.id == "cline").unwrap();

        let readers = extra_readers(universal, &targets, &agents);

        assert_eq!(
            readers,
            vec![ExtraReader {
                key: "codex".to_string(),
                name: "Codex".to_string(),
                own_target_id: "codex".to_string(),
            }],
            "Cline and Warp own the directory; the others are not reading it"
        );
        // No target for the directory at all.
        let others: Vec<TargetRow> = targets
            .iter()
            .filter(|t| t.id != "cline")
            .cloned()
            .collect();
        assert_eq!(global_universal(&home, &others, &agents), None);
    }

    /// The same directory spelled two ways — here through a symlinked home —
    /// is still one directory.
    #[cfg(unix)]
    #[test]
    fn the_shared_directory_is_recognised_through_a_symlinked_home() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir_all(real.join(".agents/skills")).unwrap();
        std::os::unix::fs::symlink(&real, tmp.path().join("home")).unwrap();
        let home = tmp.path().join("home");
        let targets = vec![target(
            "cline",
            dunce::canonicalize(home.join(".agents/skills")).unwrap(),
            &["cline", "warp"],
        )];

        assert_eq!(
            project_universal(&home, &targets),
            Some("cline".to_string())
        );
    }

    #[test]
    fn project_universal_is_the_directory_under_the_project() {
        let project = PathBuf::from("/code/foo");
        let targets = vec![
            target(
                "claude_code",
                project.join(".claude/skills"),
                &["claude_code"],
            ),
            target(
                "antigravity",
                project.join(".agents/skills"),
                &["antigravity", "cline", "warp", "gitlab_duo"],
            ),
        ];

        assert_eq!(
            project_universal(&project, &targets),
            Some("antigravity".to_string())
        );
        // Not under this project, or a relative spelling that is not the
        // directory: nothing.
        assert_eq!(project_universal(Path::new("/code/bar"), &targets), None);
        assert_eq!(project_universal(&project, &targets[..1]), None);
    }

    /// U2: a warning for a skill that a reader would load from two
    /// directories once the plan has run, and for nothing else.
    #[test]
    fn duplicate_warnings_name_the_skills_a_reader_would_load_twice() {
        let readers = [
            (
                "codex".to_string(),
                "Codex".to_string(),
                "codex".to_string(),
            ),
            (
                "cline".to_string(),
                "Cline".to_string(),
                "universal".to_string(),
            ),
        ];
        let skill = |id: &str| id.to_string();

        // Only the universal directory gets it: the reader does not have it.
        let none = duplicate_warnings(
            "universal",
            &readers,
            |target, _| target == "universal",
            &[skill("s-demo")],
        );
        assert!(none.is_empty(), "{none:?}");

        // Only the reader's own directory has it: the plan does not touch the
        // universal directory, so there is no second copy.
        let none = duplicate_warnings(
            "universal",
            &readers,
            |target, _| target == "codex",
            &[skill("s-demo")],
        );
        assert!(none.is_empty(), "{none:?}");

        // Both, after the plan: one warning, for Codex. Cline's own target is
        // the universal directory, so it loads once.
        let warnings = duplicate_warnings(
            "universal",
            &readers,
            |_, _| true,
            &[skill("s-a"), skill("s-b")],
        );
        assert_eq!(
            warnings,
            vec![
                DuplicateWarning {
                    skill_id: "s-a".to_string(),
                    reader_key: "codex".to_string(),
                    reader_name: "Codex".to_string(),
                    own_target_id: "codex".to_string(),
                },
                DuplicateWarning {
                    skill_id: "s-b".to_string(),
                    reader_key: "codex".to_string(),
                    reader_name: "Codex".to_string(),
                    own_target_id: "codex".to_string(),
                },
            ]
        );

        // A plan that removes the reader's own copy along the way leaves one
        // copy, so there is nothing to warn about.
        let cleared = duplicate_warnings(
            "universal",
            &readers,
            |target, skill| target == "universal" || skill == "s-other",
            &[skill("s-demo")],
        );
        assert!(cleared.is_empty(), "{cleared:?}");
    }
}
