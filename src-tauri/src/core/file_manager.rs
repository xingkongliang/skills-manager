//! Showing a path in the operating system's file manager.
//!
//! The three-way platform split lives here once. It already existed in three
//! places (the tray, the Settings button, and the log-export reveal), and a
//! fourth copy — for a project's folder — is how they drift apart.
//!
//! Command construction is pure so the branches can be asserted in tests
//! without launching a file manager on the machine running them.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitStatus};

/// What to do with the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileManagerAction {
    /// Show the directory's contents.
    OpenDir,
    /// Show the directory that contains this entry, with the entry selected.
    ///
    /// Not the same as `OpenDir` on a directory: it answers "where does this
    /// live?" rather than "what is in it?".
    RevealItem,
}

/// The program and arguments for an action, without running anything.
///
/// Arguments are returned unquoted. `Command` escapes them for the platform,
/// and pre-quoting would leave the quotes inside the path. They stay `OsString`
/// so a path that is not valid UTF-8 reaches the file manager byte for byte.
pub fn file_manager_command(path: &Path, action: FileManagerAction) -> (String, Vec<OsString>) {
    let shown = path.as_os_str().to_owned();

    if cfg!(target_os = "macos") {
        match action {
            FileManagerAction::OpenDir => ("open".into(), vec![shown]),
            FileManagerAction::RevealItem => ("open".into(), vec!["-R".into(), shown]),
        }
    } else if cfg!(target_os = "windows") {
        match action {
            FileManagerAction::OpenDir => ("explorer".into(), vec![shown]),
            // explorer takes the selection as one argument, path included.
            FileManagerAction::RevealItem => {
                let mut select = OsString::from("/select,");
                select.push(shown);
                ("explorer".into(), vec![select])
            }
        }
    } else {
        match action {
            FileManagerAction::OpenDir => ("xdg-open".into(), vec![shown]),
            // xdg-open cannot select an entry, so the containing directory is
            // the closest thing to revealing one. A path with no parent is its
            // own location.
            FileManagerAction::RevealItem => {
                let target = path.parent().unwrap_or(path).as_os_str().to_owned();
                ("xdg-open".into(), vec![target])
            }
        }
    }
}

/// Keep the AppImage's bundled libraries out of a host tool.
///
/// `AppRun` points `LD_LIBRARY_PATH` at libraries bundled with the app, and a
/// child inherits it. Host tools such as `xdg-open`, `kde-open` and `gio` then
/// load those older copies and die with "symbol lookup error" before they can
/// open anything. `git_command` does the same for git.
pub fn scrub_bundled_libs(command: &mut Command, in_appimage: bool) {
    if in_appimage {
        command.env_remove("LD_LIBRARY_PATH");
    }
}

/// A command for a host program (file manager, `xdg-open`), safe to launch
/// from inside an AppImage.
pub fn host_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    scrub_bundled_libs(
        &mut command,
        cfg!(target_os = "linux") && std::env::var_os("APPDIR").is_some(),
    );
    command
}

/// Run the action.
///
/// Returns the exit status rather than judging it, because callers disagree on
/// what a failure means: a button reports it to the user, a tray item logs it,
/// and the reveal after an export ignores it. Windows `explorer.exe` exits
/// non-zero even on success, so callers on that platform must not test it.
///
/// Deliberately not covered by tests: running it would launch a file manager on
/// the machine running them.
pub fn run(path: &Path, action: FileManagerAction) -> std::io::Result<ExitStatus> {
    let (program, args) = file_manager_command(path, action);
    let mut command = host_command(program);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: explorer would otherwise flash a console window.
        command.creation_flags(0x08000000);
    }

    command.args(args).status()
}

/// Whether a file manager's exit status means the open failed.
///
/// Windows `explorer.exe` exits non-zero even on success, so its status is
/// never a failure; every other platform reports one with a non-zero status.
/// Uses `cfg!` the way the command builder does, so the branch compiles (and is
/// testable) on every platform.
pub fn exit_is_failure(success: bool) -> bool {
    if cfg!(target_os = "windows") {
        let _ = success;
        false
    } else {
        !success
    }
}

