//! Deployment orchestration shared by `skills-manager-cli` and `sk-tui`:
//! resolving skill / preset / project references, deploying to agents'
//! global directories and to project workspaces, verifying the result and
//! writing the audit log. Moved verbatim from the CLI binary; the CLI's
//! JSON output is built from the report types defined here.

use std::path::Path;

use anyhow::{anyhow, bail};
use serde::Serialize;

use crate::commands::projects as project_cmd;
use crate::core::{
    audit_log::AuditDraft, error::AppError, scenario_service, skill_store::SkillStore, sync_engine,
    tool_adapters, tool_service,
};

#[derive(Debug, Serialize)]
pub struct SkillDeploymentReport {
    pub ok: bool,
    pub action: String,
    pub agents: Vec<String>,
    pub dry_run: bool,
    pub skill_count: usize,
    pub pair_count: usize,
    pub changed_pairs: usize,
    pub skills: Vec<String>,
    /// Paths left in place because they no longer match the deployment we
    /// recorded — someone else's content now lives there (#363).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserved: Vec<String>,
}

struct DeploymentVerification {
    succeeded: std::collections::HashSet<(String, String)>,
    failures: Vec<String>,
    preserved: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PresetDeploymentReport {
    pub ok: bool,
    pub action: String,
    pub preset_id: String,
    pub preset_name: String,
    pub agents: Vec<String>,
    pub dry_run: bool,
    pub skill_count: usize,
    pub pair_count: usize,
    pub changed_pairs: usize,
    /// See [`SkillDeploymentReport::preserved`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserved: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectTargetReport {
    pub skill: String,
    pub agent: String,
    pub shared_by: Vec<String>,
    pub path: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_status: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectDeploymentReport {
    pub ok: bool,
    pub action: String,
    pub dry_run: bool,
    pub project_id: String,
    pub project_path: String,
    pub agents: Vec<String>,
    pub preset: Option<String>,
    pub skill_count: usize,
    pub pair_count: usize,
    pub changed_pairs: usize,
    pub skills: Vec<String>,
    pub targets: Vec<ProjectTargetReport>,
    /// Undeploy only: requested skills with no copy in the selected directories.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_deployed: Vec<String>,
}

pub fn resolve_skill_references(
    store: &SkillStore,
    references: &[String],
) -> anyhow::Result<Vec<crate::core::skill_store::SkillRecord>> {
    if references.is_empty() {
        bail!("no skill ref provided");
    }
    let mut skills = Vec::new();
    for reference in references {
        let skill = resolve_skill(store, reference)?;
        if !skills
            .iter()
            .any(|existing: &crate::core::skill_store::SkillRecord| existing.id == skill.id)
        {
            skills.push(skill);
        }
    }
    Ok(skills)
}

pub fn run_skill_deployment(
    store: &SkillStore,
    references: &[String],
    requested_agents: &[String],
    deploy: bool,
    dry_run: bool,
) -> anyhow::Result<SkillDeploymentReport> {
    let skills = resolve_skill_references(store, references)?;
    if requested_agents.is_empty() {
        bail!("no agent key provided");
    }
    let existing_targets = store.get_all_targets()?;
    let skill_ids: Vec<String> = skills.iter().map(|skill| skill.id.clone()).collect();
    let agent_keys = if deploy {
        select_preset_agents(store, requested_agents, true)?
            .into_iter()
            .map(|agent| agent.key)
            .collect()
    } else {
        select_agent_keys_for_removal(store, requested_agents, &skill_ids, &existing_targets)?
    };
    let pair_count = skills.len() * agent_keys.len();
    // A deployed pair still changes when its recorded mode is not what the
    // `sync_mode` setting asks for now: the deployment rewrites it (a link
    // becomes a copy), so it has to be counted and audited (#654).
    let configured_mode = store.get_setting("sync_mode")?;
    let existing: std::collections::HashSet<(String, String)> = existing_targets
        .iter()
        .filter(|target| {
            !deploy
                || (target.status == "ok"
                    && scenario_service::recorded_mode_satisfies(
                        &target.mode,
                        sync_engine::sync_mode_for_tool(&target.tool, configured_mode.as_deref()),
                    ))
        })
        .map(|target| (target.skill_id.clone(), target.tool.clone()))
        .collect();
    let changed: std::collections::HashSet<(String, String)> = skills
        .iter()
        .flat_map(|skill| {
            agent_keys
                .iter()
                .map(move |agent| (skill.id.clone(), agent.clone()))
        })
        .filter(|pair| {
            let present = existing.contains(pair);
            if deploy {
                !present
            } else {
                present
            }
        })
        .collect();
    let changed_pairs = changed.len();

    let mut preserved: Vec<String> = Vec::new();
    if dry_run && deploy {
        scenario_service::preflight_add_skills_to_tools(store, &skill_ids, &agent_keys)
            .map_err(map_app_err)?;
    } else if !dry_run {
        scenario_service::apply_skills_to_tools(
            store,
            &skill_ids,
            &agent_keys,
            if deploy {
                scenario_service::BatchApplyMode::Add
            } else {
                scenario_service::BatchApplyMode::Remove
            },
        )
        .map_err(map_app_err)?;
        let verification =
            verify_deployment_state(store, &skill_ids, &agent_keys, deploy, &existing_targets)?;
        for skill in &skills {
            for agent in &agent_keys {
                if verification
                    .succeeded
                    .contains(&(skill.id.clone(), agent.clone()))
                    && changed.contains(&(skill.id.clone(), agent.clone()))
                {
                    store.log_audit(
                        AuditDraft::new(if deploy { "deploy" } else { "undeploy" })
                            .skill(skill.id.clone(), skill.name.clone())
                            .tool(agent.clone())
                            .ok(),
                    );
                }
            }
        }
        preserved = verification.preserved.clone();
        if !verification.failures.is_empty() {
            bail!(
                "deployment incomplete: {} pair(s) verified, {} verification issue(s): {}",
                verification.succeeded.len(),
                verification.failures.len(),
                verification.failures.join("; ")
            );
        }
    }

    Ok(SkillDeploymentReport {
        ok: true,
        action: if deploy { "deploy" } else { "undeploy" }.to_string(),
        agents: agent_keys,
        dry_run,
        skill_count: skills.len(),
        pair_count,
        changed_pairs,
        skills: skills.into_iter().map(|skill| skill.name).collect(),
        preserved,
    })
}

fn verify_deployment_state(
    store: &SkillStore,
    skill_ids: &[String],
    agent_keys: &[String],
    deployed: bool,
    previous_targets: &[crate::core::skill_store::SkillTargetRecord],
) -> anyhow::Result<DeploymentVerification> {
    let current_targets = store.get_all_targets()?;
    let mut failures = Vec::new();
    let mut preserved = Vec::new();
    let mut succeeded = std::collections::HashSet::new();

    for skill_id in skill_ids {
        for agent_key in agent_keys {
            let current = current_targets
                .iter()
                .find(|target| target.skill_id == *skill_id && target.tool == *agent_key);
            if deployed {
                match current.filter(|target| target.status == "ok") {
                    Some(target) => {
                        if let Err(error) = std::fs::symlink_metadata(&target.target_path) {
                            failures.push(format!(
                                "{skill_id}@{agent_key}: target is missing ({error})"
                            ));
                        } else {
                            succeeded.insert((skill_id.clone(), agent_key.clone()));
                        }
                    }
                    None => {
                        failures.push(format!("{skill_id}@{agent_key}: target was not created"))
                    }
                }
                continue;
            }

            if current.is_some() {
                failures.push(format!(
                    "{skill_id}@{agent_key}: target record still exists"
                ));
                continue;
            }

            let mut pair_succeeded = true;
            for previous in previous_targets
                .iter()
                .filter(|target| target.skill_id == *skill_id && target.tool == *agent_key)
            {
                let still_referenced = current_targets
                    .iter()
                    .any(|target| target.target_path == previous.target_path);
                if !still_referenced {
                    match std::fs::symlink_metadata(&previous.target_path) {
                        Ok(_) => {
                            // A path that survived undeploy is a failure only
                            // if it is still our deployment. If something else
                            // took it over, keeping it was the correct call and
                            // reporting it as a failure would train users to
                            // ignore the warning (#363).
                            let preserved_deliberately = !sync_engine::matches_recorded_deployment(
                                Path::new(&previous.target_path),
                                &previous.mode,
                            )
                            .unwrap_or(true);
                            if preserved_deliberately {
                                preserved.push(previous.target_path.clone());
                            } else {
                                pair_succeeded = false;
                                failures.push(format!(
                                    "{skill_id}@{agent_key}: target path still exists"
                                ));
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            pair_succeeded = false;
                            failures.push(format!(
                                "{skill_id}@{agent_key}: cannot verify removal ({error})"
                            ));
                        }
                    }
                }
            }
            if pair_succeeded {
                succeeded.insert((skill_id.clone(), agent_key.clone()));
            }
        }
    }

    Ok(DeploymentVerification {
        succeeded,
        failures,
        preserved,
    })
}

pub fn resolve_skill(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<crate::core::skill_store::SkillRecord> {
    let matches: Vec<_> = store
        .get_all_skills()?
        .into_iter()
        .filter(|skill| {
            skill.id == reference
                || skill.name == reference
                || skill.central_path == reference
                || Path::new(&skill.central_path)
                    .file_name()
                    .and_then(|v| v.to_str())
                    == Some(reference)
        })
        .collect();

    match matches.len() {
        1 => Ok(matches.into_iter().next().unwrap()),
        0 => Err(anyhow!("skill not found: {reference}")),
        _ => Err(anyhow!("skill reference is ambiguous: {reference}")),
    }
}

pub fn select_preset_agents(
    store: &SkillStore,
    requested: &[String],
    require_available: bool,
) -> anyhow::Result<Vec<tool_service::ToolInfo>> {
    let infos = tool_service::list_tool_info(store);
    if requested.is_empty() {
        return Ok(infos
            .into_iter()
            .filter(|agent| {
                agent.installed
                    && agent.enabled
                    && matches!(agent.category, tool_adapters::ToolCategory::Coding)
            })
            .collect());
    }

    let mut selected = Vec::new();
    for key in requested {
        let agent = infos
            .iter()
            .find(|agent| agent.key == *key)
            .ok_or_else(|| anyhow!("unknown agent: {key}"))?;
        if require_available && !agent.installed {
            bail!("agent is not installed: {}", agent.display_name);
        }
        if require_available && !agent.enabled {
            bail!("agent is disabled: {}", agent.display_name);
        }
        if !selected
            .iter()
            .any(|existing: &tool_service::ToolInfo| existing.key == agent.key)
        {
            selected.push(agent.clone());
        }
    }
    Ok(selected)
}

pub fn select_agent_keys_for_removal(
    store: &SkillStore,
    requested: &[String],
    skill_ids: &[String],
    existing_targets: &[crate::core::skill_store::SkillTargetRecord],
) -> anyhow::Result<Vec<String>> {
    let deployed_keys: std::collections::HashSet<String> = existing_targets
        .iter()
        .filter(|target| skill_ids.contains(&target.skill_id))
        .map(|target| target.tool.clone())
        .collect();
    if requested.is_empty() {
        let mut keys: Vec<String> = deployed_keys.into_iter().collect();
        keys.sort();
        return Ok(keys);
    }

    let known_keys: std::collections::HashSet<String> = tool_service::list_tool_info(store)
        .into_iter()
        .map(|agent| agent.key)
        .collect();
    let mut selected = Vec::new();
    for key in requested {
        if !known_keys.contains(key) && !deployed_keys.contains(key) {
            bail!("unknown agent: {key}");
        }
        if !selected.contains(key) {
            selected.push(key.clone());
        }
    }
    Ok(selected)
}

pub fn run_preset_deployment(
    store: &SkillStore,
    reference: &str,
    requested_agents: &[String],
    deploy: bool,
    dry_run: bool,
) -> anyhow::Result<PresetDeploymentReport> {
    let preset = resolve_scenario(store, reference)?;
    let skill_ids = store.get_skill_ids_for_scenario(&preset.id)?;
    let existing_targets = store.get_all_targets()?;
    let agent_keys = if deploy {
        select_preset_agents(store, requested_agents, true)?
            .into_iter()
            .map(|agent| agent.key)
            .collect()
    } else {
        select_agent_keys_for_removal(store, requested_agents, &skill_ids, &existing_targets)?
    };
    if deploy && agent_keys.is_empty() {
        bail!("no enabled, installed coding agents found");
    }
    let pair_count = skill_ids.len() * agent_keys.len();
    let existing: std::collections::HashSet<(String, String)> = existing_targets
        .iter()
        .filter(|target| !deploy || target.status == "ok")
        .map(|target| (target.skill_id.clone(), target.tool.clone()))
        .collect();
    let changed: std::collections::HashSet<(String, String)> = skill_ids
        .iter()
        .flat_map(|skill_id| {
            agent_keys
                .iter()
                .map(move |agent| (skill_id.clone(), agent.clone()))
        })
        .filter(|pair| {
            let present = existing.contains(pair);
            if deploy {
                !present
            } else {
                present
            }
        })
        .collect();
    let changed_pairs = changed.len();

    let mut preserved: Vec<String> = Vec::new();
    if dry_run && deploy {
        scenario_service::preflight_add_skills_to_tools(store, &skill_ids, &agent_keys)
            .map_err(map_app_err)?;
    } else if !dry_run {
        scenario_service::apply_skills_to_tools(
            store,
            &skill_ids,
            &agent_keys,
            if deploy {
                scenario_service::BatchApplyMode::Add
            } else {
                scenario_service::BatchApplyMode::Remove
            },
        )
        .map_err(map_app_err)?;
        let verification =
            verify_deployment_state(store, &skill_ids, &agent_keys, deploy, &existing_targets)?;
        for skill_id in &skill_ids {
            let skill = store
                .get_skill_by_id(skill_id)?
                .ok_or_else(|| anyhow!("skill missing"))?;
            for agent in &agent_keys {
                if verification
                    .succeeded
                    .contains(&(skill.id.clone(), agent.clone()))
                    && changed.contains(&(skill.id.clone(), agent.clone()))
                {
                    store.log_audit(
                        AuditDraft::new(if deploy {
                            "deploy_preset"
                        } else {
                            "undeploy_preset"
                        })
                        .skill(skill.id.clone(), skill.name.clone())
                        .tool(agent.clone())
                        .detail(format!("preset={} ({})", preset.name, preset.id))
                        .ok(),
                    );
                }
            }
        }
        preserved = verification.preserved.clone();
        if !verification.failures.is_empty() {
            bail!(
                "deployment incomplete: {} pair(s) verified, {} verification issue(s): {}",
                verification.succeeded.len(),
                verification.failures.len(),
                verification.failures.join("; ")
            );
        }
    }

    Ok(PresetDeploymentReport {
        ok: true,
        action: if deploy { "deploy" } else { "undeploy" }.to_string(),
        preset_id: preset.id,
        preset_name: preset.name,
        agents: agent_keys,
        dry_run,
        skill_count: skill_ids.len(),
        pair_count,
        changed_pairs,
        preserved,
    })
}

pub fn resolve_scenario(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<crate::core::skill_store::ScenarioRecord> {
    let scenarios = store.get_all_scenarios()?;
    if reference == "current" {
        let active = store
            .get_active_scenario_id()?
            .ok_or_else(|| anyhow!("no active preset"))?;
        return scenarios
            .into_iter()
            .find(|scenario| scenario.id == active)
            .ok_or_else(|| anyhow!("active preset not found"));
    }
    let matches: Vec<_> = scenarios
        .into_iter()
        .filter(|s| s.id == reference || s.name == reference)
        .collect();
    match matches.len() {
        1 => Ok(matches.into_iter().next().unwrap()),
        0 => Err(anyhow!("preset not found: {reference}")),
        _ => Err(anyhow!("preset reference is ambiguous: {reference}")),
    }
}

/// Resolve `<project>`: id, then path (compared canonicalized, so `.` and
/// trailing slashes work), then exact name. A path that is a directory but
/// not registered gets told how to register it.
pub fn resolve_project(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<crate::core::skill_store::ProjectRecord> {
    let projects = store.get_all_projects()?;
    if let Some(project) = projects.iter().find(|project| project.id == reference) {
        return Ok(project.clone());
    }

    let canonical = dunce::canonicalize(reference).ok();
    if let Some(project) = projects.iter().find(|project| {
        project.path == reference
            || canonical.as_ref().is_some_and(|canonical| {
                dunce::canonicalize(&project.path).is_ok_and(|path| &path == canonical)
            })
    }) {
        return Ok(project.clone());
    }

    let by_name: Vec<_> = projects.iter().filter(|project| project.name == reference).collect();
    match by_name.as_slice() {
        [project] => Ok((*project).clone()),
        [] => match canonical.filter(|path| path.is_dir()) {
            Some(path) => bail!(
                "project not registered: {}; run `projects add {}` first",
                path.display(),
                path.display()
            ),
            None => bail!("project not found: {reference}; run `projects list` to see registered projects"),
        },
        candidates => bail!(
            "project name is ambiguous: {reference}; use an id or path. Candidates: {}",
            candidates
                .iter()
                .map(|project| format!("{} (id: {}, path: {})", project.name, project.id, project.path))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    }
}

/// Library skill ids from explicit refs, or a preset's current members.
pub fn project_skill_selection(
    store: &SkillStore,
    references: &[String],
    preset: Option<&str>,
) -> anyhow::Result<(Vec<crate::core::skill_store::SkillRecord>, Option<String>)> {
    match preset {
        Some(preset) => {
            let scenario = resolve_scenario(store, preset)?;
            let skills = store.get_skills_for_scenario(&scenario.id)?;
            if skills.is_empty() {
                bail!("preset has no skills: {}", scenario.name);
            }
            Ok((skills, Some(scenario.name)))
        }
        None => Ok((resolve_skill_references(store, references)?, None)),
    }
}

fn dedup_keys(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in keys {
        if !out.contains(key) {
            out.push(key.clone());
        }
    }
    out
}

pub fn deploy_to_project(
    store: &SkillStore,
    reference: &str,
    references: &[String],
    preset: Option<&str>,
    agents: &[String],
    dry_run: bool,
) -> anyhow::Result<ProjectDeploymentReport> {
    deploy_to_project_with(
        store,
        reference,
        references,
        preset,
        agents,
        dry_run,
        project_cmd::ProjectDeployOptions::default(),
    )
}

/// [`deploy_to_project`] with options for the agent check of the plan. The
/// CLI and the app use the default; sk-tui relaxes it for `.agents/skills`.
pub fn deploy_to_project_with(
    store: &SkillStore,
    reference: &str,
    references: &[String],
    preset: Option<&str>,
    agents: &[String],
    dry_run: bool,
    opts: project_cmd::ProjectDeployOptions,
) -> anyhow::Result<ProjectDeploymentReport> {
    let record = resolve_project(store, reference)?;
    let (skills, preset_name) = project_skill_selection(store, references, preset)?;
    let skill_ids: Vec<String> = skills.iter().map(|skill| skill.id.clone()).collect();
    let agents = dedup_keys(agents);

    let plan = project_cmd::plan_project_deploy_with(store, &record.id, &skill_ids, &agents, opts)
        .map_err(map_app_err)?;
    if let Some(conflict) = project_cmd::project_deploy_conflicts(&plan) {
        return Err(map_app_err(conflict));
    }
    if !dry_run {
        project_cmd::apply_project_deploy(store, &plan).map_err(map_app_err)?;
    }

    let mut targets = Vec::new();
    for target in &plan {
        let created = target.state == project_cmd::ProjectDeployState::Create;
        if created && !dry_run {
            if std::fs::symlink_metadata(&target.path).is_err() {
                bail!("deployment incomplete: {} was not written", target.path);
            }
            store.log_audit(
                AuditDraft::new("deploy")
                    .skill(target.skill_id.clone(), target.skill.clone())
                    .tool(target.agent.clone())
                    .detail(format!("project {}", record.path))
                    .ok(),
            );
        }
        targets.push(ProjectTargetReport {
            skill: target.skill.clone(),
            agent: target.agent.clone(),
            shared_by: target.shared_by.clone(),
            path: target.path.clone(),
            result: match (created, dry_run) {
                (true, true) => "would_create",
                (true, false) => "created",
                (false, _) => "already_deployed",
            }
            .to_string(),
            sync_status: target.sync_status.clone(),
        });
    }

    Ok(ProjectDeploymentReport {
        ok: true,
        action: "deploy".to_string(),
        dry_run,
        project_id: record.id,
        project_path: record.path,
        agents,
        preset: preset_name,
        skill_count: skills.len(),
        pair_count: plan.len(),
        changed_pairs: targets.iter().filter(|t| t.result != "already_deployed").count(),
        skills: skills.into_iter().map(|skill| skill.name).collect(),
        targets,
        not_deployed: Vec::new(),
    })
}

pub fn undeploy_from_project(
    store: &SkillStore,
    reference: &str,
    references: &[String],
    preset: Option<&str>,
    agents: &[String],
    force: bool,
    dry_run: bool,
) -> anyhow::Result<ProjectDeploymentReport> {
    let record = resolve_project(store, reference)?;
    let (skills, preset_name) = project_skill_selection(store, references, preset)?;
    let skill_ids: Vec<String> = skills.iter().map(|skill| skill.id.clone()).collect();
    let agents = dedup_keys(agents);

    let plan = project_cmd::plan_project_undeploy(store, &record.id, &skill_ids, &agents)
        .map_err(map_app_err)?;
    if !force {
        if let Some(conflict) = project_cmd::project_removal_conflicts(&plan) {
            return Err(map_app_err(conflict));
        }
    }

    let mut targets = Vec::new();
    for target in &plan {
        if !dry_run {
            // The planned path, not a lookup by name: the enabled and
            // disabled slots can hold different things.
            project_cmd::remove_planned_project_copy(store, &record.id, target, force)
                .map_err(map_app_err)?;
            store.log_audit(
                AuditDraft::new("undeploy")
                    .skill(target.skill_id.clone(), target.skill.clone())
                    .tool(target.agent.clone())
                    .detail(format!("project {}", record.path))
                    .ok(),
            );
        }
        targets.push(ProjectTargetReport {
            skill: target.skill.clone(),
            agent: target.agent.clone(),
            shared_by: target.shared_by.clone(),
            path: target.path.clone(),
            result: if dry_run { "would_remove" } else { "removed" }.to_string(),
            sync_status: Some(target.sync_status.clone()),
        });
    }
    let not_deployed = skills
        .iter()
        .filter(|skill| !plan.iter().any(|target| target.skill_id == skill.id))
        .map(|skill| skill.name.clone())
        .collect();

    Ok(ProjectDeploymentReport {
        ok: true,
        action: "undeploy".to_string(),
        dry_run,
        project_id: record.id,
        project_path: record.path,
        agents,
        preset: preset_name,
        skill_count: skills.len(),
        pair_count: targets.len(),
        changed_pairs: targets.len(),
        skills: skills.into_iter().map(|skill| skill.name).collect(),
        targets,
        not_deployed,
    })
}

fn map_app_err(e: AppError) -> anyhow::Error {
    anyhow::Error::new(e)
}
