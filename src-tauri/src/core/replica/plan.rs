//! Every change an apply would make, decided without writing anything.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::files::{same_files, scan, FileMap, IgnoreRules, Scan};
use super::package::{unsupported, Package, PresetEntry, SkillEntry};
use super::state::{self, ReceivedPreset, ReceivedSkill, SourceInfo};
use crate::core::central_repo;
use crate::core::scenario_service::deployment_target;
use crate::core::skill_store::{ScenarioRecord, SkillRecord, SkillStore, SkillTargetRecord};
use crate::core::sync_engine::{self, TargetState};
use crate::core::sync_metadata::{path_key, relative_skill_path, sorted_tags};
use crate::core::tool_adapters::{all_tool_adapters, ToolAdapter};
use crate::core::tool_service::get_disabled_tools;

/// What the user chose to overwrite.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplaceChoice {
    pub all: bool,
    pub names: Vec<String>, // skill or preset name, or skill path
}

impl ReplaceChoice {
    fn chose(&self, names: &[&str]) -> bool {
        self.all || self.names.iter().any(|name| names.contains(&name.as_str()))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Add,
    Update,
    Adopt,
    Unchanged,
    Conflict,
    Replace,
    Delete,
    Unsupported,
}

impl Action {
    /// Whether the source's version ends up on the replica.
    pub(super) fn syncs(&self) -> bool {
        !matches!(
            self,
            Action::Conflict | Action::Delete | Action::Unsupported
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAction {
    Deploy,
    Remove,
    Unavailable,
    Blocked,
}

#[derive(Serialize, Deserialize)]
pub struct ItemStep {
    pub source_id: String,
    pub local_id: String,
    pub name: String,
    pub path: Option<String>, // None for a preset
    pub action: Action,
    pub save_copy: bool,
    pub reason: Option<String>,
}

impl ItemStep {
    /// Whether `--replace` would overwrite what is there.
    pub(super) fn replaceable(&self) -> bool {
        let different = |reason: &String| reason.starts_with("a different ");
        self.action == Action::Conflict && self.reason.as_ref().is_some_and(different)
    }
}

/// The status of a deployment that could not be taken away yet.
pub(super) const LEAVING: &str = "leaving";

#[derive(Serialize, Deserialize)]
pub struct AgentStep {
    /// The skill step it belongs to.
    pub source_id: String,
    /// The skill it concerns: that one, or the local skill that gives way to it.
    pub local_id: String,
    pub skill: String,
    pub agent: String,
    pub path: Option<PathBuf>,
    pub action: AgentAction,
    pub save_copy: bool,
    /// Why a folder that could not be read is blocked.
    pub reason: Option<String>,
}

impl AgentStep {
    /// The step with what was found out about its folder. One that cannot be
    /// read blocks this agent alone.
    fn checked(self, save_copy: Result<bool>) -> Self {
        match save_copy {
            Ok(save_copy) => Self { save_copy, ..self },
            Err(err) => Self {
                action: AgentAction::Blocked,
                reason: Some(format!("{err:#}")),
                ..self
            },
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Plan {
    pub source: SourceInfo,
    pub skills: Vec<ItemStep>,
    pub presets: Vec<ItemStep>,
    pub agents: Vec<AgentStep>,
    /// Source to local id, for every skill that is or stays under the source.
    #[serde(skip)]
    pub(super) members: HashMap<String, String>,
}

/// Reads only. A folder or record that cannot be read is an error.
pub fn build(store: &SkillStore, package: &Package, replace: &ReplaceChoice) -> Result<Plan> {
    let ignores_case = cfg!(any(windows, target_os = "macos"));
    build_for(store, package, replace, cfg!(windows), ignores_case)
}

fn build_for(
    store: &SkillStore,
    package: &Package,
    replace: &ReplaceChoice,
    windows: bool,
    ignores_case: bool,
) -> Result<Plan> {
    let manifest = &package.manifest;
    for name in &replace.names {
        ensure!(
            manifest
                .skills
                .iter()
                .any(|s| &s.name == name || &s.path == name)
                || manifest.presets.iter().any(|p| &p.name == name),
            "nothing in the package is called '{name}'"
        );
    }
    let library = Library::read(store)?;

    let ids: HashSet<&str> = manifest.skills.iter().map(|s| s.id.as_str()).collect();
    let received = own_records(
        &library.skills_received,
        manifest
            .skills
            .iter()
            .map(|s| (s.id.as_str(), path_key(&s.path))),
        |r| (r.source_id.as_str(), path_key(&r.path)),
    );
    let mut skills = Vec::new();
    for entry in &manifest.skills {
        let record = received.get(entry.id.as_str()).copied();
        let unsupported = unsupported(entry, windows, ignores_case);
        skills.push(match unsupported {
            Some(reason) => ItemStep {
                local_id: record.map_or(&entry.id, |r| &r.local_id).clone(),
                reason: Some(reason),
                ..skill_step(entry, Action::Unsupported)
            },
            None => library.plan_skill(entry, record, &manifest.skills, replace)?,
        });
    }

    // The local id of every skill that is, or stays, under the source.
    let members: HashMap<&str, &str> = manifest
        .skills
        .iter()
        .zip(&skills)
        .filter_map(|(entry, step)| {
            let id = entry.id.as_str();
            if step.action.syncs() {
                Some((id, step.local_id.as_str()))
            } else {
                received.get(id).map(|r| (id, r.local_id.as_str()))
            }
        })
        .collect();
    let presets = library.plan_presets(store, &manifest.presets, &members, replace)?;

    let mut agents = Vec::new();
    for (entry, step) in manifest.skills.iter().zip(&skills) {
        if step.action.syncs() {
            let record = received.get(entry.id.as_str()).copied();
            library.plan_agents(entry, &step.local_id, record, &mut agents)?;
            // A local skill that gives way loses its deployments.
            let key = path_key(&entry.path);
            for (at, skill) in &library.skills {
                if *at == key && skill.id != step.local_id {
                    let folder = Path::new(&skill.central_path);
                    let removal = (&*entry.id, &*skill.id, &*skill.name);
                    library.plan_removals(removal, folder, None, &mut agents);
                }
            }
        }
    }

    let taken: HashSet<&str> = received.values().map(|r| r.source_id.as_str()).collect();
    let mut deleted = Vec::new();
    let mut leaving: Vec<&ReceivedSkill> = library
        .skills_received
        .iter()
        .filter(|r| !ids.contains(r.source_id.as_str()) && !taken.contains(r.source_id.as_str()))
        .collect();
    // A folder inside another one goes first.
    leaving.sort_by_key(|r| std::cmp::Reverse(path_key(&r.path).len()));
    for record in leaving {
        let step = library.plan_delete(record, &skills, &deleted)?;
        if step.action == Action::Delete {
            let removal = (&*record.source_id, &*record.local_id, &*step.name);
            let folder = library.root.join(&record.path);
            library.plan_removals(removal, &folder, Some(record), &mut agents);
        }
        deleted.push(step);
    }
    library.block_recorded_folders(&mut agents);
    let members = members
        .into_iter()
        .map(|(id, local_id)| (id.to_string(), local_id.to_string()))
        .collect();
    skills.extend(deleted);

    Ok(Plan {
        source: manifest.source.clone(),
        skills,
        presets,
        agents,
        members,
    })
}

/// Each manifest id's received record. An id without one takes over a record the
/// manifest no longer lists but that holds its path or name: the source deleted
/// that one and made it again.
fn own_records<'a, 'm, R>(
    records: &'a [R],
    manifest: impl Iterator<Item = (&'m str, String)> + Clone,
    key: impl Fn(&R) -> (&str, String),
) -> HashMap<&'m str, &'a R> {
    let ids: HashSet<&str> = manifest.clone().map(|(id, _)| id).collect();
    manifest
        .filter_map(|(id, place)| {
            let record = records.iter().find(|r| key(r).0 == id).or_else(|| {
                records.iter().find(|r| {
                    let (old, held) = key(r);
                    !ids.contains(old) && held == place
                })
            })?;
            Some((id, record))
        })
        .collect()
}

fn skill_step(entry: &SkillEntry, action: Action) -> ItemStep {
    ItemStep {
        source_id: entry.id.clone(),
        local_id: entry.id.clone(),
        name: entry.name.clone(),
        path: Some(entry.path.clone()),
        action,
        save_copy: false,
        reason: None,
    }
}

struct Library {
    root: PathBuf,
    skills: Vec<(String, SkillRecord)>, // by path key
    tags: HashMap<String, Vec<String>>, // by skill id
    skills_received: Vec<ReceivedSkill>,
    targets: Vec<SkillTargetRecord>,
    adapters: Vec<ToolAdapter>,
    disabled: Vec<String>,
}

impl Library {
    fn read(store: &SkillStore) -> Result<Self> {
        Ok(Self {
            root: central_repo::skills_dir(),
            skills: skills_by_path(store)?,
            tags: store.get_tags_map()?,
            skills_received: read_records("skills")?,
            targets: store.get_all_targets()?,
            adapters: all_tool_adapters(store),
            disabled: get_disabled_tools(store),
        })
    }

    fn plan_skill(
        &self,
        entry: &SkillEntry,
        record: Option<&ReceivedSkill>,
        manifest: &[SkillEntry],
        replace: &ReplaceChoice,
    ) -> Result<ItemStep> {
        let key = path_key(&entry.path);
        let occupant = occupant(&self.root, &entry.path)?;
        let own = record.map(|r| r.local_id.as_str());
        let nested = self.skills.iter().any(|(other, skill)| {
            Some(skill.id.as_str()) != own && (inside(other, &key) || inside(&key, other))
        });
        let step = |local_id: &str, action| ItemStep {
            local_id: local_id.to_string(),
            ..skill_step(entry, action)
        };

        let others = || {
            self.skills_received
                .iter()
                .filter(|other| record.map_or(true, |r| r.source_id != other.source_id))
        };
        // Another record holds its path, and all inside or around it, until its
        // own step has run. A row does even while its folder is missing.
        let promised = others().any(|other| {
            let held = path_key(&other.path);
            held == key || inside(&held, &key) || inside(&key, &held)
        });
        let at_path = self.skills.iter().find(|(other, _)| *other == key);
        let taken = at_path.is_some_and(|(_, skill)| own.is_some_and(|id| skill.id != id));

        // What is in the way: the skill at the path, or else the same id.
        let same_id = self.skills.iter().find(|(_, skill)| skill.id == entry.id);
        let there = match (&occupant, record) {
            (None, None) => at_path.or(same_id),
            _ => at_path,
        };
        let local_id = own
            .or(there.map(|(_, skill)| skill.id.as_str()))
            .unwrap_or(&entry.id);
        let Places { home, left } =
            places(&self.root, &self.skills, local_id, record, &entry.path)?;
        for folder in home.iter().chain(&left) {
            let mut held = skills_below(&self.skills, folder, local_id);
            if let Some((_, skill)) = held.find(|(at, _)| *at != key) {
                return Ok(ItemStep {
                    reason: Some(holds_reason(skill)),
                    ..step(local_id, Action::Conflict)
                });
            }
        }
        let left = match &left {
            Some(left) => needs_copy(&self.root.join(left), record)?,
            None => false,
        };

        if let Some(record) = record.filter(|_| !nested && !promised && !taken) {
            match &home {
                None if occupant.is_none() => return Ok(step(&record.local_id, Action::Add)),
                Some(home) if occupant.as_ref().map_or(true, |o| o == home) => {
                    let disk = scanned(&self.root.join(home))?;
                    let incoming = disk
                        .as_ref()
                        .is_some_and(|d| same_files(&d.files, &entry.files));
                    let moved = *home != entry.path;
                    if incoming && !moved {
                        let tags = self.tags.get(&record.local_id);
                        let tags = tags.map(Vec::as_slice).unwrap_or_default();
                        let mut rows = self.skills.iter().map(|(_, skill)| skill);
                        let same = rows
                            .any(|row| row.id == record.local_id && same_skill(row, tags, entry));
                        let action = match record.path == entry.path {
                            // An interrupted move has yet to be recorded.
                            false => Action::Adopt,
                            true if same => Action::Unchanged,
                            true => Action::Update,
                        };
                        return Ok(ItemStep {
                            save_copy: left,
                            ..step(&record.local_id, action)
                        });
                    }
                    // A move takes the folder's own links with it.
                    let edited = moved && disk.as_ref().is_some_and(|d| new_link(d, Some(record)))
                        || disk
                            .as_ref()
                            .is_some_and(|d| collides(&d.kept, &entry.files))
                        || !incoming && !disk.is_some_and(|d| as_received(&d, record));
                    return Ok(ItemStep {
                        save_copy: edited || left,
                        ..step(&record.local_id, Action::Update)
                    });
                }
                _ => {}
            }
        }

        let held = promised
            || there.is_some_and(|(_, skill)| others().any(|other| skill.id == other.local_id));
        let id_in_use = record.is_none()
            && at_path.is_none()
            && same_id.is_some_and(|(at, _)| {
                occupant.is_some()
                    || manifest
                        .iter()
                        .any(|other| other.id != entry.id && path_key(&other.path) == *at)
            });
        let blocked = if nested {
            Some("its path is inside, or around, another skill here")
        } else if held {
            Some("another synced skill is there")
        } else if id_in_use {
            Some("another skill here has its id")
        } else {
            None
        };
        if let Some(reason) = blocked {
            return Ok(ItemStep {
                reason: Some(reason.to_string()),
                ..step(local_id, Action::Conflict)
            });
        }
        if occupant.is_none() && there.map_or(true, |(at, _)| *at == key) && !taken {
            return Ok(step(local_id, Action::Add));
        }
        if let Some(occupant) = &occupant {
            let disk = scanned(&self.root.join(occupant))?;
            if let Some(disk) = disk.filter(|d| same_files(&d.files, &entry.files)) {
                // Adopting can still rename this folder, or give it the ignored
                // files of the received one, which then goes.
                let renamed = *occupant != entry.path && new_link(&disk, record);
                let replaced = match home.filter(|home| home != occupant) {
                    Some(home) => {
                        !disk.kept.is_empty() || needs_copy(&self.root.join(home), record)?
                    }
                    None => false,
                };
                return Ok(ItemStep {
                    save_copy: renamed || replaced,
                    ..step(local_id, Action::Adopt)
                });
            }
        }
        Ok(if replace.chose(&[&entry.name, &entry.path]) {
            ItemStep {
                save_copy: true,
                ..step(local_id, Action::Replace)
            }
        } else {
            ItemStep {
                reason: Some("a different skill is already there".to_string()),
                ..step(local_id, Action::Conflict)
            }
        })
    }

    /// `synced` and `deleted` are the steps that run before this one.
    fn plan_delete(
        &self,
        record: &ReceivedSkill,
        synced: &[ItemStep],
        deleted: &[ItemStep],
    ) -> Result<ItemStep> {
        let key = path_key(&record.path);
        let at = |step: &ItemStep| step.path.as_deref().map(path_key).unwrap_or_default();
        let held =
            skills_below(&self.skills, &record.path, &record.local_id).find(|(inner, skill)| {
                let moves = synced.iter().any(|step| {
                    step.action.syncs() && step.local_id == skill.id && !inside(&at(step), &key)
                });
                let goes = deleted.iter().any(|step| {
                    step.action == Action::Delete && step.local_id == skill.id && at(step) == *inner
                });
                !moves && !goes
            });
        let name = self
            .skills
            .iter()
            .find(|(_, skill)| skill.id == record.local_id)
            .map_or(&record.path, |(_, skill)| &skill.name);
        Ok(ItemStep {
            source_id: record.source_id.clone(),
            local_id: record.local_id.clone(),
            name: name.clone(),
            path: Some(record.path.clone()),
            action: match held {
                Some(_) => Action::Conflict,
                None => Action::Delete,
            },
            save_copy: held.is_none() && needs_copy(&self.root.join(&record.path), Some(record))?,
            reason: held.map(|(_, skill)| holds_reason(skill)),
        })
    }

    fn plan_presets(
        &self,
        store: &SkillStore,
        manifest: &[PresetEntry],
        members: &HashMap<&str, &str>,
        replace: &ReplaceChoice,
    ) -> Result<Vec<ItemStep>> {
        let records: Vec<ReceivedPreset> = read_records("presets")?;
        let local = store
            .get_all_scenarios()?
            .into_iter()
            .map(|preset| Ok((store.get_skill_ids_for_scenario(&preset.id)?, preset)))
            .collect::<Result<Vec<_>>>()?;
        let by_id = |id: &str| local.iter().find(|(_, p)| p.id == id);
        let own = own_records(
            &records,
            manifest.iter().map(|p| (p.id.as_str(), p.name.clone())),
            |r| (r.preset.id.as_str(), r.preset.name.clone()),
        );

        let mut steps = Vec::new();
        for entry in manifest {
            let record = own.get(entry.id.as_str()).copied();
            let current = record.and_then(|r| by_id(&r.local_id));
            let named = local.iter().find(|(_, p)| p.name == entry.name);
            let incoming = PresetEntry {
                skills: entry
                    .skills
                    .iter()
                    .filter_map(|id| members.get(id.as_str()).map(|id| id.to_string()))
                    .collect(),
                ..entry.clone()
            };
            let step = |local_id: &str, action| ItemStep {
                source_id: entry.id.clone(),
                local_id: local_id.to_string(),
                name: entry.name.clone(),
                path: None,
                action,
                save_copy: false,
                reason: None,
            };

            if let Some(record) = record {
                match current {
                    None if named.is_none() => {
                        steps.push(step(&record.local_id, Action::Add));
                        continue;
                    }
                    Some((skills, preset)) if named.map_or(true, |(_, n)| n.id == preset.id) => {
                        steps.push(if same_preset(preset, skills, &incoming) {
                            step(&record.local_id, Action::Unchanged)
                        } else {
                            ItemStep {
                                save_copy: !same_preset(preset, skills, &record.preset),
                                ..step(&record.local_id, Action::Update)
                            }
                        });
                        continue;
                    }
                    _ => {}
                }
            }

            let same_id = match record {
                Some(_) => None,
                None => by_id(&entry.id),
            };
            let there = same_id.or(named);
            let local_id = record
                .map(|r| r.local_id.as_str())
                .or(there.map(|(_, p)| p.id.as_str()))
                .unwrap_or(&entry.id);
            let Some((skills, preset)) = there else {
                steps.push(step(local_id, Action::Add));
                continue;
            };
            let held = records.iter().any(|other| {
                record.map_or(true, |r| r.preset.id != other.preset.id)
                    && preset.id == other.local_id
            });
            let split = same_id.is_some_and(|(_, p)| {
                named.is_some_and(|(_, n)| n.id != p.id)
                    || manifest
                        .iter()
                        .any(|other| other.id != entry.id && other.name == p.name)
            });
            steps.push(if held || split {
                ItemStep {
                    reason: Some("another preset here is in the way".to_string()),
                    ..step(local_id, Action::Conflict)
                }
            } else if preset.name == entry.name
                && (skills.is_empty() || same_preset(preset, skills, &incoming))
            {
                ItemStep {
                    // An empty one can still have a description or icon of its
                    // own. The received preset is left behind for this one.
                    save_copy: preset.description != entry.description
                        || preset.icon != entry.icon
                        || record
                            .zip(current)
                            .is_some_and(|(r, (skills, p))| !same_preset(p, skills, &r.preset)),
                    ..step(local_id, Action::Adopt)
                }
            } else if replace.chose(&[&entry.name]) {
                ItemStep {
                    save_copy: true,
                    ..step(local_id, Action::Replace)
                }
            } else {
                ItemStep {
                    reason: Some("a different preset is already there".to_string()),
                    ..step(local_id, Action::Conflict)
                }
            });
        }

        let ids: HashSet<&str> = manifest.iter().map(|p| p.id.as_str()).collect();
        let taken: HashSet<&str> = own.values().map(|r| r.preset.id.as_str()).collect();
        for record in &records {
            let id = record.preset.id.as_str();
            if ids.contains(id) || taken.contains(id) {
                continue;
            }
            let current = by_id(&record.local_id);
            steps.push(ItemStep {
                source_id: id.to_string(),
                local_id: record.local_id.clone(),
                name: record.preset.name.clone(),
                path: None,
                action: Action::Delete,
                save_copy: current
                    .is_some_and(|(skills, p)| !same_preset(p, skills, &record.preset)),
                reason: None,
            });
        }
        Ok(steps)
    }

    /// The agent changes for a skill that will be synced.
    fn plan_agents(
        &self,
        entry: &SkillEntry,
        local_id: &str,
        record: Option<&ReceivedSkill>,
        steps: &mut Vec<AgentStep>,
    ) -> Result<()> {
        let new = self.root.join(&entry.path);
        let home = match record {
            Some(_) => places(&self.root, &self.skills, local_id, record, &entry.path)?.home,
            None => None,
        };
        // A moved skill leaves its old agent folders for ones with its new name.
        let renamed = record.is_some_and(|r| r.path != entry.path)
            || home.as_ref().is_some_and(|home| *home != entry.path);
        let current = home.map_or(new.clone(), |home| self.root.join(home));
        // Nor does it stay in one that an earlier apply could not take away.
        let mut recorded = self.targets.clone();
        recorded.retain(|row| !renamed && row.status != LEAVING);
        let dir_name = sync_engine::target_dir_name(&new, &entry.name);
        let step = |agent: &str, path, action, save_copy| AgentStep {
            source_id: entry.id.clone(),
            local_id: local_id.to_string(),
            skill: entry.name.clone(),
            agent: agent.to_string(),
            path,
            action,
            save_copy,
            reason: None,
        };

        // A copy has a file where the library has a link of the user's.
        let copied = |target: &Path| {
            let library = scanned(&new).ok().flatten();
            library.is_some_and(|disk| same_files(&disk.files, &entry.files))
                && sync_engine::copy_is_unedited(target, &new, &[]).unwrap_or(false)
        };

        // The change for the agent folder at `target`, if it needs one.
        let decide = |agent: &str, target: &Path| -> Result<Option<(AgentAction, bool)>> {
            let state = sync_engine::classify_target(target, Some(&new))?;
            let named = self.rows_at(target).next().is_some();
            // Unrecorded ignored files are not ours to delete, so they block too.
            let disk = match state {
                TargetState::RealDir => Some(
                    scanned(target)?
                        .with_context(|| format!("cannot read {}", target.display()))?,
                ),
                _ => None,
            };
            let matches = |files: &FileMap| {
                disk.as_ref()
                    .is_some_and(|d| same_files(&d.files, files) && d.links.is_empty())
            };
            // A link's record never lets the deploy replace a real folder.
            let link_record = state == TargetState::RealDir
                && named
                && !self.rows_at(target).any(|row| row.mode == "copy");
            let ours = named
                || matches!(state, TargetState::Absent | TargetState::LinkToSource)
                || (disk.as_ref().is_some_and(|d| d.kept.is_empty())
                    && (matches(&entry.files) || record.is_some_and(|r| matches(&r.files))));
            let in_library = sync_engine::is_library_dir(target, "copy", Some(&new))?;
            if !ours || link_record || in_library {
                return Ok(Some((AgentAction::Blocked, false)));
            }
            let deployed = self.rows_at(target).any(|row| {
                row.skill_id == local_id
                    && row.tool == agent
                    && row.status == "ok"
                    && match state {
                        TargetState::LinkToSource => true,
                        TargetState::RealDir => {
                            row.mode == "copy" && (matches(&entry.files) || copied(target))
                        }
                        _ => false,
                    }
            });
            if deployed {
                return Ok(None);
            }
            let save_copy = self.save_copy(target, &current, record, None)?;
            Ok(Some((AgentAction::Deploy, save_copy)))
        };

        let mut targets = HashMap::new();
        for agent in &entry.agents {
            let adapter = self
                .adapters
                .iter()
                .find(|a| a.key == *agent && a.is_installed() && !self.disabled.contains(&a.key));
            let Some(adapter) = adapter else {
                steps.push(step(agent, None, AgentAction::Unavailable, false));
                continue;
            };
            let target = deployment_target(adapter, &dir_name, local_id, &recorded);
            targets.insert(agent.as_str(), target.clone());
            let (action, save_copy) = match decide(agent, &target) {
                Ok(None) => continue,
                Ok(Some((action, save_copy))) => (action, Ok(save_copy)),
                Err(err) => (AgentAction::Blocked, Err(err)),
            };
            steps.push(step(agent, Some(target), action, false).checked(save_copy));
        }

        for row in self.targets.iter().filter(|row| row.skill_id == local_id) {
            let path = PathBuf::from(&row.target_path);
            // An agent that is off has no new folder, but must not keep the old.
            let moved = targets
                .get(row.tool.as_str())
                .map_or(renamed || row.status == LEAVING, |t| *t != path);
            if moved || !entry.agents.contains(&row.tool) {
                let save_copy = self.save_copy(&path, &current, record, Some(&row.mode));
                let step = step(&row.tool, Some(path), AgentAction::Remove, false);
                steps.push(step.checked(save_copy));
            }
        }
        Ok(())
    }

    /// Blocks a deploy into a folder that another skill's row records, unless
    /// this plan takes that skill out for every agent there.
    fn block_recorded_folders(&self, steps: &mut [AgentStep]) {
        // Nor can an agent get a skill while it cannot lose the old folder: it
        // has one row for each skill.
        let stuck: HashMap<(String, String), Option<String>> = steps
            .iter()
            .filter(|step| step.action == AgentAction::Blocked)
            .map(|step| {
                let key = (step.source_id.clone(), step.agent.clone());
                (key, step.reason.clone())
            })
            .collect();
        for step in steps.iter_mut() {
            let key = (step.source_id.clone(), step.agent.clone());
            if let Some(reason) = stuck
                .get(&key)
                .filter(|_| step.action == AgentAction::Deploy)
            {
                step.action = AgentAction::Blocked;
                step.save_copy = false;
                step.reason = reason.clone();
            }
        }
        let leaving: HashSet<(String, String, PathBuf)> = steps
            .iter()
            .filter(|step| step.action == AgentAction::Remove)
            .filter_map(|step| {
                Some((
                    step.local_id.clone(),
                    step.agent.clone(),
                    step.path.clone()?,
                ))
            })
            .collect();
        for step in steps {
            let Some(path) = &step.path else { continue };
            if step.action != AgentAction::Deploy {
                continue;
            }
            let mut others = self
                .rows_at(path)
                .filter(|row| row.skill_id != step.local_id)
                .peekable();
            if others.peek().is_none() {
                continue;
            }
            // The other skill's own step says whether its copy is saved.
            step.save_copy = false;
            let leaves = |row: &SkillTargetRecord| {
                leaving.contains(&(row.skill_id.clone(), row.tool.clone(), path.clone()))
            };
            if !others.all(leaves) {
                step.action = AgentAction::Blocked;
            }
        }
    }

    /// The agent folders lost by a skill that is deleted or gives way, given as
    /// the source id of the step it belongs to, its local id and its name.
    fn plan_removals(
        &self,
        (source_id, local_id, name): (&str, &str, &str),
        library: &Path,
        record: Option<&ReceivedSkill>,
        steps: &mut Vec<AgentStep>,
    ) {
        for row in self.targets.iter().filter(|row| row.skill_id == local_id) {
            let path = PathBuf::from(&row.target_path);
            let save_copy = self.save_copy(&path, library, record, Some(&row.mode));
            let step = AgentStep {
                source_id: source_id.to_string(),
                local_id: local_id.to_string(),
                skill: name.to_string(),
                agent: row.tool.clone(),
                path: Some(path),
                action: AgentAction::Remove,
                save_copy: false,
                reason: None,
            };
            steps.push(step.checked(save_copy));
        }
    }

    fn rows_at<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a SkillTargetRecord> {
        self.targets
            .iter()
            .filter(move |row| Path::new(&row.target_path) == path)
    }

    /// Whether the agent folder at `target` must be saved before it is touched.
    /// `leaving` is the mode of the row that a removal takes away.
    fn save_copy(
        &self,
        target: &Path,
        library: &Path,
        record: Option<&ReceivedSkill>,
        leaving: Option<&str>,
    ) -> Result<bool> {
        // First, as a link in a folder that cannot be read blocks too. The
        // apply decides the same in `set_aside`, and a removal leaves what is
        // not of the kind that its row says.
        match sync_engine::classify_target(target, Some(library))? {
            TargetState::Absent | TargetState::LinkToSource => return Ok(false),
            TargetState::ForeignLink => {
                return Ok(leaving.map_or(true, |mode| mode == "symlink")
                    && !fs::read_link(target)?.starts_with(&self.root))
            }
            TargetState::RealFile => return Ok(leaving.is_none()),
            TargetState::RealDir => {}
        }
        if !self.rows_at(target).any(|row| row.mode == "copy")
            || sync_engine::copy_is_unedited(target, library, &[])?
        {
            return Ok(false);
        }
        Ok(!scanned(target)?.is_some_and(|disk| {
            record.is_some_and(|r| same_files(&disk.files, &r.files))
                && disk.kept.is_empty()
                && disk.links.is_empty()
        }))
    }
}

/// Every skill with a row, by the key of its path.
pub(super) type SkillRows = Vec<(String, SkillRecord)>;

pub(super) fn skills_by_path(store: &SkillStore) -> Result<SkillRows> {
    let skills = store.get_all_skills()?.into_iter();
    Ok(skills
        .filter_map(|skill| {
            let path = relative_skill_path(&skill.central_path).ok()?;
            Some((path_key(&path), skill))
        })
        .collect())
}

/// The folders a skill has before it is synced, spelled as on disk.
pub(super) struct Places {
    /// Where it lives: its ignored files are the ones to keep.
    pub home: Option<String>,
    /// The received folder, if a stopped apply already moved the skill on.
    pub left: Option<String>,
}

/// The row says where a skill lives, and the record only when that is missing.
pub(super) fn places(
    root: &Path,
    rows: &SkillRows,
    local_id: &str,
    record: Option<&ReceivedSkill>,
    incoming: &str, // the path the package gives it
) -> Result<Places> {
    let on_disk = |path: &str| match exists(&root.join(path))? {
        true => occupant(root, path),
        false => Ok(None),
    };
    let row = rows.iter().find(|(_, skill)| skill.id == local_id);
    let row = row.and_then(|(_, skill)| relative_skill_path(&skill.central_path).ok());
    let mut home = match row {
        Some(path) => on_disk(&path)?,
        None => None,
    };
    let received = record.map(|r| (path_key(&r.path), r)).filter(|(key, _)| {
        let mut others = rows.iter().filter(|(_, skill)| skill.id != local_id);
        !others.any(|(at, _)| at == key)
    });
    let mut left = None;
    if let Some((key, record)) = received {
        match &home {
            None => home = on_disk(&record.path)?,
            Some(home) if home == incoming => {
                let home = path_key(home);
                if home != key && !inside(&home, &key) && !inside(&key, &home) {
                    left = on_disk(&record.path)?;
                }
            }
            _ => {}
        }
    }
    Ok(Places { home, left })
}

/// The other skills whose folders are inside the folder at `path`.
pub(super) fn skills_below<'a>(
    rows: &'a SkillRows,
    path: &str,
    local_id: &'a str,
) -> impl Iterator<Item = &'a (String, SkillRecord)> {
    let outer = path_key(path);
    rows.iter()
        .filter(move |(at, skill)| skill.id != local_id && inside(at, &outer))
}

pub(super) fn holds_reason(inner: &SkillRecord) -> String {
    format!("its folder holds another skill, '{}'", inner.name)
}

/// Whether the folder holds anything that was not received.
fn needs_copy(folder: &Path, record: Option<&ReceivedSkill>) -> Result<bool> {
    Ok(exists(folder)?
        && !scanned(folder)?.is_some_and(|disk| {
            record.is_some_and(|r| as_received(&disk, r)) && disk.kept.is_empty()
        }))
}

pub(super) fn as_received(disk: &Scan, record: &ReceivedSkill) -> bool {
    same_files(&disk.files, &record.files) && disk.links == record.links
}

/// Whether the folder holds a link it did not receive.
fn new_link(disk: &Scan, record: Option<&ReceivedSkill>) -> bool {
    disk.links
        .iter()
        .any(|link| record.map_or(true, |r| !r.links.contains(link)))
}

/// Whether an ignored path is, holds or is inside an incoming one.
pub(super) fn collides(kept: &[String], files: &FileMap) -> bool {
    let kept: Vec<String> = kept.iter().map(|path| path_key(path)).collect();
    files.keys().map(|file| path_key(file)).any(|file| {
        kept.iter()
            .any(|k| *k == file || inside(k, &file) || inside(&file, k))
    })
}

/// Whether the row and its tags say what an apply of `entry` writes. `enabled`
/// is left out: every launch turns it on.
pub(super) fn same_skill(row: &SkillRecord, tags: &[String], entry: &SkillEntry) -> bool {
    row.name == entry.name && same_source(row, entry) && same_tags(tags, entry)
}

pub(super) fn same_source(row: &SkillRecord, entry: &SkillEntry) -> bool {
    row.source_type == entry.source_type
        && row.source_ref == entry.source_ref
        && row.source_subpath == entry.source_subpath
        && row.source_branch == entry.source_branch
        && row.source_revision == entry.source_revision
}

/// Compared as they are stored: trimmed, and each one once.
pub(super) fn same_tags(tags: &[String], entry: &SkillEntry) -> bool {
    sorted_tags(tags) == sorted_tags(&entry.tags)
}

/// Name, description, icon and ordered members, never the sort order.
fn same_preset(local: &ScenarioRecord, skills: &[String], other: &PresetEntry) -> bool {
    local.name == other.name
        && local.description == other.description
        && local.icon == other.icon
        && skills == other.skills
}

/// Whether the path key `inner` is below `outer`.
pub(super) fn inside(inner: &str, outer: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The records in `replica/<kind>/`.
pub(super) fn read_records<T: DeserializeOwned>(kind: &str) -> Result<Vec<T>> {
    let folder = state::dir().join(kind);
    if !exists(&folder)? {
        return Ok(Vec::new());
    }
    let mut paths = fs::read_dir(&folder)
        .and_then(|entries| {
            entries
                .map(|e| Ok(e?.path()))
                .collect::<std::io::Result<Vec<_>>>()
        })
        .with_context(|| format!("cannot read {}", folder.display()))?;
    paths.retain(|path| path.extension().is_some_and(|e| e == "json"));
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let context = || format!("cannot read {}", path.display());
            serde_json::from_slice(&fs::read(&path).with_context(context)?).with_context(context)
        })
        .collect()
}

pub(super) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(false),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// The folder's files, or None for a file or a link that leads to no folder.
pub(super) fn scanned(dir: &Path) -> Result<Option<Scan>> {
    match fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(Some(scan(dir, &IgnoreRules::from_dir(dir)?)?)),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", dir.display())),
    }
}

/// What is on disk at `path`, compared by `path_key` and spelled as on disk.
/// A file where a folder of `path` would go counts.
pub(super) fn occupant(root: &Path, path: &str) -> Result<Option<String>> {
    let mut dir = root.to_path_buf();
    let mut found = Vec::new();
    for part in path.split('/') {
        let context = || format!("cannot read {}", dir.display());
        let mut matched = None;
        for entry in fs::read_dir(&dir).with_context(context)? {
            let Ok(name) = entry.with_context(context)?.file_name().into_string() else {
                continue;
            };
            if name == part {
                matched = Some(name);
                break;
            }
            if path_key(&name) == path_key(part) {
                matched = Some(name);
            }
        }
        let Some(name) = matched else {
            return Ok(None);
        };
        dir.push(&name);
        found.push(name);
        if !dir.is_dir() {
            break;
        }
    }
    Ok(Some(found.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::replica::test_support::{write, Pair};

    fn folder(pair: &Pair, machine: &str, name: &str) -> PathBuf {
        pair.library(machine).join(name)
    }

    /// Records that the replica received its skill `name` as it is now, from
    /// the source's skill of that name, or else from one since deleted.
    fn receive(pair: &Pair, name: &str) {
        let id = pair.on("source", |store| id_of(store, name));
        receive_as(pair, name, &id.unwrap_or_else(|| format!("gone-{name}")));
    }

    fn receive_as(pair: &Pair, name: &str, source_id: &str) {
        pair.on("replica", |store| {
            let disk = scanned(&folder(pair, "replica", name)).unwrap().unwrap();
            let record = ReceivedSkill {
                source_id: source_id.to_string(),
                local_id: id_of(store, name).unwrap(),
                path: name.to_string(),
                files: disk.files,
                links: disk.links,
            };
            let path = state::dir()
                .join("skills")
                .join(format!("{source_id}.json"));
            state::write_json(&path, &record).unwrap();
            // An apply also takes on where the source has it from.
            let mut skill = store.get_skill_by_id(&record.local_id).unwrap().unwrap();
            skill.source_ref = None;
            store.upsert_skill(&skill).unwrap();
        });
    }

    fn id_of(store: &SkillStore, name: &str) -> Option<String> {
        let skills = store.get_all_skills().unwrap();
        skills.into_iter().find(|s| s.name == name).map(|s| s.id)
    }

    fn both(pair: &Pair, name: &str, files: &[(&str, &str)]) -> (String, String) {
        (
            pair.skill("source", name, files),
            pair.skill("replica", name, files),
        )
    }

    fn open(pair: &Pair) -> Package {
        Package::open(&pair.package()).unwrap()
    }

    fn plan_of(pair: &Pair, package: &Package, replace: &ReplaceChoice) -> Plan {
        pair.on("replica", |store| build(store, package, replace).unwrap())
    }

    fn plan(pair: &Pair) -> Plan {
        plan_of(pair, &open(pair), &ReplaceChoice::default())
    }

    fn outcomes<'a>(steps: &'a [ItemStep], name: &str) -> Vec<(&'a Action, bool)> {
        steps
            .iter()
            .filter(|s| s.name == name)
            .map(|s| (&s.action, s.save_copy))
            .collect()
    }

    fn all_replaced() -> ReplaceChoice {
        ReplaceChoice {
            all: true,
            names: Vec::new(),
        }
    }

    #[test]
    fn each_row_of_the_sync_table() {
        use Action::*;
        const V1: &[(&str, &str)] = &[("SKILL.md", "v1"), (".gitignore", ".env\n")];
        type Setup = fn(&Pair);
        fn synced(pair: &Pair) {
            both(pair, "s", V1);
            receive(pair, "s");
        }
        fn change(pair: &Pair, machine: &str) {
            write(&folder(pair, machine, "s"), "SKILL.md", machine);
        }
        fn deleted(pair: &Pair) {
            pair.skill("replica", "s", V1);
            receive(pair, "s");
        }
        fn differing(pair: &Pair) {
            pair.skill("source", "s", V1);
            pair.skill("replica", "s", &[("SKILL.md", "mine")]);
        }
        let rows: [(&str, Setup, bool, Action, bool); 11] = [
            (
                "missing",
                |p| drop(p.skill("source", "s", V1)),
                false,
                Add,
                false,
            ),
            (
                "source changed",
                |p| {
                    synced(p);
                    change(p, "source");
                },
                false,
                Update,
                false,
            ),
            (
                "both changed",
                |p| {
                    synced(p);
                    change(p, "source");
                    change(p, "replica");
                },
                false,
                Update,
                true,
            ),
            (
                "edited",
                |p| {
                    synced(p);
                    change(p, "replica");
                },
                false,
                Update,
                true,
            ),
            ("identical", |p| drop(both(p, "s", V1)), false, Adopt, false),
            ("different", differing, false, Conflict, false),
            ("chosen", differing, true, Replace, true),
            ("deleted", deleted, false, Delete, false),
            (
                "deleted, edited",
                |p| {
                    deleted(p);
                    change(p, "replica");
                },
                false,
                Delete,
                true,
            ),
            (
                "deleted, with .env",
                |p| {
                    deleted(p);
                    write(&folder(p, "replica", "s"), ".env", "secret");
                },
                false,
                Delete,
                true,
            ),
            (
                "folder removed here",
                |p| {
                    synced(p);
                    fs::remove_dir_all(folder(p, "replica", "s")).unwrap();
                },
                false,
                Add,
                false,
            ),
        ];
        for (case, setup, all, action, save_copy) in rows {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            setup(&pair);
            let replace = ReplaceChoice {
                all,
                names: Vec::new(),
            };
            let plan = plan_of(&pair, &open(&pair), &replace);
            assert_eq!(
                outcomes(&plan.skills, "s"),
                [(&action, save_copy)],
                "{case}"
            );
        }
    }

    #[test]
    fn a_never_sent_skill_is_not_in_the_plan() {
        let pair = Pair::new();
        pair.skill("source", "s", &[("SKILL.md", "s")]);
        pair.skill("replica", "mine", &[("SKILL.md", "m")]);
        assert!(outcomes(&plan(&pair).skills, "mine").is_empty());
    }

    #[test]
    fn a_local_env_file_is_not_an_edit() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s"), (".gitignore", ".env\n")]);
        receive(&pair, "s");
        write(&folder(&pair, "replica", "s"), ".env", "secret");
        assert_eq!(
            outcomes(&plan(&pair).skills, "s"),
            [(&Action::Unchanged, false)]
        );
    }

    #[test]
    fn a_disk_that_already_matches_is_unchanged() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "old")]);
        receive(&pair, "s");
        for machine in ["source", "replica"] {
            write(&folder(&pair, machine, "s"), "SKILL.md", "new");
        }
        assert_eq!(
            outcomes(&plan(&pair).skills, "s"),
            [(&Action::Unchanged, false)]
        );
    }

