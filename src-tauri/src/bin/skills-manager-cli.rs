use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use anyhow::{Context, anyhow, bail};
use app_lib::commands::{
    git_backup as git_cmd, new_repo_skills, presets as preset_cmd, projects as project_cmd, skills as cmd,
    tools as tool_cmd,
};
use app_lib::core::replica::{
    apply::{self as replica_apply, Failure},
    package as replica_package,
    plan::ReplaceChoice,
    remote as replica_remote, state as replica_state,
};
use app_lib::core::{
    app_state, audit_log::AuditDraft, central_repo, error::AppError, git_backup, git_fetcher,
    installer, merge, path_guard, repo_lock::RepoLock, scanner, scenario_service, skill_metadata,
    skill_store::SkillStore, skillssh_api, sync_engine, sync_metadata, tool_adapters, tool_service,
    well_known,
};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;

/// Manage the Skills Manager library and what each agent can see.
///
/// Three states are separate. Library: `skills install` and `skills remove`
/// decide what Skills Manager owns. Preset membership: `presets add-skill` and
/// `presets remove-skill` group library skills and touch no agent. Deployment:
/// `skills deploy` / `undeploy` and `presets deploy` / `undeploy` decide what
/// an agent can see. Installing a skill does not deploy it. Copies inside one
/// repository are separate again, see `projects`.
///
/// Output is JSON. With --json it is compact, and a failure is one JSON object
/// on stderr with `ok: false`, `code` and `message`. Exit codes: 0 success,
/// 1 failure, 2 invalid arguments.
///
/// Code TARGET_CONFLICT means the command refused to touch files that are not
/// ours or that were edited; `details.conflicts` lists each `path` with the
/// `reason`. Nothing was changed, except by the legacy `skills sync` and
/// `presets apply`, which do the rest first. Tell the user the paths. --force,
/// --shared and moving or deleting those files are the user's decision.
///
/// `<command> --help` describes that command's result fields and refusals.
//
// This text is the contract agents work from: it ships with the binary, so it
// cannot describe another version. Keep it here rather than in the
// `manage-skills` skill, which people install and update separately.
#[derive(Parser, Debug)]
#[command(name = "skills-manager-cli", version)]
struct Cli {
    /// Compact JSON on stdout, and errors as JSON on stderr
    #[arg(long, global = true)]
    json: bool,
    /// Use another library folder instead of the configured one
    #[arg(long, global = true)]
    skills_root: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Where the library is, and how much it holds
    Repo(RepoArgs),
    /// The agents skills can be deployed to, and their keys
    #[command(name = "agents", visible_alias = "tools")]
    Tools(ToolsArgs),
    /// Library skills: install, update, deploy, organize
    Skills(SkillsArgs),
    /// Reusable groups of library skills
    #[command(alias = "scenarios")]
    Presets(PresetArgs),
    /// Git backup of the library
    Git(GitArgs),
    /// Skills inside one repository's own agent directories
    ///
    /// A project must be registered (`projects add`) before any other command
    /// touches it. PROJECT is its id, its path (any spelling, `.` included) or
    /// its exact name.
    ///
    /// These copies are not deployments: `skills status` and `deployed_to`
    /// never show them, `projects show` does. Not available with
    /// --skills-root. When the project's folder is gone (`path_exists: false`)
    /// `deploy`, `undeploy` and `import` are refused; `remove` still works.
    Projects(ProjectsArgs),
    /// Copy this library to other machines
    Replicas(ReplicasArgs),
    /// Make this library a copy of another machine's (its source)
    Replica(ReplicaArgs),
}

#[derive(Args, Debug)]
struct ReplicasArgs {
    #[command(subcommand)]
    command: ReplicasCommand,
}

#[derive(Subcommand, Debug)]
enum ReplicasCommand {
    /// Write the whole library to a package file for `replica apply`
    ///
    /// Result: `path`, `skills` and `presets` (counts), `skipped_links` (links
    /// that were not packed). Files a skill's .gitignore excludes stay here.
    /// An existing file at OUT is overwritten.
    /// Refused on a replica and for an empty library.
    Pack { out: PathBuf },
    /// Add a machine reached over SSH, and preview its first sync
    ///
    /// TARGET is what `ssh` takes, such as `me@vps`. SSH must get in without a
    /// password, and Skills Manager's CLI must be installed there. Nothing is
    /// synced yet: run `replicas sync NAME` next.
    ///
    /// Result: as `replicas sync --dry-run`.
    Add {
        target: String,
        /// What to call it here. Default: the host in TARGET
        #[arg(long)]
        name: Option<String>,
        /// The command that starts the CLI there. Default: the usual places
        #[arg(long)]
        cli: Option<String>,
    },
    /// List the replicas. Read-only, connects to none
    ///
    /// Result: an array of `name`, `target`, `cli`, `last_synced_at` (Unix ms,
    /// null before the first sync), `last_error` (null if the last sync went
    /// well), `differing` (names left alone there, which --replace overwrites).
    List,
    /// Make a replica the same as this library
    ///
    /// Sends only the skills that differ. Result: `name`, `skipped_links`, and
    /// the fields of `replica apply` there. If `failed` is not empty the exit
    /// code is 1, and the other items stay applied.
    Sync {
        name: String,
        /// Report what would happen and change nothing
        #[arg(long)]
        dry_run: bool,
        /// As for `replica apply`. The user's decision: ask first
        #[arg(long, value_name = "NAME")]
        replace: Vec<String>,
        /// As for `replica apply`. The user's decision: ask first
        #[arg(long, conflicts_with = "replace")]
        replace_all: bool,
    },
    /// Stop syncing a replica. Nothing changes on that machine
    ///
    /// To resume Git sync there, run `replica leave` on it.
    Remove { name: String },
}

#[derive(Args, Debug)]
struct ReplicaArgs {
    #[command(subcommand)]
    command: ReplicaCommand,
}

#[derive(Subcommand, Debug)]
enum ReplicaCommand {
    /// Apply a package from `replicas pack`. Preview with --dry-run first
    ///
    /// The first apply makes this library a replica of the package's source.
    /// Refused for another source's package, on the source itself, for a
    /// damaged package, and for a --replace name that matches nothing in the
    /// package: exit 1, nothing changed apart from finishing a stopped apply.
    ///
    /// Result: `dry_run`, `source`, `skills`, `presets`, `agents`, `saved_to`,
    /// `git_paused` (true while Git sync and `git pull` are off), `failed`
    /// (`name`, `message`). If `failed` is not empty the report is still printed, the
    /// other items stay applied, and the exit code is 1.
    ///
    /// `action` of a skill or preset: add, update (its files, or only its name,
    /// tags, source or members), replace, delete (the source
    /// no longer has it), adopt (already here, now synced), unchanged, conflict
    /// (left alone, see `reason`), unsupported (this system cannot store it).
    ///
    /// `agents` lists only what differs. `action`: deploy, remove, unavailable
    /// (agent missing or disabled here), blocked (the folder is left alone; one
    /// that cannot be read has a `reason`, and the other agents go on).
    /// `remove` drops only the record when the item there is not ours, or
    /// another record still uses it.
    /// `source_id` is that of the skill step it belongs to, `local_id` the
    /// skill concerned: that one, or a local skill that gives way to it.
    ///
    /// `save_copy`: what is there is saved before it is touched, under
    /// `saved_to` (null when nothing was saved). Saved copies are never deleted.
    Apply {
        /// The package, or `-` to read it from stdin
        package: PathBuf,
        /// Report what would happen and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Overwrite a conflict whose `reason` is "a different skill (or
        /// preset) is already there", saving a copy first. NAME is a skill's
        /// name or path, or a preset's name; a skill and a preset that share it
        /// are both replaced. Other conflicts stay. Repeatable. The user's
        /// decision: ask first
        #[arg(long, value_name = "NAME")]
        replace: Vec<String>,
        /// --replace for every conflict it can overwrite; the others stay.
        /// The user's decision: ask first
        #[arg(long, conflicts_with = "replace")]
        replace_all: bool,
    },
    /// Whether this library is a replica, and of what. Read-only
    ///
    /// Result: `protocol`, `source` (null if not a replica), `last_applied_at`
    /// (Unix ms of the last apply that changed something), `skills` (number
    /// synced), `edited` (names of synced skills changed here), `saved_copies`
    /// (their folder, or null), `git_paused` (true while Git sync and `git
    /// pull` are off).
    Status {
        /// Add `files`: each library skill's files and their hashes, by path
        #[arg(long)]
        files: bool,
    },
    /// Stop being a replica and allow Git sync again
    ///
    /// Skills, presets, agent folders and saved copies stay, after finishing
    /// what a stopped apply left. Refused if this is not a replica. Result: `left`, `git_paused`, `failed`. A `failed` entry
    /// (exit 1) is an agent folder that could not be put back: its message says
    /// where it was saved. The library has left all the same.
    Leave,
}

#[derive(Args, Debug)]
struct RepoArgs {
    #[command(subcommand)]
    command: RepoCommand,
}

#[derive(Subcommand, Debug)]
enum RepoCommand {
    /// Library paths, skill and preset counts. Read-only
    Status,
    /// Move the library to another folder
    SetPath { path: String },
    /// Move the library back to the default folder
    ResetPath,
}

#[derive(Args, Debug)]
struct ToolsArgs {
    #[command(subcommand)]
    command: ToolsCommand,
}

#[derive(Subcommand, Debug)]
enum ToolsCommand {
    /// Every known agent: key, folder, whether it is installed and enabled
    ///
    /// `key` is what --agent takes. `read_by` names the other agents that read
    /// the same folder. `also_reads` lists the other folders this agent reads;
    /// nothing is deployed into them.
    List,
    /// Make agents available again. Deploys nothing
    Enable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
    /// Make agents unavailable for new deployments. Removes nothing: what is
    /// deployed stays, and `skills undeploy` / `presets undeploy` still work.
    Disable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
    /// Add a custom agent: a skills folder this app does not know by default
    AddCustom {
        /// Unique agent key, e.g. `hermes-work`
        key: String,
        /// Agent skills folder, e.g. `~/.hermes/profiles/work/skills`
        #[arg(long)]
        path: String,
        /// Display name (defaults to the key)
        #[arg(long)]
        name: Option<String>,
        /// Project-relative skills folder, e.g. `.hermes/skills`
        #[arg(long)]
        project_path: Option<String>,
    },
}

#[derive(Args, Debug)]
struct SkillsArgs {
    #[command(subcommand)]
    command: SkillsCommand,
}

