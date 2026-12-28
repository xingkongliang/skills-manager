//! Scan a skill's files and compare them one by one.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::core::removals::is_regenerable;

const GITIGNORE: &str = ".gitignore";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub sha256: String,
    pub executable: Option<bool>, // None on Windows
}

/// Relative path with `/` to what is in the file.
pub type FileMap = BTreeMap<String, FileEntry>;

/// A skill's own `.gitignore` files. Git's global and library rules never apply.
#[derive(Default)]
pub struct IgnoreRules {
    /// One matcher per folder that has a `.gitignore`, keyed by `""` or `"a/b/"`.
    folders: BTreeMap<String, Gitignore>,
}

impl IgnoreRules {
    pub fn from_dir(skill: &Path) -> Result<Self> {
        // A linked root does not count as a folder to walkdir, so walk its target.
        let root = canonical_dir(skill)?;
        let mut rules = Self::default();
        let mut walk = WalkDir::new(&root).into_iter();
        while let Some(entry) = walk.next() {
            let entry = entry?;
            if !entry.file_type().is_dir() {
                continue;
            }
            let relative = relative_path(&root, entry.path())?;
            if entry.depth() > 0 {
                let name = entry.file_name().to_string_lossy();
                if name == ".git" || is_regenerable(&name) || rules.is_ignored(&relative, true) {
                    walk.skip_current_dir();
                    continue;
                }
            }
            let file = entry.path().join(GITIGNORE);
            // A linked `.gitignore` is not read, as in Git.
            if fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
                let body =
                    fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
                let folder = if relative.is_empty() {
                    relative
                } else {
                    format!("{relative}/")
                };
                rules.add(folder, &body)?;
            }
        }
        Ok(rules)
    }

    fn add(&mut self, folder: String, body: &[u8]) -> Result<()> {
        let mut builder = GitignoreBuilder::new("");
        let body = String::from_utf8_lossy(body);
        for line in body.trim_start_matches('\u{feff}').lines() {
            builder
                .add_line(None, line)
                .with_context(|| format!("bad rule in {folder}{GITIGNORE}: {line}"))?;
        }
        self.folders.insert(folder, builder.build()?);
        Ok(())
    }

    /// Whether `relative`, or any folder above it, is ignored. No rule can
    /// ignore a `.gitignore` itself, so both sides of a sync see the same rules.
    pub fn is_ignored(&self, relative: &str, is_dir: bool) -> bool {
        relative
            .match_indices('/')
            .map(|(end, _)| (&relative[..end], true))
            .chain(
                [(relative, is_dir)]
                    .into_iter()
                    .filter(|&(path, is_dir)| is_dir || path.rsplit('/').next() != Some(GITIGNORE)),
            )
            .any(|(path, is_dir)| self.matches(path, is_dir))
    }

    /// The deepest folder with a rule for `path` decides.
    fn matches(&self, path: &str, is_dir: bool) -> bool {
        path.rmatch_indices('/')
            .map(|(slash, _)| slash + 1)
            .chain([0])
            .filter_map(|split| {
                let rules = self.folders.get(&path[..split])?;
                let found = rules.matched(&path[split..], is_dir);
                (!found.is_none()).then(|| found.is_ignore())
            })
            .next()
            .unwrap_or(false)
    }
}

pub struct Scan {
    pub files: FileMap,
    pub kept: Vec<String>,  // topmost ignored paths, plus any `.git`
    pub links: Vec<String>, // every link, though a sent one is also in `files`
}

pub fn scan(skill: &Path, rules: &IgnoreRules) -> Result<Scan> {
    let root = canonical_dir(skill)?;
    let mut scan = Scan {
        files: FileMap::new(),
        kept: Vec::new(),
        links: Vec::new(),
    };
    let mut walk = WalkDir::new(skill).min_depth(1).into_iter();
    while let Some(entry) = walk.next() {
        let entry = entry?;
        let kind = entry.file_type();
        let name = entry.file_name().to_string_lossy();
        if is_regenerable(&name) {
            if kind.is_dir() {
                walk.skip_current_dir();
            }
            continue;
        }
        let relative = relative_path(skill, entry.path())?;
        if name == ".git" || rules.is_ignored(&relative, kind.is_dir()) {
            if kind.is_dir() {
                walk.skip_current_dir();
            }
            scan.kept.push(relative);
        } else if kind.is_dir() {
            continue;
        } else if kind.is_symlink()
            && (name == GITIGNORE || !is_sent_target(&root, entry.path(), rules))
        {
            // Junctions count as symlinks here, and are never walked into.
            scan.links.push(relative);
        } else if kind.is_file() || kind.is_symlink() {
            if kind.is_symlink() {
                scan.links.push(relative.clone());
            }
            let file = file_entry(entry.path())
                .with_context(|| format!("cannot read {}", entry.path().display()))?;
            scan.files.insert(relative, file);
        } else {
            // A socket or pipe stays where it is; reading one would hang.
            scan.kept.push(relative);
        }
    }
    scan.kept.sort();
    scan.links.sort();
    Ok(scan)
}

