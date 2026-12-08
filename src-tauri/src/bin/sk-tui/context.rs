//! Launch-context detection: decide whether the start directory means global
//! mode, a registered workspace, a directory to register, or a refusal.
//!
//! [`resolve`] is pure — it only compares paths. Everything that touches the
//! store, the filesystem or the terminal lives in the functions below it, so
//! the decision table can be tested without a real HOME.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use app_lib::core::skill_store::{ProjectRecord, SkillStore};
use app_lib::core::{central_repo, tool_adapters};

use crate::i18n::{tr, Key, Lang};

/// A registered workspace with its path already canonicalized. Entries whose
/// directory no longer exists never reach [`resolve`].
pub struct ProjectEntry {
    pub record: ProjectRecord,
    pub canonical: PathBuf,
}

/// A directory that must never become a workspace: the library itself, or an
/// agent's global configuration directory.
pub struct ForbiddenRoot {
    pub path: PathBuf,
    pub label: String,
}

pub struct ContextInput<'a> {
    /// Canonical start directory.
    pub target: &'a Path,
    /// Canonical home directory.
    pub home: &'a Path,
    pub force_global: bool,
    pub projects: &'a [ProjectEntry],
    pub forbidden: &'a [ForbiddenRoot],
    /// Canonical, from [`find_git_root`].
    pub git_root: Option<&'a Path>,
}

pub enum Launch {
    Global,
    Project {
        record: ProjectRecord,
        via_ancestor: bool,
    },
    Unregistered {
        dir: PathBuf,
        git_root: Option<PathBuf>,
    },
    Refused(RefuseReason),
}

pub enum RefuseReason {
    NotADirectory(PathBuf),
    ContainsHome(PathBuf),
    Forbidden {
        path: PathBuf,
        root: PathBuf,
        label: String,
    },
}

const LIBRARY_LABEL: &str = "skills-manager library";

/// The rules, in order; the first one that matches wins:
///
/// 1. `--global` → global.
/// 2. The start directory is the home directory → global.
/// 3. The start directory contains the home directory → refused.
/// 4. A registered workspace is the start directory or one of its ancestors →
///    that workspace, the deepest match. Registration beats rule 5: a linked
///    workspace may legitimately live under `~/.hermes/…`.
/// 5. The start directory is an agent's config directory or the library →
///    refused.
/// 6. Anything else → not registered yet.
pub fn resolve(input: &ContextInput<'_>) -> Launch {
    if input.force_global {
        return Launch::Global;
    }
    if input.target == input.home {
        return Launch::Global;
    }
    // `Path::starts_with` compares whole components, so `/home` is an ancestor
    // of `/home/me` while `/homer` is not.
    if input.home.starts_with(input.target) {
        return Launch::Refused(RefuseReason::ContainsHome(input.target.to_path_buf()));
    }

    let deepest = input
        .projects
        .iter()
        // A workspace registered as the home directory (or above it) would
        // otherwise swallow every directory below it.
        .filter(|entry| !input.home.starts_with(&entry.canonical))
        .filter(|entry| input.target.starts_with(&entry.canonical))
        .max_by_key(|entry| entry.canonical.components().count());
    if let Some(entry) = deepest {
        return Launch::Project {
            record: entry.record.clone(),
            via_ancestor: entry.canonical != input.target,
        };
    }

    if let Some(root) = input
        .forbidden
        .iter()
        .find(|root| input.target.starts_with(&root.path))
    {
        return Launch::Refused(RefuseReason::Forbidden {
            path: input.target.to_path_buf(),
            root: root.path.clone(),
            label: root.label.clone(),
        });
    }

    Launch::Unregistered {
        dir: input.target.to_path_buf(),
        git_root: usable_git_root(input),
    }
}

/// A git root is only worth offering when it is a directory the user could
/// register: not the start directory itself, not the home directory or above
/// it, and not inside a directory skills-manager manages.
fn usable_git_root(input: &ContextInput<'_>) -> Option<PathBuf> {
    let root = input.git_root?;
    if root == input.target || input.home.starts_with(root) {
        return None;
    }
    if input
        .forbidden
        .iter()
        .any(|forbidden| root.starts_with(&forbidden.path))
    {
        return None;
    }
    Some(root.to_path_buf())
}

