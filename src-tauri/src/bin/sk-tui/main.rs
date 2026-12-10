//! sk-tui: set up skills for the current workspace (or, from the home
//! directory, for every agent) in a terminal UI. Ships next to
//! `skills-manager-cli` and calls the same `app_lib` code.

mod app;
mod backend;
mod changeset;
mod context;
mod filter;
mod i18n;
mod model;
mod skill_doc;
mod ui;
mod universal;

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _};
use app_lib::core::app_state;
use app_lib::core::cli_bridge::{self, BridgeCopyStatus};
use app_lib::core::skill_store::SkillStore;
use clap::Parser;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use serde_json::json;

use app::App;
use backend::ModeInfo;
use context::{ContextInput, ForbiddenRoot, Launch, ProjectEntry, PromptIo, RefuseReason};
use i18n::{detect_lang, tr, Key, Lang};

#[derive(Parser, Debug)]
#[command(name = "sk-tui", version, about = "Set up skills for this workspace")]
struct Args {
    /// Ignore the current directory and go straight to global mode
    #[arg(long, conflicts_with = "path")]
    global: bool,

    /// Treat <DIR> as the start directory (default: the current directory)
    #[arg(long, value_name = "DIR")]
    path: Option<PathBuf>,

    /// Interface language (default: desktop setting, then LANG, then en)
    #[arg(long, value_name = "zh|en")]
    lang: Option<String>,

    /// Print the recognised launch context as JSON and exit; never asks and
    /// never registers
    #[arg(long, hide = true)]
    print_context: bool,
}

fn main() -> anyhow::Result<()> {
    // clap handles `--version` and exits here, which has to keep working: M8
    // runs `sk-tui --version` without a terminal to validate the bridge copy.
    let args = Args::parse();

    // The desktop app publishes a copy of this binary to
    // ~/.skills-manager/bin and stamps it once the copy is complete (M8). If
    // this is that copy and the stamp does not vouch for it, the replace
    // failed half-way and the file may be older than the app that tried to
    // replace it: refuse it, as the manage-skills skill refuses an unstamped
    // CLI. Nothing is opened before this, so the desktop language setting is
    // not available yet: `--lang`, then LANG.
    let exe = std::env::current_exe().context("failed to locate the running executable")?;
    if cli_bridge::sk_tui_copy_status(&exe, env!("CARGO_PKG_VERSION"))
        == BridgeCopyStatus::Unvouched
    {
        let lang = detect_lang(
            args.lang.as_deref(),
            None,
            std::env::var("LANG").ok().as_deref(),
        );
        eprintln!("{}", tr(lang, Key::BridgeCopyUnvouched));
        std::process::exit(2);
    }

    let store = app_state::initialize_cli_store()?;
    let lang = detect_lang(
        args.lang.as_deref(),
        store.get_setting("language").ok().flatten().as_deref(),
        std::env::var("LANG").ok().as_deref(),
    );

    let home = dunce::canonicalize(
        dirs::home_dir().ok_or_else(|| anyhow!("cannot determine the home directory"))?,
    )
    .context("failed to canonicalize the home directory")?;
    let start = match &args.path {
        Some(path) => path.clone(),
        None => std::env::current_dir().context("failed to read the current directory")?,
    };

    let launch = match canonical_dir(&start) {
        Some(target) => resolve_launch(&store, &home, &target, args.global)?,
        // `--global` wins before anything looks at the directory.
        None if args.global => Launch::Global,
        None => Launch::Refused(RefuseReason::NotADirectory(start.clone())),
    };

    // `--print-context` is a machine-readable probe: it never asks, never
    // registers, and has to keep working when stdout is a pipe.
    if args.print_context {
        println!("{}", context_json(&launch));
        return Ok(());
    }

    let mode = match launch {
        Launch::Refused(reason) => {
            print_refusal(&reason, lang);
            std::process::exit(2);
        }
        Launch::Unregistered { dir, git_root } => {
            let mut io = StdioPrompt;
            match context::register_interactively(&store, &dir, git_root.as_deref(), &mut io, lang)
            {
                Ok(Some(record)) => ModeInfo::Project {
                    record,
                    via_ancestor: false,
                },
                Ok(None) => return Ok(()),
                // Another process registered the same directory between our
                // resolve and our registration: what it registered is what the
                // user asked for.
                Err(err) if context::is_already_registered(&err) => {
                    match resolve_launch(&store, &home, &dir, args.global)? {
                        Launch::Project {
                            record,
                            via_ancestor,
                        } => ModeInfo::Project {
                            record,
                            via_ancestor,
                        },
                        _ => return Err(err),
                    }
                }
                // The message was already printed by `register_interactively`.
                Err(err) if err.downcast_ref::<context::NotInteractive>().is_some() => {
                    std::process::exit(2);
                }
                Err(err) => return Err(err),
            }
        }
        Launch::Global => ModeInfo::Global { home: home.clone() },
        Launch::Project {
            record,
            via_ancestor,
        } => ModeInfo::Project {
            record,
            via_ancestor,
        },
    };

    if !std::io::stdout().is_terminal() {
        let mut out = std::io::stderr().lock();
        let _ = writeln!(
            out,
            "sk-tui needs an interactive terminal; use skills-manager-cli for scripts"
        );
        std::process::exit(2);
    }

    // The snapshot is not read here: the first frame says "loading…", and
    // the loop reads it after that frame, so a slow workspace does not look
    // like a hang before anything is on screen.
    let mut app = App::new(backend::for_mode(store.clone(), &mode), lang)?;
    let mut terminal = ratatui::init();
    // `init` installed a panic hook that restores the terminal, so a panic
    // inside the loop is covered too; this covers the other two ways out.
    let result = event_loop(&mut terminal, &mut app);
    ratatui::restore();
    result
}