/// An unknown execute bit (Windows) matches either value.
pub fn same_files(a: &FileMap, b: &FileMap) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((path_a, a), (path_b, b))| {
            path_a == path_b
                && a.sha256 == b.sha256
                && (a.executable.is_none()
                    || b.executable.is_none()
                    || a.executable == b.executable)
        })
}

fn canonical_dir(skill: &Path) -> Result<std::path::PathBuf> {
    let root = fs::canonicalize(skill)
        .with_context(|| format!("cannot read skill folder {}", skill.display()))?;
    anyhow::ensure!(root.is_dir(), "{} is not a folder", skill.display());
    Ok(root)
}

/// Whether a link ends at a regular file inside the canonical `root` that would
/// be sent itself, so it cannot carry out what stays local.
/// Both sides come from `fs::canonicalize`, so Windows prefixes agree.
fn is_sent_target(root: &Path, link: &Path, rules: &IgnoreRules) -> bool {
    let Ok(real) = fs::canonicalize(link) else {
        return false;
    };
    real.is_file()
        && relative_path(root, &real).is_ok_and(|target| {
            !target.split('/').any(|part| part == ".git") && !rules.is_ignored(&target, false)
        })
}

fn relative_path(skill: &Path, path: &Path) -> Result<String> {
    let parts = path
        .strip_prefix(skill)?
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .with_context(|| format!("file name is not UTF-8: {}", path.display()))?;
    Ok(parts.join("/"))
}