/// Show a directory's contents in the file manager.
pub fn open_dir(path: &Path) -> std::io::Result<ExitStatus> {
    run(path, FileManagerAction::OpenDir)
}

/// Show an entry in its containing directory, selected where the platform can.
pub fn reveal_item(path: &Path) -> std::io::Result<ExitStatus> {
    run(path, FileManagerAction::RevealItem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path with spaces and non-ASCII characters must leave here as one
    /// unquoted argument: quoting is `Command`'s job, and doing it here would
    /// put the quotes in the path.
    #[test]
    fn opening_a_directory_passes_the_path_as_one_unquoted_argument() {
        let (program, args) = file_manager_command(
            Path::new("/tmp/My Projects/技能库"),
            FileManagerAction::OpenDir,
        );

        assert_eq!(args, vec![OsString::from("/tmp/My Projects/技能库")]);
        assert_eq!(
            program,
            if cfg!(target_os = "macos") {
                "open"
            } else if cfg!(target_os = "windows") {
                "explorer"
            } else {
                "xdg-open"
            }
        );
    }

    /// Inside an AppImage the child must not see the bundled library path, or
    /// `xdg-open` and the file managers it dispatches to fail to start.
    #[test]
    fn appimage_child_does_not_inherit_the_bundled_library_path() {
        let mut inside = Command::new("xdg-open");
        scrub_bundled_libs(&mut inside, true);
        assert!(inside
            .get_envs()
            .any(|(key, value)| key == "LD_LIBRARY_PATH" && value.is_none()));

        let mut outside = Command::new("xdg-open");
        scrub_bundled_libs(&mut outside, false);
        assert!(outside.get_envs().next().is_none());
    }

    #[test]
    fn revealing_targets_the_entry_not_its_contents() {
        let path = Path::new("/tmp/My Projects/技能库");
        let (program, args) = file_manager_command(path, FileManagerAction::RevealItem);

        if cfg!(target_os = "macos") {
            assert_eq!(program, "open");
            // -R must precede the path, or `open` reads it as a file to launch.
            assert_eq!(
                args,
                vec![OsString::from("-R"), OsString::from("/tmp/My Projects/技能库")]
            );
        } else if cfg!(target_os = "windows") {
            assert_eq!(program, "explorer");
            // explorer wants the path inside the single /select argument.
            assert_eq!(args, vec![OsString::from("/select,/tmp/My Projects/技能库")]);
        } else {
            assert_eq!(program, "xdg-open");
            // No selection concept, so the containing directory is opened.
            assert_eq!(args, vec![OsString::from("/tmp/My Projects")]);
        }
    }

    #[test]
    fn no_platform_produces_an_empty_argument() {
        // A path with no parent must still yield something runnable.
        let (_, args) = file_manager_command(Path::new("/"), FileManagerAction::RevealItem);

        assert!(!args.is_empty());
        assert!(args.iter().all(|arg| !arg.is_empty()), "{args:?}");
    }

    /// Linux paths are bytes, not text. Rendering one through `display()` would
    /// swap an invalid byte for U+FFFD and open a different (missing) path.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_reaches_the_file_manager_unchanged() {
        use std::os::unix::ffi::OsStrExt;

        let raw = std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9");
        let (_, args) = file_manager_command(Path::new(raw), FileManagerAction::OpenDir);

        assert_eq!(args.last().map(|arg| arg.as_bytes()), Some(raw.as_bytes()));
    }

    /// A clean exit is never a failure; a non-zero one is, except on Windows
    /// where `explorer.exe` reports success with a non-zero code.
    #[test]
    fn a_nonzero_exit_is_a_failure_except_on_windows() {
        assert!(!exit_is_failure(true));
        assert_eq!(exit_is_failure(false), !cfg!(target_os = "windows"));
    }
}