/// Draw, then block on the next event. A resize changes nothing but what the
/// next draw paints.
///
/// A queued job runs after the frame that announced it was drawn and before
/// the next event is read, so the user sees "loading…" or "working…" while
/// the backend blocks.
fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> anyhow::Result<()> {
    loop {
        terminal.draw(|frame| app.render(frame))?;
        if let Some(job) = app.take_job() {
            app.run_job(job);
            continue;
        }
        if let Event::Key(key) = event::read()? {
            // Windows also reports releases; a held key repeats.
            if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                app.on_key(key);
            }
        }
        if app.should_quit {
            // A start that could not read the snapshot ends here; its
            // message is for the terminal, after it is restored.
            return match app.take_exit_error() {
                Some(error) => Err(anyhow!(error)),
                None => Ok(()),
            };
        }
    }
}

/// Canonicalize the start directory; `None` when it does not exist or is not a
/// directory.
fn canonical_dir(path: &Path) -> Option<PathBuf> {
    dunce::canonicalize(path).ok().filter(|dir| dir.is_dir())
}

fn resolve_launch(
    store: &SkillStore,
    home: &Path,
    target: &Path,
    force_global: bool,
) -> anyhow::Result<Launch> {
    let projects: Vec<ProjectEntry> = context::project_entries(store)?;
    let forbidden: Vec<ForbiddenRoot> = context::forbidden_roots(store, home);
    let git_root = context::find_git_root(target, home);
    Ok(context::resolve(&ContextInput {
        target,
        home,
        force_global,
        projects: &projects,
        forbidden: &forbidden,
        git_root: git_root.as_deref(),
    }))
}

fn print_refusal(reason: &RefuseReason, lang: Lang) {
    let mut out = std::io::stderr().lock();
    match reason {
        RefuseReason::NotADirectory(path) => {
            let _ = writeln!(out, "{}", tr(lang, Key::RefuseNotADirectory));
            let _ = writeln!(out, "  {}", path.display());
        }
        RefuseReason::ContainsHome(path) => {
            let _ = writeln!(out, "{}", tr(lang, Key::RefuseContainsHome));
            let _ = writeln!(out, "  {}", path.display());
        }
        RefuseReason::Forbidden { path, root, label } => {
            let _ = writeln!(out, "{}", tr(lang, Key::RefuseForbidden));
            let _ = writeln!(out, "  {}", path.display());
            let _ = writeln!(out, "  {label}: {}", root.display());
        }
    }
    let _ = writeln!(out, "{}", tr(lang, Key::UseGlobalHint));
}

fn context_json(launch: &Launch) -> serde_json::Value {
    match launch {
        Launch::Global => json!({ "mode": "global" }),
        Launch::Project {
            record,
            via_ancestor,
        } => json!({
            "mode": "project",
            "id": record.id,
            "name": record.name,
            "path": record.path,
            "workspace_type": record.workspace_type,
            "via_ancestor": via_ancestor,
        }),
        Launch::Unregistered { dir, git_root } => json!({
            "mode": "unregistered",
            "dir": dir.display().to_string(),
            "git_root": git_root.as_ref().map(|p| p.display().to_string()),
        }),
        Launch::Refused(reason) => match reason {
            RefuseReason::NotADirectory(path) => json!({
                "mode": "refused",
                "reason": "not_a_directory",
                "path": path.display().to_string(),
            }),
            RefuseReason::ContainsHome(path) => json!({
                "mode": "refused",
                "reason": "contains_home",
                "path": path.display().to_string(),
            }),
            RefuseReason::Forbidden { path, root, label } => json!({
                "mode": "refused",
                "reason": "forbidden",
                "path": path.display().to_string(),
                "root": root.display().to_string(),
                "label": label,
            }),
        },
    }
}

/// Plain stdin/stdout: the registration prompt runs before the TUI takes the
/// terminal over.
struct StdioPrompt;

impl PromptIo for StdioPrompt {
    fn is_interactive(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn println(&mut self, line: &str) {
        println!("{line}");
    }

    fn read_line(&mut self) -> std::io::Result<String> {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok(line)
    }
}