/// Walk up from `start` looking for `.git` — a directory, or a file as in
/// worktrees and submodules. Stops at, without inspecting, the home directory
/// and the filesystem root.
pub fn find_git_root(start: &Path, home: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(dir) = current {
        if dir == home || dir.parent().is_none() {
            return None;
        }
        let git = dir.join(".git");
        if git.is_dir() || git.is_file() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// The library directories and every agent's global config directories.
pub fn forbidden_roots(store: &SkillStore, home: &Path) -> Vec<ForbiddenRoot> {
    let mut roots = Vec::new();
    for path in [
        central_repo::home_base_dir(),
        central_repo::base_dir(),
        central_repo::skills_dir(),
    ] {
        push_forbidden(&mut roots, path, LIBRARY_LABEL, home);
    }
    for adapter in tool_adapters::all_tool_adapters(store) {
        let skills_dir = adapter.skills_dir();
        let mut paths = vec![skills_dir.clone()];
        if let Some(parent) = skills_dir.parent() {
            paths.push(parent.to_path_buf());
        }
        paths.push(home.join(&adapter.relative_detect_dir));
        for path in paths {
            push_forbidden(&mut roots, path, &adapter.display_name, home);
        }
    }
    roots
}

/// Canonicalize, fall back to the absolute path when the directory does not
/// exist, and drop anything that is the home directory or above it: refusing
/// `/` would refuse every directory on the machine.
// `std::path::absolute` needs 1.79, above the `rust-version` this package
// declares; the crate already relies on newer items (`is_none_or`, and
// `std::path::absolute` in `commands::projects`).
#[allow(clippy::incompatible_msrv)]
fn push_forbidden(roots: &mut Vec<ForbiddenRoot>, path: PathBuf, label: &str, home: &Path) {
    let canonical = dunce::canonicalize(&path)
        .unwrap_or_else(|_| std::path::absolute(&path).unwrap_or_else(|_| path.clone()));
    if home.starts_with(&canonical) {
        return;
    }
    roots.push(ForbiddenRoot {
        path: canonical,
        label: label.to_string(),
    });
}

/// Registered workspaces whose directory still exists, canonicalized.
pub fn project_entries(store: &SkillStore) -> anyhow::Result<Vec<ProjectEntry>> {
    Ok(store
        .get_all_projects()?
        .into_iter()
        .filter_map(|record| {
            dunce::canonicalize(&record.path)
                .ok()
                .map(|canonical| ProjectEntry { record, canonical })
        })
        .collect())
}

pub trait PromptIo {
    fn is_interactive(&self) -> bool;
    fn println(&mut self, line: &str);
    fn read_line(&mut self) -> std::io::Result<String>;
}

/// Ask, then register through `commands::projects::add_project_internal` so
/// the workspace looks exactly like one added from the desktop app. Returns
/// `None` when the user declines.
pub fn register_interactively(
    store: &SkillStore,
    dir: &Path,
    git_root: Option<&Path>,
    io: &mut impl PromptIo,
    lang: Lang,
) -> anyhow::Result<Option<ProjectRecord>> {
    if !io.is_interactive() {
        io.println(&not_interactive_message(dir));
        return Err(anyhow::Error::new(NotInteractive {
            dir: dir.to_path_buf(),
        }));
    }

    io.println(tr(lang, Key::NotAWorkspaceYet));
    io.println(&format!("  {}", dir.display()));
    io.println("");
    io.println(tr(lang, Key::RegisterCreatesDirs));
    io.println(tr(lang, Key::RegisterShowsInDesktop));
    io.println("");

    loop {
        io.println(&format!(
            "  [1] {} {}",
            tr(lang, Key::RegisterThisDir),
            dir.display()
        ));
        if let Some(root) = git_root {
            io.println(&format!(
                "  [2] {} {}",
                tr(lang, Key::RegisterGitRoot),
                root.display()
            ));
        }
        io.println(&format!("  [q] {}", tr(lang, Key::Quit)));
        io.println(">");

        let answer = io.read_line()?.trim().to_ascii_lowercase();
        match answer.as_str() {
            "1" => return register(store, dir).map(Some),
            "2" if git_root.is_some() => {
                return register(store, git_root.expect("checked above")).map(Some)
            }
            // An empty line is what a closed stdin gives us; treat it as "quit"
            // rather than asking again forever.
            "q" | "" => return Ok(None),
            _ => io.println(tr(lang, Key::UnknownChoice)),
        }
    }
}

/// Registration goes through the desktop app's own path (decision D2), which
/// creates `.claude/skills` and `.claude/skills-disabled` in the workspace.
fn register(store: &SkillStore, path: &Path) -> anyhow::Result<ProjectRecord> {
    let dto = app_lib::commands::projects::add_project_internal(
        store,
        path.to_string_lossy().to_string(),
    )?;
    store.get_project_by_id(&dto.id)?.ok_or_else(|| {
        anyhow!(
            "project {} disappeared right after it was registered",
            dto.id
        )
    })
}

/// sk-tui cannot ask without a terminal, and it must not register on a guess.
#[derive(Debug)]
pub struct NotInteractive {
    pub dir: PathBuf,
}

impl std::fmt::Display for NotInteractive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", not_interactive_message(&self.dir))
    }
}

