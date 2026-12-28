//! The package a source hands to a replica: a ZIP of `manifest.json` and
//! `files/<sha256>`, so it cannot hold a link or an escaping name.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

use super::files::{same_files, scan, FileMap, IgnoreRules};
use super::plan::ReplaceChoice;
use super::state::{self, SourceInfo};
use crate::core::git_backup::default_device_name;
use crate::core::git_fetcher::validate_git_url;
use crate::core::scenario_service::deployed_records;
use crate::core::skill_metadata::is_portable_dir_name;
use crate::core::skill_store::{SkillRecord, SkillStore};
use crate::core::sync_metadata::{path_key, relative_skill_path, with_repo_lock};

pub const PROTOCOL: u32 = 1;

/// Keeps a small ZIP from filling memory with its manifest.
const MAX_MANIFEST: u64 = 64 << 20;
/// Folders of the library that no skill may take.
const RESERVED_FOLDERS: [&str; 3] = [".git", ".skills-manager", ".replica-work"];

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub protocol: u32,
    pub source: SourceInfo,
    pub skills: Vec<SkillEntry>,
    pub presets: Vec<PresetEntry>,
    /// Set by a source that sends the package itself: what to replace. Files
    /// may then be missing, as the replica has them or this is a preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<ReplaceChoice>,
}

#[derive(Serialize, Deserialize)]
pub struct SkillEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub enabled: bool,
    pub tags: Vec<String>,
    pub agents: Vec<String>,
    pub files: FileMap,
    pub source_type: String,
    pub source_ref: Option<String>,
    pub source_subpath: Option<String>,
    pub source_branch: Option<String>,
    pub source_revision: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetEntry {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub skills: Vec<String>,
}

#[derive(Serialize)]
pub struct PackReport {
    pub path: PathBuf,
    pub skills: usize,
    pub presets: usize,
    pub skipped_links: Vec<String>, // "<skill path>/<link>"
}

/// Writes the whole library to `out`, or nothing at all.
pub fn pack(store: &SkillStore, out: &Path) -> Result<PackReport> {
    with_repo_lock("pack replica", || pack_locked(store, out, None, |_| true))
}

/// Like [`pack`], for a replica that holds the skills in `held`, by path. A
/// preview has no files at all.
pub(super) fn pack_for(
    store: &SkillStore,
    out: &Path,
    held: &BTreeMap<String, FileMap>,
    replace: ReplaceChoice,
    dry_run: bool,
) -> Result<PackReport> {
    let differs = |skill: &SkillEntry| {
        let held = held.get(&skill.path);
        !dry_run && !held.is_some_and(|files| same_files(files, &skill.files))
    };
    with_repo_lock("pack replica", || {
        pack_locked(store, out, Some(replace), differs)
    })
}