    #[test]
    fn a_renamed_skill_is_an_update_at_its_new_path() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Update, false)]);
        assert_eq!(plan.skills[0].path.as_deref(), Some("t"));
    }

    /// A link to a file outside the skill, which no package sends.
    #[cfg(unix)]
    fn link_in(pair: &Pair, name: &str) {
        let link = folder(pair, "replica", name).join("notes");
        std::os::unix::fs::symlink("/dev/null", link).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_new_link_is_saved_when_its_folder_moves() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        link_in(&pair, "s");
        assert_eq!(
            outcomes(&plan(&pair).skills, "s"),
            [(&Action::Unchanged, false)]
        );
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Update, true)]);
    }

    #[cfg(unix)]
    #[test]
    fn adopting_a_folder_whose_case_changes_saves_its_link() {
        let pair = Pair::new();
        pair.skill("source", "s", &[("SKILL.md", "s")]);
        pair.skill("replica", "S", &[("SKILL.md", "s")]);
        let mut package = open(&pair);
        package.manifest.skills[0].name = "S".into();
        let adopted = |package: &Package| {
            let plan = plan_of(&pair, package, &ReplaceChoice::default());
            outcomes(&plan.skills, "S")[0].1
        };
        assert!(!adopted(&package));
        link_in(&pair, "S");
        assert!(adopted(&package));
    }

    #[test]
    fn adopting_another_folder_saves_an_edited_received_one() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        write(&folder(&pair, "replica", "t"), "SKILL.md", "s");
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let adopted = || plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&adopted().skills, "s"), [(&Action::Adopt, false)]);
        write(&folder(&pair, "replica", "s"), "SKILL.md", "mine");
        assert_eq!(outcomes(&adopted().skills, "s"), [(&Action::Adopt, true)]);
    }

    #[test]
    fn a_renamed_skill_does_not_take_an_occupied_path() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.skill("replica", "t", &[("SKILL.md", "mine")]);
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Conflict, false)]);
    }

    #[test]
    fn a_skill_does_not_move_onto_another_synced_skill() {
        let pair = Pair::new();
        for name in ["s", "t"] {
            both(&pair, name, &[("SKILL.md", name)]);
            receive(&pair, name);
        }
        let mut package = open(&pair);
        for skill in &mut package.manifest.skills {
            skill.path = if skill.name == "s" { "t" } else { "u" }.into();
        }
        let plan = plan_of(&pair, &package, &all_replaced());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Conflict, false)]);
        assert_eq!(outcomes(&plan.skills, "t"), [(&Action::Update, false)]);
    }

    #[test]
    fn a_missing_skill_with_something_at_its_new_path_is_not_added_over_it() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        fs::remove_dir_all(folder(&pair, "replica", "s")).unwrap();
        write(&folder(&pair, "replica", "t"), "SKILL.md", "mine");
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Conflict, false)]);
    }

    // Windows cannot have a file with that name.
    #[cfg(unix)]
    #[test]
    fn an_unsupported_skill_is_skipped_and_never_deleted() {
        let pair = Pair::new();
        let (_, local) = both(&pair, "s", &[("SKILL.md", "s"), ("a:b.md", "x")]);
        receive_as(&pair, "s", "old");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha");
        });
        let package = open(&pair);
        // Once under its received id, once reinstalled under a new one.
        for id in ["old", package.manifest.skills[0].id.as_str()] {
            receive_as(&pair, "s", id);
            let plan = pair.on("replica", |store| {
                build_for(store, &package, &all_replaced(), true, true).unwrap()
            });
            assert_eq!(
                outcomes(&plan.skills, "s"),
                [(&Action::Unsupported, false)],
                "{id}"
            );
            assert_eq!(plan.skills[0].local_id, local);
            assert!(plan.agents.is_empty());
            fs::remove_file(pair.on("replica", |_| {
                state::dir().join("skills").join(format!("{id}.json"))
            }))
            .unwrap();
        }
    }

    #[test]
    fn a_reinstalled_skill_takes_over_the_record_of_the_deleted_one() {
        for (edit, action, save_copy) in [
            (false, Action::Unchanged, false),
            (true, Action::Update, true),
        ] {
            let pair = Pair::new();
            let (_, local) = both(&pair, "s", &[("SKILL.md", "s")]);
            receive_as(&pair, "s", "old");
            if edit {
                write(&folder(&pair, "replica", "s"), "SKILL.md", "mine");
            }
            let plan = plan(&pair);
            assert_eq!(outcomes(&plan.skills, "s"), [(&action, save_copy)]);
            assert_eq!(plan.skills.len(), 1);
            assert_eq!(plan.skills[0].local_id, local);
        }
    }

    #[test]
    fn an_unknown_replace_name_is_an_error() {
        let pair = Pair::new();
        pair.skill("source", "s", &[("SKILL.md", "s")]);
        let package = open(&pair);
        let replace = ReplaceChoice {
            all: false,
            names: vec!["typo".into()],
        };
        pair.on("replica", |store| {
            assert!(build(store, &package, &replace).is_err());
        });
    }

    fn preset(store: &SkillStore, id: &str, name: &str, skills: &[&str]) {
        store
            .insert_scenario(&ScenarioRecord {
                id: id.into(),
                name: name.into(),
                description: None,
                icon: None,
                sort_order: 9,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        for skill in skills {
            store.add_skill_to_scenario(id, skill).unwrap();
        }
        crate::core::sync_metadata::write_all_from_db(store).unwrap();
    }

    fn receive_preset(pair: &Pair, source_id: &str, local_id: &str, name: &str, skills: &[&str]) {
        pair.on("replica", |_| {
            let record = ReceivedPreset {
                local_id: local_id.into(),
                preset: PresetEntry {
                    id: source_id.into(),
                    name: name.into(),
                    description: None,
                    icon: None,
                    sort_order: 0,
                    skills: skills.iter().map(|s| s.to_string()).collect(),
                },
            };
            let path = state::dir()
                .join("presets")
                .join(format!("{source_id}.json"));
            state::write_json(&path, &record).unwrap();
        });
    }

    #[test]
    fn presets_follow_the_table_and_an_empty_one_is_adopted() {
        use Action::*;
        let pair = Pair::new();
        let (source, local) = both(&pair, "s", &[("SKILL.md", "s")]);
        let names = [
            "added",
            "updated",
            "edited",
            "same",
            "adopted",
            "empty",
            "described",
            "drawn",
            "differs",
            "again",
        ];
        pair.on("source", |store| {
            for name in names {
                preset(store, name, name, &[&source]);
            }
        });
        pair.on("replica", |store| {
            preset(store, "l-updated", "updated", &[]);
            preset(store, "l-edited", "edited", &[]);
            preset(store, "l-same", "same", &[&local]);
            preset(store, "l-adopted", "adopted", &[&local]);
            preset(store, "l-empty", "empty", &[]);
            preset(store, "l-described", "described", &[]);
            store
                .update_scenario("l-described", "described", Some("mine"), None)
                .unwrap();
            preset(store, "l-drawn", "drawn", &[]);
            store
                .update_scenario("l-drawn", "drawn", None, Some("star"))
                .unwrap();
            preset(store, "l-differs", "differs", &[&local]);
            store
                .update_scenario("l-differs", "differs", Some("mine"), None)
                .unwrap();
            preset(store, "l-again", "again", &[&local]);
            preset(store, "l-gone", "gone", &[]);
        });
        receive_preset(&pair, "updated", "l-updated", "updated", &[]);
        receive_preset(&pair, "edited", "l-edited", "edited", &[&local]);
        receive_preset(&pair, "same", "l-same", "same", &[&local]);
        receive_preset(&pair, "old-again", "l-again", "again", &[&local]);
        receive_preset(&pair, "gone", "l-gone", "gone", &[]);
        let plan = plan(&pair);
        for (name, action, save_copy) in [
            ("added", Add, false),
            ("updated", Update, false),
            ("edited", Update, true),
            ("same", Unchanged, false),
            ("adopted", Adopt, false),
            ("empty", Adopt, false),
            ("described", Adopt, true),
            ("drawn", Adopt, true),
            ("differs", Conflict, false),
            ("again", Unchanged, false),
            ("gone", Delete, false),
        ] {
            assert_eq!(
                outcomes(&plan.presets, name),
                [(&action, save_copy)],
                "{name}"
            );
        }
    }

    /// Records a copy of `name` in `machine`'s `agent` folder.
    fn deploy(store: &SkillStore, pair: &Pair, machine: &str, name: &str, agent: &str) {
        let target = pair.agent(machine, agent).join(name);
        let library = folder(pair, machine, name);
        for file in scanned(&library).unwrap().unwrap().files.keys() {
            let body = fs::read_to_string(library.join(file)).unwrap();
            write(&target, file, &body);
        }
        record_target(store, name, agent, &target, "copy");
    }

    fn record_target(store: &SkillStore, name: &str, agent: &str, target: &Path, mode: &str) {
        let skill_id = id_of(store, name).unwrap();
        store
            .insert_target(&SkillTargetRecord {
                id: format!("{skill_id}-{agent}"),
                skill_id,
                tool: agent.into(),
                target_path: target.to_string_lossy().into_owned(),
                mode: mode.into(),
                status: "ok".into(),
                synced_at: Some(1),
                last_error: None,
                source_hash: None,
            })
            .unwrap();
    }

    fn agent_outcomes(plan: &Plan) -> Vec<(&str, &str, &AgentAction, bool)> {
        let mut found: Vec<_> = plan
            .agents
            .iter()
            .map(|s| (s.skill.as_str(), s.agent.as_str(), &s.action, s.save_copy))
            .collect();
        found.sort_by_key(|f| (f.0, f.1));
        found
    }

    #[test]
    fn agents_are_deployed_removed_skipped_or_blocked() {
        use AgentAction::*;
        let pair = Pair::new();
        for name in ["new", "removed", "off", "blocked", "deleted"] {
            if name != "deleted" {
                pair.skill("source", name, &[("SKILL.md", name)]);
            }
            pair.skill("replica", name, &[("SKILL.md", name)]);
        }
        receive(&pair, "deleted");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "new", "alpha");
            deploy(store, &pair, "source", "off", "beta");
            deploy(store, &pair, "source", "blocked", "alpha");
        });
        pair.on("replica", |store| {
            deploy(store, &pair, "replica", "removed", "alpha");
            deploy(store, &pair, "replica", "deleted", "alpha");
            store.set_setting("disabled_tools", r#"["beta"]"#).unwrap();
        });
        write(
            &pair.agent("replica", "alpha").join("blocked"),
            "SKILL.md",
            "x",
        );
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [
                ("blocked", "alpha", &Blocked, false),
                ("deleted", "alpha", &Remove, false),
                ("new", "alpha", &Deploy, false),
                ("off", "beta", &Unavailable, false),
                ("removed", "alpha", &Remove, false),
            ]
        );
    }

    #[test]
    fn a_skill_moved_here_leaves_the_agent_folder_with_that_name() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        pair.on("replica", |store| {
            let mut skill = store.get_all_skills().unwrap().remove(0);
            let place = folder(&pair, "replica", "u");
            fs::rename(&skill.central_path, &place).unwrap();
            skill.central_path = place.to_string_lossy().into_owned();
            skill.name = "u".to_string();
            store.upsert_skill(&skill).unwrap();
            crate::core::sync_metadata::write_all_from_db(store).unwrap();
            deploy(store, &pair, "replica", "u", "alpha");
        });
        let agents = plan(&pair).agents;
        let mut found: Vec<_> = agents
            .iter()
            .map(|step| (&step.action, step.path.clone().unwrap()))
            .collect();
        found.sort_by_key(|(_, path)| path.clone());
        let alpha = pair.agent("replica", "alpha");
        assert_eq!(
            found,
            [
                (&AgentAction::Deploy, alpha.join("s")),
                (&AgentAction::Remove, alpha.join("u")),
            ]
        );
    }

    #[test]
    fn inner_folders_are_deleted_first_and_a_held_one_keeps_its_agents() {
        for inner_received in [true, false] {
            let pair = Pair::new();
            pair.skill("source", "other", &[("SKILL.md", "o")]);
            for name in ["s", "s/inner"] {
                pair.skill("replica", name, &[("SKILL.md", name)]);
            }
            receive_as(&pair, "s", "a");
            if inner_received {
                receive_as(&pair, "s/inner", "b");
            }
            pair.on("replica", |store| {
                deploy(store, &pair, "replica", "s", "alpha")
            });
            let plan = plan(&pair);
            let steps: Vec<_> = plan
                .skills
                .iter()
                .filter(|step| step.name != "other")
                .map(|step| (step.name.as_str(), &step.action))
                .collect();
            if inner_received {
                let both = [("s/inner", &Action::Delete), ("s", &Action::Delete)];
                assert_eq!(steps, both);
                assert_eq!(plan.agents.len(), 1);
            } else {
                assert_eq!(steps, [("s", &Action::Conflict)]);
                assert!(plan.agents.is_empty());
            }
        }
    }

    #[test]
    fn a_folder_left_by_a_stopped_move_is_saved_if_edited() {
        for edited in [false, true] {
            let pair = Pair::new();
            pair.skill("source", "t", &[("SKILL.md", "s")]);
            pair.skill("replica", "s", &[("SKILL.md", "s")]);
            let id = pair.on("source", |store| id_of(store, "t")).unwrap();
            receive_as(&pair, "s", &id);
            pair.on("replica", |store| {
                let mut skill = store.get_all_skills().unwrap().remove(0);
                let place = folder(&pair, "replica", "t");
                write(&place, "SKILL.md", "s");
                skill.central_path = place.to_string_lossy().into_owned();
                store.upsert_skill(&skill).unwrap();
                crate::core::sync_metadata::write_all_from_db(store).unwrap();
            });
            if edited {
                write(&folder(&pair, "replica", "s"), "SKILL.md", "mine");
            }
            let found = plan(&pair);
            assert_eq!(outcomes(&found.skills, "t"), [(&Action::Adopt, edited)]);
        }
    }

    #[test]
    fn an_edited_agent_copy_is_saved() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s"), (".gitignore", ".env\n")]);
        receive(&pair, "s");
        for machine in ["source", "replica"] {
            pair.on(machine, |store| deploy(store, &pair, machine, "s", "alpha"));
        }
        assert!(plan(&pair).agents.is_empty());
        write(
            &pair.agent("replica", "alpha").join("s"),
            ".gitignore",
            ".env\nlogs/\n",
        );
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "alpha", &AgentAction::Deploy, true)]
        );
    }

    #[test]
    fn a_skill_does_not_move_onto_the_path_of_a_deleted_one() {
        for s_removed in [false, true] {
            let pair = Pair::new();
            for name in ["s", "t"] {
                both(&pair, name, &[("SKILL.md", name)]);
                receive(&pair, name);
            }
            fs::remove_dir_all(folder(&pair, "replica", "t")).unwrap();
            if s_removed {
                fs::remove_dir_all(folder(&pair, "replica", "s")).unwrap();
            }
            let mut package = open(&pair);
            package.manifest.skills.retain(|skill| skill.name == "s");
            package.manifest.skills[0].path = "t".into();
            let plan = plan_of(&pair, &package, &ReplaceChoice::default());
            assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Conflict, false)]);
            assert_eq!(outcomes(&plan.skills, "t"), [(&Action::Delete, false)]);
        }
    }

    #[test]
    fn adopting_a_preset_saves_the_edited_one() {
        let pair = Pair::new();
        pair.skill("source", "s", &[("SKILL.md", "s")]);
        pair.on("source", |store| preset(store, "p", "new", &[]));
        pair.on("replica", |store| {
            preset(store, "l-old", "old", &[]);
            preset(store, "l-new", "new", &[]);
        });
        receive_preset(&pair, "p", "l-old", "old", &[]);
        assert_eq!(
            outcomes(&plan(&pair).presets, "new"),
            [(&Action::Adopt, false)]
        );
        pair.on("replica", |store| {
            store
                .update_scenario("l-old", "old", Some("mine"), None)
                .unwrap();
            crate::core::sync_metadata::write_all_from_db(store).unwrap();
        });
        assert_eq!(
            outcomes(&plan(&pair).presets, "new"),
            [(&Action::Adopt, true)]
        );
    }

    #[test]
    fn another_skills_record_blocks_an_agent_folder_until_it_leaves() {
        use AgentAction::*;
        let pair = Pair::new();
        pair.skill("source", "s", &[("SKILL.md", "s")]);
        pair.skill("replica", "cat/s", &[("SKILL.md", "s")]);
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let target = pair.agent("replica", "alpha").join("s");
        pair.on("replica", |store| {
            record_target(store, "cat/s", "alpha", &target, "copy")
        });
        // Missing, then holding just what would be deployed.
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "alpha", &Blocked, false)]
        );
        write(&target, "SKILL.md", "s");
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "alpha", &Blocked, false)]
        );
        // Received and since deleted by the source, so the plan removes it.
        receive_as(&pair, "cat/s", "old");
        assert_eq!(
            agent_outcomes(&plan(&pair))
                .iter()
                .map(|f| (f.0, f.2))
                .collect::<Vec<_>>(),
            [("cat/s", &Remove), ("s", &Deploy)]
        );
    }

    #[test]
    fn a_kept_file_in_the_way_of_an_incoming_one_is_saved() {
        for (ignored, kept, incoming) in [
            ("c.json", "c.json", "c.json"),
            ("c.json", "C.json", "c.json"),
            ("d", "d", "d/x"),
            ("d/x", "d/x", "d"),
        ] {
            let pair = Pair::new();
            both(&pair, "s", &[("SKILL.md", "s"), (".gitignore", ignored)]);
            receive(&pair, "s");
            write(&folder(&pair, "replica", "s"), kept, "mine");
            write(&folder(&pair, "source", "s"), ".gitignore", "");
            write(&folder(&pair, "source", "s"), incoming, "theirs");
            assert_eq!(
                outcomes(&plan(&pair).skills, "s"),
                [(&Action::Update, true)],
                "{kept} against {incoming}"
            );
        }
    }

    #[test]
    fn a_kept_file_that_is_not_in_the_way_needs_no_copy() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s"), (".gitignore", ".env\n")]);
        receive(&pair, "s");
        write(&folder(&pair, "replica", "s"), ".env", "secret");
        write(&folder(&pair, "source", "s"), "SKILL.md", "new");
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Update, false)]);
    }

    #[test]
    fn a_skill_whose_folder_is_missing_still_holds_its_path() {
        let pair = Pair::new();
        let (_, local) = both(&pair, "s", &[("SKILL.md", "s")]);
        both(&pair, "r", &[("SKILL.md", "r")]);
        receive(&pair, "r");
        let package = open(&pair);
        let mut moved = open(&pair);
        moved.manifest.skills.retain(|skill| skill.name == "r");
        moved.manifest.skills[0].path = "s".into();
        pair.on("replica", |store| {
            // Removed while the app runs, so the row is still there.
            fs::remove_dir_all(folder(&pair, "replica", "s")).unwrap();
            let plan = |package| build(store, package, &ReplaceChoice::default()).unwrap();
            let added = plan(&package);
            assert_eq!(outcomes(&added.skills, "s"), [(&Action::Add, false)]);
            assert!(added.skills.iter().any(|s| s.local_id == local));
            // A received skill cannot move there either.
            assert_eq!(
                outcomes(&plan(&moved).skills, "r"),
                [(&Action::Conflict, false)]
            );
        });
    }

    #[test]
    fn a_real_folder_under_a_link_record_blocks() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let target = pair.agent("replica", "alpha").join("s");
        write(&target, "SKILL.md", "s");
        pair.on("replica", |store| {
            record_target(store, "s", "alpha", &target, "symlink")
        });
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "alpha", &AgentAction::Blocked, false)]
        );
    }

    #[test]
    fn a_disabled_agent_still_loses_a_skill_it_no_longer_gets() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.on("replica", |store| {
            deploy(store, &pair, "replica", "s", "beta");
            store.set_setting("disabled_tools", r#"["beta"]"#).unwrap();
        });
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "beta", &AgentAction::Remove, false)]
        );
    }

    #[test]
    fn an_unrecorded_copy_with_an_ignored_file_blocks() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s"), (".gitignore", ".env\n")]);
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let target = pair.agent("replica", "alpha").join("s");
        write(&target, "SKILL.md", "s");
        write(&target, ".gitignore", ".env\n");
        let found = |pair: &Pair| agent_outcomes(&plan(pair))[0].2.clone();
        assert_eq!(found(&pair), AgentAction::Deploy);
        write(&target, ".env", "secret");
        assert_eq!(found(&pair), AgentAction::Blocked);
    }

    #[test]
    fn a_skill_cannot_move_inside_another_synced_skills_path() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        both(&pair, "t", &[("SKILL.md", "t")]);
        receive(&pair, "s");
        receive(&pair, "t");
        let mut package = open(&pair);
        package.manifest.skills.retain(|skill| skill.name == "s");
        for path in ["t/s", "t"] {
            // A missing folder loses its row at launch, but keeps its record.
            let gone = folder(&pair, "replica", "t");
            if gone.exists() {
                fs::remove_dir_all(gone).unwrap();
            }
            package.manifest.skills[0].path = path.into();
            let plan = plan_of(&pair, &package, &ReplaceChoice::default());
            assert_eq!(
                outcomes(&plan.skills, "s"),
                [(&Action::Conflict, false)],
                "{path}"
            );
        }
    }

    #[test]
    fn a_replaced_skills_agent_folder_is_taken_over() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.skill("replica", "t", &[("SKILL.md", "t")]);
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let target = pair.agent("replica", "alpha").join("t");
        write(&target, "SKILL.md", "t");
        pair.on("replica", |store| {
            record_target(store, "t", "alpha", &target, "copy")
        });
        let mut package = open(&pair);
        package.manifest.skills[0].path = "t".into();
        let plan = plan_of(&pair, &package, &all_replaced());
        assert_eq!(outcomes(&plan.skills, "s"), [(&Action::Replace, true)]);
        assert_eq!(
            agent_outcomes(&plan),
            [
                ("s", "alpha", &AgentAction::Deploy, false),
                ("t", "alpha", &AgentAction::Remove, false),
            ]
        );
    }

    #[test]
    fn a_shared_folder_stays_blocked_while_one_agent_keeps_the_skill() {
        let pair = Pair::new();
        pair.share_agent_folder();
        both(&pair, "t", &[("SKILL.md", "t")]);
        receive(&pair, "t");
        pair.skill("source", "u", &[("SKILL.md", "other")]);
        pair.on("source", |store| {
            deploy(store, &pair, "source", "t", "beta");
            deploy(store, &pair, "source", "u", "alpha");
        });
        let shared = pair.agent("replica", "alpha").join("t");
        write(&shared, "SKILL.md", "t");
        pair.on("replica", |store| {
            record_target(store, "t", "alpha", &shared, "copy");
            record_target(store, "t", "beta", &shared, "copy");
        });
        // A different skill that deploys under the same folder name.
        let mut package = open(&pair);
        for skill in &mut package.manifest.skills {
            if skill.name == "u" {
                skill.name = "t".into();
                skill.path = "cat/t".into();
            }
        }
        let plan = plan_of(&pair, &package, &ReplaceChoice::default());
        let found: Vec<_> = plan
            .agents
            .iter()
            .filter(|step| step.path.as_ref() == Some(&shared))
            .map(|step| (step.agent.as_str(), &step.action))
            .collect();
        assert!(found.contains(&("alpha", &AgentAction::Remove)));
        assert!(
            found.contains(&("alpha", &AgentAction::Blocked)),
            "{found:?}"
        );
    }

    #[test]
    fn a_skill_leaves_a_folder_its_agent_no_longer_reads() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let old = pair.agent("replica", "before").join("s");
        write(&old, "SKILL.md", "s");
        pair.on("replica", |store| {
            record_target(store, "s", "alpha", &old, "copy")
        });
        let plan = plan(&pair);
        let new = pair.agent("replica", "alpha").join("s");
        let found: Vec<_> = plan.agents.iter().map(|s| (&s.action, &s.path)).collect();
        assert_eq!(
            found,
            [
                (&AgentAction::Deploy, &Some(new)),
                (&AgentAction::Remove, &Some(old)),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_folder_that_is_the_library_blocks() {
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.on("source", |store| {
            deploy(store, &pair, "source", "s", "alpha")
        });
        let agent = pair.agent("replica", "alpha");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(pair.library("replica"), &agent).unwrap();
        assert_eq!(
            agent_outcomes(&plan(&pair)),
            [("s", "alpha", &AgentAction::Blocked, false)]
        );
    }

    #[test]
    fn planning_changes_nothing() {
        fn tree(root: &Path, out: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
            for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
                let entry = entry.unwrap();
                let body = entry
                    .file_type()
                    .is_file()
                    .then(|| fs::read(entry.path()).unwrap());
                out.push((entry.path().to_path_buf(), body));
            }
        }
        let pair = Pair::new();
        both(&pair, "s", &[("SKILL.md", "s")]);
        receive(&pair, "s");
        pair.skill("replica", "gone", &[("SKILL.md", "g")]);
        receive(&pair, "gone");
        pair.skill("source", "new", &[("SKILL.md", "n")]);
        pair.on("source", |store| {
            deploy(store, &pair, "source", "new", "alpha")
        });
        pair.on("replica", |store| preset(store, "p", "p", &[]));
        let package = open(&pair);
        pair.on("replica", |store| {
            let snapshot = || {
                let mut files = Vec::new();
                for root in [
                    central_repo::skills_dir(),
                    state::dir(),
                    pair.agent("replica", "alpha"),
                    pair.agent("replica", "beta"),
                ] {
                    if root.exists() {
                        tree(&root, &mut files);
                    }
                }
                let rows = format!(
                    "{:?}{:?}{:?}",
                    store.get_all_skills().unwrap(),
                    store.get_all_targets().unwrap(),
                    store.get_all_scenarios().unwrap()
                );
                (files, rows)
            };
            let before = snapshot();
            build(store, &package, &all_replaced()).unwrap();
            assert!(before == snapshot());
        });
    }
}