impl std::error::Error for NotInteractive {}

fn not_interactive_message(dir: &Path) -> String {
    format!(
        "not a registered workspace: {0}; run `skills-manager-cli projects add {0}` first, or run sk-tui in a terminal",
        dir.display()
    )
}

/// Another process may have registered the same directory between our
/// `resolve` and our `add_project_internal`.
pub fn is_already_registered(err: &anyhow::Error) -> bool {
    format!("{err:#}").contains("already registered")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const HOME: &str = "/home/me";

    fn record(path: &str) -> ProjectRecord {
        ProjectRecord {
            id: format!("id-{path}"),
            name: path.rsplit('/').next().unwrap_or("unknown").to_string(),
            path: path.to_string(),
            workspace_type: "project".to_string(),
            linked_agent_key: None,
            linked_agent_name: None,
            disabled_path: None,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn entry(path: &str) -> ProjectEntry {
        ProjectEntry {
            record: record(path),
            canonical: PathBuf::from(path),
        }
    }

    fn linked_entry(path: &str) -> ProjectEntry {
        ProjectEntry {
            record: ProjectRecord {
                workspace_type: "linked".to_string(),
                ..record(path)
            },
            canonical: PathBuf::from(path),
        }
    }

    fn forbidden(path: &str, label: &str) -> ForbiddenRoot {
        ForbiddenRoot {
            path: PathBuf::from(path),
            label: label.to_string(),
        }
    }

    #[derive(Debug, PartialEq)]
    enum Expect {
        Global,
        Project { path: String, via_ancestor: bool },
        Unregistered { git_root: Option<String> },
        RefusedContainsHome,
        RefusedForbidden { label: String },
    }

    fn outcome(launch: &Launch) -> Expect {
        match launch {
            Launch::Global => Expect::Global,
            Launch::Project {
                record,
                via_ancestor,
            } => Expect::Project {
                path: record.path.clone(),
                via_ancestor: *via_ancestor,
            },
            Launch::Unregistered { git_root, .. } => Expect::Unregistered {
                git_root: git_root.as_ref().map(|p| p.display().to_string()),
            },
            Launch::Refused(RefuseReason::ContainsHome(_)) => Expect::RefusedContainsHome,
            Launch::Refused(RefuseReason::Forbidden { label, .. }) => Expect::RefusedForbidden {
                label: label.clone(),
            },
            Launch::Refused(RefuseReason::NotADirectory(path)) => {
                panic!("resolve never reports NotADirectory, got {path:?}")
            }
        }
    }

    struct Case {
        target: &'static str,
        force_global: bool,
        projects: Vec<ProjectEntry>,
        forbidden: Vec<ForbiddenRoot>,
        git_root: Option<&'static str>,
        expect: Expect,
    }

    fn cases() -> Vec<Case> {
        vec![
            Case {
                target: HOME,
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: None,
                expect: Expect::Global,
            },
            Case {
                target: "/home/me/code/foo",
                force_global: true,
                projects: vec![],
                forbidden: vec![],
                git_root: None,
                expect: Expect::Global,
            },
            Case {
                target: "/",
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: None,
                expect: Expect::RefusedContainsHome,
            },
            Case {
                target: "/home",
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: None,
                expect: Expect::RefusedContainsHome,
            },
            Case {
                target: "/home/me/code/foo",
                force_global: false,
                projects: vec![entry("/home/me/code/foo")],
                forbidden: vec![],
                git_root: None,
                expect: Expect::Project {
                    path: "/home/me/code/foo".to_string(),
                    via_ancestor: false,
                },
            },
            Case {
                target: "/r/a/b",
                force_global: false,
                projects: vec![entry("/r"), entry("/r/a")],
                forbidden: vec![],
                git_root: None,
                expect: Expect::Project {
                    path: "/r/a".to_string(),
                    via_ancestor: true,
                },
            },
            Case {
                // A workspace registered as the home directory itself must not
                // turn every directory below it into a project.
                target: "/home/me/code/x",
                force_global: false,
                projects: vec![entry(HOME)],
                forbidden: vec![],
                git_root: None,
                expect: Expect::Unregistered { git_root: None },
            },
            Case {
                target: "/home/me/.claude/skills/foo",
                force_global: false,
                projects: vec![],
                forbidden: vec![forbidden("/home/me/.claude", "Claude Code")],
                git_root: None,
                expect: Expect::RefusedForbidden {
                    label: "Claude Code".to_string(),
                },
            },
            Case {
                // Registration wins over the forbidden roots.
                target: "/home/me/.hermes/profiles/w/skills",
                force_global: false,
                projects: vec![linked_entry("/home/me/.hermes/profiles/w/skills")],
                forbidden: vec![forbidden("/home/me/.hermes", "Hermes Agent")],
                git_root: None,
                expect: Expect::Project {
                    path: "/home/me/.hermes/profiles/w/skills".to_string(),
                    via_ancestor: false,
                },
            },
            Case {
                target: "/home/me/code/x/src",
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: Some("/home/me/code/x"),
                expect: Expect::Unregistered {
                    git_root: Some("/home/me/code/x".to_string()),
                },
            },
            Case {
                target: "/home/me/code/x/src",
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: Some(HOME),
                expect: Expect::Unregistered { git_root: None },
            },
            Case {
                // The git root is the start directory: nothing to offer.
                target: "/home/me/code/x",
                force_global: false,
                projects: vec![],
                forbidden: vec![],
                git_root: Some("/home/me/code/x"),
                expect: Expect::Unregistered { git_root: None },
            },
            Case {
                // The start directory is exactly a forbidden root.
                target: "/home/me/.claude",
                force_global: false,
                projects: vec![],
                forbidden: vec![forbidden("/home/me/.claude", "Claude Code")],
                git_root: None,
                expect: Expect::RefusedForbidden {
                    label: "Claude Code".to_string(),
                },
            },
        ]
    }

    #[test]
    fn resolve_follows_the_rule_order() {
        for (index, case) in cases().into_iter().enumerate() {
            let home = PathBuf::from(HOME);
            let target = PathBuf::from(case.target);
            let git_root = case.git_root.map(PathBuf::from);
            let launch = resolve(&ContextInput {
                target: &target,
                home: &home,
                force_global: case.force_global,
                projects: &case.projects,
                forbidden: &case.forbidden,
                git_root: git_root.as_deref(),
            });
            assert_eq!(
                outcome(&launch),
                case.expect,
                "case {index}: {}",
                case.target
            );
        }
    }

    #[test]
    fn find_git_root_accepts_a_git_directory() {
        let tmp = tempdir().unwrap();
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        let repo = home.join("repo");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();

        assert_eq!(find_git_root(&repo.join("src"), &home), Some(repo));
    }

    #[test]
    fn find_git_root_accepts_a_git_file() {
        let tmp = tempdir().unwrap();
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        let worktree = home.join("wt");
        fs::create_dir_all(worktree.join("src")).unwrap();
        fs::write(worktree.join(".git"), "gitdir: ../.git/worktrees/wt\n").unwrap();

        assert_eq!(find_git_root(&worktree.join("src"), &home), Some(worktree));
    }

    #[test]
    fn find_git_root_stops_at_home() {
        let tmp = tempdir().unwrap();
        let home = dunce::canonicalize(tmp.path()).unwrap().join("home");
        let dir = home.join("code/x");
        fs::create_dir_all(&dir).unwrap();
        // A repository in the home directory itself is not a workspace root
        // for the directories below it.
        fs::create_dir_all(home.join(".git")).unwrap();

        assert_eq!(find_git_root(&dir, &home), None);
        assert_eq!(find_git_root(&home, &home), None);
    }

    struct FakeIo {
        interactive: bool,
        answers: Vec<String>,
        reads: usize,
        output: Vec<String>,
    }

    impl FakeIo {
        fn new(answers: &[&str]) -> Self {
            Self {
                interactive: true,
                answers: answers.iter().map(|a| a.to_string()).collect(),
                reads: 0,
                output: Vec::new(),
            }
        }

        fn non_interactive() -> Self {
            Self {
                interactive: false,
                answers: Vec::new(),
                reads: 0,
                output: Vec::new(),
            }
        }
    }

    impl PromptIo for FakeIo {
        fn is_interactive(&self) -> bool {
            self.interactive
        }

        fn println(&mut self, line: &str) {
            self.output.push(line.to_string());
        }

        fn read_line(&mut self) -> std::io::Result<String> {
            assert!(
                self.interactive,
                "stdin must not be read without a terminal"
            );
            let answer = self.answers.get(self.reads).cloned().unwrap_or_default();
            self.reads += 1;
            Ok(answer)
        }
    }

    fn store_in(tmp: &tempfile::TempDir) -> SkillStore {
        SkillStore::new(&tmp.path().join("skills.db")).unwrap()
    }

    #[test]
    fn choosing_one_registers_the_start_directory() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo/src");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::new(&["1"]);

        let record = register_interactively(&store, &dir, None, &mut io, Lang::En)
            .unwrap()
            .expect("the workspace is registered");

        assert_eq!(dunce::canonicalize(&record.path).unwrap(), dir);
        assert!(dir.join(".claude/skills").is_dir());
        assert!(dir.join(".claude/skills-disabled").is_dir());
        assert_eq!(store.get_all_projects().unwrap().len(), 1);
    }

    #[test]
    fn choosing_two_registers_the_git_root() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let root = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        let dir = root.join("src");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::new(&["2"]);

        let record = register_interactively(&store, &dir, Some(&root), &mut io, Lang::En)
            .unwrap()
            .expect("the git root is registered");

        assert_eq!(dunce::canonicalize(&record.path).unwrap(), root);
        assert!(root.join(".claude/skills").is_dir());
        assert!(!dir.join(".claude").exists());
        assert!(
            io.output.iter().any(|line| line.contains("[2]")),
            "the git root option is offered: {:?}",
            io.output
        );
    }

    #[test]
    fn declining_changes_nothing() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::new(&["q"]);

        let record = register_interactively(&store, &dir, None, &mut io, Lang::En).unwrap();

        assert!(record.is_none());
        assert!(store.get_all_projects().unwrap().is_empty());
        assert!(!dir.join(".claude").exists());
    }

    #[test]
    fn without_a_terminal_nothing_is_asked_or_registered() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::non_interactive();

        let err = register_interactively(&store, &dir, None, &mut io, Lang::En).unwrap_err();

        assert!(err.downcast_ref::<NotInteractive>().is_some(), "{err:#}");
        assert_eq!(io.reads, 0);
        assert!(store.get_all_projects().unwrap().is_empty());
        assert!(!dir.join(".claude").exists());
        assert!(
            io.output
                .iter()
                .any(|line| line.contains("not a registered workspace")),
            "{:?}",
            io.output
        );
    }

    #[test]
    fn an_unknown_answer_asks_again() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::new(&["nope", "1"]);

        let record = register_interactively(&store, &dir, None, &mut io, Lang::En).unwrap();

        assert!(record.is_some());
        assert_eq!(io.reads, 2);
    }

    #[test]
    fn the_git_root_option_is_hidden_when_there_is_none() {
        let tmp = tempdir().unwrap();
        let store = store_in(&tmp);
        let dir = dunce::canonicalize(tmp.path()).unwrap().join("repo");
        fs::create_dir_all(&dir).unwrap();
        let mut io = FakeIo::new(&["q"]);

        register_interactively(&store, &dir, None, &mut io, Lang::En).unwrap();

        assert!(!io.output.iter().any(|line| line.contains("[2]")));
    }

    #[test]
    fn an_already_registered_error_is_recognised() {
        assert!(is_already_registered(&anyhow!(
            "Project 'foo' is already registered at /tmp/foo (id: 1)"
        )));
        assert!(!is_already_registered(&anyhow!("Directory does not exist")));
    }
}