/// `needs_files` tells which skills' files go in the package.
fn pack_locked(
    store: &SkillStore,
    out: &Path,
    sent: Option<ReplaceChoice>,
    needs_files: impl Fn(&SkillEntry) -> bool,
) -> Result<PackReport> {
    if state::is_replica() {
        match state::current() {
            Ok(Some(state)) => bail!(
                "this library is a replica of {}; pack on that machine",
                state.source.name
            ),
            _ => bail!("this library's replica state cannot be read, so it cannot pack"),
        }
    }
    let records = store.get_all_skills()?;
    // A replica would take an empty package as "delete everything".
    ensure!(!records.is_empty(), "the library is empty; nothing to pack");

    let mut tags = store.get_tags_map()?;
    let deployed =
        deployed_records(store, store.get_all_targets()?).map_err(|e| anyhow!(e.to_string()))?;
    let mut skills = Vec::new();
    let mut sources = BTreeMap::new();
    let mut skipped_links = Vec::new();
    for record in records {
        let mut tags = tags.remove(&record.id).unwrap_or_default();
        tags.sort();
        let mut agents: Vec<String> = deployed
            .iter()
            .filter(|target| target.skill_id == record.id)
            .map(|target| target.tool.clone())
            .collect();
        agents.sort();
        agents.dedup();
        let name = record.name.clone();
        let (skill, links) = skill_entry(record, tags, agents, &mut sources)
            .with_context(|| format!("cannot pack skill '{name}'"))?;
        skipped_links.extend(links.iter().map(|link| format!("{}/{link}", skill.path)));
        skills.push(skill);
    }

    let presets = store
        .get_all_scenarios()?
        .into_iter()
        .map(|preset| {
            Ok(PresetEntry {
                skills: store.get_skill_ids_for_scenario(&preset.id)?,
                id: preset.id,
                name: preset.name,
                description: preset.description,
                icon: preset.icon,
                sort_order: preset.sort_order,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let manifest = Manifest {
        protocol: PROTOCOL,
        source: SourceInfo {
            id: source_id(store)?,
            name: default_device_name(),
        },
        skills,
        presets,
        sent,
    };
    // Never write what `open` refuses.
    check(&manifest)?;
    let needed: BTreeSet<&str> = manifest
        .skills
        .iter()
        .filter(|skill| needs_files(skill))
        .flat_map(|skill| skill.files.values())
        .map(|file| file.sha256.as_str())
        .collect();
    sources.retain(|sha256, _| needed.contains(sha256.as_str()));
    write_package(&manifest, &sources, out)?;
    Ok(PackReport {
        path: out.to_path_buf(),
        skills: manifest.skills.len(),
        presets: manifest.presets.len(),
        skipped_links,
    })
}

/// The manifest entry and the links that are not sent. Adds where to read each
/// hash from to `sources`.
fn skill_entry(
    record: SkillRecord,
    tags: Vec<String>,
    agents: Vec<String>,
    sources: &mut BTreeMap<String, PathBuf>,
) -> Result<(SkillEntry, Vec<String>)> {
    let dir = PathBuf::from(&record.central_path);
    let found = scan(&dir, &IgnoreRules::from_dir(&dir)?)?;
    ensure!(
        !found.files.is_empty(),
        "{} has no files to send",
        dir.display()
    );
    for (relative, file) in &found.files {
        sources
            .entry(file.sha256.clone())
            .or_insert_with(|| dir.join(relative));
    }
    let path = relative_skill_path(&record.central_path)?;
    let remote = matches!(record.source_type.as_str(), "git" | "skillssh");
    let source_ref = record
        .source_ref
        .as_deref()
        .and_then(|source_ref| public_source_ref(&record.source_type, source_ref));
    let mut unsent = found.links;
    unsent.retain(|link| !found.files.contains_key(link));
    let entry = SkillEntry {
        path,
        id: record.id,
        name: record.name,
        enabled: record.enabled,
        tags,
        agents,
        files: found.files,
        source_ref,
        source_subpath: record.source_subpath.filter(|_| remote),
        source_branch: record.source_branch.filter(|_| remote),
        source_revision: record.source_revision.filter(|_| remote),
        source_type: record.source_type,
    };
    Ok((entry, unsent))
}

/// This library's id as a source, made on first use.
fn source_id(store: &SkillStore) -> Result<String> {
    const KEY: &str = "replica_source_id";
    if let Some(id) = store.get_setting(KEY)? {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().to_string();
    store.set_setting(KEY, &id)?;
    Ok(id)
}

/// The origin to send: a remote one, without credentials.
fn public_source_ref(source_type: &str, source_ref: &str) -> Option<String> {
    let source_ref = source_ref.trim();
    if !matches!(source_type, "git" | "skillssh") || validate_git_url(source_ref).is_err() {
        return None;
    }
    let Some((scheme, rest)) = source_ref.split_once("://") else {
        // `git@host:path` carries no password; any other `@` might.
        let safe = source_ref.starts_with("git@") || !source_ref.contains('@');
        return safe.then(|| source_ref.to_string());
    };
    // A query or fragment can carry a token too.
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    Some(format!("{scheme}://{host}{path}"))
}

fn write_package(
    manifest: &Manifest,
    sources: &BTreeMap<String, PathBuf>,
    out: &Path,
) -> Result<()> {
    let folder = out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = tempfile::NamedTempFile::new_in(folder)
        .with_context(|| format!("cannot write in {}", folder.display()))?;
    let mut zip = zip::ZipWriter::new(temp.as_file());
    for (sha256, path) in sources {
        add_file(&mut zip, sha256, path)?;
    }
    let body = serde_json::to_vec(manifest)?;
    ensure!(
        body.len() as u64 <= MAX_MANIFEST,
        "the library is too large to pack"
    );
    zip.start_file("manifest.json", entry_options())?;
    zip.write_all(&body)?;
    zip.finish()?;
    temp.as_file().sync_all()?;
    temp.persist(out)
        .with_context(|| format!("cannot write {}", out.display()))?;
    Ok(())
}

fn entry_options() -> SimpleFileOptions {
    SimpleFileOptions::default().large_file(true)
}

/// Adds `path` as `files/<sha256>`, unless it changed since the scan.
fn add_file(zip: &mut zip::ZipWriter<&fs::File>, sha256: &str, path: &Path) -> Result<()> {
    let changed = || format!("{} changed while packing; run it again", path.display());
    let mut file = fs::File::open(path).with_context(changed)?;
    zip.start_file(format!("files/{sha256}"), entry_options())?;
    let found = copy_hashed(&mut file, zip).with_context(changed)?;
    ensure!(found == sha256, changed());
    Ok(())
}

/// Copies `from` to `to` and returns the SHA-256 of what was copied.
fn copy_hashed(from: &mut impl Read, to: &mut impl Write) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        to.write_all(&buffer[..read])?;
    }
    Ok(hex::encode(hasher.finalize()))
}

/// An opened package, checked as a whole. Its files are removed on drop.
pub struct Package {
    pub manifest: Manifest,
    files: TempDir,
}

impl Package {
    /// Manifest paths may hold names like `a:b.md`, which Windows reads as
    /// drive-relative: check [`unsupported`] before joining any of them.
    pub fn open(path: &Path) -> Result<Package> {
        let file =
            fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let mut zip = zip::ZipArchive::new(file).context("this is not a package")?;
        let manifest = read_manifest(&mut zip)?;
        check(&manifest)?;

        let mut wanted: BTreeSet<&str> = manifest
            .skills
            .iter()
            .flat_map(|skill| skill.files.values())
            .map(|file| file.sha256.as_str())
            .collect();
        let files = tempfile::tempdir()?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            let name = entry.name().to_string();
            if name == "manifest.json" {
                continue;
            }
            // Only a hash the manifest names becomes a file name.
            let sha256 = name
                .strip_prefix("files/")
                .and_then(|sha256| wanted.take(sha256))
                .with_context(|| format!("unexpected entry in the package: {name}"))?;
            let mut out = fs::File::create(files.path().join(sha256))?;
            let found = copy_hashed(&mut entry, &mut out)
                .with_context(|| format!("cannot unpack {name}"))?;
            ensure!(found == sha256, "{name} does not match its hash");
        }
        if let Some(sha256) = wanted.first().filter(|_| manifest.sent.is_none()) {
            bail!("the package is missing files/{sha256}");
        }
        Ok(Package { manifest, files })
    }

    /// Where the file with this hash was unpacked, if it was sent.
    pub fn file(&self, sha256: &str) -> PathBuf {
        self.files.path().join(sha256)
    }
}

/// The manifest, once its protocol is one this version reads.
fn read_manifest(zip: &mut zip::ZipArchive<fs::File>) -> Result<Manifest> {
    #[derive(Deserialize)]
    struct Header {
        protocol: u32,
    }
    let mut body = Vec::new();
    zip.by_name("manifest.json")
        .context("the package has no manifest.json")?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut body)?;
    ensure!(
        body.len() as u64 <= MAX_MANIFEST,
        "manifest.json is too large"
    );
    let unreadable = "cannot read manifest.json";
    let Header { protocol } = serde_json::from_slice(&body).context(unreadable)?;
    ensure!(
        protocol == PROTOCOL,
        "the package uses protocol {protocol}, but this version reads protocol {PROTOCOL}"
    );
    serde_json::from_slice(&body).context(unreadable)
}

/// Everything about a manifest that can be judged without its files.
fn check(manifest: &Manifest) -> Result<()> {
    ensure!(!manifest.skills.is_empty(), "the package has no skills");
    check_id(&manifest.source.id)?;
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for skill in &manifest.skills {
        check_id(&skill.id)?;
        ensure!(
            ids.insert(skill.id.as_str()),
            "skill id used twice: {}",
            skill.id
        );
        check_path(&skill.path)?;
        ensure!(
            !skill
                .path
                .split('/')
                .any(|part| RESERVED_FOLDERS.contains(&path_key(part).as_str())),
            "skill path uses a reserved folder: {}",
            skill.path
        );
        ensure!(
            paths.insert(path_key(&skill.path)),
            "skill path used twice: {}",
            skill.path
        );
        check_files(skill).with_context(|| format!("bad skill '{}'", skill.path))?;
    }
    for path in &paths {
        ensure!(
            !parents(path).any(|parent| paths.contains(parent)),
            "skill path is inside another skill: {path}"
        );
    }
    let mut presets = BTreeSet::new();
    let mut names = BTreeSet::new();
    for preset in &manifest.presets {
        check_id(&preset.id)?;
        ensure!(
            names.insert(preset.name.as_str()),
            "preset name used twice: {}",
            preset.name
        );
        ensure!(
            presets.insert(preset.id.as_str()),
            "preset id used twice: {}",
            preset.id
        );
        if let Some(id) = preset.skills.iter().find(|id| !ids.contains(id.as_str())) {
            bail!("preset '{}' has an unknown skill: {id}", preset.name);
        }
    }
    Ok(())
}

fn check_files(skill: &SkillEntry) -> Result<()> {
    ensure!(!skill.files.is_empty(), "no files");
    for (path, file) in &skill.files {
        check_path(path)?;
        ensure!(
            !path.split('/').any(|part| path_key(part) == ".git"),
            "file path is inside .git: {path}"
        );
        ensure!(
            !parents(path).any(|parent| skill.files.contains_key(parent)),
            "path is inside a file: {path}"
        );
        ensure!(
            file.sha256.len() == 64
                && file
                    .sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "bad sha256 for {path}"
        );
    }
    Ok(())
}

/// Ids become file names.
fn check_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "bad id: {id:?}"
    );
    Ok(())
}