pub(super) fn file_entry(path: &Path) -> std::io::Result<FileEntry> {
    let mut file = fs::File::open(path)?;
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        Some(file.metadata()?.permissions().mode() & 0o111 != 0)
    };
    #[cfg(not(unix))]
    let executable = None;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(FileEntry {
        sha256: hex::encode(hasher.finalize()),
        executable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::replica::test_support::write;
    use tempfile::{tempdir, TempDir};

    fn scanned(skill: &Path) -> Scan {
        scan(skill, &IgnoreRules::from_dir(skill).unwrap()).unwrap()
    }

    fn keys(files: &FileMap) -> Vec<&str> {
        files.keys().map(String::as_str).collect()
    }

    fn skill(files: &[(&str, &str)]) -> TempDir {
        let dir = tempdir().unwrap();
        for (path, body) in files {
            write(dir.path(), path, body);
        }
        dir
    }

    #[test]
    fn a_scan_splits_sent_files_from_kept_ones() {
        let dir = skill(&[
            ("SKILL.md", "s"),
            (".gitignore", ".env\nlogs/\n"),
            (".env", "secret"),
            ("logs/a.log", "l"),
            ("sub/.gitignore", "*.tmp\n"),
            ("sub/x.tmp", "x"),
            ("sub/y.md", "y"),
            ("__pycache__/m.pyc", "c"),
            (".git/HEAD", "ref"),
        ]);
        let s = scanned(dir.path());
        assert_eq!(
            keys(&s.files),
            [".gitignore", "SKILL.md", "sub/.gitignore", "sub/y.md"]
        );
        assert_eq!(s.kept, [".env", ".git", "logs", "sub/x.tmp"]);
        assert_eq!(
            s.files["SKILL.md"].sha256,
            "043a718774c572bd8a25adbeb1bfcd5c0256ae11cecf9f9c3f925d0e52beaf89"
        );
    }

    #[test]
    fn the_library_gitignore_does_not_apply() {
        let library = skill(&[(".gitignore", "big/\n"), ("skill/big/SKILL.md", "s")]);
        let s = scanned(&library.path().join("skill"));
        assert_eq!(keys(&s.files), ["big/SKILL.md"]);
    }

    #[test]
    fn a_negated_rule_brings_a_file_back() {
        let dir = skill(&[
            (".gitignore", "*.log\n!keep.log\n"),
            ("drop.log", "d"),
            ("keep.log", "k"),
        ]);
        let s = scanned(dir.path());
        assert_eq!(keys(&s.files), [".gitignore", "keep.log"]);
        assert_eq!(s.kept, ["drop.log"]);
    }

    #[test]
    fn a_rule_applies_to_its_folder_and_below() {
        let dir = skill(&[
            (".gitignore", "*.tmp\nlogs/\n"),
            ("sub/.gitignore", "!keep.tmp\n/only-here\n"),
        ]);
        let rules = IgnoreRules::from_dir(dir.path()).unwrap();
        for (path, is_dir, ignored) in [
            ("a.tmp", false, true),
            ("keep.tmp", false, true),
            ("sub/keep.tmp", false, false),
            ("sub/a.tmp", false, true),
            ("sub/only-here", false, true),
            ("sub/deeper/only-here", false, false),
            ("only-here", false, false),
            ("logs", true, true),
            ("logs", false, false),
            ("logs/a.md", false, true),
        ] {
            assert_eq!(rules.is_ignored(path, is_dir), ignored, "{path}");
        }
    }

    #[test]
    fn a_changed_gitignore_is_a_difference() {
        let dir = skill(&[("SKILL.md", "s"), (".gitignore", ".env\n")]);
        let before = scanned(dir.path()).files;
        assert!(same_files(&before, &scanned(dir.path()).files));
        write(dir.path(), ".gitignore", ".env\nlogs/\n");
        assert!(!same_files(&before, &scanned(dir.path()).files));
    }

    #[test]
    fn an_unknown_execute_bit_equals_any() {
        let map = |executable| {
            FileMap::from([(
                "run.sh".to_string(),
                FileEntry {
                    sha256: "a".into(),
                    executable,
                },
            )])
        };
        assert!(same_files(&map(None), &map(Some(true))));
        assert!(same_files(&map(Some(false)), &map(None)));
        assert!(!same_files(&map(Some(false)), &map(Some(true))));
        assert!(!same_files(&map(None), &FileMap::new()));
    }

    #[cfg(unix)]
    #[test]
    fn only_links_to_files_inside_the_skill_are_read() {
        use std::os::unix::fs::symlink;
        let dir = skill(&[("SKILL.md", "s"), ("sub/y.md", "y")]);
        symlink("SKILL.md", dir.path().join("in.md")).unwrap();
        symlink("/etc/hostname", dir.path().join("out")).unwrap();
        symlink("sub", dir.path().join("dir")).unwrap();
        symlink("missing", dir.path().join("dead")).unwrap();
        let s = scanned(dir.path());
        assert_eq!(keys(&s.files), ["SKILL.md", "in.md", "sub/y.md"]);
        assert_eq!(s.files["in.md"], s.files["SKILL.md"]);
        assert_eq!(s.links, ["dead", "dir", "in.md", "out"]);
    }

    #[test]
    fn a_gitignore_is_sent_even_when_a_rule_names_it() {
        let dir = skill(&[
            (".gitignore", ".gitignore\nlogs/\n"),
            ("sub/.gitignore", "*\n"),
            ("logs/.gitignore", "!*\n"),
        ]);
        let s = scanned(dir.path());
        assert_eq!(keys(&s.files), [".gitignore", "sub/.gitignore"]);
        assert_eq!(s.kept, ["logs"]);

        let rules = IgnoreRules::from_dir(dir.path()).unwrap();
        assert!(!rules.is_ignored(".gitignore", false));
        assert!(!rules.is_ignored("sub/.gitignore", false));
        assert!(rules.is_ignored("sub/other", false));
        assert!(rules.is_ignored("logs/.gitignore", false));
    }

    #[cfg(unix)]
    #[test]
    fn links_to_files_that_stay_local_are_not_read() {
        use std::os::unix::fs::symlink;
        let dir = skill(&[
            (".gitignore", ".env\nlogs/\n"),
            (".env", "secret"),
            ("logs/a.log", "l"),
            (".git/config", "c"),
        ]);
        symlink(".env", dir.path().join("in.md")).unwrap();
        symlink(".git/config", dir.path().join("x")).unwrap();
        symlink("logs/a.log", dir.path().join("log.md")).unwrap();
        let s = scanned(dir.path());
        assert_eq!(keys(&s.files), [".gitignore"]);
        assert_eq!(s.links, ["in.md", "log.md", "x"]);
    }

    // Git does not follow one either, and a package cannot carry the link.
    #[cfg(unix)]
    #[test]
    fn a_linked_gitignore_is_neither_read_nor_sent() {
        let dir = skill(&[("rules", "drop.md\n"), ("drop.md", "d")]);
        std::os::unix::fs::symlink("rules", dir.path().join(".gitignore")).unwrap();
        let s = scanned(dir.path());
        assert_eq!(keys(&s.files), ["drop.md", "rules"]);
        assert_eq!(s.links, [".gitignore"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_skill_folder_keeps_its_rules() {
        let dir = skill(&[
            ("real/.gitignore", ".env\n"),
            ("real/.env", "secret"),
            ("real/SKILL.md", "s"),
        ]);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("real", &link).unwrap();
        let s = scanned(&link);
        assert_eq!(keys(&s.files), [".gitignore", "SKILL.md"]);
        assert_eq!(s.kept, [".env"]);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_an_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = skill(&[("SKILL.md", "s")]);
        let path = dir.path().join("SKILL.md");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads it anyway.
        if std::fs::File::open(&path).is_ok() {
            return;
        }
        assert!(scan(dir.path(), &IgnoreRules::from_dir(dir.path()).unwrap()).is_err());
    }
}