#[derive(Subcommand, Debug)]
enum SkillsCommand {
    /// Library skills with their presets, tags, source and deployments
    ///
    /// `deployed_to` is checked on disk: a copy deleted by hand, or left in a
    /// folder the agent no longer reads, is not listed. `enabled` is a legacy
    /// field and says nothing about deployment. `children` names the skills
    /// nested inside a bundle's folder, and is absent when there are none; they
    /// are not library skills, so other commands take the bundle's name. A whole
    /// library is a lot of text, mostly descriptions: filter it, or pick the
    /// fields you need.
    List {
        /// Match in name, description or `children`
        #[arg(long)]
        query: Option<String>,
        /// Repeat to require several
        #[arg(long = "tag", conflicts_with = "untagged")]
        tags: Vec<String>,
        /// Members of this preset (id or name)
        #[arg(long)]
        preset: Option<String>,
        #[arg(long, value_name = "AGENT")]
        deployed_to: Option<String>,
        #[arg(long)]
        untagged: bool,
        /// Skills in no preset
        #[arg(long)]
        no_preset: bool,
        /// Match in source type (git, skillssh, local, …) or source address
        #[arg(long)]
        source: Option<String>,
    },
    /// One skill in full: the `list` fields, its note, files and SKILL.md
    Show {
        /// Skill id, name, directory name or library path
        reference: String,
    },
    /// Copy a library skill to a folder outside the library
    Export {
        reference: String,
        #[arg(long)]
        dest: PathBuf,
        /// Overwrite the destination if it already exists. Without this, an
        /// existing destination is left untouched and the command fails.
        #[arg(long)]
        force: bool,
    },
    /// Add one skill to the library. Deploys nothing by itself
    ///
    /// The reference is read by its form alone. `./`, `../`, `/` or `~/` is a
    /// local path. `://`, `git@` or a `.git` ending is a Git URL; a GitHub
    /// `/tree/<branch>/<path>` URL names a folder in the repository.
    /// `owner/repo`, `owner/repo/skill` and `owner/repo@skill` are looked up
    /// on skills.sh. --local, --git and --skillssh override that.
    ///
    /// A source holding several skills is refused with code
    /// MULTIPLE_SKILLS_FOUND and nothing is installed. `details.candidates`
    /// lists each as `{path, name}`: show the user the names, then install the
    /// chosen ones one at a time as `<repo>/tree/<branch>/<path>` or
    /// `<folder>/<path>`. SKILL_NOT_FOUND means the source has no SKILL.md.
    ///
    /// Make it visible to an agent with `skills deploy`.
    Install {
        /// Local path, Git URL, or owner/repo[@skill] / owner/repo/skill
        reference: String,
        #[arg(long, conflicts_with_all = ["git", "skillssh"])]
        local: bool,
        #[arg(long, conflicts_with_all = ["local", "skillssh"])]
        git: bool,
        #[arg(long, conflicts_with_all = ["local", "git"])]
        skillssh: bool,
        /// Library name, instead of the skill's own
        #[arg(long)]
        name: Option<String>,
        /// Legacy: add to the legacy active preset (an error when there is
        /// none) and deploy to every enabled agent. Prefer `skills deploy`.
        #[arg(long, conflicts_with = "sync_preset")]
        sync: bool,
        /// Add to the given preset (by id or name), active or not, and deploy
        /// to every enabled agent. The install can succeed while a deploy
        /// fails, still with exit code 0: `synced` is true only when every
        /// enabled agent has it, `not_deployed_to` names the others
        #[arg(long, alias = "sync-scenario", value_name = "REF")]
        sync_preset: Option<String>,
    },
    /// Fetch skills again from their source into the library
    ///
    /// Returns one report per skill. `refreshed` is true when the library copy
    /// was written; read `update_status` before calling the others up to date.
    /// `source_gone` means the source no longer has the skill: the local copy
    /// is kept, and naming the skill here looks for it again. `skipped` marks
    /// what --all passes over. A skill that failed carries `error`, the exit
    /// code is 1, and the others stay updated.
    ///
    /// An update replaces the skill's library directory. When that would lose
    /// files there, it is held back: `refreshed: false`, the paths in
    /// `held_back_removals`, and in `held_back_changes` the `kind` of each:
    /// `removed` (the new version does not have it) or `overwritten` (the user
    /// edited it and the new version also has it). Nothing changed and retrying
    /// does not help. Show the user the paths; only the desktop app can go
    /// ahead. Edits are found by fetching the installed version. When that is
    /// not possible, or the skill came from a local folder, they are
    /// overwritten without a word.
    ///
    /// Agents' copies are refreshed too, except edited ones: `kept_copies`
    /// lists those, still on the old version. To replace one, let the user
    /// save their edits first, then `skills undeploy --force` and deploy again.
    ///
    /// `held_back_removals`, `held_back_changes` and `kept_copies` are omitted
    /// when empty.
    Update {
        /// Skill ids, names, directory names or library paths. All of them
        /// are looked up before any is updated
        #[arg(value_name = "REFERENCE")]
        references: Vec<String>,
        /// Every skill that can be refreshed
        #[arg(long)]
        all: bool,
    },
    /// See which skills have an update. Changes no skill
    ///
    /// Returns one report per skill with `update_status`. A skill installed
    /// from a local folder is compared with that folder: `update_available`
    /// means the folder changed, `source_missing` that it is gone. A skill
    /// from a website has nothing to compare with and is `skipped`.
    ///
    /// `new_in_repo` (omitted when empty) lists skill directories its
    /// repository has gained and the library does not have. Tell the user;
    /// install the ones they pick.
    Check {
        /// Skill ids, names, directory names or library paths
        #[arg(value_name = "REFERENCE")]
        references: Vec<String>,
        #[arg(long)]
        all: bool,
        /// Ask the remotes again, even if checked within the hour
        #[arg(long)]
        force: bool,
        /// Use no network: compare only the skills installed from a local
        /// folder. The others are `skipped` and keep the `update_status` of
        /// their last check
        #[arg(long, conflicts_with = "force")]
        offline: bool,
    },
    /// Delete skills from the library and from every agent
    ///
    /// Cannot be undone except by installing again; tags, notes and preset
    /// membership are lost. An agent's copy that was edited stays where it is
    /// and is listed in `kept_copies` (omitted when empty).
    Remove {
        references: Vec<String>,
        /// Required for the deletion itself, with --json too
        #[arg(long, short)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Deprecated compatibility command: use skills deploy.
    #[command(hide = true)]
    Enable {
        references: Vec<String>,
    },
    /// Deprecated compatibility command: use skills undeploy.
    #[command(hide = true)]
    Disable {
        references: Vec<String>,
    },
    /// Deploy library skills to one or more agents' global skill directories
    ///
    /// Safe to repeat. A path that holds something Skills Manager did not put
    /// there is refused with TARGET_CONFLICT, and nothing in the batch is
    /// deployed. The user can have it imported with `skills adopt`, or move it
    /// aside. --dry-run refuses the same way.
    ///
    /// A copy edited in the agent's folder is never overwritten: it counts as
    /// deployed and is listed in `preserved` (omitted when empty). It may be
    /// an old version. To replace it, let the user save their edits first,
    /// then `skills undeploy --force` and deploy again.
    Deploy {
        #[arg(required = true)]
        references: Vec<String>,
        /// Agent key from `agents list`. Repeat for several
        #[arg(long = "agent", alias = "to", value_name = "AGENT", required = true)]
        agents: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Take library skills away from one or more agents. The library keeps them
    ///
    /// Refused with TARGET_CONFLICT, --dry-run included and nothing changed,
    /// in two cases. The agent's copy holds content the library does not have
    /// (it was edited), or could not be compared: --force deletes it. Other
    /// agents read the same folder and would lose the skill too: --shared
    /// removes it for all of them. Either flag is the user's decision; tell
    /// them the path, and which agents, first.
    ///
    /// Works on disabled agents, and on agents that are no longer registered.
    /// `agents` in the report includes those --shared added.
    Undeploy {
        #[arg(required = true)]
        references: Vec<String>,
        /// Agent key from `agents list`. Repeat for several
        #[arg(long = "agent", alias = "from", value_name = "AGENT", required = true)]
        agents: Vec<String>,
        /// Also delete copies that hold content not in the library: edited,
        /// or holding files or links the library copy lacks.
        #[arg(long)]
        force: bool,
        /// Also when other agents read the same folder: the skill is taken
        /// from all of them.
        #[arg(long)]
        shared: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Show preset membership and actual per-agent deployment state.
    Status {
        reference: String,
    },
    /// Legacy: deploy a preset's skills to every enabled agent. Prefer
    /// `presets deploy`.
    ///
    /// Only adds: no other preset's skills are removed and the active preset
    /// is not changed. Unlike `presets deploy`, a refused path does not stop
    /// the rest: the command deploys the others, then fails naming the paths
    /// it left.
    #[command(hide = true)]
    Sync {
        /// Preset id or name (default = the legacy active preset)
        #[arg(long, alias = "scenario")]
        preset: Option<String>,
        /// Tool key (default = all enabled tools)
        #[arg(long)]
        tool: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Search skills.sh
    ///
    /// `install_ref` goes straight into `skills install`. `installs` is how
    /// many people installed it: look at the source of a skill few people use
    /// before installing it.
    Search {
        query: String,
        /// 60 by default, at most 300
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Re-point an installed skill at a git source in place, keeping its id,
    /// tags, preset membership and deployments.
    ///
    /// Use it to make a local skill updatable, or to correct a wrong
    /// repository. Removing and reinstalling would lose all of the above.
    ///
    /// `content_changed` compares the new source with the library copy as it
    /// was recorded; edits made in the library since are not noticed. When it
    /// is false the library copy is left alone. When it is true the command is
    /// refused without --force, which replaces the whole library directory:
    /// files only the library has are deleted, and nothing lists them first.
    /// Leave that to the user.
    SetSource {
        /// Skill ref (id / name / dir basename / central path)
        reference: String,
        /// Git URL or owner/repo, optionally a GitHub tree URL encoding branch and subpath
        #[arg(long = "git-url")]
        git_url: String,
        /// Subpath inside the repo. Pass "" if the skill is at the repo root.
        /// Overrides a subpath encoded in the URL.
        #[arg(long)]
        subpath: Option<String>,
        /// Branch to track. Overrides a branch encoded in the URL.
        #[arg(long)]
        branch: Option<String>,
        /// Replace the whole library directory when the new source's content
        /// differs. Without this, a content difference is refused.
        #[arg(long)]
        force: bool,
        /// Resolve and compare without writing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Bring skills that already sit in an agent's folder into the library
    ///
    /// Skips what the library already has or deployed, so it is safe to
    /// repeat. An adopted skill is `local` and cannot be updated from Git
    /// unless --git-url is given. For a skill already in the library use
    /// `skills set-source` instead. Preview with --dry-run and let the user
    /// confirm the list.
    Adopt {
        /// Agent skill dirs to scan (e.g. ~/.claude/skills), or a single skill dir
        paths: Vec<PathBuf>,
        /// If set, adopt as git source (only with single adoptable skill)
        #[arg(long)]
        git_url: Option<String>,
        /// Subpath inside the git repo where the adopted skill lives. Required
        /// with --git-url when the URL itself does not encode a subpath. Pass
        /// "" if the skill is at the repo root.
        #[arg(long)]
        git_subpath: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Tags on library skills
    Tag(TagArgs),
    /// Read or set your own note on a skill. Notes stay on this device: they
    /// are not written into SKILL.md or the Git backup.
    Note {
        reference: String,
        /// New note text. Omit to read the current note; pass "" to clear it.
        note: Option<String>,
        /// Report what the note would become without saving it.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Args, Debug)]
struct TagArgs {
    #[command(subcommand)]
    command: TagCommand,
}

#[derive(Subcommand, Debug)]
enum TagCommand {
    /// Add tags to a skill
    Add {
        reference: String,
        tags: Vec<String>,
    },
    /// Remove tags from a skill
    Remove {
        reference: String,
        tags: Vec<String>,
    },
    /// Replace all of a skill's tags
    Set {
        reference: String,
        tags: Vec<String>,
    },
    /// Rename a tag on every skill
    Rename {
        old_name: String,
        new_name: String,
    },
    /// Remove a tag from every skill
    Delete {
        name: String,
        /// Required for the deletion itself, with --json too
        #[arg(long, short)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Tags on one skill, or every tag in use
    List {
        reference: Option<String>,
    },
}

#[derive(Args, Debug)]
struct PresetArgs {
    #[command(subcommand)]
    command: PresetCommand,
}

#[derive(Subcommand, Debug)]
enum PresetCommand {
    /// Every preset
    List,
    /// The legacy active preset, or null
    Current,
    /// One preset. For its members use `skills list --preset`
    Show {
        reference: String,
    },
    /// Create an empty preset
    Create {
        name: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        icon: Option<String>,
    },
    /// Change a preset's name, description or icon
    Update {
        reference: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        icon: Option<String>,
    },
    /// Delete a preset. Its skills stay in the library and deployed
    Delete {
        reference: String,
        /// Required for the deletion itself, with --json too
        #[arg(long, short)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Where every enabled agent would get this preset's skills. Read-only
    Preview {
        reference: String,
    },
    /// Legacy exclusive switch: removes the active preset's skills that this
    /// one lacks, deploys this one and makes it active. Prefer deploy/undeploy.
    ///
    /// Does not refuse over an edited copy it removes: the copy stays in the
    /// agent's folder and is no longer tracked.
    #[command(hide = true)]
    Apply {
        reference: String,
    },
    /// Legacy: remove this preset's skills. For the active preset, leaves no
    /// preset active; for another, keeps what the active preset deploys.
    /// Prefer undeploy.
    ///
    /// Does not refuse over an edited copy: the copy stays in the agent's
    /// folder and is no longer tracked.
    #[command(hide = true)]
    Deactivate {
        reference: String,
    },
    /// Deploy a preset's skills, next to whatever else is deployed
    ///
    /// Without --agent: every installed and enabled coding agent. Refusals and
    /// `preserved` work as in `skills deploy`. Skills added to the preset
    /// later are not deployed until you run this again.
    #[command(alias = "activate", alias = "enable", alias = "start", alias = "open")]
    Deploy {
        reference: String,
        #[arg(long = "agent", value_name = "AGENT")]
        agents: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Take a preset's skills away from agents. Its membership stays
    ///
    /// Without --agent: every agent that has them, disabled and unregistered
    /// ones included, without asking about shared folders. Otherwise refusals,
    /// --force and --shared work as in `skills undeploy`.
    #[command(alias = "disable", alias = "stop", alias = "close", alias = "off")]
    Undeploy {
        reference: String,
        #[arg(long = "agent", value_name = "AGENT")]
        agents: Vec<String>,
        /// Also delete copies that hold content not in the library: edited,
        /// or holding files or links the library copy lacks.
        #[arg(long)]
        force: bool,
        /// Also when other agents read the same folder: the skill is taken
        /// from all of them.
        #[arg(long)]
        shared: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// How much of a preset each agent has
    Status {
        reference: String,
        #[arg(long = "agent", value_name = "AGENT")]
        agents: Vec<String>,
    },
    /// Put library skills into a preset. Deploys nothing
    AddSkill {
        preset: String,
        #[arg(required = true)]
        skills: Vec<String>,
    },
    /// Take skills out of a preset. Undeploys nothing
    RemoveSkill {
        preset: String,
        #[arg(required = true)]
        skills: Vec<String>,
    },
}

#[derive(Args, Debug)]
struct ProjectsArgs {
    #[command(subcommand)]
    command: ProjectsCommand,
}

#[derive(Subcommand, Debug)]
enum ProjectsCommand {
    /// List registered project workspaces.
    List,
    /// Show a project's agent directories and the skills found in them.
    ///
    /// Several agents can read one directory: `shared_by` names the others,
    /// and `agent` is the key it is filed under. A skill with `sync_status:
    /// project_only` matches nothing in the library.
    Show {
        project: String,
        /// Only list skills in this agent's project directory.
        #[arg(long = "agent", value_name = "AGENT")]
        agent: Option<String>,
    },
    /// Register a project directory. Creates .claude/skills and
    /// .claude/skills-disabled inside it, as the app does.
    Add {
        path: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// Unregister a project. Its files are not touched.
    Remove {
        project: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// Deploy library skills (or a preset's current skills) into a project.
    /// Refuses the whole batch if any target holds something else.
    ///
    /// Safe to repeat: a target that already holds the skill reports
    /// `already_deployed` with its `sync_status`. Agents must be installed and
    /// enabled.
    #[command(group(clap::ArgGroup::new("what").required(true).args(["skills", "preset"])))]
    Deploy {
        project: String,
        skills: Vec<String>,
        /// Deploy every skill the preset holds now. No lasting link is made.
        #[arg(long, conflicts_with = "skills")]
        preset: Option<String>,
        #[arg(long = "agent", alias = "to", value_name = "AGENT", required = true)]
        agents: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove a library skill's copies from a project. Without --agent, from
    /// every agent directory of the project.
    ///
    /// A skill that exists only in the project is never removed; the user can
    /// delete it in the app. Refused with
    /// TARGET_CONFLICT, --dry-run included and nothing changed, in three
    /// cases. The copy may hold content not in the library: `projects import`
    /// keeps it, --force deletes it. Another installed agent reads the
    /// directory: --shared removes the skill for all of them. The project's
    /// skills folder is a link to the library itself: no flag helps, the user
    /// has to replace that link. Either flag is the user's decision.
    #[command(group(clap::ArgGroup::new("what").required(true).args(["skills", "preset"])))]
    Undeploy {
        project: String,
        skills: Vec<String>,
        #[arg(long, conflicts_with = "skills")]
        preset: Option<String>,
        #[arg(long = "agent", alias = "from", value_name = "AGENT")]
        agents: Vec<String>,
        /// Also remove copies that are not in sync with the library.
        #[arg(long)]
        force: bool,
        /// Also when other agents read the same folder: the skill is taken
        /// from all of them.
        #[arg(long)]
        shared: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Copy a skill from a project into the library. Refuses to overwrite a
    /// differing library copy unless --force.
    ///
    /// `action` is `create`, `overwrite` or `unchanged`. When several agents'
    /// copies of the skill in this project were edited differently, --force
    /// does not help: the user has to pick one by hand.
    Import {
        project: String,
        /// Path under the agent's project skills directory, as `projects show`
        /// reports it in `relative_path`.
        relative_path: String,
        #[arg(long = "agent", value_name = "AGENT", required = true)]
        agent: String,
        /// Overwrite the library copy when its content differs.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Args, Debug)]
struct GitArgs {
    #[command(subcommand)]
    command: GitCommand,
}

#[derive(Subcommand, Debug)]
enum GitCommand {
    /// State of the backup repository. Read-only
    Status,
    /// Make the library a backup repository
    Init,
    /// Restore the library from a backup. Deploys nothing to agents: run
    /// `presets deploy` or `skills deploy` afterwards.
    Clone {
        url: String,
    },
    /// Set the backup remote
    SetRemote {
        url: String,
    },
    /// Merge the backup remote into the library
    Pull,
    /// Push committed changes to the backup remote
    Push,
    /// Commit the library and tag it as a version `git restore` accepts
    Commit {
        #[arg(short, long)]
        message: String,
    },
    /// Saved versions, newest first
    Versions {
        /// 30 by default
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Restore a snapshot of the library. Deploys nothing to agents.
    Restore {
        tag: String,
    },
    /// Remove refs/skills-manager/* that a `git push --mirror`/--all style
    /// operation uploaded to the backup remote. Local sync refs are kept.
    PruneSyncRefs,
}

#[derive(Debug, Serialize)]
struct RepoStatus {
    base_dir: String,
    skills_dir: String,
    db_path: String,
    metadata_dir: String,
    skill_count: usize,
    preset_count: usize,
    active_preset_id: Option<String>,
    /// Set while a move to another location waits for the app to restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_base_dir: Option<String>,
}

#[derive(Debug, Serialize)]
struct SkillSummary {
    id: String,
    name: String,
    description: Option<String>,
    path: String,
    enabled: bool,
    tags: Vec<String>,
    source_type: String,
    source_ref: Option<String>,
    preset_ids: Vec<String>,
    presets: Vec<String>,
    deployed_to: Vec<String>,
    /// Skills nested inside this one's folder. They belong to the bundle and
    /// are not library entries of their own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<String>,
}

#[derive(Debug, Serialize)]
struct AgentMutationReport {
    agent: String,
    enabled: bool,
    changed: bool,
}

#[derive(Debug, Serialize)]
struct SkillAgentStatus {
    key: String,
    display_name: String,
    installed: bool,
    globally_enabled: bool,
    deployed: bool,
    target_path: Option<String>,
}

#[derive(Debug, Serialize)]
struct SkillStatusReport {
    #[serde(flatten)]
    skill: SkillSummary,
    agents: Vec<SkillAgentStatus>,
}

#[derive(Debug, Serialize)]
struct SkillDeploymentReport {
    ok: bool,
    action: String,
    agents: Vec<String>,
    dry_run: bool,
    skill_count: usize,
    pair_count: usize,
    changed_pairs: usize,
    skills: Vec<String>,
    /// Paths left in place: they no longer match the deployment we recorded —
    /// someone else's content now lives there (#363), or the copy was edited —
    /// or a deploy moved the skill to the agent's new directory and the old
    /// copy or link stays (#718).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    preserved: Vec<String>,
}

struct DeploymentVerification {
    succeeded: std::collections::HashSet<(String, String)>,
    failures: Vec<String>,
    preserved: Vec<String>,
}

#[derive(Debug, Serialize)]
struct SkillDetail {
    #[serde(flatten)]
    summary: SkillSummary,
    /// The user's own note ("" when none); see `skills note`.
    note: String,
    skill_file: String,
    files: Vec<String>,
    markdown: String,
}

#[derive(Debug, Serialize)]
struct PresetInfo {
    id: String,
    name: String,
    description: Option<String>,
    icon: Option<String>,
    sort_order: i32,
    skill_count: usize,
    active: bool,
}

#[derive(Debug, Serialize)]
struct PresetAgentStatus {
    key: String,
    display_name: String,
    deployed: usize,
    total: usize,
    status: String,
}

#[derive(Debug, Serialize)]
struct PresetStatusReport {
    preset: PresetInfo,
    agents: Vec<PresetAgentStatus>,
}

#[derive(Debug, Serialize)]
struct PresetDeploymentReport {
    ok: bool,
    action: String,
    preset_id: String,
    preset_name: String,
    agents: Vec<String>,
    dry_run: bool,
    skill_count: usize,
    pair_count: usize,
    changed_pairs: usize,
    /// See [`SkillDeploymentReport::preserved`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    preserved: Vec<String>,
}

#[derive(Debug, Serialize)]
struct PresetDeleteReport {
    ok: bool,
    preset_id: String,
    preset_name: String,
    dry_run: bool,
    deleted: bool,
}

#[derive(Debug, Serialize)]
struct InstallReport {
    ok: bool,
    skill_id: String,
    name: String,
    central_path: String,
    source_type: String,
    /// True only when the skill landed on every enabled agent.
    synced: bool,
    preset_id: Option<String>,
    /// With `--sync`: enabled agents the skill could not be deployed to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_deployed_to: Vec<String>,
}

/// The legacy `held_back_removals` string for one held-back change.
fn describe_pending_removal(p: &cmd::PendingRemoval) -> String {
    format!("library: {}", p.path)
}

#[derive(Debug, Serialize)]
struct UpdateReport {
    update_status: String,
    skill_id: String,
    name: String,
    source_type: String,
    refreshed: bool,
    error: Option<String>,
    /// `--all` passes over a source that has nothing to refresh from (a
    /// website snapshot) instead of failing on it, as `skills check` does.
    skipped: bool,
    /// Present when the update was held back because it would have removed
    /// these paths, or overwritten the user's edits to them (#256). Nothing changed, and the CLI offers no way to
    /// accept: approving means seeing the list, which needs a person, so it
    /// only exists in the app. A bare `refreshed: false` would read as
    /// "already up to date".
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    held_back_removals: Vec<String>,
    /// Structured companion to `held_back_removals`: the same paths, each with
    /// whether it would be removed or overwritten.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    held_back_changes: Vec<cmd::PendingRemoval>,
    /// Present when the library was updated but these agent copies were not:
    /// they were edited, and an update never overwrites that.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    kept_copies: Vec<String>,
}

#[derive(Debug, Serialize)]
struct CheckReport {
    skill_id: String,
    name: String,
    source_type: String,
    update_status: String,
    last_check_error: Option<String>,
    skipped: bool,
    /// Skill directories the repository has added since, not in the library.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    new_in_repo: Vec<String>,
}

#[derive(Debug, Serialize)]
struct RemoveReport {
    ok: bool,
    deleted: usize,
    failed: Vec<String>,
    dry_run: bool,
    /// Agent copies left in place because they were edited.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kept_copies: Vec<String>,
}

#[derive(Debug, Serialize)]
struct DeprecatedEnableReport {
    skill_id: String,
    name: String,
    enabled: bool,
    changed: bool,
    deprecated: bool,
    message: String,
}

#[derive(Debug, Serialize)]
struct SyncReport {
    ok: bool,
    preset_id: String,
    preset_name: String,
    tool: Option<String>,
    dry_run: bool,
    targets: Vec<scenario_service::SyncPreviewTarget>,
}

#[derive(Debug, Serialize)]
struct PresetDeactivateReport {
    ok: bool,
    preset_id: String,
    preset_name: String,
    removed_target_count: usize,
    active_preset_id: Option<String>,
    active_preset_name: Option<String>,
}

#[derive(Debug, Serialize)]
struct SearchHit {
    install_ref: String,
    name: String,
    source: String,
    skill_id: String,
    installs: u64,
    skills_sh_url: String,
}

#[derive(Debug, Serialize)]
struct AdoptCandidate {
    path: String,
    name: String,
    reason: String,
}

#[derive(Debug, Serialize)]
struct AdoptReport {
    ok: bool,
    dry_run: bool,
    adopted: Vec<InstallReport>,
    candidates: Vec<AdoptCandidate>,
    skipped: Vec<AdoptCandidate>,
}

#[derive(Debug, Serialize)]
struct NoteReport {
    skill_id: String,
    name: String,
    /// The note after this command ("" when none); with --dry-run, the note it
    /// would save.
    note: String,
    changed: bool,
    dry_run: bool,
}

#[derive(Debug, Serialize)]
struct TagReport {
    skill_id: String,
    name: String,
    tags: Vec<String>,
}

#[derive(Debug, Serialize)]
struct GlobalTagReport {
    ok: bool,
    tag: String,
    renamed_to: Option<String>,
    affected_skills: usize,
    dry_run: bool,
    deleted: bool,
}

#[derive(Debug, Serialize)]
struct PresetMembershipReport {
    preset_id: String,
    preset_name: String,
    added: Vec<String>,
    removed: Vec<String>,
    missing: Vec<String>,
}

enum InstallKind {
    Local,
    Git,
    Skillssh,
    WellKnown,
}

enum SyncTarget {
    None,
    Active,
    Specific(String),
}

fn main() {
    let json = std::env::args()
        .skip(1)
        .take_while(|a| a != "--")
        .any(|a| a == "--json" || a.starts_with("--json="));

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            if !e.use_stderr() {
                e.exit();
            }
            if json {
                let message = e.to_string();
                let envelope = serde_json::json!({
                    "ok": false,
                    "code": "INVALID_ARGUMENT",
                    "message": message,
                    "error": message,
                });
                eprintln!("{}", serde_json::to_string(&envelope).unwrap());
                std::process::exit(2);
            }
            e.exit();
        }
    };

    if let Err(err) = run(cli) {
        if json {
            eprintln!("{}", serde_json::to_string(&error_envelope(&err)).unwrap());
        } else {
            eprintln!("error: {err:#}");
            for line in unnamed_conflicts(&err) {
                eprintln!("{line}");
            }
        }
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> anyhow::Result<()> {
    reject_skills_root_for_projects(&cli)?;

    if let Commands::Repo(RepoArgs {
        command: command @ (RepoCommand::SetPath { .. } | RepoCommand::ResetPath),
    }) = &cli.command
    {
        // `--skills-root` points this run at an external checkout; recording
        // that as the app library's move source would move the wrong thing.
        if cli.skills_root.is_some() {
            anyhow::bail!("repo set-path / reset-path cannot be combined with --skills-root");
        }
        let path = match command {
            RepoCommand::SetPath { path } => Some(path.clone()),
            _ => None,
        };
        central_repo::set_base_dir_override(path)?;
        let store = app_state::initialize_cli_store_moving_repo()?;
        print_json(&repo_status(&store), cli.json);
        return Ok(());
    }

    if let Some(skills_root) = &cli.skills_root {
        let base = central_repo::external_base_dir(skills_root);
        central_repo::set_runtime_base_dir_override(Some(base));
        central_repo::set_runtime_skills_dir_override(Some(skills_root.clone()));
    }

    let store = app_state::initialize_cli_store()?;

    match cli.command {
        Commands::Repo(args) => run_repo(args, &store, cli.json),
        Commands::Tools(args) => run_tools(args, &store, cli.json),
        Commands::Skills(args) => run_skills(args, &store, cli.json),
        Commands::Presets(args) => run_presets(args, &store, cli.json),
        Commands::Git(args) => run_git(args, &store, cli.skills_root.is_some(), cli.json),
        Commands::Projects(args) => run_projects(args, &store, cli.json),
        Commands::Replicas(args) => run_replicas(args, &store, cli.json),
        Commands::Replica(args) => run_replica(args, &store, cli.json),
    }
}

// ── repo ──────────────────────────────────────────────────────────────────

fn run_repo(args: RepoArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        RepoCommand::Status => print_json(&repo_status(store), json),
        RepoCommand::SetPath { .. } | RepoCommand::ResetPath => {
            unreachable!("handled in run() before the store is opened")
        }
    }
    Ok(())
}

fn repo_status(store: &SkillStore) -> RepoStatus {
    RepoStatus {
        base_dir: central_repo::base_dir().to_string_lossy().to_string(),
        skills_dir: central_repo::skills_dir().to_string_lossy().to_string(),
        db_path: central_repo::db_path().to_string_lossy().to_string(),
        metadata_dir: sync_metadata::metadata_dir().to_string_lossy().to_string(),
        skill_count: store.get_all_skills().unwrap_or_default().len(),
        preset_count: store.get_all_scenarios().unwrap_or_default().len(),
        active_preset_id: store.get_active_scenario_id().unwrap_or(None),
        pending_base_dir: central_repo::pending_base_dir()
            .map(|path| path.to_string_lossy().to_string()),
    }
}

// ── tools ─────────────────────────────────────────────────────────────────

fn run_tools(args: ToolsArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        ToolsCommand::List => print_json(&tool_service::list_tool_info(store), json),
        ToolsCommand::Enable { agents } => {
            print_json(&run_set_agents_enabled(store, &agents, true)?, json)
        }
        ToolsCommand::Disable { agents } => {
            print_json(&run_set_agents_enabled(store, &agents, false)?, json)
        }
        ToolsCommand::AddCustom {
            key,
            path,
            name,
            project_path,
        } => {
            tool_cmd::add_custom_tool_internal(
                store,
                &key,
                name.as_deref().unwrap_or(&key),
                &path,
                project_path.as_deref(),
                None,
            )
            .map_err(map_app_err)?;
            store.log_audit(AuditDraft::new("add_custom_agent").tool(key.clone()).ok());
            let info = tool_service::list_tool_info(store)
                .into_iter()
                .find(|info| info.key == key.trim())
                .ok_or_else(|| anyhow!("agent {key} was not saved"))?;
            print_json(&info, json)
        }
    }
    Ok(())
}

fn run_set_agents_enabled(
    store: &SkillStore,
    agents: &[String],
    enabled: bool,
) -> anyhow::Result<Vec<AgentMutationReport>> {
    if agents.is_empty() {
        bail!("no agent key provided");
    }
    let infos = tool_service::list_tool_info(store);
    let mut resolved = Vec::new();
    for key in agents {
        let info = infos
            .iter()
            .find(|info| info.key == *key)
            .ok_or_else(|| anyhow!(tool_service::unknown_agent(store, key)))?;
        if !resolved
            .iter()
            .any(|existing: &String| existing == &info.key)
        {
            resolved.push(info.key.clone());
        }
    }

    let mut reports = Vec::new();
    for key in resolved {
        let before = infos.iter().find(|info| info.key == key).unwrap().enabled;
        tool_cmd::set_tool_enabled_internal(store, &key, enabled).map_err(map_app_err)?;
        store.log_audit(
            AuditDraft::new(if enabled {
                "enable_agent"
            } else {
                "disable_agent"
            })
            .tool(key.clone())
            .ok(),
        );
        reports.push(AgentMutationReport {
            agent: key,
            enabled,
            changed: before != enabled,
        });
    }
    Ok(reports)
}

// ── skills ────────────────────────────────────────────────────────────────

fn run_skills(args: SkillsArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        SkillsCommand::List {
            query,
            tags,
            preset,
            deployed_to,
            untagged,
            no_preset,
            source,
        } => print_json(
            &list_skills_filtered(
                store,
                query.as_deref(),
                &tags,
                preset.as_deref(),
                deployed_to.as_deref(),
                untagged,
                no_preset,
                source.as_deref(),
            )?,
            json,
        ),
        SkillsCommand::Show { reference } => print_json(&show_skill(store, &reference)?, json),
        SkillsCommand::Export {
            reference,
            dest,
            force,
        } => {
            let result = export_skill(store, &reference, &dest, force)?;
            print_json(
                &serde_json::json!({"ok": true, "destination": result}),
                json,
            );
        }
        SkillsCommand::Install {
            reference,
            local,
            git,
            skillssh,
            name,
            sync,
            sync_preset,
        } => {
            let kind = classify_ref(&reference, local, git, skillssh)?;
            let sync_target = if let Some(ref s) = sync_preset {
                SyncTarget::Specific(s.clone())
            } else if sync {
                SyncTarget::Active
            } else {
                SyncTarget::None
            };
            let report = run_install(store, &reference, name.as_deref(), kind, sync_target)?;
            print_json(&report, json);
        }
        SkillsCommand::Update { references, all } => {
            let reports = run_update(store, &references, all)?;
            print_json(&reports, json);
            update_outcome(&reports)?;
        }
        SkillsCommand::Check {
            references,
            all,
            force,
            offline,
        } => {
            let reports = run_check(store, &references, all, force, offline)?;
            print_json(&reports, json);
        }
        SkillsCommand::Remove {
            references,
            yes,
            dry_run,
        } => {
            let report = run_remove(store, &references, yes, dry_run)?;
            print_json(&report, json);
        }
        SkillsCommand::Enable { references } => {
            let reports = run_deprecated_set_enabled(store, &references, true)?;
            print_json(&reports, json);
        }
        SkillsCommand::Disable { references } => {
            let reports = run_deprecated_set_enabled(store, &references, false)?;
            print_json(&reports, json);
        }
        SkillsCommand::Deploy {
            references,
            agents,
            dry_run,
        } => {
            let report = run_skill_deployment(store, &references, &agents, true, dry_run, false)?;
            print_json(&report, json);
        }
        SkillsCommand::Undeploy {
            references,
            agents,
            force,
            shared,
            dry_run,
        } => {
            let report = undeploy_skills(store, &references, &agents, dry_run, force, shared)?;
            print_json(&report, json);
        }
        SkillsCommand::Status { reference } => {
            print_json(&skill_status(store, &reference)?, json);
        }
        SkillsCommand::Sync {
            preset,
            tool,
            dry_run,
        } => {
            let report = run_sync(store, preset.as_deref(), tool.as_deref(), dry_run)?;
            print_json(&report, json);
        }
        SkillsCommand::Search { query, limit } => {
            let hits = run_search(store, &query, limit)?;
            print_json(&hits, json);
        }
        SkillsCommand::SetSource {
            reference,
            git_url,
            subpath,
            branch,
            force,
            dry_run,
        } => {
            let skill = resolve_skill(store, &reference)?;
            let report = cmd::set_git_source_internal(
                store,
                &skill.id,
                &git_url,
                subpath.as_deref(),
                branch.as_deref(),
                store.proxy_url().as_deref(),
                force,
                dry_run,
            )
            .map_err(map_app_err)?;
            print_json(&report, json);
        }
        SkillsCommand::Adopt {
            paths,
            git_url,
            git_subpath,
            dry_run,
        } => {
            let report = run_adopt(
                store,
                &paths,
                git_url.as_deref(),
                git_subpath.as_deref(),
                dry_run,
            )?;
            print_json(&report, json);
        }
        SkillsCommand::Tag(args) => run_tag(args, store, json)?,
        SkillsCommand::Note {
            reference,
            note,
            dry_run,
        } => print_json(&run_note(store, &reference, note.as_deref(), dry_run)?, json),
    }
    Ok(())
}

fn list_skills(store: &SkillStore) -> anyhow::Result<Vec<SkillSummary>> {
    let tags_map = store.get_tags_map()?;
    let targets = scenario_service::deployed_records(store, store.get_all_targets()?)
        .map_err(map_app_err)?;
    let scenarios = store.get_all_scenarios()?;
    let scenario_lookup: std::collections::HashMap<String, String> =
        scenarios.into_iter().map(|s| (s.id, s.name)).collect();

    let mut items = Vec::new();
    for skill in store.get_all_skills()? {
        let preset_ids = store.get_scenarios_for_skill(&skill.id)?;
        let preset_names = preset_ids
            .iter()
            .filter_map(|id| scenario_lookup.get(id).cloned())
            .collect();
        let mut deployed_to: Vec<String> = targets
            .iter()
            .filter(|target| target.skill_id == skill.id)
            .map(|target| target.tool.clone())
            .collect();
        deployed_to.sort();
        deployed_to.dedup();
        let children = bundle_children(Path::new(&skill.central_path));
        items.push(SkillSummary {
            id: skill.id.clone(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            path: skill.central_path.clone(),
            enabled: skill.enabled,
            tags: tags_map.get(&skill.id).cloned().unwrap_or_default(),
            source_type: skill.source_type.clone(),
            source_ref: skill.source_ref.clone(),
            preset_ids,
            presets: preset_names,
            deployed_to,
            children,
        });
    }
    Ok(items)
}

#[allow(clippy::too_many_arguments)]
fn list_skills_filtered(
    store: &SkillStore,
    query: Option<&str>,
    tags: &[String],
    preset_ref: Option<&str>,
    deployed_to: Option<&str>,
    untagged: bool,
    no_preset: bool,
    source: Option<&str>,
) -> anyhow::Result<Vec<SkillSummary>> {
    let preset_id = preset_ref
        .map(|reference| resolve_scenario(store, reference).map(|preset| preset.id))
        .transpose()?;
    if let Some(agent) = deployed_to {
        if tool_adapters::find_adapter_with_store(store, agent).is_none() {
            bail!(tool_service::unknown_agent(store, agent));
        }
    }
    let query = query
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);
    let source = source
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);
    let wanted_tags: Vec<String> = tags
        .iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect();

    Ok(list_skills(store)?
        .into_iter()
        .filter(|skill| {
            query.as_ref().map_or(true, |needle| {
                skill.name.to_lowercase().contains(needle)
                    || skill
                        .description
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(needle)
                    || skill
                        .children
                        .iter()
                        .any(|child| child.to_lowercase().contains(needle))
            })
        })
        .filter(|skill| wanted_tags.iter().all(|tag| skill.tags.contains(tag)))
        .filter(|skill| !untagged || skill.tags.is_empty())
        .filter(|skill| !no_preset || skill.preset_ids.is_empty())
        .filter(|skill| {
            preset_id
                .as_ref()
                .map_or(true, |id| skill.preset_ids.contains(id))
        })
        .filter(|skill| {
            deployed_to.as_ref().map_or(true, |agent| {
                skill.deployed_to.iter().any(|key| key == agent)
            })
        })
        .filter(|skill| {
            source.as_ref().map_or(true, |needle| {
                skill.source_type.to_lowercase().contains(needle)
                    || skill
                        .source_ref
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(needle)
            })
        })
        .collect())
}

fn run_note(
    store: &SkillStore,
    reference: &str,
    new_note: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<NoteReport> {
    let skill = resolve_skill(store, reference)?;
    let current = store.get_note_for_skill(&skill.id)?.unwrap_or_default();
    let note = new_note.map_or_else(|| current.clone(), SkillStore::normalize_note);
    let changed = note != current;
    if changed && !dry_run {
        store.set_note_for_skill(&skill.id, &note)?;
    }
    Ok(NoteReport {
        skill_id: skill.id,
        name: skill.name,
        note,
        changed,
        dry_run,
    })
}

fn show_skill(store: &SkillStore, reference: &str) -> anyhow::Result<SkillDetail> {
    let skill = resolve_skill(store, reference)?;

    let summary = list_skills(store)?
        .into_iter()
        .find(|item| item.id == skill.id)
        .ok_or_else(|| anyhow!("skill summary missing"))?;

    let skill_dir = PathBuf::from(&skill.central_path);
    let skill_file = [skill_dir.join("SKILL.md"), skill_dir.join("skill.md")]
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow!("no SKILL.md found for {}", skill.name))?;
    let markdown = std::fs::read_to_string(&skill_file)?;

    Ok(SkillDetail {
        summary,
        note: store.get_note_for_skill(&skill.id)?.unwrap_or_default(),
        skill_file: skill_file.to_string_lossy().to_string(),
        files: collect_files(&skill_dir)?,
        markdown,
    })
}

fn skill_status(store: &SkillStore, reference: &str) -> anyhow::Result<SkillStatusReport> {
    let skill = resolve_skill(store, reference)?;
    let summary = list_skills(store)?
        .into_iter()
        .find(|item| item.id == skill.id)
        .ok_or_else(|| anyhow!("skill summary missing"))?;
    let targets =
        scenario_service::deployed_records(store, store.get_targets_for_skill(&skill.id)?)
            .map_err(map_app_err)?;
    let mut agents: Vec<SkillAgentStatus> = tool_service::list_tool_info(store)
        .into_iter()
        .map(|agent| {
            let target = targets.iter().find(|target| target.tool == agent.key);
            SkillAgentStatus {
                key: agent.key,
                display_name: agent.display_name,
                installed: agent.installed,
                globally_enabled: agent.enabled,
                deployed: target.is_some(),
                target_path: target.map(|target| target.target_path.clone()),
            }
        })
        .collect();
    let mut unregistered_targets: Vec<_> = targets
        .iter()
        .filter(|target| !agents.iter().any(|agent| agent.key == target.tool))
        .collect();
    unregistered_targets.sort_by(|left, right| left.tool.cmp(&right.tool));
    for target in unregistered_targets {
        agents.push(SkillAgentStatus {
            key: target.tool.clone(),
            display_name: target.tool.clone(),
            installed: false,
            globally_enabled: false,
            deployed: true,
            target_path: Some(target.target_path.clone()),
        });
    }
    Ok(SkillStatusReport {
        skill: summary,
        agents,
    })
}

fn resolve_skill_references(
    store: &SkillStore,
    references: &[String],
) -> anyhow::Result<Vec<app_lib::core::skill_store::SkillRecord>> {
    if references.is_empty() {
        bail!("no skill ref provided");
    }
    let mut skills = Vec::new();
    for reference in references {
        let skill = resolve_skill(store, reference)?;
        if !skills
            .iter()
            .any(|existing: &app_lib::core::skill_store::SkillRecord| existing.id == skill.id)
        {
            skills.push(skill);
        }
    }
    Ok(skills)
}

fn adapter_skills_roots(store: &SkillStore) -> std::collections::HashMap<String, PathBuf> {
    tool_adapters::all_tool_adapters(store)
        .into_iter()
        .map(|adapter| {
            let root = adapter.skills_dir();
            (adapter.key, root)
        })
        .collect()
}

/// The recorded pairs this run leaves alone (deploy) or takes away (undeploy).
/// A deploy leaves alone what is really there (`deployed_records`) in the mode
/// the `sync_mode` setting asks for (#654): a folder deleted by hand, or left
/// where the agent no longer reads it (#718), is written again and counted.
fn existing_pairs(
    store: &SkillStore,
    records: &[app_lib::core::skill_store::SkillTargetRecord],
    deploy: bool,
) -> anyhow::Result<std::collections::HashSet<(String, String)>> {
    let configured_mode = store.get_setting("sync_mode")?;
    let mut records = records.to_vec();
    if deploy {
        records = scenario_service::deployed_records(store, records).map_err(map_app_err)?;
        records.retain(|target| {
            scenario_service::recorded_mode_satisfies(
                &target.mode,
                sync_engine::sync_mode_for_tool(&target.tool, configured_mode.as_deref()),
            )
        });
    }
    Ok(records
        .into_iter()
        .map(|target| (target.skill_id, target.tool))
        .collect())
}

fn undeploy_skills(
    store: &SkillStore,
    references: &[String],
    agents: &[String],
    dry_run: bool,
    force: bool,
    shared: bool,
) -> anyhow::Result<SkillDeploymentReport> {
    let skill_ids: Vec<String> = resolve_skill_references(store, references)?
        .into_iter()
        .map(|skill| skill.id)
        .collect();
    let agents = agents_losing_skills(store, &skill_ids, agents, shared)?;
    run_skill_deployment(store, references, &agents, false, dry_run, force)
}

fn undeploy_preset(
    store: &SkillStore,
    reference: &str,
    agents: &[String],
    dry_run: bool,
    force: bool,
    shared: bool,
) -> anyhow::Result<PresetDeploymentReport> {
    let skill_ids = store.get_skill_ids_for_scenario(&resolve_scenario(store, reference)?.id)?;
    // Without agents the preset is removed everywhere: nobody is left out.
    let agents = if agents.is_empty() {
        Vec::new()
    } else {
        agents_losing_skills(store, &skill_ids, agents, shared)?
    };
    run_preset_deployment(store, reference, &agents, false, dry_run, force)
}

/// The agents an undeploy names, plus those recorded in a folder it shares
/// with them. Dropping the named agent's record alone would call it undeployed
/// while it still loads the skill, so without `shared` this is refused.
fn agents_losing_skills(
    store: &SkillStore,
    skill_ids: &[String],
    agents: &[String],
    shared: bool,
) -> anyhow::Result<Vec<String>> {
    let folders =
        scenario_service::shared_folders(store, skill_ids, agents).map_err(map_app_err)?;
    if !shared && !folders.is_empty() {
        return Err(map_app_err(scenario_service::shared_folder_refusal(
            folders
                .into_iter()
                .map(|folder| (folder.path, folder.others))
                .collect(),
        )));
    }
    let recorded: Vec<_> = folders.into_iter().flat_map(|folder| folder.recorded).collect();
    // The removal takes every skill from every agent listed. An agent added
    // here must not lose what it has elsewhere.
    if let Some(elsewhere) = store.get_all_targets()?.iter().find(|row| {
        skill_ids.contains(&row.skill_id)
            && !agents.contains(&row.tool)
            && recorded.iter().any(|other| other.tool == row.tool)
            && !recorded.iter().any(|other| other.id == row.id)
    }) {
        bail!(
            "{} also has one of these skills outside the shared folder, at {}. \
             Nothing was changed. Undeploy the skills one at a time",
            elsewhere.tool,
            elsewhere.target_path
        );
    }
    let added = recorded.into_iter().map(|row| row.tool);
    Ok(dedup_keys(
        &agents.iter().cloned().chain(added).collect::<Vec<_>>(),
    ))
}

/// `force` only matters for an undeploy: it deletes copies that hold content
/// the library lacks instead of refusing them.
fn run_skill_deployment(
    store: &SkillStore,
    references: &[String],
    requested_agents: &[String],
    deploy: bool,
    dry_run: bool,
    force: bool,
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
    let existing = existing_pairs(store, &existing_targets, deploy)?;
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
    } else if dry_run && !force {
        scenario_service::refuse_edited_copies(store, &skill_ids, &agent_keys)
            .map_err(undeploy_refused)?;
    } else if !dry_run {
        let written = if deploy {
            scenario_service::add_skills_to_tools(store, &skill_ids, &agent_keys)
        } else {
            let mode = if force {
                scenario_service::BatchApplyMode::ForceRemove
            } else {
                scenario_service::BatchApplyMode::Remove
            };
            scenario_service::apply_skills_to_tools(store, &skill_ids, &agent_keys, mode)
                .map(|_| Vec::new())
        }
        .map_err(if deploy { map_app_err } else { undeploy_refused })?;
        let verification = verify_deployment_state(
            store,
            &skill_ids,
            &agent_keys,
            deploy,
            &existing_targets,
            force,
            &written,
        )?;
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
    previous_targets: &[app_lib::core::skill_store::SkillTargetRecord],
    forced: bool,
    written: &[scenario_service::WrittenPair],
) -> anyhow::Result<DeploymentVerification> {
    let current_targets = store.get_all_targets()?;
    let adapter_roots = adapter_skills_roots(store);
    let mut failures = Vec::new();
    let mut preserved = Vec::new();
    let mut succeeded = std::collections::HashSet::new();

    for skill_id in skill_ids {
        for agent_key in agent_keys {
            let current = current_targets
                .iter()
                .find(|target| target.skill_id == *skill_id && target.tool == *agent_key);
            if deployed {
                // An earlier deployment still on disk must not hide this.
                if let Some((_, _, Err(error))) = written
                    .iter()
                    .find(|(skill, agent, _)| skill == skill_id && agent == agent_key)
                {
                    failures.push(format!("{skill_id}@{agent_key}: {error}"));
                    continue;
                }
                match current.filter(|target| target.status == "ok") {
                    Some(target) => {
                        if adapter_roots.get(agent_key).is_some_and(|root| {
                            !scenario_service::is_skill_path_within_root(
                                Path::new(&target.target_path),
                                root,
                            )
                        }) {
                            failures.push(format!(
                                "{skill_id}@{agent_key}: target is outside the agent's current skills directory ({})",
                                target.target_path
                            ));
                        } else if let Err(error) = std::fs::symlink_metadata(&target.target_path) {
                            failures.push(format!(
                                "{skill_id}@{agent_key}: target is missing ({error})"
                            ));
                        } else {
                            succeeded.insert((skill_id.clone(), agent_key.clone()));
                            // A deploy leaves an edited copy as it is, which
                            // may be an old version: say so.
                            let rows: Vec<_> = current_targets
                                .iter()
                                .filter(|row| row.target_path == target.target_path)
                                .collect();
                            if !preserved.contains(&target.target_path)
                                && sync_engine::is_edited_copy(
                                    Path::new(&target.target_path),
                                    &target.mode,
                                    scenario_service::library_source(store, skill_id).as_deref(),
                                    &scenario_service::recorded_hashes(&rows),
                                )
                                .unwrap_or(true)
                            {
                                preserved.push(target.target_path.clone());
                            }
                        }
                        // A deployment moved to the agent's new directory
                        // leaves the old one on disk: it may hold edits, and
                        // nothing proves it is still ours to delete (#718).
                        for previous in previous_targets.iter().filter(|previous| {
                            previous.skill_id == *skill_id
                                && previous.tool == *agent_key
                                && previous.target_path != target.target_path
                        }) {
                            let still_referenced = current_targets
                                .iter()
                                .any(|t| t.target_path == previous.target_path);
                            if !still_referenced
                                && std::fs::symlink_metadata(&previous.target_path).is_ok()
                            {
                                preserved.push(previous.target_path.clone());
                            }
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
                            // A copy the user wrote into counts as taken
                            // over too: undeploy keeps it on purpose, unless
                            // it was told to delete it (`--force`).
                            let path = Path::new(&previous.target_path);
                            let source = scenario_service::library_source(store, skill_id);
                            let ours = if forced {
                                sync_engine::matches_recorded_deployment(path, &previous.mode)
                                    .and_then(|matches| {
                                        Ok(matches
                                            && !sync_engine::is_library_dir(
                                                path,
                                                &previous.mode,
                                                source.as_deref(),
                                            )?)
                                    })
                            } else {
                                sync_engine::is_removable_deployment(
                                    path,
                                    &previous.mode,
                                    source.as_deref(),
                                    &scenario_service::recorded_hashes(&[previous]),
                                )
                            };
                            let preserved_deliberately = !ours.unwrap_or(true);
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

fn export_skill(
    store: &SkillStore,
    reference: &str,
    dest: &Path,
    force: bool,
) -> anyhow::Result<String> {
    let skill = resolve_skill(store, reference)?;
    let source = PathBuf::from(&skill.central_path);

    // `dest` is an arbitrary user-supplied path, so an unguarded export is a
    // recursive delete of whatever they typed (#363) — `--dest ~/Documents`
    // used to wipe it and leave a SKILL.md. Nothing at an export destination
    // is ever "ours", so overwriting has to be asked for explicitly.
    if !force {
        let state = sync_engine::classify_target(dest, Some(&source))
            .with_context(|| format!("Cannot inspect export destination {}", dest.display()))?;
        if state != sync_engine::TargetState::Absent {
            bail!(
                "Export destination {} already exists; refusing to overwrite it. \
                 Choose a path that does not exist, or pass --force to replace it.",
                dest.display()
            );
        }
    }

    let policy = if force {
        sync_engine::ReplacePolicy::UserConfirmed
    } else {
        sync_engine::ReplacePolicy::NoClobber
    };
    sync_engine::sync_skill(&source, dest, sync_engine::SyncMode::Copy, policy)?;
    Ok(dest.to_string_lossy().to_string())
}

fn resolve_skill(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<app_lib::core::skill_store::SkillRecord> {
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

fn collect_files(root: &Path) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    collect_files_inner(root, root, &mut out)?;
    out.sort();
    Ok(out)
}

/// Names of the skills nested inside a skill's folder, sorted. Empty for an
/// ordinary skill. Links are not followed: one can lead back to the bundle, or
/// into the rest of the library.
fn bundle_children(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            entry.file_type().is_dir()
                && !scanner::RECURSIVE_SCAN_SKIP_DIRS
                    .iter()
                    .any(|skip| entry.file_name() == *skip)
        })
        .flatten()
        .filter(|entry| skill_metadata::is_valid_skill_dir(entry.path()))
        .map(|entry| {
            skill_metadata::parse_skill_md(entry.path())
                .name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn collect_files_inner(root: &Path, current: &Path, out: &mut Vec<String>) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files_inner(root, &path, out)?;
        } else {
            out.push(path.strip_prefix(root)?.to_string_lossy().to_string());
        }
    }
    Ok(())
}

// ── install ───────────────────────────────────────────────────────────────

fn classify_ref(
    reference: &str,
    force_local: bool,
    force_git: bool,
    force_skillssh: bool,
) -> anyhow::Result<InstallKind> {
    if force_local {
        return Ok(InstallKind::Local);
    }
    if force_git {
        return Ok(InstallKind::Git);
    }
    if force_skillssh {
        return Ok(InstallKind::Skillssh);
    }

    if well_known::is_site_ref(reference) {
        return Ok(InstallKind::WellKnown);
    }

    if reference.starts_with("./")
        || reference.starts_with("../")
        || reference.starts_with('/')
        || reference.starts_with("~/")
    {
        return Ok(InstallKind::Local);
    }

    if reference.contains("://") || reference.ends_with(".git") || reference.starts_with("git@") {
        return Ok(InstallKind::Git);
    }

    if is_skillssh_shorthand(reference) {
        return Ok(InstallKind::Skillssh);
    }

    bail!(
        "ambiguous ref '{}'; pass --local, --git, or --skillssh to disambiguate",
        reference
    )
}

fn is_skillssh_shorthand(s: &str) -> bool {
    // owner/repo, owner/repo/skill, owner/repo@skill
    fn seg_ok(s: &str) -> bool {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
    }
    let (head, _at_skill) = match s.split_once('@') {
        Some((h, t)) if seg_ok(t) => (h, Some(t)),
        Some(_) => return false,
        None => (s, None),
    };
    let parts: Vec<&str> = head.split('/').collect();
    (parts.len() == 2 || parts.len() == 3) && parts.iter().all(|p| seg_ok(p))
}

fn resolve_sync_target(store: &SkillStore, target: &SyncTarget) -> anyhow::Result<Option<String>> {
    match target {
        SyncTarget::None => Ok(None),
        // Before any install: `--sync` with nothing to sync to is an error,
        // as for `skills sync`, not a quiet library-only install.
        SyncTarget::Active => match store.get_active_scenario_id()? {
            Some(id) => Ok(Some(id)),
            None => {
                bail!("no active preset; pass --sync-preset <PRESET> or deploy after installing")
            }
        },
        SyncTarget::Specific(ref_) => {
            let scenario = resolve_scenario(store, ref_)?;
            Ok(Some(scenario.id))
        }
    }
}

fn run_install(
    store: &SkillStore,
    reference: &str,
    name: Option<&str>,
    kind: InstallKind,
    sync: SyncTarget,
) -> anyhow::Result<InstallReport> {
    let preset_id = resolve_sync_target(store, &sync)?;

    let (skill_id, install_name, central_path, source_type, deployed) = match kind {
        InstallKind::Local => install_local_action(store, reference, name, preset_id.as_deref())?,
        InstallKind::Git => install_git_action(store, reference, name, preset_id.as_deref())?,
        InstallKind::Skillssh => install_skillssh_action(store, reference, preset_id.as_deref())?,
        InstallKind::WellKnown => {
            install_well_known_action(store, reference, name, preset_id.as_deref())?
        }
    };

    // Reported from what the deploy did, not from records an earlier
    // deployment may have left behind.
    let (synced, not_deployed_to) = match deployed {
        Some(outcome) => (
            !outcome.agents.is_empty() && outcome.failed.is_empty(),
            outcome.failed,
        ),
        None => (false, Vec::new()),
    };

    Ok(InstallReport {
        ok: true,
        skill_id,
        name: install_name,
        central_path,
        source_type,
        synced,
        preset_id,
        not_deployed_to,
    })
}

/// A source with no skill, or several, where `skills install` takes exactly
/// one. It has its own envelope codes so an agent can tell "pick one of these"
/// from a failed command, and the candidates ride along in `details`.
#[derive(Debug)]
struct SkillSelectionError {
    code: &'static str,
    message: String,
    candidates: Vec<SkillCandidate>,
}

#[derive(Debug, Serialize)]
struct SkillCandidate {
    /// The skill's folder relative to the repository root (or the given
    /// folder), with `/` separators; `.` when that root is the skill.
    path: String,
    name: String,
}

impl std::fmt::Display for SkillSelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SkillSelectionError {}

/// The one skill folder at `dir`: `dir` itself when it holds a SKILL.md,
/// otherwise its single nested skill. Installing anything else would copy a
/// container of skills into the library as one broken skill. `root` bounds the
/// search and is what reported paths are relative to.
fn single_skill_dir(root: &Path, dir: &Path) -> anyhow::Result<PathBuf> {
    let mut found: Vec<PathBuf> = cmd::collect_git_skill_dirs(dir)
        .into_iter()
        // The scan follows directory links; one that leaves the source is not
        // part of it.
        .filter(|candidate| path_guard::is_path_safe(root, candidate))
        .collect();
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    if found.is_empty() {
        return Err(SkillSelectionError {
            code: "SKILL_NOT_FOUND",
            message: "no skill found: the source has no folder containing a SKILL.md".to_string(),
            candidates: Vec::new(),
        }
        .into());
    }
    let candidates: Vec<SkillCandidate> = found
        .iter()
        .map(|path| SkillCandidate {
            path: git_fetcher::relative_subpath(root, path).unwrap_or_else(|| ".".to_string()),
            name: skill_metadata::parse_skill_md(path).name.unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            }),
        })
        .collect();
    let listed: Vec<&str> = candidates.iter().map(|c| c.path.as_str()).collect();
    Err(SkillSelectionError {
        code: "MULTIPLE_SKILLS_FOUND",
        message: format!(
            "the source holds {} skills; install one at a time by pointing at its folder \
             (on GitHub: https://github.com/<owner>/<repo>/tree/<branch>/<path>): {}",
            candidates.len(),
            listed.join(", ")
        ),
        candidates,
    }
    .into())
}

/// `--sync`'s deploy, if requested.
type Deployed = Option<scenario_service::DeployOutcome>;
/// `(skill_id, name, central_path, source_type, deploy)` of one install.
type InstallOutput = (String, String, String, String, Deployed);

/// With `--sync`, deploy the skill just installed. Called while the install
/// still holds the library lock, so no other install can rewrite the library
/// copy while it is being copied to the agents.
fn deploy_if_synced(
    store: &SkillStore,
    skill_id: &str,
    preset_id: Option<&str>,
) -> anyhow::Result<Deployed> {
    preset_id
        .map(|_| {
            scenario_service::deploy_skill_to_enabled_agents(store, skill_id).map_err(map_app_err)
        })
        .transpose()
}

fn install_local_action(
    store: &SkillStore,
    reference: &str,
    name: Option<&str>,
    active_scenario: Option<&str>,
) -> anyhow::Result<InstallOutput> {
    let mut path = expand_path(reference)?;
    if !path.exists() {
        bail!("local path does not exist: {}", path.display());
    }
    // Archives keep the installer's own handling; a folder must be one skill.
    if path.is_dir() {
        path = single_skill_dir(&path, &path)?;
    }

    let _lock = RepoLock::acquire_foreground("cli install local")?;
    let result = installer::install_from_local(&path, name)?;
    let metadata = cmd::InstallSourceMetadata {
        source_type: "local".to_string(),
        source_ref: Some(path.to_string_lossy().to_string()),
        source_ref_resolved: None,
        source_subpath: None,
        source_branch: None,
        source_revision: None,
        remote_revision: None,
        update_status: "local_only".to_string(),
    };
    let central_path = result.central_path.to_string_lossy().to_string();
    let install_name = result.name.clone();
    let skill_id = cmd::store_installed_skill_unlocked(store, &result, &metadata, active_scenario)
        .map_err(map_app_err)?;
    let deployed = deploy_if_synced(store, &skill_id, active_scenario)?;
    Ok((
        skill_id,
        install_name,
        central_path,
        "local".to_string(),
        deployed,
    ))
}

fn install_git_action(
    store: &SkillStore,
    repo_url: &str,
    name: Option<&str>,
    active_scenario: Option<&str>,
) -> anyhow::Result<InstallOutput> {
    git_fetcher::validate_git_url(repo_url)?;
    let proxy_url = store.proxy_url();
    let parsed = git_fetcher::parse_git_source_resolved(repo_url, proxy_url.as_deref());
    let cancel = Arc::new(AtomicBool::new(false));
    let temp_dir = git_fetcher::clone_repo_ref_scoped(
        &parsed.clone_url,
        parsed.branch.as_deref(),
        parsed.subpath.as_deref(),
        Some(&cancel),
        proxy_url.as_deref(),
        None,
    )?;
    let result = (|| -> anyhow::Result<(String, String, String, Deployed)> {
        let _lock = RepoLock::acquire_foreground("cli install git")?;
        let resolved = cmd::resolve_skill_dir(&temp_dir, parsed.subpath.as_deref(), None)
            .map_err(map_app_err)?;
        let skill_dir = single_skill_dir(&temp_dir, &resolved)?;
        let revision = git_fetcher::get_head_revision(&temp_dir)?;
        let install_result = installer::install_from_git_dir(&skill_dir, name)?;
        let metadata = cmd::InstallSourceMetadata {
            source_type: "git".to_string(),
            source_ref: Some(parsed.original_url.clone()),
            source_ref_resolved: Some(parsed.clone_url.clone()),
            source_subpath: git_fetcher::relative_subpath(&temp_dir, &skill_dir),
            source_branch: parsed.branch.clone(),
            source_revision: Some(revision.clone()),
            remote_revision: Some(revision),
            update_status: "up_to_date".to_string(),
        };
        let central_path = install_result.central_path.to_string_lossy().to_string();
        let install_name = install_result.name.clone();
        let skill_id =
            cmd::store_installed_skill_unlocked(store, &install_result, &metadata, active_scenario)
                .map_err(map_app_err)?;
        let deployed = deploy_if_synced(store, &skill_id, active_scenario)?;
        Ok((skill_id, install_name, central_path, deployed))
    })();
    git_fetcher::cleanup_temp(&temp_dir);
    let (skill_id, install_name, central_path, deployed) = result?;
    Ok((
        skill_id,
        install_name,
        central_path,
        "git".to_string(),
        deployed,
    ))
}

fn install_skillssh_action(
    store: &SkillStore,
    shorthand: &str,
    active_scenario: Option<&str>,
) -> anyhow::Result<InstallOutput> {
    let (source, skill_id_field) = parse_skillssh_shorthand(shorthand)?;
    let proxy_url = store.proxy_url();
    let repo_url = format!("https://github.com/{}.git", source);
    let cancel = Arc::new(AtomicBool::new(false));
    let temp_dir =
        git_fetcher::clone_repo_ref(&repo_url, None, Some(&cancel), proxy_url.as_deref())?;
    let result = (|| -> anyhow::Result<(String, String, String, Deployed)> {
        let _lock = RepoLock::acquire_foreground("cli install skillssh")?;
        let skill_dir =
            cmd::resolve_skill_dir(&temp_dir, None, Some(&skill_id_field)).map_err(map_app_err)?;
        let revision = git_fetcher::get_head_revision(&temp_dir)?;
        let source_ref = format!("{}/{}", source, skill_id_field);
        let (install_name, destination) =
            cmd::resolve_skillssh_install_target(store, &source_ref, &skill_id_field)
                .map_err(map_app_err)?;
        let install_result =
            installer::install_skill_dir_to_destination(&skill_dir, &install_name, &destination)?;
        let metadata = cmd::InstallSourceMetadata {
            source_type: "skillssh".to_string(),
            source_ref: Some(source_ref),
            source_ref_resolved: Some(repo_url.clone()),
            source_subpath: git_fetcher::relative_subpath(&temp_dir, &skill_dir),
            source_branch: None,
            source_revision: Some(revision.clone()),
            remote_revision: Some(revision),
            update_status: "up_to_date".to_string(),
        };
        let central_path = install_result.central_path.to_string_lossy().to_string();
        let skill_id =
            cmd::store_installed_skill_unlocked(store, &install_result, &metadata, active_scenario)
                .map_err(map_app_err)?;
        let deployed = deploy_if_synced(store, &skill_id, active_scenario)?;
        Ok((skill_id, install_name, central_path, deployed))
    })();
    git_fetcher::cleanup_temp(&temp_dir);
    let (skill_id, install_name, central_path, deployed) = result?;
    Ok((
        skill_id,
        install_name,
        central_path,
        "skillssh".to_string(),
        deployed,
    ))
}

fn install_well_known_action(
    store: &SkillStore,
    site_url: &str,
    name: Option<&str>,
    active_scenario: Option<&str>,
) -> anyhow::Result<InstallOutput> {
    let downloaded = well_known::download_site_skill(site_url, store.proxy_url().as_deref())?;
    let result = (|| -> anyhow::Result<(String, String, String, Deployed)> {
        let _lock = RepoLock::acquire_foreground("cli install website skill")?;
        let (skill_id, install_result) = cmd::install_site_skill_dir(
            store,
            site_url,
            &downloaded.skill_dir,
            name,
            &downloaded.resolved_url,
            downloaded.revision.clone(),
            active_scenario,
        )
        .map_err(map_app_err)?;
        let central_path = install_result.central_path.to_string_lossy().to_string();
        let deployed = deploy_if_synced(store, &skill_id, active_scenario)?;
        Ok((skill_id, install_result.name, central_path, deployed))
    })();
    well_known::cleanup_temp(&downloaded.temp_dir);
    let (skill_id, install_name, central_path, deployed) = result?;
    Ok((
        skill_id,
        install_name,
        central_path,
        "well-known".to_string(),
        deployed,
    ))
}

/// Parse `owner/repo`, `owner/repo@skill`, or `owner/repo/skill` into
/// (source = "owner/repo", skill_id) — matching SkillsMP / install_from_skillssh.
fn parse_skillssh_shorthand(s: &str) -> anyhow::Result<(String, String)> {
    if let Some((head, skill_id)) = s.split_once('@') {
        if head.split('/').count() != 2 {
            bail!("invalid shorthand: '{s}' (expected owner/repo@skill)");
        }
        return Ok((head.to_string(), skill_id.to_string()));
    }
    let parts: Vec<&str> = s.split('/').collect();
    match parts.len() {
        2 => Ok((s.to_string(), parts[1].to_string())),
        3 => Ok((format!("{}/{}", parts[0], parts[1]), parts[2].to_string())),
        _ => bail!("invalid shorthand: '{s}'"),
    }
}

fn expand_path(s: &str) -> anyhow::Result<PathBuf> {
    if let Some(rest) = s.strip_prefix("~/") {
        let home = dirs_home()?;
        return Ok(home.join(rest));
    }
    if s == "~" {
        return dirs_home();
    }
    Ok(PathBuf::from(s))
}

fn dirs_home() -> anyhow::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME env var not set"))
}

// ── update / check ────────────────────────────────────────────────────────

/// The reports go to stdout either way; a failure among them makes the command
/// fail too (stderr envelope, exit 1), as `skills update --help` promises.
/// The other skills' updates stay applied. A held-back update is not a failure.
fn update_outcome(reports: &[UpdateReport]) -> anyhow::Result<()> {
    let failed = reports.iter().filter(|r| r.error.is_some()).count();
    if failed > 0 {
        bail!(
            "{failed} of {} skill update(s) failed; each report's `error` says why, \
             and the rest were applied",
            reports.len()
        );
    }
    Ok(())
}

fn run_update(
    store: &SkillStore,
    references: &[String],
    all: bool,
) -> anyhow::Result<Vec<UpdateReport>> {
    let targets = select_skills(store, references, all)?;
    let proxy_url = store.proxy_url();
    let mut reports = Vec::new();

    for skill in targets {
        if all && skill.update_status == "source_gone" {
            reports.push(UpdateReport {
                update_status: skill.update_status.clone(),
                skill_id: skill.id.clone(),
                name: skill.name.clone(),
                source_type: skill.source_type.clone(),
                refreshed: false,
                error: None,
                skipped: true,
                held_back_removals: Vec::new(),
                held_back_changes: Vec::new(),
                kept_copies: Vec::new(),
            });
            continue;
        }
        let report = match skill.source_type.as_str() {
            "git" | "skillssh" => {
                match cmd::update_git_skill_internal(store, &skill.id, proxy_url.as_deref(), None, None) {
                    Ok(r) => UpdateReport {
                        update_status: r.skill.update_status.clone(),
                        skill_id: skill.id.clone(),
                        name: skill.name.clone(),
                        source_type: skill.source_type.clone(),
                        refreshed: r.content_changed,
                        error: None,
                        skipped: false,
                        held_back_removals: r
                            .pending_removals
                            .iter()
                            .map(describe_pending_removal)
                            .collect(),
                        held_back_changes: r.pending_removals,
                        kept_copies: r.kept_copies,
                    },
                    Err(e) => UpdateReport {
                        update_status: "error".to_string(),
                        skill_id: skill.id.clone(),
                        name: skill.name.clone(),
                        source_type: skill.source_type.clone(),
                        refreshed: false,
                        error: Some(e.message.clone()),
                        skipped: false,
                        held_back_removals: Vec::new(),
                        held_back_changes: Vec::new(),
                        kept_copies: Vec::new(),
                    },
                }
            }
            "local" | "import" => match cmd::reimport_local_skill_internal(store, &skill.id, None) {
                Ok(r) => UpdateReport {
                    update_status: r.skill.update_status.clone(),
                    skill_id: skill.id.clone(),
                    name: skill.name.clone(),
                    source_type: skill.source_type.clone(),
                    refreshed: r.pending_removals.is_empty(),
                    error: None,
                    skipped: false,
                    held_back_removals: r
                        .pending_removals
                        .iter()
                        .map(describe_pending_removal)
                        .collect(),
                    held_back_changes: r.pending_removals,
                    kept_copies: r.kept_copies,
                },
                Err(e) => UpdateReport {
                    update_status: "error".to_string(),
                    skill_id: skill.id.clone(),
                    name: skill.name.clone(),
                    source_type: skill.source_type.clone(),
                    refreshed: false,
                    error: Some(e.message.clone()),
                    skipped: false,
                    held_back_removals: Vec::new(),
                    held_back_changes: Vec::new(),
                    kept_copies: Vec::new(),
                },
            },
            other => UpdateReport {
                update_status: skill.update_status.clone(),
                skill_id: skill.id.clone(),
                name: skill.name.clone(),
                source_type: skill.source_type.clone(),
                refreshed: false,
                // Naming the skill asks for this one; `--all` asks for every
                // skill that can be refreshed, which this is not.
                error: (!all).then(|| format!("source type '{other}' cannot be refreshed")),
                skipped: all,
                held_back_removals: Vec::new(),
                held_back_changes: Vec::new(),
                kept_copies: Vec::new(),
            },
        };
        reports.push(report);
    }

    Ok(reports)
}

fn run_check(
    store: &SkillStore,
    references: &[String],
    all: bool,
    force: bool,
    offline: bool,
) -> anyhow::Result<Vec<CheckReport>> {
    let targets = select_skills(store, references, all)?;
    let proxy_url = store.proxy_url();
    let mut reports = Vec::new();

    for skill in targets {
        // Local and import skills are compared with their source folder, as the
        // app does (#590). Website snapshots have nothing to compare against.
        // In --offline mode, remote sources are skipped without network I/O.
        let is_remote = matches!(skill.source_type.as_str(), "git" | "skillssh");
        let is_local = matches!(skill.source_type.as_str(), "local" | "import");
        if (!is_remote && !is_local) || (offline && is_remote) {
            reports.push(CheckReport {
                skill_id: skill.id.clone(),
                name: skill.name.clone(),
                source_type: skill.source_type.clone(),
                update_status: skill.update_status.clone(),
                last_check_error: skill.last_check_error.clone(),
                skipped: true,
                new_in_repo: Vec::new(),
            });
            continue;
        }
        // A local check only reads the disk, so the cache that spares remote
        // round-trips must not answer for it.
        let force = force || matches!(skill.source_type.as_str(), "local" | "import");
        let report =
            match cmd::check_skill_update_internal(store, &skill.id, force, proxy_url.as_deref()) {
                Ok(dto) => CheckReport {
                    skill_id: dto.id,
                    name: dto.name,
                    source_type: dto.source_type,
                    update_status: dto.update_status,
                    last_check_error: dto.last_check_error,
                    skipped: false,
                    new_in_repo: Vec::new(),
                },
                Err(e) => CheckReport {
                    skill_id: skill.id.clone(),
                    name: skill.name.clone(),
                    source_type: skill.source_type.clone(),
                    update_status: "error".to_string(),
                    last_check_error: Some(e.message.clone()),
                    skipped: false,
                    new_in_repo: Vec::new(),
                },
            };
        reports.push(report);
    }

    let new = new_repo_skills::new_repo_skills(store).map_err(map_app_err)?;
    for report in &mut reports {
        if let Some(skill) = store.get_skill_by_id(&report.skill_id)? {
            report.new_in_repo = new_repo_skills::for_skill(&new, &skill).to_vec();
        }
    }
    Ok(reports)
}

fn select_skills(
    store: &SkillStore,
    references: &[String],
    all: bool,
) -> anyhow::Result<Vec<app_lib::core::skill_store::SkillRecord>> {
    match (references.is_empty(), all) {
        (false, true) => bail!("pass either skill refs or --all, not both"),
        (false, false) => resolve_skill_references(store, references),
        (true, true) => Ok(store.get_all_skills()?),
        (true, false) => bail!("pass a skill ref or --all"),
    }
}

// ── remove ────────────────────────────────────────────────────────────────

fn run_remove(
    store: &SkillStore,
    references: &[String],
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<RemoveReport> {
    if references.is_empty() {
        bail!("no skill ref provided");
    }
    let mut ids = Vec::new();
    let mut failed = Vec::new();
    for r in references {
        match resolve_skill(store, r) {
            Ok(skill) => ids.push(skill.id),
            Err(e) => failed.push(format!("{r}: {e}")),
        }
    }

    // Before the dry run returns: a preview must fail exactly where the real
    // run would.
    if !failed.is_empty() {
        bail!("could not resolve every skill: {}", failed.join("; "));
    }
    if dry_run {
        return Ok(RemoveReport {
            ok: true,
            deleted: ids.len(),
            failed,
            dry_run: true,
            kept_copies: Vec::new(),
        });
    }
    if !yes {
        bail!("refusing to delete {} skill(s) without --yes", ids.len());
    }

    let result = cmd::delete_managed_skills_by_ids(store, &ids).map_err(map_app_err)?;
    for missing in result.failed {
        failed.push(format!("{missing}: not found"));
    }
    Ok(RemoveReport {
        ok: true,
        deleted: result.deleted,
        failed,
        dry_run: false,
        kept_copies: result.kept_copies,
    })
}

// ── enable / disable ──────────────────────────────────────────────────────

fn run_deprecated_set_enabled(
    store: &SkillStore,
    references: &[String],
    requested_enabled: bool,
) -> anyhow::Result<Vec<DeprecatedEnableReport>> {
    if references.is_empty() {
        bail!("no skill ref provided");
    }
    let mut reports = Vec::new();
    for r in references {
        let skill = resolve_skill(store, r)?;
        // `skills enable` repairs legacy enabled=false rows; `skills disable`
        // is a true no-op. Flipping enabled to true on disable would be the
        // opposite of what the user asked for.
        let changed = if requested_enabled && !skill.enabled {
            store.update_skill_enabled(&skill.id, true)?;
            true
        } else {
            false
        };
        let enabled_after = if requested_enabled {
            true
        } else {
            skill.enabled
        };
        let message = if requested_enabled {
            "Deprecated compatibility command: use `skills deploy --agent <key>` to make a skill available to an agent."
        } else {
            "Deprecated compatibility command: use `skills undeploy --agent <key>` to remove a skill from an agent."
        };
        reports.push(DeprecatedEnableReport {
            skill_id: skill.id,
            name: skill.name,
            enabled: enabled_after,
            changed,
            deprecated: true,
            message: message.to_string(),
        });
    }
    if reports.iter().any(|report| report.changed) {
        sync_metadata::write_all_from_db(store)?;
    }
    Ok(reports)
}

// ── sync ──────────────────────────────────────────────────────────────────

fn run_sync(
    store: &SkillStore,
    preset_ref: Option<&str>,
    tool_key: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<SyncReport> {
    let preset = match preset_ref {
        Some(s) => resolve_scenario(store, s)?,
        None => {
            let active = store
                .get_active_scenario_id()?
                .ok_or_else(|| anyhow!("no active preset; pass --preset"))?;
            store
                .get_all_scenarios()?
                .into_iter()
                .find(|s| s.id == active)
                .ok_or_else(|| anyhow!("active preset not found"))?
        }
    };

    let preview =
        scenario_service::preview_scenario_sync(store, &preset.id).map_err(map_app_err)?;

    let filtered: Vec<_> = if let Some(t) = tool_key {
        preview.into_iter().filter(|p| p.tool == t).collect()
    } else {
        preview
    };

    if dry_run {
        let desired = scenario_service::collect_scenario_sync_targets(store, &preset.id)
            .map_err(map_app_err)?;
        let desired: Vec<_> = desired
            .into_iter()
            .filter(|target| tool_key.is_none_or(|tool| target.tool == tool))
            .collect();
        scenario_service::preflight_scenario_sync_targets(store, &desired).map_err(map_app_err)?;
        return Ok(SyncReport {
            ok: true,
            preset_id: preset.id,
            preset_name: preset.name,
            tool: tool_key.map(|s| s.to_string()),
            dry_run: true,
            targets: filtered,
        });
    }

    // Deploys the preset's skills and nothing else: the active preset is not
    // changed and no other preset's skills are removed. The exclusive switch
    // is the legacy `presets apply`.
    let desired: Vec<_> = scenario_service::collect_scenario_sync_targets(store, &preset.id)
        .map_err(map_app_err)?
        .into_iter()
        .filter(|target| tool_key.is_none_or(|tool| target.tool == tool))
        .collect();
    let refusals = scenario_service::sync_desired_targets(store, &desired).map_err(map_app_err)?;
    scenario_service::refusals_to_error(refusals).map_err(map_app_err)?;

    Ok(SyncReport {
        ok: true,
        preset_id: preset.id,
        preset_name: preset.name,
        tool: tool_key.map(|s| s.to_string()),
        dry_run: false,
        targets: filtered,
    })
}

// ── search ────────────────────────────────────────────────────────────────

fn run_search(
    store: &SkillStore,
    query: &str,
    limit: Option<usize>,
) -> anyhow::Result<Vec<SearchHit>> {
    let proxy_url = store.proxy_url();
    let bounded = limit.unwrap_or(60).clamp(1, 300);
    let hits = skillssh_api::search_skills(query, bounded, proxy_url.as_deref())?;
    Ok(hits
        .into_iter()
        .map(|s| {
            // A source with no `/` is a website, listed under /site/ on skills.sh;
            // that URL is also what `skills install` accepts for it.
            let (install_ref, skills_sh_url) = if s.source.contains('/') {
                (
                    format!("{}/{}", s.source, s.skill_id),
                    format!("https://skills.sh/{}/{}", s.source, s.skill_id),
                )
            } else {
                let url = format!("https://skills.sh/site/{}/{}", s.source, s.skill_id);
                (url.clone(), url)
            };
            SearchHit {
                install_ref,
                name: s.name,
                source: s.source,
                skill_id: s.skill_id,
                installs: s.installs,
                skills_sh_url,
            }
        })
        .collect())
}

// ── adopt ─────────────────────────────────────────────────────────────────

fn run_adopt(
    store: &SkillStore,
    paths: &[PathBuf],
    git_url: Option<&str>,
    git_subpath: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<AdoptReport> {
    if paths.is_empty() {
        bail!("provide at least one path to scan");
    }
    if git_url.is_some() && paths.len() != 1 {
        bail!("--git-url requires exactly one path");
    }
    if git_subpath.is_some() && git_url.is_none() {
        bail!("--git-subpath requires --git-url");
    }

    // Resolve the source subpath for git-based adopts up front so we fail fast
    // before any filesystem work. parse_git_source pulls a subpath out of GitHub
    // /tree/branch/path URLs; --git-subpath is the explicit override (pass ""
    // to mean "skill lives at the repo root").
    let resolved_git: Option<(String, Option<String>, Option<String>, Option<String>)> =
        if let Some(url) = git_url {
            git_fetcher::validate_git_url(url)?;
            let parsed = git_fetcher::parse_git_source(url);
            let subpath = match git_subpath {
                Some(s) => {
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                }
                None => parsed.subpath.clone(),
            };
            if subpath.is_none() && git_subpath.is_none() {
                bail!(
                    "--git-url has no subpath and --git-subpath was not provided. \
                     Pass --git-subpath \"\" if the skill lives at the repo root, \
                     --git-subpath <path> for a subdirectory, or use a URL like \
                     https://github.com/owner/repo/tree/branch/path/to/skill"
                );
            }
            Some((
                parsed.clone_url,
                subpath,
                parsed.branch,
                Some(url.to_string()),
            ))
        } else {
            None
        };

    // Build exclusion set: existing central paths, sync target paths, canonicals
    let mut excluded: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for skill in store.get_all_skills()? {
        let p = PathBuf::from(&skill.central_path);
        excluded.insert(p.clone());
        if let Ok(c) = p.canonicalize() {
            excluded.insert(c);
        }
    }
    for target in store.get_all_targets()? {
        let p = PathBuf::from(&target.target_path);
        excluded.insert(p.clone());
        if let Ok(c) = p.canonicalize() {
            excluded.insert(c);
        }
    }
    let central_root = central_repo::skills_dir();
    let central_root_canonical = central_root.canonicalize().unwrap_or(central_root.clone());

    let mut candidates: Vec<AdoptCandidate> = Vec::new();
    let mut skipped: Vec<AdoptCandidate> = Vec::new();

    for path in paths {
        let path = expand_path(&path.to_string_lossy())?;
        if !path.is_dir() {
            skipped.push(AdoptCandidate {
                path: path.to_string_lossy().to_string(),
                name: String::new(),
                reason: "not a directory".to_string(),
            });
            continue;
        }

        // If the user pointed directly at a single skill dir, treat it as one
        // candidate rather than scanning its children (which would be the
        // skill's own files/references and miss the SKILL.md at the root).
        if skill_metadata::is_valid_skill_dir(&path) {
            classify_adopt_candidate(
                &path,
                false, // path itself can't be a symlink-into-central in this branch
                &excluded,
                &central_root_canonical,
                &mut candidates,
                &mut skipped,
            );
            continue;
        }

        for entry in std::fs::read_dir(&path)? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let is_symlink = entry.file_type()?.is_symlink();
            classify_adopt_candidate(
                &dir,
                is_symlink,
                &excluded,
                &central_root_canonical,
                &mut candidates,
                &mut skipped,
            );
        }
    }

    // Checked before the dry run returns, so a preview never promises an
    // adoption the real run would refuse.
    if git_url.is_some() && candidates.len() != 1 {
        bail!(
            "--git-url requires exactly one adoptable skill, found {}",
            candidates.len()
        );
    }

    if dry_run {
        return Ok(AdoptReport {
            ok: true,
            dry_run: true,
            adopted: Vec::new(),
            candidates,
            skipped,
        });
    }

    let mut adopted = Vec::new();
    for c in &candidates {
        let dir = PathBuf::from(&c.path);
        let _lock = RepoLock::acquire_foreground("cli adopt")?;
        let result = installer::install_from_local(&dir, None)?;
        let metadata = if let Some((clone_url, subpath, branch, original_url)) = &resolved_git {
            cmd::InstallSourceMetadata {
                source_type: "git".to_string(),
                source_ref: original_url.clone(),
                source_ref_resolved: Some(clone_url.clone()),
                source_subpath: subpath.clone(),
                source_branch: branch.clone(),
                source_revision: None,
                remote_revision: None,
                update_status: "unknown".to_string(),
            }
        } else {
            cmd::InstallSourceMetadata {
                source_type: "local".to_string(),
                source_ref: Some(dir.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                update_status: "local_only".to_string(),
            }
        };
        let central_path = result.central_path.to_string_lossy().to_string();
        let install_name = result.name.clone();
        let source_type = metadata.source_type.clone();
        let skill_id = cmd::store_installed_skill_unlocked(store, &result, &metadata, None)
            .map_err(map_app_err)?;
        adopted.push(InstallReport {
            ok: true,
            skill_id,
            name: install_name,
            central_path,
            source_type,
            synced: false,
            preset_id: None,
            not_deployed_to: Vec::new(),
        });
    }

    Ok(AdoptReport {
        ok: true,
        dry_run: false,
        adopted,
        candidates: Vec::new(),
        skipped,
    })
}

fn classify_adopt_candidate(
    dir: &Path,
    is_symlink: bool,
    excluded: &std::collections::HashSet<PathBuf>,
    central_root_canonical: &Path,
    candidates: &mut Vec<AdoptCandidate>,
    skipped: &mut Vec<AdoptCandidate>,
) {
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    if excluded.contains(dir) || excluded.contains(&canonical) {
        skipped.push(AdoptCandidate {
            path: dir.to_string_lossy().to_string(),
            name,
            reason: "already managed (in DB or sync target)".to_string(),
        });
        return;
    }

    if is_symlink && canonical.starts_with(central_root_canonical) {
        skipped.push(AdoptCandidate {
            path: dir.to_string_lossy().to_string(),
            name,
            reason: "symlink into central repo (already managed)".to_string(),
        });
        return;
    }

    if !skill_metadata::is_valid_skill_dir(dir) {
        skipped.push(AdoptCandidate {
            path: dir.to_string_lossy().to_string(),
            name,
            reason: "no SKILL.md / skill.md".to_string(),
        });
        return;
    }

    candidates.push(AdoptCandidate {
        path: dir.to_string_lossy().to_string(),
        name,
        reason: "ready".to_string(),
    });
}

// ── tag ───────────────────────────────────────────────────────────────────

fn run_tag(args: TagArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        TagCommand::Add { reference, tags } => {
            let skill = resolve_skill(store, &reference)?;
            let mut current = store
                .get_tags_map()?
                .get(&skill.id)
                .cloned()
                .unwrap_or_default();
            for t in tags {
                let tag = t.trim();
                if !tag.is_empty() && !current.iter().any(|c| c == tag) {
                    current.push(tag.to_string());
                }
            }
            cmd::set_skill_tags_internal(store, &skill.id, &current).map_err(map_app_err)?;
            print_json(
                &TagReport {
                    skill_id: skill.id,
                    name: skill.name,
                    tags: current,
                },
                json,
            );
        }
        TagCommand::Remove { reference, tags } => {
            let skill = resolve_skill(store, &reference)?;
            let mut current = store
                .get_tags_map()?
                .get(&skill.id)
                .cloned()
                .unwrap_or_default();
            current.retain(|c| !tags.iter().any(|t| t.trim() == c));
            cmd::set_skill_tags_internal(store, &skill.id, &current).map_err(map_app_err)?;
            print_json(
                &TagReport {
                    skill_id: skill.id,
                    name: skill.name,
                    tags: current,
                },
                json,
            );
        }
        TagCommand::Set { reference, tags } => {
            let skill = resolve_skill(store, &reference)?;
            cmd::set_skill_tags_internal(store, &skill.id, &tags).map_err(map_app_err)?;
            let current = store
                .get_tags_map()?
                .get(&skill.id)
                .cloned()
                .unwrap_or_default();
            print_json(
                &TagReport {
                    skill_id: skill.id,
                    name: skill.name,
                    tags: current,
                },
                json,
            );
        }
        TagCommand::Rename { old_name, new_name } => {
            let old_name = old_name.trim().to_string();
            let new_name = new_name.trim().to_string();
            let affected =
                cmd::rename_tag_internal(store, &old_name, &new_name).map_err(map_app_err)?;
            print_json(
                &GlobalTagReport {
                    ok: true,
                    tag: old_name,
                    renamed_to: Some(new_name),
                    affected_skills: affected.len(),
                    dry_run: false,
                    deleted: false,
                },
                json,
            );
        }
        TagCommand::Delete { name, yes, dry_run } => {
            let name = name.trim().to_string();
            let affected_skills = store
                .get_tags_map()?
                .values()
                .filter(|tags| tags.iter().any(|tag| tag == &name))
                .count();
            if !dry_run && !yes {
                bail!("refusing to delete tag without --yes");
            }
            if !dry_run {
                cmd::delete_tag_internal(store, &name).map_err(map_app_err)?;
            }
            print_json(
                &GlobalTagReport {
                    ok: true,
                    tag: name,
                    renamed_to: None,
                    affected_skills,
                    dry_run,
                    deleted: !dry_run,
                },
                json,
            );
        }
        TagCommand::List { reference } => {
            if let Some(r) = reference {
                let skill = resolve_skill(store, &r)?;
                let tags = store
                    .get_tags_map()?
                    .get(&skill.id)
                    .cloned()
                    .unwrap_or_default();
                print_json(
                    &TagReport {
                        skill_id: skill.id,
                        name: skill.name,
                        tags,
                    },
                    json,
                );
            } else {
                print_json(&store.get_all_tags()?, json);
            }
        }
    }
    Ok(())
}

// ── presets ───────────────────────────────────────────────────────────────

fn run_presets(args: PresetArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        PresetCommand::List => print_json(&list_presets(store)?, json),
        PresetCommand::Current => print_json(&current_preset(store)?, json),
        PresetCommand::Show { reference } => {
            let preset = resolve_scenario(store, &reference)?;
            print_json(&preset_info_for(store, preset)?, json);
        }
        PresetCommand::Create {
            name,
            description,
            icon,
        } => {
            let preset = preset_cmd::create_preset_internal(
                store,
                &name,
                description.as_deref(),
                icon.as_deref(),
            )
            .map_err(map_app_err)?;
            print_json(&preset_info_for(store, preset)?, json);
        }
        PresetCommand::Update {
            reference,
            name,
            description,
            icon,
        } => {
            if name.is_none() && description.is_none() && icon.is_none() {
                bail!("pass at least one of --name, --description, or --icon");
            }
            let preset = resolve_scenario(store, &reference)?;
            let next_name = name.unwrap_or_else(|| preset.name.clone());
            let next_description = match description {
                Some(value) if value.trim().is_empty() => None,
                Some(value) => Some(value),
                None => preset.description.clone(),
            };
            let next_icon = match icon {
                Some(value) if value.trim().is_empty() => None,
                Some(value) => Some(value),
                None => preset.icon.clone(),
            };
            preset_cmd::update_preset_internal(
                store,
                &preset.id,
                &next_name,
                next_description.as_deref(),
                next_icon.as_deref(),
            )
            .map_err(map_app_err)?;
            let updated = resolve_scenario(store, &preset.id)?;
            print_json(&preset_info_for(store, updated)?, json);
        }
        PresetCommand::Delete {
            reference,
            yes,
            dry_run,
        } => {
            let preset = resolve_scenario(store, &reference)?;
            if !dry_run && !yes {
                bail!("refusing to delete preset without --yes");
            }
            if !dry_run {
                preset_cmd::delete_preset_internal(store, &preset.id).map_err(map_app_err)?;
            }
            print_json(
                &PresetDeleteReport {
                    ok: true,
                    preset_id: preset.id,
                    preset_name: preset.name,
                    dry_run,
                    deleted: !dry_run,
                },
                json,
            );
        }
        PresetCommand::Preview { reference } => {
            let preset = resolve_scenario(store, &reference)?;
            let preview =
                scenario_service::preview_scenario_sync(store, &preset.id).map_err(map_app_err)?;
            print_json(&preview, json);
        }
        PresetCommand::Apply { reference } => {
            let preset = resolve_scenario(store, &reference)?;
            let refusals = scenario_service::apply_scenario_to_default(store, &preset.id)
                .map_err(map_app_err)?;
            scenario_service::refusals_to_error(refusals).map_err(map_app_err)?;
            print_json(&current_preset(store)?, json);
        }
        PresetCommand::Deactivate { reference } => {
            let preset = resolve_scenario(store, &reference)?;
            let active = store.get_active_scenario_id()?;
            let is_active = active.as_deref() == Some(preset.id.as_str());
            let count_before = count_synced_targets_for_preset(store, &preset.id)?;

            // Legacy. Deactivating the active preset leaves no preset active
            // (it no longer switches to another one). Deactivating any other
            // keeps what the active preset still deploys, without redeploying
            // the active preset.
            if is_active {
                scenario_service::unsync_scenario_skills(store, &preset.id).map_err(map_app_err)?;
                store.clear_active_scenario()?;
            } else {
                let kept = match active.as_deref() {
                    Some(active_id) => {
                        scenario_service::collect_scenario_sync_targets(store, active_id)
                            .map_err(map_app_err)?
                    }
                    None => Vec::new(),
                };
                scenario_service::unsync_obsolete_scenario_targets(store, &preset.id, &kept)
                    .map_err(map_app_err)?;
            }

            let count_after = count_synced_targets_for_preset(store, &preset.id)?;
            let removed_target_count = count_before.saturating_sub(count_after);

            let active_after = current_preset(store)?;
            print_json(
                &PresetDeactivateReport {
                    ok: true,
                    preset_id: preset.id,
                    preset_name: preset.name,
                    removed_target_count,
                    active_preset_id: active_after.as_ref().map(|preset| preset.id.clone()),
                    active_preset_name: active_after.map(|preset| preset.name),
                },
                json,
            );
        }
        PresetCommand::Deploy {
            reference,
            agents,
            dry_run,
        } => {
            let report = run_preset_deployment(store, &reference, &agents, true, dry_run, false)?;
            print_json(&report, json);
        }
        PresetCommand::Undeploy {
            reference,
            agents,
            force,
            shared,
            dry_run,
        } => {
            let report = undeploy_preset(store, &reference, &agents, dry_run, force, shared)?;
            print_json(&report, json);
        }
        PresetCommand::Status { reference, agents } => {
            print_json(&preset_status(store, &reference, &agents)?, json);
        }
        PresetCommand::AddSkill { preset, skills } => {
            let s = resolve_scenario(store, &preset)?;
            let resolved = resolve_skill_references(store, &skills)?;
            let ids: Vec<String> = resolved.iter().map(|skill| skill.id.clone()).collect();
            preset_cmd::set_preset_skills_internal(store, &s.id, &ids, true)
                .map_err(map_app_err)?;
            print_json(
                &PresetMembershipReport {
                    preset_id: s.id,
                    preset_name: s.name,
                    added: resolved.into_iter().map(|skill| skill.name).collect(),
                    removed: Vec::new(),
                    missing: Vec::new(),
                },
                json,
            );
        }
        PresetCommand::RemoveSkill { preset, skills } => {
            let s = resolve_scenario(store, &preset)?;
            let resolved = resolve_skill_references(store, &skills)?;
            let ids: Vec<String> = resolved.iter().map(|skill| skill.id.clone()).collect();
            preset_cmd::set_preset_skills_internal(store, &s.id, &ids, false)
                .map_err(map_app_err)?;
            print_json(
                &PresetMembershipReport {
                    preset_id: s.id,
                    preset_name: s.name,
                    added: Vec::new(),
                    removed: resolved.into_iter().map(|skill| skill.name).collect(),
                    missing: Vec::new(),
                },
                json,
            );
        }
    }
    Ok(())
}

fn preset_info_for(
    store: &SkillStore,
    preset: app_lib::core::skill_store::ScenarioRecord,
) -> anyhow::Result<PresetInfo> {
    let active = store.get_active_scenario_id()?;
    Ok(PresetInfo {
        skill_count: store.get_skill_ids_for_scenario(&preset.id)?.len(),
        active: active.as_deref() == Some(preset.id.as_str()),
        id: preset.id,
        name: preset.name,
        description: preset.description,
        icon: preset.icon,
        sort_order: preset.sort_order,
    })
}

fn select_preset_agents(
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
            .ok_or_else(|| anyhow!(tool_service::unknown_agent(store, key)))?;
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

fn select_agent_keys_for_removal(
    store: &SkillStore,
    requested: &[String],
    skill_ids: &[String],
    existing_targets: &[app_lib::core::skill_store::SkillTargetRecord],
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
            bail!(tool_service::unknown_agent(store, key));
        }
        if !selected.contains(key) {
            selected.push(key.clone());
        }
    }
    Ok(selected)
}

fn preset_status(
    store: &SkillStore,
    reference: &str,
    requested_agents: &[String],
) -> anyhow::Result<PresetStatusReport> {
    let preset = resolve_scenario(store, reference)?;
    let preset_info = preset_info_for(store, preset.clone())?;
    let skill_ids = store.get_skill_ids_for_scenario(&preset.id)?;
    let all_targets = store.get_all_targets()?;
    let deployed_targets =
        scenario_service::deployed_records(store, all_targets.clone()).map_err(map_app_err)?;
    let targets: std::collections::HashSet<(String, String)> = deployed_targets
        .iter()
        .map(|target| (target.skill_id.clone(), target.tool.clone()))
        .collect();
    let infos = tool_service::list_tool_info(store);
    let agent_keys = if requested_agents.is_empty() {
        let mut keys: Vec<String> = infos
            .iter()
            .filter(|agent| {
                agent.installed
                    && agent.enabled
                    && matches!(agent.category, tool_adapters::ToolCategory::Coding)
            })
            .map(|agent| agent.key.clone())
            .collect();
        for target in deployed_targets
            .iter()
            .filter(|target| skill_ids.contains(&target.skill_id))
        {
            if !keys.contains(&target.tool) {
                keys.push(target.tool.clone());
            }
        }
        keys
    } else {
        select_agent_keys_for_removal(store, requested_agents, &skill_ids, &all_targets)?
    };
    let agents = agent_keys
        .into_iter()
        .map(|agent_key| {
            let deployed = skill_ids
                .iter()
                .filter(|skill_id| targets.contains(&((*skill_id).clone(), agent_key.clone())))
                .count();
            let total = skill_ids.len();
            let status = if total == 0 {
                "empty"
            } else if deployed == 0 {
                "inactive"
            } else if deployed == total {
                "active"
            } else {
                "partial"
            };
            let display_name = infos
                .iter()
                .find(|agent| agent.key == agent_key)
                .map(|agent| agent.display_name.clone())
                .unwrap_or_else(|| agent_key.clone());
            PresetAgentStatus {
                key: agent_key,
                display_name,
                deployed,
                total,
                status: status.to_string(),
            }
        })
        .collect();
    Ok(PresetStatusReport {
        preset: preset_info,
        agents,
    })
}

/// `force` only matters for an undeploy: it deletes copies that hold content
/// the library lacks instead of refusing them.
fn run_preset_deployment(
    store: &SkillStore,
    reference: &str,
    requested_agents: &[String],
    deploy: bool,
    dry_run: bool,
    force: bool,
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
    let existing = existing_pairs(store, &existing_targets, deploy)?;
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
    } else if dry_run && !force {
        scenario_service::refuse_edited_copies(store, &skill_ids, &agent_keys)
            .map_err(undeploy_refused)?;
    } else if !dry_run {
        let written = if deploy {
            scenario_service::add_skills_to_tools(store, &skill_ids, &agent_keys)
        } else {
            let mode = if force {
                scenario_service::BatchApplyMode::ForceRemove
            } else {
                scenario_service::BatchApplyMode::Remove
            };
            scenario_service::apply_skills_to_tools(store, &skill_ids, &agent_keys, mode)
                .map(|_| Vec::new())
        }
        .map_err(if deploy { map_app_err } else { undeploy_refused })?;
        let verification = verify_deployment_state(
            store,
            &skill_ids,
            &agent_keys,
            deploy,
            &existing_targets,
            force,
            &written,
        )?;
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

fn list_presets(store: &SkillStore) -> anyhow::Result<Vec<PresetInfo>> {
    let active = store.get_active_scenario_id()?;
    let scenarios = store.get_all_scenarios()?;
    Ok(scenarios
        .into_iter()
        .map(|scenario| PresetInfo {
            skill_count: store
                .get_skill_ids_for_scenario(&scenario.id)
                .unwrap_or_default()
                .len(),
            active: active.as_deref() == Some(scenario.id.as_str()),
            id: scenario.id,
            name: scenario.name,
            description: scenario.description,
            icon: scenario.icon,
            sort_order: scenario.sort_order,
        })
        .collect())
}

fn current_preset(store: &SkillStore) -> anyhow::Result<Option<PresetInfo>> {
    let scenarios = list_presets(store)?;
    Ok(scenarios.into_iter().find(|s| s.active))
}

fn count_synced_targets_for_preset(store: &SkillStore, preset_id: &str) -> anyhow::Result<usize> {
    let skill_ids = store.get_skill_ids_for_scenario(preset_id)?;
    let mut count = 0;
    for skill_id in skill_ids {
        count += store.get_targets_for_skill(&skill_id)?.len();
    }
    Ok(count)
}

fn resolve_scenario(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<app_lib::core::skill_store::ScenarioRecord> {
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

// ── projects ──────────────────────────────────────────────────────────────

/// `--skills-root` opens a separate, namespaced library database, which has
/// no projects; running a project command there would report an empty list
/// or "not registered" for every real project.
fn reject_skills_root_for_projects(cli: &Cli) -> anyhow::Result<()> {
    if matches!(cli.command, Commands::Projects(_)) && cli.skills_root.is_some() {
        bail!(
            "projects commands cannot be combined with --skills-root: it opens a separate library database that has no projects"
        );
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct ProjectListItem {
    #[serde(flatten)]
    project: project_cmd::ProjectDto,
    path_exists: bool,
}

#[derive(Debug, Serialize)]
struct ProjectShowAgent {
    key: String,
    display_name: String,
    shared_by: Vec<String>,
    skills_dir: String,
    installed: bool,
    enabled: bool,
}

#[derive(Debug, Serialize)]
struct ProjectShowReport {
    project: ProjectListItem,
    agents: Vec<ProjectShowAgent>,
    skills: Vec<app_lib::core::project_scanner::ProjectSkillInfo>,
}

#[derive(Debug, Serialize)]
struct ProjectAddReport {
    ok: bool,
    dry_run: bool,
    /// None on a dry run: nothing was registered.
    project_id: Option<String>,
    name: String,
    path: String,
    created_dirs: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ProjectRemoveReport {
    ok: bool,
    dry_run: bool,
    project_id: String,
    name: String,
    path: String,
    removed: bool,
}

#[derive(Debug, Serialize)]
struct ProjectTargetReport {
    skill: String,
    agent: String,
    shared_by: Vec<String>,
    path: String,
    result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sync_status: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProjectDeploymentReport {
    ok: bool,
    action: String,
    dry_run: bool,
    project_id: String,
    project_path: String,
    agents: Vec<String>,
    preset: Option<String>,
    skill_count: usize,
    pair_count: usize,
    changed_pairs: usize,
    skills: Vec<String>,
    targets: Vec<ProjectTargetReport>,
    /// Undeploy only: requested skills with no copy in the selected directories.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_deployed: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ProjectImportReport {
    ok: bool,
    dry_run: bool,
    #[serde(flatten)]
    result: project_cmd::ProjectImportResult,
}

fn run_projects(args: ProjectsArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        ProjectsCommand::List => print_json(&list_projects(store)?, json),
        ProjectsCommand::Show { project, agent } => {
            print_json(&show_project(store, &project, agent.as_deref())?, json)
        }
        ProjectsCommand::Add { path, dry_run } => print_json(&add_project(store, &path, dry_run)?, json),
        ProjectsCommand::Remove { project, dry_run } => {
            let record = resolve_project(store, &project)?;
            if !dry_run {
                project_cmd::remove_project_internal(store, record.id.clone()).map_err(map_app_err)?;
            }
            print_json(
                &ProjectRemoveReport {
                    ok: true,
                    dry_run,
                    project_id: record.id,
                    name: record.name,
                    path: record.path,
                    removed: !dry_run,
                },
                json,
            );
        }
        ProjectsCommand::Deploy {
            project,
            skills,
            preset,
            agents,
            dry_run,
        } => print_json(
            &deploy_to_project(store, &project, &skills, preset.as_deref(), &agents, dry_run)?,
            json,
        ),
        ProjectsCommand::Undeploy {
            project,
            skills,
            preset,
            agents,
            force,
            shared,
            dry_run,
        } => print_json(
            &undeploy_from_project(
                store,
                &project,
                &skills,
                preset.as_deref(),
                &agents,
                force,
                shared,
                dry_run,
            )?,
            json,
        ),
        ProjectsCommand::Import {
            project,
            relative_path,
            agent,
            force,
            dry_run,
        } => print_json(
            &import_from_project(store, &project, &relative_path, &agent, force, dry_run)?,
            json,
        ),
    }
    Ok(())
}

fn list_projects(store: &SkillStore) -> anyhow::Result<Vec<ProjectListItem>> {
    Ok(project_cmd::get_projects_internal(store)
        .map_err(map_app_err)?
        .into_iter()
        .map(|project| ProjectListItem {
            path_exists: Path::new(&project.path).is_dir(),
            project,
        })
        .collect())
}

/// Resolve `<project>`: id, then path (compared canonicalized, so `.` and
/// trailing slashes work), then exact name. A path that is a directory but
/// not registered gets told how to register it.
fn resolve_project(
    store: &SkillStore,
    reference: &str,
) -> anyhow::Result<app_lib::core::skill_store::ProjectRecord> {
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

fn show_project(
    store: &SkillStore,
    reference: &str,
    agent: Option<&str>,
) -> anyhow::Result<ProjectShowReport> {
    let record = resolve_project(store, reference)?;
    let project = list_projects(store)?
        .into_iter()
        .find(|item| item.project.id == record.id)
        .ok_or_else(|| anyhow!("project summary missing"))?;
    let groups = project_cmd::project_agent_groups(store, &record);
    let agents = project_cmd::get_project_agent_targets_internal(store, record.id.clone())
        .map_err(map_app_err)?
        .into_iter()
        .filter_map(|row| {
            let group = groups.iter().find(|group| group.key == row.key)?;
            Some(ProjectShowAgent {
                shared_by: group.shared_by.clone(),
                skills_dir: group.skills_root.clone(),
                key: row.key,
                display_name: row.display_name,
                installed: row.installed,
                enabled: row.enabled,
            })
        })
        .collect();
    let filter = match agent {
        Some(agent) => Some(
            project_cmd::project_agent_group(store, &record, agent)
                .ok_or_else(|| map_app_err(project_cmd::no_project_agent(store, agent)))?
                .key,
        ),
        None => None,
    };
    let skills = project_cmd::get_project_skills_internal(store, record.id.clone())
        .map_err(map_app_err)?
        .into_iter()
        .filter(|skill| filter.as_ref().is_none_or(|key| &skill.agent == key))
        .collect();
    Ok(ProjectShowReport {
        project,
        agents,
        skills,
    })
}

fn add_project(store: &SkillStore, path: &Path, dry_run: bool) -> anyhow::Result<ProjectAddReport> {
    let record = project_cmd::prepare_project_record(store, path).map_err(map_app_err)?;
    let claude = Path::new(&record.path).join(".claude");
    let created_dirs: Vec<String> = [claude.join("skills"), claude.join("skills-disabled")]
        .into_iter()
        .filter(|dir| !dir.is_dir())
        .map(|dir| dir.to_string_lossy().to_string())
        .collect();
    let project_id = if dry_run {
        None
    } else {
        // Pass what the caller gave, not the stored spelling: preparing the
        // stored spelling again could resolve to a different directory on
        // Windows (`\\?\C:\repo.` and `C:\repo`).
        let dto = project_cmd::add_project_internal(store, path.to_string_lossy().to_string())
            .map_err(map_app_err)?;
        Some(dto.id)
    };
    Ok(ProjectAddReport {
        ok: true,
        dry_run,
        project_id,
        name: record.name,
        path: record.path,
        created_dirs,
    })
}

/// Library skill ids from explicit refs, or a preset's current members.
fn project_skill_selection(
    store: &SkillStore,
    references: &[String],
    preset: Option<&str>,
) -> anyhow::Result<(Vec<app_lib::core::skill_store::SkillRecord>, Option<String>)> {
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

fn deploy_to_project(
    store: &SkillStore,
    reference: &str,
    references: &[String],
    preset: Option<&str>,
    agents: &[String],
    dry_run: bool,
) -> anyhow::Result<ProjectDeploymentReport> {
    let record = resolve_project(store, reference)?;
    let (skills, preset_name) = project_skill_selection(store, references, preset)?;
    let skill_ids: Vec<String> = skills.iter().map(|skill| skill.id.clone()).collect();
    let agents = dedup_keys(agents);

    let plan = project_cmd::plan_project_deploy(store, &record.id, &skill_ids, &agents)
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

fn undeploy_from_project(
    store: &SkillStore,
    reference: &str,
    references: &[String],
    preset: Option<&str>,
    agents: &[String],
    force: bool,
    shared: bool,
    dry_run: bool,
) -> anyhow::Result<ProjectDeploymentReport> {
    let record = resolve_project(store, reference)?;
    let (skills, preset_name) = project_skill_selection(store, references, preset)?;
    let skill_ids: Vec<String> = skills.iter().map(|skill| skill.id.clone()).collect();
    let agents = dedup_keys(agents);

    let plan = project_cmd::plan_project_undeploy(store, &record.id, &skill_ids, &agents)
        .map_err(map_app_err)?;
    if !shared && !agents.is_empty() {
        let folders =
            project_cmd::project_removals_shared_with_others(store, &record, &plan, &agents);
        if !folders.is_empty() {
            return Err(map_app_err(scenario_service::shared_folder_refusal(folders)));
        }
    }
    if !force {
        if let Some(conflict) = project_cmd::project_removal_conflicts(&plan) {
            return Err(refused(
                conflict,
                "`projects import` keeps that content. Ask the user before using --force: \
                 it deletes it",
            ));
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

fn import_from_project(
    store: &SkillStore,
    reference: &str,
    relative_path: &str,
    agent: &str,
    force: bool,
    dry_run: bool,
) -> anyhow::Result<ProjectImportReport> {
    let record = resolve_project(store, reference)?;
    let plan = project_cmd::plan_project_import(store, &record.id, relative_path, agent)
        .map_err(map_app_err)?;
    if let Some(refusal) = project_cmd::project_import_refusal(&plan, force) {
        return Err(refused(
            refusal,
            "Ask the user before using --force: it replaces the library copy",
        ));
    }
    let result = if dry_run {
        plan
    } else {
        project_cmd::import_project_skill_to_center_internal(
            store,
            record.id.clone(),
            relative_path.to_string(),
            agent.to_string(),
            force,
        )
        .map_err(map_app_err)?
    };
    Ok(ProjectImportReport {
        ok: true,
        dry_run,
        result,
    })
}

// ── git ───────────────────────────────────────────────────────────────────

fn run_git(
    args: GitArgs,
    store: &SkillStore,
    has_skills_root: bool,
    json: bool,
) -> anyhow::Result<()> {
    // The app applies the saved git engine (git2 / system) and proxy before
    // anything that can reach the network; the CLI does the same.
    git_cmd::sync_engine_pref(store);
    match args.command {
        GitCommand::Status => {
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json)
        }
        GitCommand::Init => {
            git_cmd::init_backup_repo(store)?;
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json);
        }
        GitCommand::Clone { url } => {
            // `--skills-root` may point anywhere, so a populated folder that is
            // not a repo is refused rather than merged into the clone.
            git_cmd::clone_backup(store, &url, has_skills_root)?;
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json);
            print_deploy_hint(json);
        }
        GitCommand::SetRemote { url } => {
            git_cmd::set_backup_remote(store, &url)?;
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json);
        }
        GitCommand::Pull => {
            // Same engine gate as the GUI sync (object merge by default,
            // merge_engine=system opts out). A raw line merge from this CLI
            // would read as an old-client violation on other devices (§6).
            let dir = central_repo::skills_dir();
            {
                let _lock = RepoLock::acquire_foreground("git pull")?;
                let device = store
                    .get_setting("backup_device_name")
                    .ok()
                    .flatten()
                    .map(|v| git_backup::sanitize_device_name(&v))
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(git_backup::default_device_name);
                let _ = git_backup::configure_device_identity(&dir, &device);
                merge::gated_pull_unlocked(store, &dir)?;
            }
            // Reconcile the DB from the merged metadata (takes its own lock).
            sync_metadata::reindex_from_metadata(store)?;
            print_json(&git_backup::get_status(&dir)?, json);
        }
        GitCommand::Push => {
            git_backup::push(&central_repo::skills_dir())?;
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json);
        }
        GitCommand::Commit { message } => {
            let tag = git_cmd::commit_backup_snapshot(store, &message)?;
            print_json(&serde_json::json!({"ok": true, "tag": tag}), json);
        }
        GitCommand::Versions { limit } => print_json(
            &git_backup::list_snapshot_versions(&central_repo::skills_dir(), limit)?,
            json,
        ),
        GitCommand::Restore { tag } => {
            git_cmd::restore_backup_version(store, &tag)?;
            print_json(&git_backup::get_status(&central_repo::skills_dir())?, json);
            print_deploy_hint(json);
        }
        GitCommand::PruneSyncRefs => {
            let removed = git_backup::prune_hidden_refs_on_remote(&central_repo::skills_dir())?;
            print_json(&serde_json::json!({ "removed": removed }), json);
        }
    }
    Ok(())
}

// ── replica ───────────────────────────────────────────────────────────────

fn run_replicas(args: ReplicasArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        ReplicasCommand::Pack { out } => print_json(&replica_package::pack(store, &out)?, json),
        ReplicasCommand::Add { target, name, cli } => {
            let report = replica_remote::add(store, &target, name.as_deref(), cli.as_deref())?;
            print_json(&report, json);
        }
        ReplicasCommand::List => print_json(&replica_remote::list(store)?, json),
        ReplicasCommand::Sync {
            name,
            dry_run,
            replace,
            replace_all,
        } => {
            let choice = ReplaceChoice {
                all: replace_all,
                names: replace,
            };
            let report = replica_remote::sync(store, &name, choice, dry_run)?;
            print_json(&report, json);
            check_failed(&report.report.failed)?;
        }
        ReplicasCommand::Remove { name } => {
            print_json(&replica_remote::remove(store, &name)?, json);
        }
    }
    Ok(())
}

fn check_failed(failed: &[Failure]) -> anyhow::Result<()> {
    if !failed.is_empty() {
        bail!(
            "{} item(s) failed; the report's `failed` says why, and the rest were applied",
            failed.len()
        );
    }
    Ok(())
}

#[derive(Serialize)]
struct LeaveReport {
    left: bool,
    git_paused: bool,
    failed: Vec<Failure>,
}

fn run_replica(args: ReplicaArgs, store: &SkillStore, json: bool) -> anyhow::Result<()> {
    match args.command {
        ReplicaCommand::Apply {
            package,
            dry_run,
            replace,
            replace_all,
        } => {
            let choice = ReplaceChoice {
                all: replace_all,
                names: replace,
            };
            let mut stdin = tempfile::NamedTempFile::new()?;
            let package = if package == Path::new("-") {
                std::io::copy(&mut std::io::stdin().lock(), &mut stdin)?;
                stdin.path()
            } else {
                &package
            };
            let report = replica_apply::apply(store, package, &choice, dry_run)?;
            print_json(&report, json);
            check_failed(&report.failed)?;
        }
        ReplicaCommand::Status { files } => {
            print_json(&replica_state::status(store, files)?, json);
        }
        ReplicaCommand::Leave => {
            let failed: Vec<Failure> = replica_state::leave(store)?.into_iter().collect();
            let report = LeaveReport {
                left: true,
                git_paused: replica_state::is_replica(),
                failed,
            };
            print_json(&report, json);
            if let Some(failure) = report.failed.first() {
                bail!("this library has left its source, but {}", failure.message);
            }
        }
    }
    Ok(())
}

// ── helpers ───────────────────────────────────────────────────────────────

/// A restore leaves the agents' folders alone; say how to deploy. On stderr
/// and only without `--json`, so the JSON on stdout stays as it was.
fn print_deploy_hint(json: bool) {
    if !json {
        eprintln!(
            "Nothing was deployed to agents. Deploy with `presets deploy <PRESET> --agent <AGENT>` \
             or `skills deploy <SKILL> --agent <AGENT>`."
        );
    }
}

/// Keep the `AppError` itself in the chain rather than only its sentence:
/// `main` downcasts it to emit a machine-readable JSON envelope for the kinds
/// that carry details (a deployment refusal names the paths in the way).
/// The `--json` failure envelope.
///
/// Most failures are one sentence and `COMMAND_FAILED`. A few carry specifics
/// the caller has to act on rather than repeat — a deployment refusal names
/// the paths in the way — and those pass their structure straight through, so
/// an agent can say which directory is blocking and offer the way out (#363).
fn error_envelope(err: &anyhow::Error) -> serde_json::Value {
    let message = format!("{err:#}");
    if let Some(selection) = err.downcast_ref::<SkillSelectionError>() {
        let mut value = serde_json::json!({
            "ok": false,
            "code": selection.code,
            "message": message.clone(),
            "error": message,
        });
        if !selection.candidates.is_empty() {
            value["details"] = serde_json::json!({ "candidates": selection.candidates });
        }
        return value;
    }
    match err.downcast_ref::<AppError>() {
        Some(app_err) if app_err.details.is_some() => {
            let mut value = serde_json::to_value(app_err).unwrap();
            let object = value.as_object_mut().unwrap();
            object.insert("ok".into(), serde_json::Value::Bool(false));
            // Derive the code from the kind that is already on the wire, so a
            // future detail-carrying kind cannot ship a contradicting code.
            let code = object
                .get("kind")
                .and_then(|kind| kind.as_str())
                .unwrap_or("command_failed")
                .to_ascii_uppercase();
            object.insert("code".into(), serde_json::Value::String(code));
            object.insert("error".into(), serde_json::Value::String(message));
            value
        }
        _ => serde_json::json!({
            "ok": false,
            "code": "COMMAND_FAILED",
            "message": message.clone(),
            "error": message,
        }),
    }
}

fn map_app_err(e: AppError) -> anyhow::Error {
    anyhow::Error::new(e)
}

/// Add to a refusal what its caller should do next. An agent often runs a
/// command without having read any documentation, so the refusal itself has to
/// say whose decision a flag is. Only the CLI adds this: the app shows the
/// same errors and has no flags. Other errors pass through unchanged.
fn refused(mut e: AppError, next: &str) -> anyhow::Error {
    if e.details.is_some() {
        e.message = format!("{}. {next}", e.message);
    }
    map_app_err(e)
}

/// See [`refused`]; for the edited copies an undeploy will not delete.
fn undeploy_refused(e: AppError) -> anyhow::Error {
    refused(e, "Ask the user before using --force: it deletes that content")
}

/// The refused paths a plain-text error message does not name already.
fn unnamed_conflicts(err: &anyhow::Error) -> Vec<String> {
    let message = format!("{err:#}");
    err.downcast_ref::<AppError>()
        .and_then(|e| e.details.as_ref())
        .map(|details| {
            details
                .conflicts
                .iter()
                .filter(|c| !message.contains(&c.path))
                .map(|c| format!("  {}: {}", c.path, c.reason))
                .collect()
        })
        .unwrap_or_default()
}

fn print_json<T: Serialize>(value: &T, json: bool) {
    let rendered = if json {
        serde_json::to_string(value).unwrap()
    } else {
        serde_json::to_string_pretty(value).unwrap()
    };
    println!("{rendered}");
}

#[cfg(test)]
mod tests {
    /// An agent has to name the directory that is in the way and say the
    /// contents survived. Flattening the refusal into one sentence is what
    /// made that impossible, so the paths must reach the envelope as data.
    #[test]
    fn a_deployment_refusal_keeps_its_paths_in_the_json_envelope() {
        let err = map_app_err(AppError::target_conflict(
            "Refusing to deploy: 1 of 2 target(s) …",
            vec![app_lib::core::error::TargetConflictDetail {
                path: "/home/me/.claude/skills/db".to_string(),
                reason: "is not a managed deployment".to_string(),
            }],
        ));

        let envelope = error_envelope(&err);
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["code"], "TARGET_CONFLICT");
        assert_eq!(envelope["kind"], "target_conflict");
        assert_eq!(
            envelope["details"]["conflicts"][0]["path"],
            "/home/me/.claude/skills/db"
        );
    }

    /// Everything else keeps the shape callers already parse.
    #[test]
    fn an_ordinary_failure_keeps_the_command_failed_envelope() {
        let envelope = error_envelope(&anyhow!("no agent key provided"));
        assert_eq!(envelope["code"], "COMMAND_FAILED");
        assert_eq!(envelope["message"], "no agent key provided");
        assert!(envelope.get("details").is_none());
    }

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
    }

    /// `skills install <repo>` on a repository that groups its skills under
    /// `skills/` used to copy that whole folder in as one skill and report
    /// success. It must refuse and name the skills to choose from instead.
    #[test]
    fn a_source_with_several_skills_is_refused_with_its_candidates() {
        let tmp = tempdir().unwrap();
        let repo = tmp.path();
        write_skill(&repo.join("skills/alpha"), "alpha");
        write_skill(&repo.join("skills/beta"), "beta-name");

        let err = single_skill_dir(repo, &repo.join("skills")).unwrap_err();
        let envelope = error_envelope(&err);
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["code"], "MULTIPLE_SKILLS_FOUND");
        let candidates = envelope["details"]["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 2);
        // Relative to the repository root, so the path can go straight into a
        // `…/tree/<branch>/<path>` URL.
        assert_eq!(candidates[0]["path"], "skills/alpha");
        assert_eq!(candidates[0]["name"], "alpha");
        assert_eq!(candidates[1]["path"], "skills/beta");
        assert_eq!(candidates[1]["name"], "beta-name");
    }

    #[test]
    fn a_source_with_no_skill_is_refused() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("docs")).unwrap();

        let err = single_skill_dir(tmp.path(), tmp.path()).unwrap_err();
        let envelope = error_envelope(&err);
        assert_eq!(envelope["code"], "SKILL_NOT_FOUND");
        assert!(envelope.get("details").is_none());
    }

    #[test]
    fn a_source_with_one_skill_resolves_to_it() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_skill(root, "root-skill");
        assert_eq!(single_skill_dir(root, root).unwrap(), root);

        let nested = tempdir().unwrap();
        write_skill(&nested.path().join("skills/only"), "only");
        assert_eq!(
            single_skill_dir(nested.path(), nested.path()).unwrap(),
            nested.path().join("skills/only")
        );
    }

    /// The scan follows directory links, so a link to a skill elsewhere on
    /// disk must not count as one of the source's skills.
    #[cfg(unix)]
    #[test]
    fn a_linked_skill_outside_the_source_is_not_a_candidate() {
        let outside = tempdir().unwrap();
        write_skill(&outside.path().join("elsewhere"), "elsewhere");
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_skill(&root.join("skills/inside"), "inside");
        std::os::unix::fs::symlink(
            outside.path().join("elsewhere"),
            root.join("skills/linked"),
        )
        .unwrap();

        assert_eq!(
            single_skill_dir(root, &root.join("skills")).unwrap(),
            root.join("skills/inside")
        );
    }

    use super::*;
    use app_lib::core::skill_store::{ScenarioRecord, SkillRecord};
    use app_lib::core::tool_adapters::{CustomToolDef, ToolCategory};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn agents_add_custom_registers_the_agent_and_rejects_a_duplicate() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let skills = tmp.path().join("hermes-work/skills");
        let args = |key: &str| match Cli::try_parse_from([
            "skills-manager-cli",
            "agents",
            "add-custom",
            key,
            "--path",
            skills.to_str().unwrap(),
            "--name",
            "Hermes Work",
            "--project-path",
            ".hermes/skills",
        ])
        .unwrap()
        .command
        {
            Commands::Tools(args) => args,
            other => panic!("unexpected command {other:?}"),
        };

        run_tools(args("hermes-work"), &store, true).unwrap();
        let custom = tool_service::get_custom_tools(&store);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].key, "hermes-work");
        assert_eq!(custom[0].display_name, "Hermes Work");
        assert_eq!(
            custom[0].project_relative_skills_dir.as_deref(),
            Some(".hermes/skills")
        );

        assert!(run_tools(args("hermes-work"), &store, true).is_err());
        assert_eq!(tool_service::get_custom_tools(&store).len(), 1);
    }

    #[test]
    fn deployment_dry_runs_refuse_a_foreign_target_without_changes() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let source = tmp.path().join("central/demo");
        let target_root = tmp.path().join("agent-skills");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target_root).unwrap();
        fs::write(source.join("SKILL.md"), "# Demo\n").unwrap();
        tool_service::set_custom_tools(
            &store,
            &[CustomToolDef {
                key: "test_agent".to_string(),
                display_name: "Test Agent".to_string(),
                skills_dir: target_root.to_string_lossy().to_string(),
                project_relative_skills_dir: None,
                category: ToolCategory::Coding,
                icon: None,
            }],
        )
        .unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "skill-demo".to_string(),
                name: "demo".to_string(),
                description: None,
                source_type: "local".to_string(),
                source_ref: Some(source.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: source.to_string_lossy().to_string(),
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
        store
            .insert_scenario(&ScenarioRecord {
                id: "preset-demo".to_string(),
                name: "Demo".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store
            .add_skill_to_scenario("preset-demo", "skill-demo")
            .unwrap();

        let target = target_root.join("demo");
        let foreign = tmp.path().join("foreign");
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("mine.txt"), "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&foreign, &target).unwrap();
        #[cfg(not(unix))]
        {
            fs::create_dir_all(&target).unwrap();
            fs::write(target.join("mine.txt"), "keep").unwrap();
        }

        let skill_err = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            true,
            false,
        )
        .unwrap_err();
        let preset_err = run_preset_deployment(
            &store,
            "Demo",
            &["test_agent".to_string()],
            true,
            true,
            false,
        )
        .unwrap_err();
        let sync_err = run_sync(&store, Some("Demo"), Some("test_agent"), true).unwrap_err();
        assert_eq!(store.get_active_scenario_id().unwrap(), None);
        assert!(store.get_all_targets().unwrap().is_empty());
        let real_skill_err = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap_err();
        let real_preset_err = run_preset_deployment(
            &store,
            "Demo",
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap_err();
        let real_sync_err = run_sync(&store, Some("Demo"), Some("test_agent"), false).unwrap_err();
        for error in [
            skill_err,
            preset_err,
            sync_err,
            real_skill_err,
            real_preset_err,
            real_sync_err,
        ] {
            let envelope = error_envelope(&error);
            assert_eq!(envelope["code"], "TARGET_CONFLICT");
            assert_eq!(
                envelope["details"]["conflicts"][0]["path"],
                target.to_string_lossy().as_ref()
            );
        }
        assert_eq!(fs::read_to_string(target.join("mine.txt")).unwrap(), "keep");
        assert!(store.get_all_targets().unwrap().is_empty());
    }

    #[test]
    fn parses_agent_friendly_commands_and_aliases() {
        let cli = Cli::try_parse_from([
            "skills-manager-cli",
            "--json",
            "skills",
            "deploy",
            "browser",
            "--to",
            "codex",
            "--agent",
            "claude_code",
            "--dry-run",
        ])
        .unwrap();
        assert!(cli.json);
        assert!(matches!(
            cli.command,
            Commands::Skills(SkillsArgs {
                command: SkillsCommand::Deploy {
                    agents,
                    dry_run: true,
                    ..
                }
            }) if agents == vec!["codex", "claude_code"]
        ));

        let cli = Cli::try_parse_from([
            "skills-manager-cli",
            "skills",
            "list",
            "--query",
            "react",
            "--tag",
            "frontend",
            "--preset",
            "Web Dev",
            "--deployed-to",
            "claude_code",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Skills(SkillsArgs {
                command: SkillsCommand::List {
                    query: Some(query),
                    tags,
                    preset: Some(preset),
                    deployed_to: Some(agent),
                    ..
                }
            }) if query == "react"
                && tags == vec!["frontend"]
                && preset == "Web Dev"
                && agent == "claude_code"
        ));

        let cli = Cli::try_parse_from([
            "skills-manager-cli",
            "agents",
            "enable",
            "codex",
            "claude_code",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Tools(ToolsArgs {
                command: ToolsCommand::Enable { agents }
            }) if agents == vec!["codex", "claude_code"]
        ));

        let cli = Cli::try_parse_from([
            "skills-manager-cli",
            "presets",
            "open",
            "Web Dev",
            "--agent",
            "codex",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Presets(PresetArgs {
                command: PresetCommand::Deploy {
                    reference,
                    agents,
                    ..
                }
            }) if reference == "Web Dev" && agents == vec!["codex"]
        ));
    }

    /// `--help` is where an agent learns a command, so none may be blank, and
    /// the legacy commands still run without being offered.
    #[test]
    fn every_offered_command_says_what_it_does() {
        fn walk(command: &clap::Command, path: &str, hidden: &mut Vec<String>) {
            for sub in command.get_subcommands() {
                let path = format!("{path} {}", sub.get_name());
                if sub.is_hide_set() {
                    hidden.push(path.trim().to_string());
                    continue;
                }
                assert!(sub.get_about().is_some(), "no description:{path}");
                walk(sub, &path, hidden);
            }
        }
        let mut hidden = Vec::new();
        walk(&<Cli as clap::CommandFactory>::command(), "", &mut hidden);
        assert_eq!(
            hidden,
            [
                "skills enable",
                "skills disable",
                "skills sync",
                "presets apply",
                "presets deactivate"
            ]
        );
        assert!(Cli::try_parse_from(["skills-manager-cli", "skills", "sync"]).is_ok());
    }

    #[test]
    fn a_search_for_a_nested_skill_finds_its_bundle() {
        let tmp = tempdir().unwrap();
        let (store, _) = sync_mode_fixture(tmp.path(), "copy");
        let nested = tmp.path().join("central/demo/parts/tokens");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("SKILL.md"), "---\nname: design:tokens\n---\n").unwrap();
        let search = |query| {
            list_skills_filtered(&store, Some(query), &[], None, None, false, false, None).unwrap()
        };

        let found = search("Design:Tokens");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "demo");
        assert_eq!(found[0].children, ["design:tokens"]);
        assert!(search("no-such-skill").is_empty());
    }

    #[test]
    fn an_unknown_agent_error_names_the_installed_ones() {
        let tmp = tempdir().unwrap();
        let (store, _) = sync_mode_fixture(tmp.path(), "copy");
        let demo = ["demo".to_string()];
        let claude = ["claude".to_string()];
        let deployment = |deploy| run_skill_deployment(&store, &demo, &claude, deploy, true, false);
        for err in [
            deployment(true).unwrap_err(),
            deployment(false).unwrap_err(),
            run_set_agents_enabled(&store, &claude, false).unwrap_err(),
            list_skills_filtered(&store, None, &[], None, Some("claude"), false, false, None)
                .unwrap_err(),
        ] {
            let message = err.to_string();
            assert!(message.starts_with("unknown agent: claude. "), "{message}");
            assert!(message.contains("test_agent"), "{message}");
        }
    }

    #[test]
    fn update_and_check_take_several_skills() {
        let tmp = tempdir().unwrap();
        let (store, _) = sync_mode_fixture(tmp.path(), "copy");
        let mut record = store.get_skill_by_id("skill-demo").unwrap().unwrap();
        record.id = "skill-site".to_string();
        record.name = "site".to_string();
        record.source_type = "well-known".to_string();
        record.central_path = tmp.path().join("central/site").to_string_lossy().to_string();
        store.insert_skill(&record).unwrap();

        let dispatch = |args: &[&str]| {
            let cli = Cli::try_parse_from(
                ["skills-manager-cli", "skills"].iter().chain(args).copied(),
            )
            .unwrap();
            match cli.command {
                Commands::Skills(SkillsArgs {
                    command: SkillsCommand::Check { references, all, force, offline },
                }) => run_check(&store, &references, all, force, offline)
                    .map(|reports| reports.into_iter().map(|r| r.name).collect::<Vec<_>>()),
                Commands::Skills(SkillsArgs {
                    command: SkillsCommand::Update { references, all },
                }) => run_update(&store, &references, all)
                    .map(|reports| reports.into_iter().map(|r| r.name).collect()),
                _ => unreachable!(),
            }
        };
        for command in ["check", "update"] {
            // Naming one twice is still one report.
            assert_eq!(dispatch(&[command, "site", "demo", "site"]).unwrap(), ["site", "demo"]);
            assert!(dispatch(&[command, "demo", "--all"]).is_err());
            assert!(dispatch(&[command]).is_err());
        }

        // A name that does not exist stops the command before it updates any.
        let source = tmp.path().join("source/demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), "---\nname: demo\n---\nnew\n").unwrap();
        let mut demo = store.get_skill_by_id("skill-demo").unwrap().unwrap();
        demo.id = "skill-moved".to_string();
        demo.name = "moved".to_string();
        demo.source_ref = Some(source.to_string_lossy().to_string());
        demo.central_path = tmp.path().join("central/moved").to_string_lossy().to_string();
        fs::create_dir_all(&demo.central_path).unwrap();
        let installed = Path::new(&demo.central_path).join("SKILL.md");
        fs::write(&installed, "---\nname: demo\n---\nold\n").unwrap();
        store.insert_skill(&demo).unwrap();
        assert!(dispatch(&["update", "moved", "missing"]).is_err());
        assert!(fs::read_to_string(&installed).unwrap().contains("old"));
    }

    /// One library skill `demo` and one custom agent `test_agent` deploying to
    /// `<tmp>/agent-skills`, with `sync_mode` set to `mode`.
    fn point_test_agent_at(store: &SkillStore, root: &Path) {
        tool_service::set_custom_tools(
            store,
            &[CustomToolDef {
                key: "test_agent".to_string(),
                display_name: "Test Agent".to_string(),
                skills_dir: root.to_string_lossy().to_string(),
                project_relative_skills_dir: None,
                category: ToolCategory::Coding,
                icon: None,
            }],
        )
        .unwrap();
        // Built-in agents resolve under the real `$HOME`: a command run without
        // `--agent` would deploy the fixture into the developer's own agents.
        let builtins: Vec<String> = app_lib::core::tool_adapters::default_tool_adapters()
            .into_iter()
            .map(|adapter| adapter.key)
            .collect();
        store
            .set_setting("disabled_tools", &serde_json::to_string(&builtins).unwrap())
            .unwrap();
    }

    /// Undeploying one of two agents that read a folder either dropped its
    /// record while it still loaded the skill, or took the skill from the other
    /// one without a word.
    #[test]
    fn an_undeploy_from_a_shared_folder_needs_shared() {
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let mut agents = tool_service::get_custom_tools(&store);
        agents.push(CustomToolDef {
            key: "neighbour".to_string(),
            display_name: "Neighbour".to_string(),
            ..agents[0].clone()
        });
        tool_service::set_custom_tools(&store, &agents).unwrap();
        // A disabled agent still reads its folder.
        let mut disabled = tool_service::get_disabled_tools(&store);
        disabled.push("neighbour".to_string());
        store
            .set_setting("disabled_tools", &serde_json::to_string(&disabled).unwrap())
            .unwrap();
        store
            .insert_scenario(&ScenarioRecord {
                id: "web".to_string(),
                name: "Web".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario("web", "skill-demo").unwrap();
        let copy = root.join("demo");
        let deploy = |agents: &[&str]| {
            let agents: Vec<String> = agents.iter().map(|key| key.to_string()).collect();
            scenario_service::add_skills_to_tools(&store, &["skill-demo".to_string()], &agents)
                .unwrap();
        };
        let undeploy = |preset: bool, agents: &[&str], dry_run: bool, shared: bool| {
            let agents: Vec<String> = agents.iter().map(|key| key.to_string()).collect();
            if preset {
                undeploy_preset(&store, "web", &agents, dry_run, false, shared).map(|r| r.agents)
            } else {
                undeploy_skills(&store, &["demo".to_string()], &agents, dry_run, false, shared)
                    .map(|r| r.agents)
            }
        };
        let refused = |result: anyhow::Result<Vec<String>>| {
            let envelope = error_envelope(&result.unwrap_err());
            assert_eq!(envelope["code"], "TARGET_CONFLICT");
            let conflicts = envelope["details"]["conflicts"].as_array().unwrap().clone();
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0]["path"], copy.to_string_lossy().as_ref());
            assert_eq!(conflicts[0]["reason"], "is also read by neighbour");
            // An agent that never read the docs learns here whose call it is.
            let message = envelope["message"].as_str().unwrap();
            assert!(message.contains("if they agree, --shared"), "{message}");
            assert!(copy.join("SKILL.md").is_file());
        };

        // The skill is there for both, whichever of them it was deployed to.
        deploy(&["test_agent"]);
        let conflict = undeploy(false, &["neighbour"], false, false).unwrap_err();
        assert!(format!("{conflict:#}").contains("is also read by test_agent"));
        undeploy(false, &["neighbour"], false, true).unwrap();
        assert!(!copy.exists());

        for preset in [false, true] {
            deploy(&["test_agent"]);
            // The neighbour has a record there, or only reads the folder.
            for neighbour_recorded in [false, true] {
                if neighbour_recorded {
                    let row = store.get_all_targets().unwrap().remove(0);
                    store
                        .insert_target(&app_lib::core::skill_store::SkillTargetRecord {
                            id: "neighbour".to_string(),
                            tool: "neighbour".to_string(),
                            ..row
                        })
                        .unwrap();
                }
                let rows = store.get_all_targets().unwrap().len();
                refused(undeploy(preset, &["test_agent"], true, false));
                refused(undeploy(preset, &["test_agent"], false, false));
                assert_eq!(store.get_all_targets().unwrap().len(), rows);
            }

            assert_eq!(
                undeploy(preset, &["test_agent"], false, true).unwrap(),
                ["test_agent", "neighbour"]
            );
            assert!(!copy.exists());
            assert!(store.get_all_targets().unwrap().is_empty());

            // Naming everyone who reads it says the same thing.
            deploy(&["test_agent"]);
            undeploy(preset, &["test_agent", "neighbour"], false, false).unwrap();
            assert!(!copy.exists());
        }

        // Everywhere leaves nobody out.
        deploy(&["test_agent"]);
        undeploy(true, &[], false, false).unwrap();
        assert!(!copy.exists());
    }

    /// `--shared` is about the folder: what the other agent has elsewhere stays.
    /// And an agent that moved away takes nothing from those still there.
    #[test]
    fn a_shared_undeploy_leaves_other_folders_alone() {
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let point = |own: &Path, neighbour: &Path| {
            let first = tool_service::get_custom_tools(&store).remove(0);
            let agent = |key: &str, dir: &Path| CustomToolDef {
                key: key.to_string(),
                skills_dir: dir.to_string_lossy().to_string(),
                ..first.clone()
            };
            tool_service::set_custom_tools(
                &store,
                &[agent("test_agent", own), agent("neighbour", neighbour)],
            )
            .unwrap();
        };
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let both = ["test_agent".to_string(), "neighbour".to_string()];
        let demo = ["demo".to_string()];
        point(&root, &elsewhere);
        scenario_service::add_skills_to_tools(&store, &["skill-demo".to_string()], &both).unwrap();

        // The neighbour now reads the shared folder; its record is elsewhere.
        point(&root, &root);
        undeploy_skills(&store, &demo, &both[..1], false, false, false).unwrap_err();
        let report = undeploy_skills(&store, &demo, &both[..1], false, false, true).unwrap();
        assert_eq!(report.agents, both[..1]);
        assert!(!root.join("demo").exists());
        assert!(elsewhere.join("demo/SKILL.md").is_file());

        // Both in one folder, then the first one moves away.
        scenario_service::add_skills_to_tools(&store, &["skill-demo".to_string()], &both).unwrap();
        point(&elsewhere, &root);
        undeploy_skills(&store, &demo, &both[..1], false, false, false).unwrap();
        assert!(root.join("demo/SKILL.md").is_file());

        // In a batch the neighbour's other skill, in its old folder, is not
        // part of the deal. One at a time it does not come up.
        let library = tmp.path().join("central/other");
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join("SKILL.md"), "---\nname: other\n---\n").unwrap();
        let demo_record = store.get_skill_by_id("skill-demo").unwrap().unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "skill-other".to_string(),
                name: "other".to_string(),
                central_path: library.to_string_lossy().to_string(),
                source_ref: None,
                ..demo_record
            })
            .unwrap();
        point(&root, &elsewhere);
        scenario_service::add_skills_to_tools(&store, &["skill-other".to_string()], &both).unwrap();
        point(&root, &root);
        scenario_service::add_skills_to_tools(&store, &["skill-demo".to_string()], &both).unwrap();
        let batch = ["demo".to_string(), "other".to_string()];
        let rows = store.get_all_targets().unwrap().len();
        let err = undeploy_skills(&store, &batch, &both[..1], false, false, true).unwrap_err();
        assert!(format!("{err:#}").contains("one at a time"), "{err:#}");
        assert_eq!(store.get_all_targets().unwrap().len(), rows);
        undeploy_skills(&store, &demo, &both[..1], false, false, true).unwrap();
        assert!(!root.join("demo").exists());
        assert!(elsewhere.join("other/SKILL.md").is_file());
    }

    /// `skills undeploy` and `presets undeploy` deleted a copy the user had
    /// written into. They now refuse with the machine-readable conflict and
    /// change nothing, in the dry run as in the real run; `--force` deletes
    /// it. An unedited copy goes without `--force`.
    #[test]
    fn undeploy_refuses_an_edited_copy_unless_forced() {
        for command in ["skills", "presets"] {
            let tmp = tempdir().unwrap();
            let (store, root) = sync_mode_fixture(tmp.path(), "copy");
            store
                .insert_scenario(&ScenarioRecord {
                    id: "preset-demo".to_string(),
                    name: "Demo".to_string(),
                    description: None,
                    icon: None,
                    sort_order: 0,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
            store
                .add_skill_to_scenario("preset-demo", "skill-demo")
                .unwrap();
            let agents = ["test_agent".to_string()];
            let undeploy = |dry_run: bool, force: bool| -> anyhow::Result<(usize, Vec<String>)> {
                Ok(if command == "skills" {
                    let report = run_skill_deployment(
                        &store,
                        &["demo".to_string()],
                        &agents,
                        false,
                        dry_run,
                        force,
                    )?;
                    (report.changed_pairs, report.preserved)
                } else {
                    let report =
                        run_preset_deployment(&store, "Demo", &agents, false, dry_run, force)?;
                    (report.changed_pairs, report.preserved)
                })
            };
            let deploy = || {
                run_skill_deployment(&store, &["demo".to_string()], &agents, true, false, false)
                    .unwrap()
            };
            let copy = root.join("demo");

            deploy();
            fs::write(copy.join("notes.md"), "user edit").unwrap();
            for dry_run in [true, false] {
                let err = undeploy(dry_run, false).unwrap_err();
                let envelope = error_envelope(&err);
                assert_eq!(
                    envelope["code"], "TARGET_CONFLICT",
                    "{command} dry_run={dry_run}"
                );
                let message = envelope["message"].as_str().unwrap();
                assert!(
                    message.contains("Ask the user before using --force"),
                    "{command} dry_run={dry_run}: {message}"
                );
                assert_eq!(
                    envelope["details"]["conflicts"][0]["path"],
                    copy.to_string_lossy().as_ref()
                );
                assert_eq!(
                    fs::read_to_string(copy.join("notes.md")).unwrap(),
                    "user edit"
                );
                assert_eq!(store.get_all_targets().unwrap().len(), 1, "{command}");
            }
            assert_eq!(undeploy(true, true).unwrap().0, 1, "{command}");
            assert!(copy.exists(), "{command}: a forced dry run writes nothing");

            let (_, preserved) = undeploy(false, true).unwrap();
            assert!(preserved.is_empty(), "{command}");
            assert!(!copy.exists(), "{command}: --force deletes the copy");
            assert!(store.get_all_targets().unwrap().is_empty(), "{command}");

            deploy();
            undeploy(false, false).unwrap();
            assert!(
                !copy.exists(),
                "{command}: an unedited copy needs no --force"
            );
        }
    }

    /// The agent folder was linked into the library after the copy was
    /// recorded. `--force` keeps the library's directory, and the CLI reports
    /// it as kept on purpose, not as a failed delete.
    #[cfg(unix)]
    #[test]
    fn a_forced_undeploy_keeps_the_library_and_says_so() {
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let agents = ["test_agent".to_string()];
        let run = |deploy: bool, force: bool| {
            run_skill_deployment(&store, &["demo".to_string()], &agents, deploy, false, force)
        };
        run(true, false).unwrap();
        fs::remove_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("central"), &root).unwrap();

        let report = run(false, true).unwrap();
        assert_eq!(
            report.preserved,
            vec![root.join("demo").to_string_lossy().to_string()]
        );
        assert!(tmp.path().join("central/demo/SKILL.md").is_file());
    }

    /// `sync_mode_fixture` plus a second library skill `other`, and two
    /// presets: "Demo" = `demos`, "Other" = `others`.
    fn two_preset_fixture(tmp: &Path, demos: &[&str], others: &[&str]) -> (SkillStore, PathBuf) {
        let (store, root) = sync_mode_fixture(tmp, "copy");
        let mut other = store.get_skill_by_id("skill-demo").unwrap().unwrap();
        let other_dir = tmp.join("central/other");
        fs::create_dir_all(&other_dir).unwrap();
        fs::write(other_dir.join("SKILL.md"), "---\nname: other\n---\n").unwrap();
        other.id = "skill-other".to_string();
        other.name = "other".to_string();
        other.central_path = other_dir.to_string_lossy().to_string();
        other.source_ref = Some(other.central_path.clone());
        store.insert_skill(&other).unwrap();
        for (id, name, members) in [
            ("preset-demo", "Demo", demos),
            ("preset-other", "Other", others),
        ] {
            store
                .insert_scenario(&ScenarioRecord {
                    id: id.to_string(),
                    name: name.to_string(),
                    description: None,
                    icon: None,
                    sort_order: 0,
                    created_at: 1,
                    updated_at: 1,
                })
                .unwrap();
            for skill in members {
                store.add_skill_to_scenario(id, skill).unwrap();
            }
        }
        (store, root)
    }

    fn preset_command(store: &SkillStore, command: PresetCommand) {
        run_presets(PresetArgs { command }, store, true).unwrap();
    }

    /// `presets deactivate` of the active preset switched to another preset
    /// and deployed it. It leaves no preset active now and deploys nothing.
    #[test]
    fn deactivating_the_active_preset_no_longer_switches_to_another() {
        let tmp = tempdir().unwrap();
        let (store, root) = two_preset_fixture(tmp.path(), &["skill-demo"], &["skill-other"]);
        preset_command(
            &store,
            PresetCommand::Apply {
                reference: "Demo".into(),
            },
        );
        assert!(root.join("demo").exists());

        preset_command(
            &store,
            PresetCommand::Deactivate {
                reference: "Demo".into(),
            },
        );

        assert_eq!(store.get_active_scenario_id().unwrap(), None);
        assert!(!root.join("demo").exists());
        assert!(
            !root.join("other").exists(),
            "it switched to the other preset"
        );
    }

    /// Deactivating a preset that is not the active one keeps the skills the
    /// active preset deploys and removes the rest.
    #[test]
    fn deactivating_another_preset_keeps_what_the_active_one_deploys() {
        let tmp = tempdir().unwrap();
        let (store, root) =
            two_preset_fixture(tmp.path(), &["skill-demo", "skill-other"], &["skill-demo"]);
        preset_command(
            &store,
            PresetCommand::Apply {
                reference: "Other".into(),
            },
        );
        run_preset_deployment(
            &store,
            "Demo",
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap();
        assert!(root.join("other").exists());

        preset_command(
            &store,
            PresetCommand::Deactivate {
                reference: "Demo".into(),
            },
        );

        assert!(root.join("demo").exists(), "the active preset's skill went");
        assert!(!root.join("other").exists());
        assert_eq!(
            store.get_active_scenario_id().unwrap().as_deref(),
            Some("preset-other")
        );
    }

    /// `skills sync --preset` made the preset active and removed the old
    /// active preset's skills. It only adds now.
    #[test]
    fn skills_sync_adds_a_preset_without_switching_to_it() {
        let tmp = tempdir().unwrap();
        let (store, root) = two_preset_fixture(tmp.path(), &["skill-demo"], &["skill-other"]);
        preset_command(
            &store,
            PresetCommand::Apply {
                reference: "Demo".into(),
            },
        );

        let report = run_sync(&store, Some("Other"), None, false).unwrap();

        assert!(report.ok);
        assert!(root.join("other").exists());
        assert!(
            root.join("demo").exists(),
            "it removed the active preset's skill"
        );
        assert_eq!(
            store.get_active_scenario_id().unwrap().as_deref(),
            Some("preset-demo")
        );
    }

    /// The library location is process-wide; tests that move it take turns.
    static LIBRARY_OVERRIDE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// `skills install <tmp>/src/demo --sync-preset Work`, end to end, into a
    /// library under `tmp`, with `test_agent` deploying to
    /// `<tmp>/agent-skills`. `prepare` runs first, on the store and that root.
    fn install_with_sync_preset(
        tmp: &Path,
        prepare: impl FnOnce(&SkillStore, &Path),
    ) -> (serde_json::Value, PathBuf, SkillStore) {
        let _turn = LIBRARY_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner());
        central_repo::set_runtime_base_dir_override(Some(tmp.join("library")));
        fs::create_dir_all(central_repo::skills_dir()).unwrap();
        let store = SkillStore::new(&tmp.join("skills.db")).unwrap();
        let root = tmp.join("agent-skills");
        fs::create_dir_all(&root).unwrap();
        point_test_agent_at(&store, &root);
        store.set_setting("sync_mode", "copy").unwrap();
        store
            .insert_scenario(&ScenarioRecord {
                id: "preset-work".to_string(),
                name: "Work".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        let source = tmp.join("src/demo");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: demo\ndescription: test skill\n---\n",
        )
        .unwrap();
        prepare(&store, &root);

        let report = run_install(
            &store,
            &source.to_string_lossy(),
            None,
            InstallKind::Local,
            SyncTarget::Specific("Work".to_string()),
        );
        central_repo::set_runtime_base_dir_override(None);
        (serde_json::to_value(report.unwrap()).unwrap(), root, store)
    }

    /// `install --sync` reported `synced: true` from the request alone, even
    /// when the deploy was refused, and later from records an earlier
    /// deployment left. It reports what the deploy did now.
    #[test]
    fn install_sync_preset_reports_a_full_deploy() {
        let tmp = tempdir().unwrap();
        let (report, root, store) = install_with_sync_preset(tmp.path(), |_, _| {});

        assert_eq!(report["synced"], true);
        assert_eq!(report["preset_id"], "preset-work");
        assert!(report.get("not_deployed_to").is_none(), "{report}");
        assert!(root.join("demo/SKILL.md").is_file());
        let skill_id = report["skill_id"].as_str().unwrap().to_string();
        assert_eq!(
            store.get_skill_ids_for_scenario("preset-work").unwrap(),
            [skill_id]
        );
    }

    #[test]
    fn install_sync_preset_reports_an_agent_it_could_not_deploy_to() {
        let tmp = tempdir().unwrap();
        let second = tmp.path().join("second-skills");
        // An unmanaged folder where test_agent's deploy would go: refused.
        // second_agent, listed after it, still gets the skill.
        let (report, root, _) = install_with_sync_preset(tmp.path(), |store, root| {
            fs::create_dir_all(root.join("demo")).unwrap();
            fs::create_dir_all(&second).unwrap();
            let mut tools = tool_service::get_custom_tools(store);
            tools.push(CustomToolDef {
                key: "second_agent".to_string(),
                display_name: "Second Agent".to_string(),
                skills_dir: second.to_string_lossy().to_string(),
                project_relative_skills_dir: None,
                category: ToolCategory::Coding,
                icon: None,
            });
            tool_service::set_custom_tools(store, &tools).unwrap();
        });

        assert_eq!(report["ok"], true);
        assert_eq!(report["synced"], false);
        assert_eq!(report["not_deployed_to"], serde_json::json!(["test_agent"]));
        assert!(!root.join("demo/SKILL.md").exists());
        assert!(second.join("demo/SKILL.md").is_file());
    }

    #[test]
    fn install_sync_preset_with_no_enabled_agent_is_not_synced() {
        let tmp = tempdir().unwrap();
        let (report, _root, _) = install_with_sync_preset(tmp.path(), |store, _| {
            let mut disabled = tool_service::get_disabled_tools(store);
            disabled.push("test_agent".to_string());
            tool_service::set_disabled_tools(store, &disabled).unwrap();
        });

        assert_eq!(report["synced"], false);
        assert!(report.get("not_deployed_to").is_none(), "{report}");
    }

    /// A redeploy that fails over the agent's own earlier record is reported
    /// as failed, not as deployed on the strength of that record.
    #[cfg(unix)]
    #[test]
    fn a_failed_redeploy_over_an_old_record_is_reported() {
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let outcome =
            app_lib::core::scenario_service::deploy_skill_to_enabled_agents(&store, "skill-demo")
                .unwrap();
        assert_eq!(outcome.failed, Vec::<String>::new());
        // New library content, and something foreign where the copy was.
        let mut skill = store.get_skill_by_id("skill-demo").unwrap().unwrap();
        skill.content_hash = Some("v2".to_string());
        store
            .update_skill_after_reinstall(
                &skill.id,
                &skill.name,
                skill.description.as_deref(),
                &skill.source_type,
                skill.source_ref.as_deref(),
                None,
                None,
                None,
                None,
                None,
                skill.content_hash.as_deref(),
                &skill.update_status,
            )
            .unwrap();
        fs::remove_dir_all(root.join("demo")).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("demo")).unwrap();

        let outcome =
            app_lib::core::scenario_service::deploy_skill_to_enabled_agents(&store, "skill-demo")
                .unwrap();

        assert_eq!(outcome.agents, ["test_agent"]);
        assert_eq!(outcome.failed, ["test_agent"]);
    }

    /// With no active preset (launches no longer pick one), `install --sync`
    /// installed library-only and exited 0. It fails before installing now.
    #[test]
    fn install_sync_without_an_active_preset_fails_before_installing() {
        let tmp = tempdir().unwrap();
        let (store, _root) = sync_mode_fixture(tmp.path(), "copy");
        let missing = tmp.path().join("not-installed");

        let err = run_install(
            &store,
            &missing.to_string_lossy(),
            None,
            InstallKind::Local,
            SyncTarget::Active,
        )
        .unwrap_err();

        assert!(err.to_string().contains("no active preset"), "{err:#}");
    }

    /// `--force` that fails to delete the copy is a failure, not a copy kept
    /// on purpose: the user asked for it gone.
    #[cfg(unix)]
    #[test]
    fn a_forced_undeploy_that_cannot_delete_the_copy_fails() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let agents = ["test_agent".to_string()];
        let run = |deploy: bool, force: bool| {
            run_skill_deployment(&store, &["demo".to_string()], &agents, deploy, false, force)
        };
        run(true, false).unwrap();
        fs::write(root.join("demo/notes.md"), "user edit").unwrap();

        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
        let outcome = run(false, true);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();

        let err = outcome.unwrap_err();
        assert!(
            format!("{err:#}").contains("target path still exists"),
            "{err:#}"
        );
        assert!(root.join("demo").is_dir());
    }

    /// #718: after an agent's skills directory moves, `skills deploy` counts
    /// the pair recorded at the old path, redeploys it to the new one, and
    /// reports the old copy instead of deleting it (it may hold edits).
    #[test]
    fn deploy_treats_stale_target_path_as_drifted_and_keeps_the_old_copy() {
        let tmp = tempdir().unwrap();
        let (store, old_root) = sync_mode_fixture(tmp.path(), "copy");
        let deploy = |dry_run: bool| {
            run_skill_deployment(
                &store,
                &["demo".to_string()],
                &["test_agent".to_string()],
                true,
                dry_run,
                false,
            )
            .unwrap()
        };

        assert_eq!(deploy(false).changed_pairs, 1);
        assert_eq!(deploy(false).changed_pairs, 0);
        let old_target = old_root.join("demo");
        fs::write(old_target.join("notes.md"), "user edit").unwrap();

        let new_root = tmp.path().join("new-agent-skills");
        fs::create_dir_all(&new_root).unwrap();
        point_test_agent_at(&store, &new_root);

        assert_eq!(deploy(true).changed_pairs, 1, "dry run sees the stale path");
        assert!(!new_root.join("demo").exists(), "dry run writes nothing");

        let audit_before = store.list_audit(None).unwrap().len();
        let report = deploy(false);
        assert!(report.ok);
        assert_eq!(report.changed_pairs, 1);
        assert_eq!(store.list_audit(None).unwrap().len(), audit_before + 1);
        assert!(new_root.join("demo/SKILL.md").is_file());
        assert_eq!(
            fs::read_to_string(old_target.join("notes.md")).unwrap(),
            "user edit",
            "the old copy is left alone"
        );
        assert_eq!(report.preserved, vec![old_target.to_string_lossy().to_string()]);
        let targets = store.get_all_targets().unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(PathBuf::from(&targets[0].target_path), new_root.join("demo"));

        assert_eq!(deploy(false).changed_pairs, 0, "nothing left to do");
    }

    /// A write that failed was only logged; the report judged by the record and
    /// the folder an earlier deployment had left.
    #[cfg(unix)]
    #[test]
    fn a_deploy_reports_the_write_that_failed() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let deploy = || {
            run_skill_deployment(
                &store,
                &["demo".to_string()],
                &["test_agent".to_string()],
                true,
                false,
                false,
            )
        };
        deploy().unwrap();
        fs::remove_dir_all(root.join("demo")).unwrap();
        let library = store.get_skill_by_id("skill-demo").unwrap().unwrap().central_path;
        fs::set_permissions(Path::new(&library).join("SKILL.md"), fs::Permissions::from_mode(0o000))
            .unwrap();

        let message = format!("{:#}", deploy().unwrap_err());

        assert!(message.contains("Permission denied"), "{message}");
        assert!(!root.join("demo").exists());
    }

    /// A deploy leaves an edited copy as it is, so it may still hold an old
    /// version. The report names it, or "ok" would read as "up to date".
    #[test]
    fn a_deploy_names_the_edited_copy_it_left_alone() {
        let tmp = tempdir().unwrap();
        let (store, root) = sync_mode_fixture(tmp.path(), "copy");
        let deploy = || {
            run_skill_deployment(
                &store,
                &["demo".to_string()],
                &["test_agent".to_string()],
                true,
                false,
                false,
            )
            .unwrap()
        };
        assert!(deploy().preserved.is_empty());
        fs::write(root.join("demo/notes.md"), "user edit").unwrap();

        let report = deploy();

        assert_eq!(report.changed_pairs, 0);
        assert_eq!(report.preserved, [root.join("demo").to_string_lossy()]);
        assert_eq!(fs::read_to_string(root.join("demo/notes.md")).unwrap(), "user edit");
    }

    /// A folder deleted by hand was still listed as deployed, and deploying it
    /// again wrote the files but reported no change.
    #[test]
    fn a_hand_deleted_deployment_is_reported_missing_and_redeployed() {
        for mode in ["copy", "symlink"] {
            let tmp = tempdir().unwrap();
            let (store, root) = sync_mode_fixture(tmp.path(), mode);
            let deploy = || {
                run_skill_deployment(
                    &store,
                    &["demo".to_string()],
                    &["test_agent".to_string()],
                    true,
                    false,
                    false,
                )
                .unwrap()
            };
            let deployed_to = || {
                let status = skill_status(&store, "demo").unwrap();
                let agent = status.agents.iter().find(|a| a.key == "test_agent").unwrap();
                assert_eq!(agent.deployed, !status.skill.deployed_to.is_empty());
                status.skill.deployed_to
            };
            deploy();
            assert_eq!(deployed_to(), ["test_agent"], "{mode}");

            sync_engine::remove_target(&root.join("demo")).unwrap();
            assert!(deployed_to().is_empty(), "{mode}");

            assert_eq!(deploy().changed_pairs, 1, "{mode}");
            assert!(root.join("demo/SKILL.md").is_file(), "{mode}");
            assert_eq!(deployed_to(), ["test_agent"], "{mode}");
        }
    }

    #[test]
    fn preset_deploy_treats_stale_target_path_as_drifted() {
        let tmp = tempdir().unwrap();
        let (store, _old_root) = sync_mode_fixture(tmp.path(), "copy");
        store
            .insert_scenario(&ScenarioRecord {
                id: "preset-dev".to_string(),
                name: "Dev".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store.add_skill_to_scenario("preset-dev", "skill-demo").unwrap();
        let deploy = |dry_run: bool| {
            run_preset_deployment(&store, "Dev", &["test_agent".to_string()], true, dry_run, false)
                .unwrap()
        };
        assert_eq!(deploy(false).changed_pairs, 1);
        assert_eq!(deploy(false).changed_pairs, 0);

        let new_root = tmp.path().join("new-agent-skills");
        fs::create_dir_all(&new_root).unwrap();
        point_test_agent_at(&store, &new_root);

        assert_eq!(deploy(true).changed_pairs, 1);
        assert_eq!(deploy(false).changed_pairs, 1);
        assert!(new_root.join("demo/SKILL.md").is_file());
        assert_eq!(deploy(false).changed_pairs, 0);
    }

    #[test]
    fn note_reads_sets_clears_and_dry_runs() {
        let tmp = tempdir().unwrap();
        let (store, _) = sync_mode_fixture(tmp.path(), "symlink");

        let read = run_note(&store, "demo", None, false).unwrap();
        assert_eq!((read.note.as_str(), read.changed), ("", false));

        let dry = run_note(&store, "demo", Some(" for PDFs "), true).unwrap();
        assert_eq!((dry.note.as_str(), dry.changed, dry.dry_run), ("for PDFs", true, true));
        assert_eq!(store.get_note_for_skill("skill-demo").unwrap(), None, "dry run saves nothing");

        let set = run_note(&store, "demo", Some(" for PDFs "), false).unwrap();
        assert_eq!((set.note.as_str(), set.changed), ("for PDFs", true));
        assert_eq!(show_skill(&store, "demo").unwrap().note, "for PDFs");
        assert!(!run_note(&store, "demo", Some("for PDFs"), false).unwrap().changed);

        let multiline = run_note(&store, "demo", Some("one\r\ntwo\n"), true).unwrap();
        assert_eq!(multiline.note, "one  two", "notes are one line");

        let cleared = run_note(&store, "demo", Some(""), false).unwrap();
        assert_eq!((cleared.note.as_str(), cleared.changed), ("", true));
        assert_eq!(store.get_note_for_skill("skill-demo").unwrap(), None);
    }

    fn sync_mode_fixture(tmp: &Path, mode: &str) -> (SkillStore, PathBuf) {
        let store = SkillStore::new(&tmp.join("skills.db")).unwrap();
        let source = tmp.join("central/demo");
        let target_root = tmp.join("agent-skills");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target_root).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: demo\ndescription: test skill\n---\n",
        )
        .unwrap();
        point_test_agent_at(&store, &target_root);
        store.set_setting("sync_mode", mode).unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "skill-demo".to_string(),
                name: "demo".to_string(),
                description: Some("test skill".to_string()),
                source_type: "local".to_string(),
                source_ref: Some(source.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: source.to_string_lossy().to_string(),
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
        (store, target_root)
    }

    fn recorded_mode(store: &SkillStore) -> String {
        let targets = store.get_all_targets().unwrap();
        assert_eq!(targets.len(), 1);
        targets[0].mode.clone()
    }

    /// #654: a link deployed in Symlink mode is rewritten as a copy by the next
    /// deploy after the setting changed to Copy, so the report counts it and
    /// the audit log records it, dry run included.
    #[cfg(unix)]
    #[test]
    fn deploy_counts_a_link_it_converts_after_switching_to_copy() {
        let tmp = tempdir().unwrap();
        let (store, target_root) = sync_mode_fixture(tmp.path(), "symlink");
        let deploy = |dry_run: bool| {
            run_skill_deployment(
                &store,
                &["demo".to_string()],
                &["test_agent".to_string()],
                true,
                dry_run,
                false,
            )
            .unwrap()
        };
        let target = target_root.join("demo");

        assert_eq!(deploy(false).changed_pairs, 1);
        assert!(fs::symlink_metadata(&target).unwrap().file_type().is_symlink());
        assert_eq!(recorded_mode(&store), "symlink");
        assert_eq!(deploy(false).changed_pairs, 0, "same mode: nothing to do");

        store.set_setting("sync_mode", "copy").unwrap();
        assert_eq!(deploy(true).changed_pairs, 1, "dry run sees the conversion");
        assert!(fs::symlink_metadata(&target).unwrap().file_type().is_symlink());

        let audit_before = store.list_audit(None).unwrap().len();
        assert_eq!(deploy(false).changed_pairs, 1);
        assert!(fs::symlink_metadata(&target).unwrap().is_dir());
        assert_eq!(recorded_mode(&store), "copy");
        assert_eq!(store.list_audit(None).unwrap().len(), audit_before + 1);

        assert_eq!(deploy(false).changed_pairs, 0, "converted: nothing left to do");
    }

    /// #654: changing the setting converts the links deployed in the old mode
    /// without another deploy, and leaves a recorded copy alone when switching
    /// back to Symlink (a copy still serves Symlink mode, #153).
    #[cfg(unix)]
    #[test]
    fn switching_sync_mode_converts_existing_links() {
        let tmp = tempdir().unwrap();
        let (store, target_root) = sync_mode_fixture(tmp.path(), "symlink");
        run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap();
        let target = target_root.join("demo");
        assert_eq!(
            scenario_service::resync_targets_to_sync_mode(&store).unwrap(),
            0,
            "nothing is off the current mode"
        );
        assert!(fs::symlink_metadata(&target).unwrap().file_type().is_symlink());

        store.set_setting("sync_mode", "copy").unwrap();
        assert_eq!(scenario_service::resync_targets_to_sync_mode(&store).unwrap(), 1);
        assert!(fs::symlink_metadata(&target).unwrap().is_dir());
        assert!(target.join("SKILL.md").is_file());
        assert_eq!(recorded_mode(&store), "copy");

        store.set_setting("sync_mode", "symlink").unwrap();
        assert_eq!(scenario_service::resync_targets_to_sync_mode(&store).unwrap(), 0);
        assert!(fs::symlink_metadata(&target).unwrap().is_dir());
    }

    /// An agent pointed elsewhere keeps its records now. Changing the sync
    /// mode converted its link at the old folder, a folder it no longer reads.
    #[cfg(unix)]
    #[test]
    fn switching_sync_mode_leaves_a_moved_agents_old_link_alone() {
        let tmp = tempdir().unwrap();
        let (store, target_root) = sync_mode_fixture(tmp.path(), "symlink");
        run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap();
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&moved).unwrap();
        point_test_agent_at(&store, &moved);

        store.set_setting("sync_mode", "copy").unwrap();
        assert_eq!(
            scenario_service::resync_targets_to_sync_mode(&store).unwrap(),
            0
        );

        let old = target_root.join("demo");
        assert!(fs::symlink_metadata(&old).unwrap().file_type().is_symlink());
        assert!(!moved.join("demo").exists());
    }

    #[test]
    fn skill_and_preset_deployment_round_trip() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let source = tmp.path().join("central/demo");
        let target_root = tmp.path().join("agent-skills");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target_root).unwrap();
        fs::write(
            source.join("SKILL.md"),
            "---\nname: demo\ndescription: test skill\n---\n",
        )
        .unwrap();
        fs::write(source.join("payload.txt"), "managed").unwrap();

        let test_agent = CustomToolDef {
            key: "test_agent".to_string(),
            display_name: "Test Agent".to_string(),
            skills_dir: target_root.to_string_lossy().to_string(),
            project_relative_skills_dir: None,
            category: ToolCategory::Coding,
            icon: None,
        };
        tool_service::set_custom_tools(&store, &[test_agent.clone()]).unwrap();
        store.set_setting("sync_mode", "copy").unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "skill-demo".to_string(),
                name: "demo".to_string(),
                description: Some("test skill".to_string()),
                source_type: "local".to_string(),
                source_ref: Some(source.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: source.to_string_lossy().to_string(),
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

        let dry_run = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            true,
            false,
        )
        .unwrap();
        assert_eq!(dry_run.changed_pairs, 1);
        assert!(!target_root.join("demo").exists());
        assert!(store.get_all_targets().unwrap().is_empty());

        let deployed = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap();
        assert_eq!(deployed.changed_pairs, 1);
        assert_eq!(
            fs::read_to_string(target_root.join("demo/payload.txt")).unwrap(),
            "managed"
        );
        let status = skill_status(&store, "demo").unwrap();
        assert!(status
            .agents
            .iter()
            .any(|agent| agent.key == "test_agent" && agent.deployed));

        let dry_remove = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            false,
            true,
            false,
        )
        .unwrap();
        assert_eq!(dry_remove.changed_pairs, 1);
        assert!(target_root.join("demo").exists());

        run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            false,
            false,
            false,
        )
        .unwrap();
        assert!(!target_root.join("demo").exists());
        assert!(store.get_all_targets().unwrap().is_empty());
        let audit_count = store.list_audit(None).unwrap().len();
        let noop_remove = run_skill_deployment(
            &store,
            &["demo".to_string()],
            &["test_agent".to_string()],
            false,
            false,
            false,
        )
        .unwrap();
        assert_eq!(noop_remove.changed_pairs, 0);
        assert_eq!(store.list_audit(None).unwrap().len(), audit_count);

        store
            .insert_scenario(&ScenarioRecord {
                id: "preset-web".to_string(),
                name: "Web Dev".to_string(),
                description: None,
                icon: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        store
            .add_skill_to_scenario("preset-web", "skill-demo")
            .unwrap();

        let deployed =
            run_preset_deployment(&store, "Web Dev", &["test_agent".to_string()], true, false, false)
                .unwrap();
        assert_eq!(deployed.changed_pairs, 1);
        let status = preset_status(&store, "Web Dev", &["test_agent".to_string()]).unwrap();
        assert_eq!(status.agents[0].status, "active");

        store
            .set_setting(
                "disabled_tools",
                &serde_json::to_string(&vec!["test_agent"]).unwrap(),
            )
            .unwrap();
        let status = preset_status(&store, "Web Dev", &[]).unwrap();
        assert!(status
            .agents
            .iter()
            .any(|agent| agent.key == "test_agent" && agent.status == "active"));

        tool_service::set_custom_tools(&store, &[]).unwrap();
        let status = skill_status(&store, "demo").unwrap();
        assert!(status
            .agents
            .iter()
            .any(|agent| { agent.key == "test_agent" && agent.deployed && !agent.installed }));

        run_preset_deployment(&store, "Web Dev", &[], false, false, false).unwrap();
        tool_service::set_custom_tools(&store, &[test_agent]).unwrap();
        let status = preset_status(&store, "Web Dev", &["test_agent".to_string()]).unwrap();
        assert_eq!(status.agents[0].status, "inactive");
        assert!(!target_root.join("demo").exists());

        store.set_setting("disabled_tools", "[]").unwrap();
        let missing_source = tmp.path().join("central/broken");
        store
            .insert_skill(&SkillRecord {
                id: "skill-broken".to_string(),
                name: "broken".to_string(),
                description: Some("missing source".to_string()),
                source_type: "local".to_string(),
                source_ref: Some(missing_source.to_string_lossy().to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: missing_source.to_string_lossy().to_string(),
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
        let audit_count = store.list_audit(None).unwrap().len();
        let error = run_skill_deployment(
            &store,
            &["demo".to_string(), "broken".to_string()],
            &["test_agent".to_string()],
            true,
            false,
            false,
        )
        .unwrap_err();
        assert!(error.to_string().contains("deployment incomplete"));
        assert!(target_root.join("demo").exists());
        assert!(!target_root.join("broken").exists());
        let audit = store.list_audit(None).unwrap();
        assert_eq!(audit.len(), audit_count + 1);
        assert_eq!(audit[0].action, "deploy");
        assert_eq!(audit[0].skill_id.as_deref(), Some("skill-demo"));
    }

    /// `skills update` promised a non-zero exit on failure but always exited 0,
    /// and `--all` "failed" on every website skill it could never refresh.
    #[test]
    fn update_failures_fail_the_command_and_all_skips_what_cannot_refresh() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "site".to_string(),
                name: "site".to_string(),
                description: None,
                source_type: "well-known".to_string(),
                source_ref: Some("https://example.com".to_string()),
                source_ref_resolved: None,
                source_subpath: None,
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: tmp.path().join("central/site").to_string_lossy().to_string(),
                content_hash: None,
                enabled: true,
                created_at: 1,
                updated_at: 1,
                status: "ok".to_string(),
                update_status: "unknown".to_string(),
                last_checked_at: None,
                last_check_error: None,
            })
            .unwrap();

        // Asked for by name: it cannot be refreshed, and the exit code says so.
        let named = run_update(&store, &["site".to_string()], false).unwrap();
        assert!(named[0].error.is_some());
        assert!(!named[0].skipped);
        assert!(update_outcome(&named).is_err());

        // `--all` means every skill that can be refreshed: passed over, no failure.
        let all = run_update(&store, &[], true).unwrap();
        assert!(all[0].error.is_none());
        assert!(all[0].skipped);
        assert!(update_outcome(&all).is_ok());

        // Through the command's own dispatch, so dropping the check there fails
        // this test too.
        let dispatch = |args: &[&str]| {
            let cli = Cli::try_parse_from(
                std::iter::once("skills-manager-cli").chain(args.iter().copied()),
            )
            .unwrap();
            let Commands::Skills(args) = cli.command else {
                unreachable!()
            };
            run_skills(args, &store, true)
        };
        assert!(dispatch(&["skills", "update", "site"]).is_err());
        assert!(dispatch(&["skills", "update", "--all"]).is_ok());

        // A held-back update is reported, not failed.
        let held_back = UpdateReport {
            update_status: "update_available".to_string(),
            skill_id: "x".to_string(),
            name: "x".to_string(),
            source_type: "git".to_string(),
            refreshed: false,
            error: None,
            skipped: false,
            held_back_removals: vec!["library: notes.md".to_string()],
            held_back_changes: Vec::new(),
            kept_copies: Vec::new(),
        };
        assert!(update_outcome(&[held_back]).is_ok());
    }

    #[test]
    fn update_all_skips_terminal_sources_and_reports_the_state() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        store
            .insert_skill(&SkillRecord {
                id: "gone".into(),
                name: "gone".into(),
                description: None,
                source_type: "git".into(),
                source_ref: Some("file:///missing".into()),
                source_ref_resolved: None,
                source_subpath: Some("skills/gone".into()),
                source_branch: None,
                source_revision: None,
                remote_revision: None,
                central_path: tmp.path().join("gone").display().to_string(),
                content_hash: None,
                enabled: true,
                created_at: 1,
                updated_at: 1,
                status: "ok".into(),
                update_status: "source_gone".into(),
                last_checked_at: Some(1),
                last_check_error: None,
            })
            .unwrap();
        let reports = run_update(&store, &[], true).unwrap();
        assert_eq!(reports.len(), 1);
        let json = serde_json::to_value(&reports[0]).unwrap();
        assert_eq!(json["update_status"], "source_gone");
        assert_eq!(json["skipped"], true);
        assert_eq!(json["refreshed"], false);
        assert!(json["error"].is_null());
        assert!(update_outcome(&reports).is_ok());
        let check = run_check(&store, &[], true, false, false).unwrap();
        assert_eq!(check[0].update_status, "source_gone");
    }

    #[test]
    fn held_back_update_keeps_legacy_strings_and_serializes_change_kinds() {
        let changes = vec![
            cmd::PendingRemoval {
                path: "gone.md".into(),
                kind: cmd::PendingRemovalKind::Removed,
            },
            cmd::PendingRemoval {
                path: "edited.md".into(),
                kind: cmd::PendingRemovalKind::Overwritten,
            },
        ];
        let mut report = UpdateReport {
            update_status: "update_available".into(),
            skill_id: "x".into(),
            name: "x".into(),
            source_type: "git".into(),
            refreshed: false,
            error: None,
            skipped: false,
            held_back_removals: changes.iter().map(describe_pending_removal).collect(),
            held_back_changes: changes,
            kept_copies: Vec::new(),
        };
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["held_back_removals"],
            serde_json::json!(["library: gone.md", "library: edited.md"])
        );
        assert_eq!(
            json["held_back_changes"],
            serde_json::json!([
                {"path": "gone.md", "kind": "removed"},
                {"path": "edited.md", "kind": "overwritten"},
            ])
        );
        report.held_back_removals.clear();
        report.held_back_changes.clear();
        let json = serde_json::to_value(&report).unwrap();
        assert!(json.get("held_back_removals").is_none());
        assert!(json.get("held_back_changes").is_none());
    }

    /// A dry run has to fail where the real run fails; it used to preview a
    /// success for refs it could not resolve, and for an adopt `--git-url`
    /// the real run refuses.
    #[test]
    fn dry_runs_refuse_what_the_real_run_refuses() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let missing = vec!["no-such-skill".to_string()];
        assert!(run_remove(&store, &missing, false, true).is_err());

        let scan = tmp.path().join("agent-skills");
        write_skill(&scan.join("one"), "one");
        write_skill(&scan.join("two"), "two");
        let err = run_adopt(
            &store,
            &[scan],
            Some("https://github.com/owner/repo/tree/main/one"),
            None,
            true,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("exactly one adoptable skill"));
    }

    /// `skills check` on a local skill used to answer `skipped: true` with
    /// whatever status was stored, which reads as "checked, up to date" (#590).
    #[test]
    fn check_compares_a_local_skill_with_its_source_folder() {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let source = tmp.path().join("work/demo");
        let central = tmp.path().join("central/demo");
        for dir in [&source, &central] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();
        }
        let hash = installer::hash_local_source(&source).unwrap();
        let record = |id: &str, source_type: &str| SkillRecord {
            id: id.to_string(),
            name: id.to_string(),
            description: None,
            source_type: source_type.to_string(),
            source_ref: Some(source.to_string_lossy().to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: central.with_file_name(id).to_string_lossy().to_string(),
            content_hash: Some(hash.clone()),
            enabled: true,
            created_at: 1,
            updated_at: 1,
            status: "ok".to_string(),
            update_status: "unknown".to_string(),
            last_checked_at: None,
            last_check_error: None,
        };
        // As an install leaves it: checked a moment ago, nothing compared yet.
        let mut installed = record("demo", "local");
        installed.update_status = "local_only".to_string();
        installed.last_checked_at = Some(chrono::Utc::now().timestamp_millis());
        store.insert_skill(&installed).unwrap();
        let check = || {
            run_check(&store, &["demo".to_string()], false, false, false)
                .unwrap()
                .remove(0)
        };

        let report = check();
        assert!(!report.skipped);
        assert_eq!(report.update_status, "up_to_date");

        fs::write(source.join("SKILL.md"), "---\nname: demo\n---\nedited\n").unwrap();
        assert_eq!(check().update_status, "update_available");

        fs::remove_dir_all(&source).unwrap();
        assert_eq!(check().update_status, "source_missing");

        store.insert_skill(&record("imported", "import")).unwrap();
        let report = run_check(&store, &["imported".to_string()], false, false, false)
            .unwrap()
            .remove(0);
        assert_eq!(report.update_status, "source_missing");

        store.insert_skill(&record("site", "well-known")).unwrap();
        let report = run_check(&store, &["site".to_string()], false, true, false)
            .unwrap()
            .remove(0);
        assert!(report.skipped);
    }

    #[test]
    fn check_offline_skips_remote_sources_and_checks_local_skills() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from([&["skills-manager-cli", "skills", "check", "--all"], args].concat())
        };
        assert!(parse(&["--offline"]).is_ok());
        assert!(parse(&["--offline", "--force"]).is_err());

        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        let source = tmp.path().join("work/demo");
        let central = tmp.path().join("central/demo");
        for dir in [&source, &central] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("SKILL.md"), "---\nname: demo\n---\n").unwrap();
        }
        let hash = installer::hash_local_source(&source).unwrap();
        let base_record = |id: &str, source_type: &str, source_ref: &str| SkillRecord {
            id: id.to_string(),
            name: id.to_string(),
            description: None,
            source_type: source_type.to_string(),
            source_ref: Some(source_ref.to_string()),
            source_ref_resolved: None,
            source_subpath: None,
            source_branch: None,
            source_revision: None,
            remote_revision: None,
            central_path: central.with_file_name(id).to_string_lossy().to_string(),
            content_hash: Some(hash.clone()),
            enabled: true,
            created_at: 1,
            updated_at: 1,
            status: "ok".to_string(),
            update_status: "unknown".to_string(),
            last_checked_at: None,
            last_check_error: None,
        };

        let mut local_skill = base_record("demo", "local", &source.to_string_lossy());
        local_skill.update_status = "local_only".to_string();
        store.insert_skill(&local_skill).unwrap();

        let mut git_skill = base_record("remote-git", "git", "https://127.0.0.1:1/nonexistent.git");
        git_skill.update_status = "up_to_date".to_string();
        store.insert_skill(&git_skill).unwrap();

        let mut skillssh_skill = base_record("remote-skillssh", "skillssh", "owner/repo");
        skillssh_skill.update_status = "error".to_string();
        skillssh_skill.last_check_error = Some("previous network error".to_string());
        store.insert_skill(&skillssh_skill).unwrap();

        let reports = run_check(&store, &[], true, false, true).unwrap();
        assert_eq!(reports.len(), 3);

        let local_report = reports.iter().find(|r| r.skill_id == "demo").unwrap();
        assert!(!local_report.skipped);
        assert_eq!(local_report.update_status, "up_to_date");

        let git_report = reports.iter().find(|r| r.skill_id == "remote-git").unwrap();
        assert!(git_report.skipped);
        assert_eq!(git_report.update_status, "up_to_date");
        assert!(git_report.last_check_error.is_none());

        let skillssh_report = reports.iter().find(|r| r.skill_id == "remote-skillssh").unwrap();
        assert!(skillssh_report.skipped);
        assert_eq!(skillssh_report.update_status, "error");
        assert_eq!(
            skillssh_report.last_check_error.as_deref(),
            Some("previous network error")
        );
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;
    use app_lib::core::skill_store::SkillRecord;
    use app_lib::core::tool_adapters::{CustomToolDef, ToolCategory};
    use std::fs;
    use tempfile::{tempdir, TempDir};

    struct Fx {
        tmp: TempDir,
        store: SkillStore,
        repo: PathBuf,
    }

    fn write_skill(dir: &Path, name: &str, body: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n{body}\n")).unwrap();
    }

    /// A store with a custom agent whose project directory is `.test/skills`,
    /// one library skill `demo`, and one registered project.
    fn fixture() -> Fx {
        let tmp = tempdir().unwrap();
        let store = SkillStore::new(&tmp.path().join("skills.db")).unwrap();
        tool_service::set_custom_tools(
            &store,
            &[CustomToolDef {
                key: "test_agent".to_string(),
                display_name: "Test Agent".to_string(),
                skills_dir: tmp.path().join("agent-skills").to_string_lossy().to_string(),
                project_relative_skills_dir: Some(".test/skills".to_string()),
                category: ToolCategory::Coding,
                icon: None,
            }],
        )
        .unwrap();
        let central = tmp.path().join("central/demo");
        write_skill(&central, "demo", "# Demo");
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
        Fx { tmp, store, repo }
    }

    fn repo_ref(fx: &Fx) -> String {
        fx.repo.to_string_lossy().to_string()
    }

    fn envelope_code(err: &anyhow::Error) -> String {
        error_envelope(err)["code"].as_str().unwrap().to_string()
    }

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("skills-manager-cli").chain(args.iter().copied()))
    }

    #[test]
    fn replica_commands_parse() {
        for line in [
            "replicas pack package.zip",
            "replicas add me@vps --name vps --cli /opt/skills-manager-cli",
            "replicas list",
            "replicas sync vps --dry-run",
            "replicas sync vps --replace code-review",
            "replicas remove vps",
            "replica apply - --dry-run",
            "replica status --files",
            "replica apply package.zip --dry-run",
            "replica apply package.zip --replace code-review --replace preset",
            "replica apply package.zip --replace-all",
            "replica status",
            "replica leave",
        ] {
            let args: Vec<_> = line.split(' ').collect();
            assert!(parse(&args).is_ok(), "{line}");
        }
    }

    #[test]
    fn replace_and_replace_all_are_exclusive() {
        let err = parse(&[
            "replica",
            "apply",
            "p.zip",
            "--replace",
            "a",
            "--replace-all",
        ]);
        assert_eq!(
            err.unwrap_err().kind(),
            clap::error::ErrorKind::ArgumentConflict
        );
    }

    #[test]
    fn parses_project_commands() {
        assert!(parse(&["projects", "deploy", ".", "demo", "--agent", "codex", "--dry-run"]).is_ok());
        assert!(parse(&["projects", "deploy", ".", "--preset", "Web", "--to", "codex"]).is_ok());
        assert!(parse(&["projects", "deploy", ".", "demo"]).is_err(), "--agent is required");
        assert!(parse(&["projects", "deploy", ".", "--agent", "codex"]).is_err(), "skills or --preset");
        assert!(
            parse(&["projects", "deploy", ".", "demo", "--preset", "Web", "--agent", "codex"]).is_err(),
            "skills and --preset are exclusive"
        );
        assert!(parse(&["projects", "undeploy", ".", "demo"]).is_ok(), "--agent is optional");
        assert!(parse(&["projects", "undeploy", ".", "demo", "--force", "--from", "codex"]).is_ok());
        assert!(parse(&["projects", "import", ".", "mine"]).is_err(), "--agent is required");
        assert!(parse(&["--json", "projects", "show", ".", "--agent", "codex"]).is_ok());
    }

    /// `--skills-root` opens another database, which has no projects.
    #[test]
    fn projects_commands_refuse_skills_root() {
        let cli = parse(&["--skills-root", "/tmp/elsewhere", "projects", "list"]).unwrap();
        let err = reject_skills_root_for_projects(&cli).unwrap_err();
        assert!(err.to_string().contains("--skills-root"));
        let other = parse(&["--skills-root", "/tmp/elsewhere", "skills", "list"]).unwrap();
        assert!(reject_skills_root_for_projects(&other).is_ok());
        let plain = parse(&["projects", "list"]).unwrap();
        assert!(reject_skills_root_for_projects(&plain).is_ok());
    }

    #[test]
    fn resolve_project_accepts_any_spelling_and_explains_an_unregistered_dir() {
        let fx = fixture();
        let id = fx.store.get_all_projects().unwrap()[0].id.clone();
        for spelling in [repo_ref(&fx), format!("{}/", repo_ref(&fx)), id.clone(), "repo".to_string()] {
            assert_eq!(resolve_project(&fx.store, &spelling).unwrap().id, id, "{spelling}");
        }
        let other = fx.tmp.path().join("other");
        fs::create_dir_all(&other).unwrap();
        let err = resolve_project(&fx.store, &other.to_string_lossy()).unwrap_err();
        assert!(err.to_string().contains("projects add"), "{err}");
        let err = resolve_project(&fx.store, "nope").unwrap_err();
        assert!(err.to_string().contains("projects list"), "{err}");
    }

    #[test]
    fn project_dry_runs_write_nothing() {
        let fx = fixture();
        let repo = repo_ref(&fx);
        let target = fx.repo.join(".test/skills/demo");

        // add --dry-run: no row, no directories.
        let fresh = fx.tmp.path().join("fresh");
        fs::create_dir_all(&fresh).unwrap();
        let report = add_project(&fx.store, &fresh, true).unwrap();
        assert!(report.project_id.is_none());
        assert_eq!(report.created_dirs.len(), 2);
        assert!(!fresh.join(".claude").exists());
        assert_eq!(fx.store.get_all_projects().unwrap().len(), 1);

        // deploy --dry-run: reported, not written.
        let report = deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], true).unwrap();
        assert_eq!(report.targets[0].result, "would_create");
        assert!(fs::symlink_metadata(&target).is_err());
        assert!(fx.store.list_audit(None).unwrap().is_empty());

        // a real deploy, so there is something to undeploy.
        let report = deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        assert_eq!(report.targets[0].result, "created");
        assert!(target.join("SKILL.md").is_file());
        let audits = fx.store.list_audit(None).unwrap().len();

        // undeploy --dry-run: reported, not removed.
        let report = undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &[], false, false, true).unwrap();
        assert_eq!(report.targets[0].result, "would_remove");
        assert!(target.join("SKILL.md").is_file());
        assert_eq!(fx.store.list_audit(None).unwrap().len(), audits);

        // import --dry-run of a project-only skill: no library row.
        write_skill(&fx.repo.join(".test/skills/mine"), "mine", "# Mine");
        let report = import_from_project(&fx.store, &repo, "mine", "test_agent", false, true).unwrap();
        assert_eq!(report.result.action, project_cmd::ProjectImportAction::Create);
        assert_eq!(fx.store.get_all_skills().unwrap().len(), 1);

        // remove --dry-run: still registered.
        let mut cli = parse(&["projects", "remove", &repo, "--dry-run"]).unwrap();
        let Commands::Projects(args) = std::mem::replace(&mut cli.command, Commands::Repo(RepoArgs { command: RepoCommand::Status })) else {
            unreachable!()
        };
        run_projects(args, &fx.store, true).unwrap();
        assert_eq!(fx.store.get_all_projects().unwrap().len(), 1);
    }