/// A relative path with `/` that cannot leave its folder on any system.
fn check_path(path: &str) -> Result<()> {
    // A backslash is a separator on Windows.
    ensure!(!path.contains('\\'), "path has a backslash: {path}");
    // Only a whole `C:` component is a drive; `a:b.md` is a Unix file name.
    let drive = matches!(path.as_bytes(), [letter, b':'] | [letter, b':', b'/', ..]
        if letter.is_ascii_alphabetic());
    ensure!(
        !drive
            && !path.contains('\0')
            && path.split('/').all(|part| !matches!(part, "" | "." | "..")),
        "unsafe path: {path:?}"
    );
    Ok(())
}

/// The folders above `path`: "a" and "a/b" for "a/b/c".
fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

/// Why this skill cannot be stored on such a disk, or None. Callers must ask
/// before joining any manifest path of the skill.
pub fn unsupported(skill: &SkillEntry, windows: bool, ignores_case: bool) -> Option<String> {
    if windows {
        let bad = std::iter::once(&skill.path)
            .chain(skill.files.keys())
            .flat_map(|path| path.split('/'))
            .find(|name| !is_portable_dir_name(name));
        if let Some(name) = bad {
            return Some(format!("Windows cannot store the name '{name}'"));
        }
    }
    if ignores_case {
        // Folders count too: "A/x" and "a/y" would share one folder.
        let mut seen = BTreeMap::new();
        for path in skill.files.keys() {
            for name in parents(path).chain([path.as_str()]) {
                match seen.insert(path_key(name), name) {
                    Some(other) if other != name => {
                        return Some(format!("'{other}' and '{name}' differ only by case"));
                    }
                    _ => {}
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::replica::files;
    use crate::core::replica::test_support::{write, Pair};
    use crate::core::skill_store::{ScenarioRecord, SkillTargetRecord};
    use crate::core::sync_metadata;

    fn entry_names(package: &Path) -> Vec<String> {
        let zip = zip::ZipArchive::new(fs::File::open(package).unwrap()).unwrap();
        zip.file_names().map(str::to_string).collect()
    }

    fn manifest(package: &Path) -> Manifest {
        let mut zip = zip::ZipArchive::new(fs::File::open(package).unwrap()).unwrap();
        let manifest = zip.by_name("manifest.json").unwrap();
        serde_json::from_reader(manifest).unwrap()
    }

    /// Why packing "source" is refused. Nothing may be left behind.
    fn refusal(store: &SkillStore, pair: &Pair) -> String {
        let folder = pair.library("source").join("../out");
        fs::create_dir_all(&folder).unwrap();
        let error = pack(store, &folder.join("p.zip")).err().expect("packed");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        format!("{error:#}")
    }

    #[test]
    fn a_package_holds_each_file_once_and_no_paths() {
        let pair = Pair::new();
        pair.skill(
            "source",
            "one",
            &[("SKILL.md", "one"), ("sub/same.md", "same")],
        );
        pair.skill("source", "two", &[("SKILL.md", "two"), ("same.md", "same")]);
        let package = pair.package();
        let names = entry_names(&package);
        assert!(names
            .iter()
            .all(|n| n == "manifest.json" || n.starts_with("files/")));
        assert_eq!(names.len(), 1 + 3);
        let mut zip = zip::ZipArchive::new(fs::File::open(&package).unwrap()).unwrap();
        for name in names.iter().filter_map(|n| n.strip_prefix("files/")) {
            let mut body = Vec::new();
            let mut file = zip.by_name(&format!("files/{name}")).unwrap();
            file.read_to_end(&mut body).unwrap();
            assert_eq!(hex::encode(Sha256::digest(&body)), name);
        }
    }

    #[test]
    fn the_manifest_lists_tags_presets_and_deployed_agents() {
        let pair = Pair::new();
        let id = pair.skill("source", "one", &[("SKILL.md", "one")]);
        let deployed = pair.agent("source", "alpha").join("one");
        write(&deployed, "SKILL.md", "one");
        pair.on("source", |store| {
            store
                .set_tags_for_skill(&id, &["b".into(), "a".into()])
                .unwrap();
            store
                .insert_scenario(&ScenarioRecord {
                    id: "p".into(),
                    name: "Writing".into(),
                    description: Some("d".into()),
                    icon: Some("i".into()),
                    sort_order: 3,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
            store.add_skill_to_scenario("p", &id).unwrap();
            let gone = pair.agent("source", "beta").join("one");
            for (tool, path) in [("alpha", &deployed), ("beta", &gone)] {
                store
                    .insert_target(&SkillTargetRecord {
                        id: tool.into(),
                        skill_id: id.clone(),
                        tool: tool.into(),
                        target_path: path.to_string_lossy().into_owned(),
                        mode: "copy".into(),
                        status: "ok".into(),
                        synced_at: None,
                        last_error: None,
                        source_hash: None,
                    })
                    .unwrap();
            }
            sync_metadata::write_all_from_db(store).unwrap();
        });
        let manifest = manifest(&pair.package());
        assert_eq!(manifest.protocol, PROTOCOL);
        let entry = &manifest.skills[0];
        assert_eq!((&entry.id, entry.path.as_str()), (&id, "one"));
        assert_eq!(entry.tags, ["a", "b"]);
        assert_eq!(entry.agents, ["alpha"]);
        let preset = manifest.presets.iter().find(|p| p.id == "p").unwrap();
        assert_eq!(preset.name, "Writing");
        assert_eq!(preset.description.as_deref(), Some("d"));
        assert_eq!(preset.icon.as_deref(), Some("i"));
        assert_eq!(preset.sort_order, 3);
        assert_eq!(preset.skills, [id]);
    }

    #[test]
    fn excluded_files_stay_on_the_source() {
        let pair = Pair::new();
        pair.skill(
            "source",
            "one",
            &[
                ("SKILL.md", "s"),
                (".gitignore", ".env\n"),
                (".env", "secret"),
            ],
        );
        let package = pair.package();
        let files = &manifest(&package).skills[0].files;
        assert!(files.contains_key("SKILL.md") && !files.contains_key(".env"));
        let secret = format!("files/{}", hex::encode(Sha256::digest("secret")));
        assert!(!entry_names(&package).contains(&secret));
    }

    #[test]
    fn a_local_skill_does_not_reveal_its_source_folder() {
        let pair = Pair::new();
        pair.skill("source", "one", &[("SKILL.md", "s")]);
        let entry = &manifest(&pair.package()).skills[0];
        assert_eq!(entry.source_type, "import");
        assert_eq!(entry.source_ref, None);
    }

    #[test]
    fn only_a_public_origin_is_sent_and_without_credentials() {
        let cases = [
            (
                "git",
                "https://u:tok@host.test/o/r.git?token=x",
                Some("https://host.test/o/r.git"),
            ),
            (
                "git",
                "ssh://git@host.test/o/r",
                Some("ssh://host.test/o/r"),
            ),
            (
                "git",
                "git@host.test:o/r.git",
                Some("git@host.test:o/r.git"),
            ),
            ("git", "u:tok@host.test/o/r", None),
            ("git", "/home/me/repo", None),
            ("git", "file:///home/me/repo", None),
            ("skillssh", "o/r/skill", Some("o/r/skill")),
            ("local", "o/r/skill", None),
        ];
        for (source_type, source_ref, sent) in cases {
            assert_eq!(
                public_source_ref(source_type, source_ref).as_deref(),
                sent,
                "{source_type} {source_ref}"
            );
        }
    }

    #[test]
    fn an_empty_library_is_refused() {
        let pair = Pair::new();
        pair.on("source", |store| {
            assert!(refusal(store, &pair).contains("empty"));
        });
    }

    #[test]
    fn a_skill_whose_folder_is_gone_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "kept", &[("SKILL.md", "k")]);
        pair.skill("source", "lost", &[("SKILL.md", "l")]);
        pair.on("source", |store| {
            fs::remove_dir_all(pair.library("source").join("lost")).unwrap();
            assert!(refusal(store, &pair).contains("lost"));
        });
    }

    #[test]
    fn a_skill_with_no_files_to_send_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "kept", &[("SKILL.md", "k")]);
        pair.skill("source", "hollow", &[("SKILL.md", "h")]);
        pair.on("source", |store| {
            fs::remove_file(pair.library("source").join("hollow/SKILL.md")).unwrap();
            assert!(refusal(store, &pair).contains("hollow"));
        });
    }

    #[test]
    fn a_replica_cannot_pack() {
        let pair = Pair::new();
        pair.skill("source", "one", &[("SKILL.md", "s")]);
        pair.on("source", |store| {
            let state = state::ReplicaState {
                source: SourceInfo {
                    id: "i".into(),
                    name: "office-desk".into(),
                },
                last_applied_at: 1,
            };
            state::write_json(&state::dir().join("state.json"), &state).unwrap();
            assert!(refusal(store, &pair).contains("office-desk"));
            write(&state::dir(), "state.json", "{");
            assert!(refusal(store, &pair).contains("replica"));
        });
    }

    #[test]
    fn the_source_id_is_stable() {
        let pair = Pair::new();
        pair.skill("source", "one", &[("SKILL.md", "s")]);
        let first = manifest(&pair.package()).source;
        let second = manifest(&pair.package()).source;
        assert_eq!(first, second);
        assert_eq!(
            uuid::Uuid::parse_str(&first.id).unwrap().get_version_num(),
            4
        );
        assert!(!first.name.is_empty());
    }

    #[test]
    fn a_file_changed_since_the_scan_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "a", "new");
        let out = tempfile::tempfile().unwrap();
        let mut zip = zip::ZipWriter::new(&out);
        let old = hex::encode(Sha256::digest("old"));
        let error = add_file(&mut zip, &old, &folder.path().join("a")).unwrap_err();
        assert!(format!("{error:#}").contains("run it again"));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_name_with_a_backslash_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "one", &[("SKILL.md", "s"), ("a\\b.md", "x")]);
        pair.on("source", |store| {
            assert!(refusal(store, &pair).contains("a\\b.md"));
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_skill_folder_with_a_backslash_is_refused() {
        let pair = Pair::new();
        pair.skill("source", "c\\d", &[("SKILL.md", "s")]);
        pair.on("source", |store| {
            assert!(refusal(store, &pair).contains("backslash"));
        });
    }

    // Unix only: Windows cannot create these names.
    #[cfg(unix)]
    #[test]
    fn a_colon_name_packs_and_opens() {
        let pair = Pair::new();
        pair.skill("source", "a:b", &[("SKILL.md", "s"), ("a:b.md", "x")]);
        let package = Package::open(&pair.package()).unwrap();
        let skill = &package.manifest.skills[0];
        assert_eq!(skill.path, "a:b");
        assert!(skill.files.contains_key("a:b.md"));
    }

    #[cfg(unix)]
    #[test]
    fn unsent_links_are_reported() {
        let pair = Pair::new();
        pair.skill("source", "one", &[("SKILL.md", "s")]);
        let link = pair.library("source").join("one/out");
        std::os::unix::fs::symlink("/etc/hostname", link).unwrap();
        let sent = pair.library("source").join("one/in.md");
        std::os::unix::fs::symlink("SKILL.md", sent).unwrap();
        pair.on("source", |store| {
            let out = pair.library("source").join("../p.zip");
            let report = pack(store, &out).unwrap();
            assert_eq!(report.skipped_links, ["one/out"]);
            assert_eq!((report.skills, report.path), (1, out));
        });
    }

    type Entries = BTreeMap<String, Vec<u8>>;

    /// A valid package of skills "one" and "two" with preset "p".
    fn valid() -> (Pair, PathBuf) {
        let pair = Pair::new();
        let id = pair.skill(
            "source",
            "one",
            &[
                ("SKILL.md", "one"),
                (".gitignore", "*.tmp\n"),
                ("sub/.gitignore", "local\n"),
                ("sub/a.md", "same"),
            ],
        );
        pair.skill("source", "two", &[("SKILL.md", "two"), ("a.md", "same")]);
        pair.on("source", |store| {
            store
                .insert_scenario(&ScenarioRecord {
                    id: "p".into(),
                    name: "Writing".into(),
                    description: None,
                    icon: None,
                    sort_order: 1,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
            store.add_skill_to_scenario("p", &id).unwrap();
            sync_metadata::write_all_from_db(store).unwrap();
        });
        let package = pair.package();
        (pair, package)
    }

    /// Why a copy of `package` with edited entries does not open.
    fn refused_entries(package: &Path, edit: impl FnOnce(&mut Entries)) -> String {
        let mut zip = zip::ZipArchive::new(fs::File::open(package).unwrap()).unwrap();
        let mut entries = Entries::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            let mut body = Vec::new();
            entry.read_to_end(&mut body).unwrap();
            entries.insert(entry.name().to_string(), body);
        }
        edit(&mut entries);
        let copy = package.with_extension("edited");
        let mut zip = zip::ZipWriter::new(fs::File::create(&copy).unwrap());
        for (name, body) in entries {
            zip.start_file(name, entry_options()).unwrap();
            zip.write_all(&body).unwrap();
        }
        zip.finish().unwrap();
        let error = Package::open(&copy).err().expect("opened");
        format!("{error:#}")
    }

    /// Why a copy of `package` with an edited manifest does not open.
    fn refused(package: &Path, edit: impl FnOnce(&mut Manifest)) -> String {
        refused_entries(package, |entries| {
            let body = &mut entries.get_mut("manifest.json").unwrap();
            let mut manifest: Manifest = serde_json::from_slice(body).unwrap();
            edit(&mut manifest);
            **body = serde_json::to_vec(&manifest).unwrap();
        })
    }

    fn first_file(manifest: &mut Manifest) -> files::FileEntry {
        manifest.skills[0].files["SKILL.md"].clone()
    }

    #[test]
    fn what_pack_wrote_opens() {
        let (_pair, path) = valid();
        let package = Package::open(&path).unwrap();
        assert_eq!(package.manifest.skills.len(), 2);
        for skill in &package.manifest.skills {
            for file in skill.files.values() {
                let body = fs::read(package.file(&file.sha256)).unwrap();
                assert_eq!(hex::encode(Sha256::digest(&body)), file.sha256);
            }
        }
        let unpacked = package.file("");
        drop(package);
        assert!(!unpacked.exists());
    }

    #[test]
    fn a_package_that_could_escape_is_refused() {
        let (_pair, package) = valid();
        for path in [
            "../x",
            "/x",
            "a/../../x",
            "C:/x",
            "a\\..\\x",
            "",
            "a//b",
            "./x",
            "a\0b",
        ] {
            let skill = refused(&package, |m| m.skills[0].path = path.into());
            let file = refused(&package, |m| {
                let entry = first_file(m);
                m.skills[0].files.insert(path.into(), entry);
            });
            for error in [skill, file] {
                assert!(
                    error.contains("unsafe path") || error.contains("backslash"),
                    "{path}: {error}"
                );
            }
        }
    }

    #[test]
    fn reserved_library_folders_are_refused() {
        let (_pair, package) = valid();
        for path in [
            ".git/x",
            ".Skills-Manager/x",
            "a/.replica-work",
            ".\u{17f}kills-manager/x",
            ".s\u{212a}ills-manager/x",
        ] {
            let error = refused(&package, |m| m.skills[0].path = path.into());
            assert!(error.contains("reserved"), "{path}: {error}");
        }
        for path in [".git/config", "sub/.GIT"] {
            let error = refused(&package, |m| {
                let entry = first_file(m);
                m.skills[0].files.insert(path.into(), entry);
            });
            assert!(error.contains("inside .git"), "{path}: {error}");
        }
    }

    #[test]
    fn an_id_that_is_not_a_plain_name_is_refused() {
        let (_pair, package) = valid();
        for id in ["../state", "", "a.b"] {
            for error in [
                refused(&package, |m| m.source.id = id.into()),
                refused(&package, |m| m.skills[0].id = id.into()),
                refused(&package, |m| m.presets[0].id = id.into()),
            ] {
                assert!(error.contains("bad id"), "{id}: {error}");
            }
        }
    }

    #[test]
    fn a_file_that_does_not_match_its_hash_is_refused() {
        let (_pair, package) = valid();
        let name = format!("files/{}", hex::encode(Sha256::digest("same")));
        let error = refused_entries(&package, |entries| {
            *entries.get_mut(&name).unwrap() = b"other".to_vec();
        });
        assert!(error.contains("does not match"), "{error}");
        for sha256 in ["../x".to_string(), "A".repeat(64), "a".repeat(63)] {
            let error = refused(&package, |m| {
                m.skills[0].files.get_mut("SKILL.md").unwrap().sha256 = sha256.clone();
            });
            assert!(error.contains("bad sha256"), "{sha256}: {error}");
        }
    }

    #[test]
    fn a_missing_file_is_refused() {
        let (_pair, package) = valid();
        let name = format!("files/{}", hex::encode(Sha256::digest("same")));
        let error = refused_entries(&package, |entries| {
            entries.remove(&name).unwrap();
        });
        assert!(error.contains("missing"), "{error}");
    }

    #[test]
    fn an_entry_the_manifest_does_not_name_is_refused() {
        let (_pair, package) = valid();
        let unnamed = format!("files/{}", hex::encode(Sha256::digest("x")));
        for name in [unnamed.as_str(), "extra", "files/../x"] {
            let error = refused_entries(&package, |entries| {
                entries.insert(name.into(), b"x".to_vec());
            });
            assert!(error.contains("unexpected entry"), "{name}: {error}");
        }
    }

    #[test]
    fn an_oversized_manifest_is_refused() {
        let (_pair, package) = valid();
        let error = refused_entries(&package, |entries| {
            let body = entries.get_mut("manifest.json").unwrap();
            body.resize(MAX_MANIFEST as usize + 1, b' ');
        });
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn duplicate_skill_paths_or_ids_are_refused() {
        let (_pair, package) = valid();
        let error = refused(&package, |m| m.skills[1].path = "ONE".into());
        assert!(error.contains("path used twice"), "{error}");
        let error = refused(&package, |m| m.skills[1].path = "One/two".into());
        assert!(error.contains("inside another skill"), "{error}");
        let error = refused(&package, |m| m.skills[1].id = m.skills[0].id.clone());
        assert!(error.contains("skill id used twice"), "{error}");
        let error = refused(&package, |m| {
            m.presets.push(m.presets[0].clone());
            m.presets.last_mut().unwrap().name = "other".into();
        });
        assert!(error.contains("preset id used twice"), "{error}");
        let error = refused(&package, |m| {
            m.presets.push(m.presets[0].clone());
            m.presets.last_mut().unwrap().id = "other".into();
        });
        assert!(error.contains("preset name used twice"), "{error}");
        let error = refused(&package, |m| m.presets[0].skills.push("gone".into()));
        assert!(error.contains("unknown skill"), "{error}");
    }

    #[test]
    fn a_path_that_is_both_a_file_and_a_folder_is_refused() {
        let (_pair, package) = valid();
        let error = refused(&package, |m| {
            let entry = first_file(m);
            m.skills[0].files.insert("SKILL.md/x".into(), entry);
        });
        assert!(error.contains("inside a file"), "{error}");
    }

    #[test]
    fn an_empty_skill_list_is_refused() {
        let (_pair, package) = valid();
        let error = refused(&package, |m| m.skills.clear());
        assert!(error.contains("no skills"), "{error}");
        let error = refused(&package, |m| m.skills[0].files.clear());
        assert!(error.contains("no files"), "{error}");
    }

    #[test]
    fn another_protocol_is_refused_with_both_versions() {
        let (_pair, package) = valid();
        // A newer layout: nothing but the version can be relied on.
        let error = refused_entries(&package, |entries| {
            entries.insert("manifest.json".into(), br#"{"protocol":2}"#.to_vec());
        });
        assert!(
            error.contains("protocol 2") && error.contains("protocol 1"),
            "{error}"
        );
    }

    /// A skill with these files and nothing else that matters.
    fn with(files: &[&str]) -> SkillEntry {
        let file = files::FileEntry {
            sha256: "a".repeat(64),
            executable: None,
        };
        SkillEntry {
            id: "i".into(),
            name: "n".into(),
            path: "one".into(),
            enabled: true,
            tags: Vec::new(),
            agents: Vec::new(),
            files: files
                .iter()
                .map(|f| (f.to_string(), file.clone()))
                .collect(),
            source_type: "import".into(),
            source_ref: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
        }
    }

    #[test]
    fn names_a_disk_cannot_store_are_reported() {
        assert!(unsupported(&with(&["aux.md"]), true, true).is_some());
        assert!(unsupported(&with(&["a:b.md"]), true, true).is_some());
        assert!(unsupported(&with(&["a:b.md"]), false, false).is_none());
        let mut colon = with(&["SKILL.md"]);
        colon.path = "a:b".into();
        assert!(unsupported(&colon, true, false).is_some());
        for files in [["A.md", "a.md"], ["D/x", "d/y"], ["A", "a/x"]] {
            assert!(
                unsupported(&with(&files), false, true).is_some(),
                "{files:?}"
            );
            assert!(unsupported(&with(&files), false, false).is_none());
        }
        assert!(unsupported(&with(&["d/x", "d/y"]), true, true).is_none());
        let mut skill = with(&["SKILL.md"]);
        skill.path = "group/nul".into();
        assert!(unsupported(&skill, true, false).is_some());
    }
}
