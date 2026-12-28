//! The source's side of a sync over SSH: its list of replicas, and the two
//! commands it runs on one. Everything the replica decides, it decides itself.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::apply::ApplyReport;
use super::package::{pack_for, PROTOCOL};
use super::plan::{ItemStep, ReplaceChoice};
use super::state::ReplicaStatus;
use crate::core::skill_store::SkillStore;
use crate::core::sync_metadata::with_repo_lock;
use crate::core::{central_repo, host_process};

/// In the database, so it stays out of Git.
const SETTING: &str = "replicas";
/// Where the CLI is looked for: on the PATH, where the README installs it, and
/// where the app puts its own copy. `cmd.exe` does not know `~`.
const PLACES: [&str; 4] = [
    "skills-manager-cli",
    "~/.local/bin/skills-manager-cli",
    "~/.skills-manager/bin/skills-manager-cli",
    r"%USERPROFILE%\.skills-manager\bin\skills-manager-cli",
];
const INSTALL: &str = "https://github.com/xingkongliang/skills-manager#cli";

#[derive(Clone, Serialize, Deserialize)]
pub struct Replica {
    pub name: String,
    /// What `ssh` gets: `user@host`, or a name from its configuration.
    pub target: String,
    /// How that machine's shell starts the CLI.
    pub cli: String,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
    /// Skills and presets left alone at the last sync, which can be replaced.
    pub differing: Vec<String>,
}

#[derive(Serialize)]
pub struct SyncReport {
    pub name: String,
    pub skipped_links: Vec<String>, // "<skill path>/<link>"
    #[serde(flatten)]
    pub report: ApplyReport,
}

pub fn list(store: &SkillStore) -> Result<Vec<Replica>> {
    match store.get_setting(SETTING)? {
        Some(body) => serde_json::from_str(&body).context("cannot read the list of replicas"),
        None => Ok(Vec::new()),
    }
}

fn update<T>(store: &SkillStore, f: impl FnOnce(&mut Vec<Replica>) -> Result<T>) -> Result<T> {
    with_repo_lock("update replicas", || {
        let mut replicas = list(store)?;
        let done = f(&mut replicas)?;
        store.set_setting(SETTING, &serde_json::to_string(&replicas)?)?;
        Ok(done)
    })
}

/// Checks the connection and adds the replica. The report is a preview:
/// nothing is synced yet.
pub fn add(
    store: &SkillStore,
    target: &str,
    name: Option<&str>,
    cli: Option<&str>,
) -> Result<SyncReport> {
    check_word("address", target)?;
    let host = target.trim_start_matches("ssh://");
    let host = host.rsplit('@').next().unwrap_or(host);
    let name = name.unwrap_or(host).trim();
    ensure!(!name.is_empty(), "the name is empty");
    let free = |replicas: &[Replica]| {
        let taken = replicas
            .iter()
            .find(|r| r.name == name || r.target == target);
        match taken {
            Some(other) => bail!("{} is already added, as '{}'", other.target, other.name),
            None => Ok(()),
        }
    };
    free(&list(store)?)?;

    let mut replica = Replica {
        name: name.to_string(),
        target: target.to_string(),
        cli: String::new(),
        last_synced_at: None,
        last_error: None,
        differing: Vec::new(),
    };
    connect(target)?;
    let status = match cli {
        Some(cli) => {
            check_command(cli)?;
            replica.cli = cli.to_string();
            ask_status(&replica)?
        }
        None => find_cli(&mut replica)?,
    };
    let preview = send(store, &replica, &status, ReplaceChoice::default(), true)?;
    update(store, |replicas| {
        free(replicas)?;
        replicas.push(replica);
        Ok(())
    })?;
    Ok(preview)
}

/// Stops syncing. The other machine is not told, and keeps its skills.
pub fn remove(store: &SkillStore, name: &str) -> Result<Replica> {
    update(store, |replicas| {
        let index = replicas.iter().position(|r| r.name == name);
        Ok(replicas.remove(index.with_context(|| unknown(name))?))
    })
}

fn unknown(name: &str) -> String {
    format!("no replica is called '{name}'; see `replicas list`")
}

pub fn sync(
    store: &SkillStore,
    name: &str,
    replace: ReplaceChoice,
    dry_run: bool,
) -> Result<SyncReport> {
    let lock = fs::File::create(central_repo::base_dir().join(".replica-sync.lock"))?;
    if !dry_run {
        // Two at once could leave the older package applied last.
        lock.lock_exclusive()?;
    }
    let replica = list(store)?.into_iter().find(|r| r.name == name);
    let replica = replica.with_context(|| unknown(name))?;
    let done =
        ask_status(&replica).and_then(|status| send(store, &replica, &status, replace, dry_run));
    if !dry_run {
        update(store, |replicas| {
            // It may have been removed meanwhile.
            if let Some(replica) = replicas.iter_mut().find(|r| r.name == name) {
                replica.note(&done);
            }
            Ok(())
        })?;
    }
    done
}

impl Replica {
    fn note(&mut self, done: &Result<SyncReport>) {
        let report = match done {
            Ok(done) => &done.report,
            Err(err) => {
                self.last_error = Some(format!("{err:#}"));
                return;
            }
        };
        let failed = report.failed.iter();
        let failed: Vec<_> = failed
            .map(|f| format!("{}: {}", f.name, f.message))
            .collect();
        self.last_error = (!failed.is_empty()).then(|| failed.join("; "));
        self.last_synced_at = Some(chrono::Utc::now().timestamp_millis());
        let items = report.plan.skills.iter().chain(&report.plan.presets);
        self.differing = items
            .filter(|step| step.replaceable())
            .map(|step: &ItemStep| step.name.clone())
            .collect();
    }
}