    /// Something else sits where the skill would go: the dry run must refuse
    /// with the machine-readable conflict, exactly as the real run would.
    #[test]
    fn deploy_refuses_a_foreign_directory_in_dry_run_and_real_run() {
        let fx = fixture();
        let squatter = fx.repo.join(".test/skills/demo");
        fs::create_dir_all(&squatter).unwrap();
        fs::write(squatter.join("notes.txt"), "not a skill").unwrap();

        for dry_run in [true, false] {
            let err = deploy_to_project(&fx.store, &repo_ref(&fx), &["demo".into()], None, &["test_agent".into()], dry_run).unwrap_err();
            assert_eq!(envelope_code(&err), "TARGET_CONFLICT", "dry_run={dry_run}: {err:#}");
        }
        assert_eq!(fs::read_to_string(squatter.join("notes.txt")).unwrap(), "not a skill");
    }

    #[test]
    fn undeploy_refuses_an_edited_copy_in_dry_run_and_removes_it_with_force() {
        let fx = fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        let repo = repo_ref(&fx);
        deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        let copy = fx.repo.join(".test/skills/demo");
        fs::write(copy.join("SKILL.md"), "---\nname: demo\n---\n# Edited\n").unwrap();

        for dry_run in [true, false] {
            let err = undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &[], false, false, dry_run).unwrap_err();
            assert_eq!(envelope_code(&err), "TARGET_CONFLICT", "dry_run={dry_run}");
            assert!(err.to_string().contains("Ask the user before using --force"), "{err}");
            // Without --json the paths are not in the sentence.
            let lines = unnamed_conflicts(&err);
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("demo: has content not in the library"), "{lines:?}");
            assert!(copy.join("SKILL.md").is_file());
        }
        let report = undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &[], true, false, false).unwrap();
        assert_eq!(report.targets[0].result, "removed");
        assert!(!copy.exists());
    }

    #[test]
    fn a_project_undeploy_from_a_shared_folder_needs_shared() {
        let fx = fixture();
        let mut agents = tool_service::get_custom_tools(&fx.store);
        agents.push(CustomToolDef { key: "neighbour".to_string(), ..agents[0].clone() });
        agents.push(CustomToolDef {
            key: "no_project_folder".to_string(),
            project_relative_skills_dir: Some(String::new()),
            ..agents[0].clone()
        });
        tool_service::set_custom_tools(&fx.store, &agents).unwrap();
        let repo = repo_ref(&fx);
        let copy = fx.repo.join(".test/skills/demo");
        let undeploy = |agents: &[&str], shared: bool, dry_run: bool| {
            let agents: Vec<String> = agents.iter().map(|key| key.to_string()).collect();
            undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &agents, false, shared, dry_run)
        };
        let deploy = || {
            deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        };

        deploy();
        for dry_run in [true, false] {
            let err = undeploy(&["test_agent"], false, dry_run).unwrap_err();
            assert_eq!(envelope_code(&err), "TARGET_CONFLICT");
            assert!(format!("{err:#}").contains("is also read by neighbour. Tell the user which agents; if they agree, --shared"), "{err:#}");
            assert!(fs::symlink_metadata(&copy).is_ok());
        }
        for (agents, shared) in [
            (&["test_agent"][..], true),
            (&["test_agent", "neighbour"][..], false),
            (&[][..], false),
        ] {
            deploy();
            undeploy(agents, shared, false).unwrap();
            assert!(fs::symlink_metadata(&copy).is_err());
        }

        // Nobody reads a disabled copy.
        deploy();
        let disabled = fx.repo.join(".test/skills-disabled");
        fs::create_dir_all(&disabled).unwrap();
        fs::rename(&copy, disabled.join("demo")).unwrap();
        undeploy(&["test_agent"], false, false).unwrap();
        assert!(fs::symlink_metadata(disabled.join("demo")).is_err());

        // Unless that folder is a link to one somebody reads.
        #[cfg(unix)]
        {
            let mut agents = tool_service::get_custom_tools(&fx.store);
            agents.push(CustomToolDef {
                key: "other".to_string(),
                project_relative_skills_dir: Some(".other/skills".to_string()),
                ..agents[0].clone()
            });
            tool_service::set_custom_tools(&fx.store, &agents).unwrap();
            deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["other".into()], false).unwrap();
            fs::remove_dir(&disabled).unwrap();
            std::os::unix::fs::symlink(fx.repo.join(".other/skills"), &disabled).unwrap();
            let err = undeploy(&["test_agent"], false, false).unwrap_err();
            assert!(format!("{err:#}").contains("is also read by other"), "{err:#}");
            assert!(fs::symlink_metadata(fx.repo.join(".other/skills/demo")).is_ok());
        }
    }

    /// Codex has its own project folder and reads `.agents/skills` as well.
    #[test]
    fn a_project_folder_another_agent_also_scans_is_shared() {
        let fx = fixture();
        let mut agents = tool_service::get_custom_tools(&fx.store);
        agents[0].project_relative_skills_dir = Some(".agents/skills".to_string());
        tool_service::set_custom_tools(&fx.store, &agents).unwrap();
        // With a path of its own it counts as installed on any machine.
        let codex = fx.tmp.path().join("codex-skills").to_string_lossy().to_string();
        tool_service::set_custom_tool_paths(&fx.store, &[("codex".to_string(), codex)].into()).unwrap();
        let repo = repo_ref(&fx);
        deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();

        let err = undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false, false, false).unwrap_err();

        let conflicts = error_envelope(&err)["details"]["conflicts"].clone();
        assert!(conflicts[0]["reason"].as_str().unwrap().contains("codex"), "{conflicts}");
    }

    /// Repositories link one agent's skills folder to another's.
    #[cfg(unix)]
    #[test]
    fn a_project_folder_linked_to_another_agents_is_shared() {
        let fx = fixture();
        let mut agents = tool_service::get_custom_tools(&fx.store);
        agents.push(CustomToolDef {
            key: "neighbour".to_string(),
            project_relative_skills_dir: Some(".neighbour/skills".to_string()),
            ..agents[0].clone()
        });
        tool_service::set_custom_tools(&fx.store, &agents).unwrap();
        let repo = repo_ref(&fx);
        deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        fs::create_dir_all(fx.repo.join(".neighbour")).unwrap();
        std::os::unix::fs::symlink(fx.repo.join(".test/skills"), fx.repo.join(".neighbour/skills")).unwrap();

        let err = undeploy_from_project(&fx.store, &repo, &["demo".into()], None, &["neighbour".into()], false, false, false).unwrap_err();

        assert!(format!("{err:#}").contains("is also read by test_agent"));
        assert!(fs::symlink_metadata(fx.repo.join(".test/skills/demo")).is_ok());
    }

    /// The dry run of an import that would overwrite a differing library copy
    /// refuses it the way the real run does.
    #[test]
    fn import_dry_run_refuses_an_overwrite_without_force() {
        let fx = fixture();
        fx.store.set_setting("sync_mode", "copy").unwrap();
        let repo = repo_ref(&fx);
        deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        fs::write(fx.repo.join(".test/skills/demo/SKILL.md"), "---\nname: demo\n---\n# Better\n").unwrap();

        for dry_run in [true, false] {
            let err = import_from_project(&fx.store, &repo, "demo", "test_agent", false, dry_run).unwrap_err();
            assert_eq!(envelope_code(&err), "TARGET_CONFLICT");
            assert!(err.to_string().contains("Ask the user before using --force"), "{err}");
        }
        let ok = import_from_project(&fx.store, &repo, "demo", "test_agent", true, true).unwrap();
        assert_eq!(ok.result.action, project_cmd::ProjectImportAction::Overwrite);
    }

    /// Review finding 1: the CLI must delete the copy it planned and checked
    /// (the disabled one), never the unrelated files in the enabled slot, and
    /// report that path.
    #[test]
    fn undeploy_removes_the_planned_copy_not_the_enabled_slot() {
        let fx = fixture();
        let disabled = fx.repo.join(".test/skills-disabled/demo");
        fs::create_dir_all(&disabled).unwrap();
        fs::copy(fx.tmp.path().join("central/demo/SKILL.md"), disabled.join("SKILL.md")).unwrap();
        let junk = fx.repo.join(".test/skills/demo");
        fs::create_dir_all(&junk).unwrap();
        fs::write(junk.join("notes.txt"), "mine").unwrap();

        let report = undeploy_from_project(&fx.store, &repo_ref(&fx), &["demo".into()], None, &[], false, false, false).unwrap();
        assert_eq!(report.targets.len(), 1);
        assert_eq!(PathBuf::from(&report.targets[0].path), disabled);
        assert!(!disabled.exists(), "the planned copy is removed");
        assert_eq!(fs::read_to_string(junk.join("notes.txt")).unwrap(), "mine");
    }

    #[test]
    fn deploy_is_idempotent_and_reports_already_deployed() {
        let fx = fixture();
        let repo = repo_ref(&fx);
        deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        let again = deploy_to_project(&fx.store, &repo, &["demo".into()], None, &["test_agent".into()], false).unwrap();
        assert_eq!(again.targets[0].result, "already_deployed");
        assert_eq!(again.changed_pairs, 0);
    }

    #[test]
    fn bundle_children_lists_nested_skills_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ckw-design");
        fs::create_dir_all(root.join("design-system")).unwrap();
        fs::create_dir_all(root.join("nested/deep")).unwrap();
        fs::write(root.join("SKILL.md"), "---\nname: ckw-design\ndescription: entry\n---\n# entry\n")
            .unwrap();
        fs::write(
            root.join("design-system/SKILL.md"),
            "---\nname: design-system\ndescription: sys\n---\n",
        )
        .unwrap();
        fs::write(root.join("nested/deep/skill.md"), "no frontmatter here").unwrap();
        fs::write(root.join("README.md"), "not a skill").unwrap();
        // A dependency's own skill is not part of the bundle.
        fs::create_dir_all(root.join("node_modules/dep")).unwrap();
        fs::write(root.join("node_modules/dep/SKILL.md"), "---\nname: dep\n---\n").unwrap();
        // Neither is what a link leads to: here the bundle itself and its
        // neighbours.
        let other = dir.path().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("SKILL.md"), "---\nname: other\n---\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("..", root.join("up")).unwrap();

        let children = bundle_children(&root);
        assert_eq!(children, vec!["deep".to_string(), "design-system".to_string()]);

        // A plain single skill folder has no children.
        let plain = dir.path().join("plain");
        fs::create_dir_all(&plain).unwrap();
        fs::write(plain.join("SKILL.md"), "---\nname: plain\n---\n").unwrap();
        assert!(bundle_children(&plain).is_empty());
    }
}