fn ask_status(replica: &Replica) -> Result<ReplicaStatus> {
    let status: ReplicaStatus = run(replica, "replica status --files", None)?;
    ensure!(
        status.protocol == PROTOCOL,
        "Skills Manager on {} uses sync protocol {}, but this one uses {PROTOCOL}; \
         install the same version on both",
        replica.target,
        status.protocol
    );
    Ok(status)
}

fn find_cli(replica: &mut Replica) -> Result<ReplicaStatus> {
    let mut failed = Vec::new();
    for place in PLACES {
        replica.cli = place.to_string();
        match ask_status(replica) {
            Ok(status) => return Ok(status),
            Err(err) => failed.push(err),
        }
    }
    // An old CLI says more than the places that have none.
    let telling = failed.iter().position(|err| !err.is::<NoAnswer>());
    Err(failed.swap_remove(telling.unwrap_or(0)))
}

fn send(
    store: &SkillStore,
    replica: &Replica,
    status: &ReplicaStatus,
    replace: ReplaceChoice,
    dry_run: bool,
) -> Result<SyncReport> {
    let folder = tempfile::tempdir()?;
    let package = folder.path().join("package.zip");
    let held = status.files.clone().unwrap_or_default();
    let packed = pack_for(store, &package, &held, replace, dry_run)?;
    let command = match dry_run {
        true => "replica apply - --dry-run",
        false => "replica apply -",
    };
    Ok(SyncReport {
        name: replica.name.clone(),
        skipped_links: packed.skipped_links,
        report: run(replica, command, Some(&package))?,
    })
}

/// The machine answered, but not as the CLI does.
#[derive(Debug)]
struct NoAnswer(String);

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoAnswer {}

/// Runs the CLI there and reads its answer. Every argument is a fixed word:
/// each system's shell quotes in its own way.
fn run<T: DeserializeOwned>(replica: &Replica, args: &str, stdin: Option<&Path>) -> Result<T> {
    let command = format!("{} --json {args}", replica.cli);
    let out = ssh(&replica.target, &command, stdin)?;
    if out.status.code() == Some(255) {
        bail!(unreachable(&replica.target, &out));
    }
    // A login script can print too. A sync with failed items has a report.
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut answers = stdout.lines().rev();
    if let Some(answer) = answers.find_map(|line| serde_json::from_str(line).ok()) {
        return Ok(answer);
    }

    #[derive(Deserialize)]
    struct Refusal {
        code: String,
        message: String,
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut lines = stderr.lines().rev();
    let refusal: Option<Refusal> = lines.find_map(|line| serde_json::from_str(line).ok());
    match refusal {
        // It does not know the command, or not all of it.
        Some(refusal) if refusal.code == "INVALID_ARGUMENT" => bail!(
            "Skills Manager on {} is too old to sync; update it: {INSTALL}",
            replica.target
        ),
        Some(refusal) => bail!("{}: {}", replica.target, refusal.message),
        None => bail!(NoAnswer(format!(
            "`{}` does not run on {} ({}); install it there: {INSTALL}, or give its place with --cli",
            replica.cli,
            replica.target,
            stderr.trim()
        ))),
    }
}

fn unreachable(target: &str, out: &Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let reason = stderr.trim().trim_end_matches('.');
    format!("cannot connect to {target}: {reason}")
}

/// Checks that `ssh` gets in without a question. In a terminal it may first ask
/// its own, about the other machine's fingerprint or the key's passphrase.
fn connect(target: &str) -> Result<()> {
    let refused = |out: &Output| out.status.code() == Some(255);
    let mut out = ssh(target, "exit", None)?;
    if refused(&out) && std::io::stdin().is_terminal() {
        let options = [
            "PasswordAuthentication=no",
            "KbdInteractiveAuthentication=no",
        ];
        ssh_command(&options)
            .args([target, "exit"])
            .stdout(Stdio::null())
            .status()
            .context("cannot start ssh")?;
        out = ssh(target, "exit", None)?;
    }
    ensure!(
        !refused(&out),
        "{}. `ssh {target}` must work without a password, and once in a terminal so that \
         it knows the machine. To send your key: `ssh-copy-id {target}`",
        unreachable(target, &out)
    );
    Ok(())
}

/// Runs `command` in that machine's shell. Never asks anything.
fn ssh(target: &str, command: &str, stdin: Option<&Path>) -> Result<Output> {
    let mut cmd = ssh_command(&["BatchMode=yes"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.args([target, command]);
    cmd.stdin(match stdin {
        Some(path) => fs::File::open(path)?.into(),
        None => Stdio::null(),
    });
    cmd.output().context("cannot start ssh; is it installed?")
}

fn ssh_command(options: &[&str]) -> Command {
    let mut cmd = Command::new("ssh");
    host_process::use_host_libraries(&mut cmd);
    cmd.arg("-T");
    let always = [
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=4",
        "RemoteCommand=none",
    ];
    for option in always.iter().chain(options) {
        cmd.args(["-o", option]);
    }
    cmd
}

/// `ssh` would take a leading `-` for an option.
fn check_word(what: &str, word: &str) -> Result<()> {
    ensure!(
        !word.is_empty()
            && !word.starts_with('-')
            && !word.contains(|c: char| c.is_whitespace() || c.is_control()),
        "not an SSH {what}: {word:?}"
    );
    Ok(())
}

/// The command is for the other machine's shell, so it may have quotes.
fn check_command(cli: &str) -> Result<()> {
    ensure!(
        !cli.trim().is_empty() && !cli.starts_with('-') && !cli.contains(char::is_control),
        "not a command: {cli:?}"
    );
    Ok(())
}
