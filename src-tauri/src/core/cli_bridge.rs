//! The copies of `skills-manager-cli` and `sk-tui` in `~/.skills-manager/bin`.
//!
//! The CLI already ships inside the desktop bundle — Tauri packages every
//! `[[bin]]` of the crate — but nothing puts it anywhere an agent can find it.
//! On Linux the `.deb`/`.rpm` land it in `/usr/bin`, which is already on PATH;
//! on macOS it sits inside the `.app`, and on Windows inside the install
//! directory. Neither is on PATH, and putting it there is not ours to do:
//! `/usr/local/bin` needs an admin prompt, `~/.local/bin` is not on the default
//! macOS PATH at all, and Windows reserves symlink creation for administrators.
//!
//! So the app maintains its own copy at a fixed, predictable path instead, and
//! the `manage-skills` skill looks there first. A copy, not a symlink: an
//! AppImage is mounted at a temporary path, and a `.app` the user drags
//! elsewhere would leave a dangling link.
//!
//! `sk-tui` is published beside the CLI for the user's sake: with this one
//! directory on PATH, `sk-tui` runs on every platform, its copy in the bundle
//! being off PATH on macOS and Windows just like the CLI's. Each binary has a
//! stamp of its own (`.version`, `.sk-tui.version`) and goes through the steps
//! below on its own. `.version` is what the skill reads, and it means "the CLI
//! copy is complete and current" — nothing more. One stamp for both would
//! force a choice when sk-tui fails to publish: drop it, and the agent loses
//! its CLI over a TUI it never runs; keep it, and it vouches for a copy that
//! was never verified. Nothing outside reads sk-tui's stamp, so sk-tui reads
//! it itself before it opens anything ([`sk_tui_copy_status`]).
//!
//! ## Why the stamp file
//!
//! The copy can fail — on Windows the old binary may be running (an agent
//! mid-command) or held by a virus scanner, and then the rename cannot replace
//! it. A stale bridge is not merely out of date: before #363 the deploy path
//! deleted a user's unmanaged directory outright, so an old binary can be one
//! that destroys data a new one refuses to touch. The database's own
//! `user_version` gate does not catch this, because such a fix carries no
//! schema change.
//!
//! The stamp is therefore written last and removed first. Its presence means
//! "a copy of exactly this version completed and ran"; its absence means the
//! bridge must not be used, whether or not a binary is sitting there. It is a
//! small text file, so it can still be removed when the locked binary cannot.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::central_repo;

const BRIDGE_BIN_NAME: &str = if cfg!(windows) {
    "skills-manager-cli.exe"
} else {
    "skills-manager-cli"
};

/// Where the bridge lives. Deliberately the home directory rather than
/// `central_repo::base_dir()`: the library can be relocated to anywhere the
/// user likes, and the skill has to be able to name this path without asking.
pub fn bridge_dir() -> PathBuf {
    central_repo::home_base_dir().join("bin")
}

/// One binary the app publishes to [`bridge_dir`], with a stamp of its own.
///
/// Each goes through "invalidate → stage → verify → replace → stamp" by
/// itself, so a failure of one leaves the other exactly as it was.
struct BridgeBinary {
    /// File name in the bundle and in the bridge dir.
    file_name: &'static str,
    /// Written last, removed first; see the module docs.
    stamp_name: &'static str,
}

const CLI: BridgeBinary = BridgeBinary {
    file_name: BRIDGE_BIN_NAME,
    // This very name: it is what the `manage-skills` skill reads.
    stamp_name: ".version",
};

const SK_TUI: BridgeBinary = BridgeBinary {
    file_name: if cfg!(windows) {
        "sk-tui.exe"
    } else {
        "sk-tui"
    },
    stamp_name: ".sk-tui.version",
};

impl BridgeBinary {
    fn path(&self) -> PathBuf {
        bridge_dir().join(self.file_name)
    }

    fn stamp_path(&self) -> PathBuf {
        bridge_dir().join(self.stamp_name)
    }

    fn staged_path(&self) -> PathBuf {
        bridge_dir().join(format!(".{}.staged", self.file_name))
    }
}

/// Whether `name` is one of the files the bridge keeps in [`bridge_dir`]:
/// either binary, either stamp, or a staged copy waiting to be verified.
pub(crate) fn is_bridge_file(name: &str) -> bool {
    [CLI, SK_TUI].iter().any(|bin| {
        name == bin.file_name
            || name == bin.stamp_name
            || name == format!(".{}.staged", bin.file_name)
    })
}

/// The published CLI: the path the `manage-skills` skill is told to run.
pub fn bridge_path() -> PathBuf {
    CLI.path()
}

/// The copy of `bin` that shipped in `dir`, beside the app binary.
fn bundled(bin: &BridgeBinary, dir: &Path) -> Result<PathBuf> {
    let candidate = dir.join(bin.file_name);
    if !candidate.is_file() {
        bail!(
            "this build does not ship {} next to the app binary ({})",
            bin.file_name,
            dir.display()
        );
    }
    Ok(candidate)
}

/// Where the bundled binaries sit: the directory of the running app binary.
fn bundled_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot locate the running executable")?;
    let dir = exe
        .parent()
        .context("the running executable has no parent directory")?;
    Ok(dir.to_path_buf())
}

/// An empty stamp counts as no stamp — that is how `invalidate` disables
/// a file it cannot delete. The skill's own check uses `-s` for the same reason.
fn read_stamp_of(bin: &BridgeBinary) -> Option<String> {
    std::fs::read_to_string(bin.stamp_path())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The CLI's stamp, for the tests written before sk-tui had one of its own.
#[cfg(test)]
fn read_stamp() -> Option<String> {
    read_stamp_of(&CLI)
}

/// Make the current bridge untrusted before touching the binary.
///
/// A stamp that survives a failed republish is the one way the whole scheme
/// breaks: the old binary and its old stamp agree with each other, so nothing
/// downstream can tell they are stale. Three fallbacks, cheapest first, each
/// enough on its own to satisfy "an unstamped or absent binary is never run":
///
/// 1. unlink the stamp — the normal path;
/// 2. truncate it — a file that cannot be removed but can still be written
///    (the reader treats an empty stamp as no stamp);
/// 3. remove the binary itself — on Windows a locked or read-only stamp
///    can defeat both of the above while the executable beside it is still
///    removable, and no binary is as good as no stamp.
///
/// If none of them works, the publish is abandoned rather than run with a
/// stamp that lies.
fn invalidate(bin: &BridgeBinary) -> Result<()> {
    let stamp = bin.stamp_path();
    match std::fs::remove_file(&stamp) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => log::warn!(
            "bridge: {} could not remove {}: {e}",
            bin.file_name,
            stamp.display()
        ),
    }
    if std::fs::write(&stamp, b"").is_ok() {
        return Ok(());
    }
    log::warn!(
        "bridge: {} could not truncate {}",
        bin.file_name,
        stamp.display()
    );
    let binary = bin.path();
    match std::fs::remove_file(&binary) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(anyhow::Error::new(e).context(format!(
            "cannot invalidate the published {}: neither {} nor {} could be removed",
            bin.file_name,
            stamp.display(),
            binary.display()
        ))),
    }
}

/// The CLI-only name the tests written before sk-tui were built around.
#[cfg(test)]
fn invalidate_bridge() -> Result<()> {
    invalidate(&CLI)
}

/// Build the command that runs a published binary, without a console window.
///
/// Both are console-subsystem binaries and the app is not, so spawning them
/// plainly makes Windows open a console window for each — a black flash on
/// the first launch after every install (#413). Every other spawn in this
/// crate hides it the same way; a new one here has to as well.
fn bridge_command(path: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(path);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Run the freshly copied binary. A copy that cannot report its own version is
/// truncated, blocked, or built for another architecture — publishing it would
/// hand agents a binary that fails on first use.
fn verify(path: &Path, expected_version: &str) -> Result<()> {
    let output = run_version(path)?;
    if !output.status.success() {
        bail!("{} --version exited with {}", path.display(), output.status);
    }
    // Whole-token equality, not `contains`: 1.35.1 would otherwise accept a
    // binary reporting 1.35.10, and catching exactly that mismatch is the
    // reason this check exists.
    let reported = String::from_utf8_lossy(&output.stdout);
    let version = reported.split_whitespace().last().unwrap_or_default();
    if version != expected_version {
        bail!(
            "{} reports {:?}, expected version {expected_version}",
            path.display(),
            reported.trim()
        );
    }
    Ok(())
}

/// `path --version`, waiting out a copy that something else still holds open
/// for writing.
///
/// The app forks helpers while it starts — D-Bus, WebKit — with `fork`, then
/// `exec` a few milliseconds later, and a child forked by another thread
/// inherits the descriptor `fs::copy` wrote the staged copy through, until
/// it execs. For as long as any process holds a file open for writing, the
/// kernel refuses to exec that file at all (`ETXTBSY`), so a publish that
/// races such a fork cannot run its `--version`. That is a matter of
/// milliseconds: wait, as `rename_retrying_sharing_violation` does for the
/// Windows rename. ~2 s at most; any other error, or a holder that outlasts
/// it, is reported as before.
fn run_version(path: &Path) -> Result<std::process::Output> {
    // ETXTBSY is 26 on Linux and macOS alike; `libc` is not a dependency.
    const ETXTBSY: i32 = 26;
    const ATTEMPTS: u32 = 10;
    let mut attempt = 0;
    loop {
        attempt += 1;
        let result = bridge_command(path).arg("--version").output();
        let held = matches!(&result, Err(e) if e.raw_os_error() == Some(ETXTBSY));
        if !(held && attempt < ATTEMPTS) {
            return result.with_context(|| format!("could not run {}", path.display()));
        }
        log::info!(
            "bridge: {} is still open for writing elsewhere, waiting to run it ({attempt}/{ATTEMPTS})",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// What [`sk_tui_copy_status`] concluded about the running sk-tui.
#[derive(Debug, PartialEq, Eq)]
pub enum BridgeCopyStatus {
    /// `exe` is not the sk-tui in [`bridge_dir`] (the bundle, cargo, a download).
    NotABridgeCopy,
    /// The bridge copy, and its stamp names `own_version`.
    Vouched,
    /// The bridge copy, but its stamp is absent, empty or names another version.
    Unvouched,
}

/// Whether the running sk-tui is the published bridge copy and may run.
///
/// The stamp's other reader: `manage-skills` checks the CLI's itself, and
/// nothing does the same for sk-tui, so sk-tui does. A copy left unstamped by
/// a replace that failed half-way is exactly the one that may predate a fix
/// (see the module docs), which is why `Unvouched` means "do not start".
///
/// Paths are compared after dunce::canonicalize, so a symlink on PATH that
/// points at the bridge copy counts as the bridge copy. The staged copy that
/// [`verify`] runs has a different name, so it never counts as this one.
pub fn sk_tui_copy_status(exe: &Path, own_version: &str) -> BridgeCopyStatus {
    // A path that does not resolve is not the bridge copy either: a binary
    // deleted since it started, or a bridge dir nothing was published to.
    let (Ok(exe), Ok(copy)) = (dunce::canonicalize(exe), dunce::canonicalize(SK_TUI.path())) else {
        return BridgeCopyStatus::NotABridgeCopy;
    };
    if exe != copy {
        return BridgeCopyStatus::NotABridgeCopy;
    }
    if read_stamp_of(&SK_TUI).as_deref() == Some(own_version) {
        BridgeCopyStatus::Vouched
    } else {
        BridgeCopyStatus::Unvouched
    }
}

/// Publish the bundled CLI and sk-tui to the bridge dir, replacing whatever
/// is there. The CLI goes first: it is the one an agent waits for.
///
/// Best-effort by contract: any failure is logged and the caller carries on,
/// to the other binary too. The app must start whether or not an agent can
/// drive it. A copy that could not be replaced is left unstamped, and the
/// stamp is what gates it — for the CLI in the skill, for sk-tui in itself.
pub fn ensure_bridge(app_version: &str) {
    for bin in [&CLI, &SK_TUI] {
        let result = bundled_dir().and_then(|dir| ensure_binary(bin, &dir, app_version));
        match result {
            Ok(path) => log::info!("bridge: {} ready at {}", bin.file_name, path.display()),
            Err(e) => log::warn!("bridge: {} not available: {e:#}", bin.file_name),
        }
    }
}

fn ensure_binary(bin: &BridgeBinary, bundle_dir: &Path, app_version: &str) -> Result<PathBuf> {
    // Fast path: this version already published and still present. Checked
    // before anything is removed so an ordinary launch does not spend 15 MB of
    // copying, and so a running agent's binary is not disturbed for no reason.
    if read_stamp_of(bin).as_deref() == Some(app_version) && bin.path().is_file() {
        return Ok(bin.path());
    }
    publish_binary_from(bin, &bundled(bin, bundle_dir)?, app_version)
}

fn publish_binary_from(bin: &BridgeBinary, source: &Path, app_version: &str) -> Result<PathBuf> {
    let target = bin.path();

    // From here the bridge is not to be trusted until the new copy lands.
    invalidate(bin)?;

    let dir = bridge_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("could not create {}", dir.display()))?;

    // Copy beside the target so the rename stays on one filesystem.
    let staged = bin.staged_path();
    let _ = std::fs::remove_file(&staged);
    std::fs::copy(source, &staged)
        .with_context(|| format!("could not copy {} to {}", source.display(), staged.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("could not make the staged {} executable", bin.file_name))?;
    }

    if let Err(e) = verify(&staged, app_version) {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }

    // On Windows this fails while the old binary is running or held open by a
    // scanner. That is the case the stamp exists for: the stale binary stays,
    // unusable, rather than being silently presented as current.
    rename_retrying_sharing_violation(&staged, &target)
        .with_context(|| format!("could not replace {} (it may be in use)", target.display()))?;

    std::fs::write(bin.stamp_path(), app_version)
        .with_context(|| format!("could not write {}", bin.stamp_path().display()))?;

    log::info!(
        "bridge: {} published {app_version} to {}",
        bin.file_name,
        target.display()
    );
    Ok(target)
}

/// The CLI-only name the tests written before sk-tui were built around.
#[cfg(test)]
fn publish_from(source: &Path, app_version: &str) -> Result<PathBuf> {
    publish_binary_from(&CLI, source, app_version)
}

/// #487: right after `verify` ran the staged exe, Windows can still hold it
/// for a moment (scanners inspect a freshly executed binary), so the rename
/// fails with a sharing violation. Wait that out, ~2 s at most; any other
/// error, or a lock that outlasts it, is reported as before.
fn rename_retrying_sharing_violation(from: &Path, to: &Path) -> std::io::Result<()> {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let mut attempts = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && e.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
                    && attempts < 10 =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// A fake "bundled CLI" that reports the version it is told to. The copy,
    /// verify, rename and stamp sequence is what this module owns; which real
    /// binary it copies is not.
    #[cfg(unix)]
    fn fake_cli(dir: &Path, reports: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("skills-manager-cli");
        std::fs::write(&path, format!("#!/bin/sh\necho 'skills-manager-cli {reports}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The same fake for sk-tui. It only ever answers `--version`, which is
    /// all `verify` asks of it; the TUI itself is never started.
    #[cfg(unix)]
    fn fake_tui(dir: &Path, reports: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("sk-tui");
        std::fs::write(&path, format!("#!/bin/sh\necho 'sk-tui {reports}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The names in `dir`, sorted, for an exact "nothing else was left".
    #[cfg(unix)]
    fn entry_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Points `bridge_dir()` at a throwaway home for the duration of a test,
    /// serialized against every other test that redirects the home (the three
    /// tests above do the same by hand). The directory goes before the lock,
    /// so the override is cleared under the lock and the files are gone
    /// before anyone else can point at them.
    struct TestHome {
        tmp: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl TestHome {
        fn new() -> Self {
            let lock = central_repo::test_base_dir_lock();
            let tmp = tempdir().unwrap();
            central_repo::set_test_home_dir_override(Some(tmp.path().to_path_buf()));
            TestHome { tmp, _lock: lock }
        }

        /// Where the app binary and the `[[bin]]`s bundled beside it live.
        fn bundle_dir(&self) -> PathBuf {
            let dir = self.tmp.path().join("bundle");
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
    }

    impl Drop for TestHome {
        fn drop(&mut self) {
            central_repo::set_test_home_dir_override(None);
        }
    }

    #[cfg(unix)]
    #[test]
    fn publishing_stamps_only_after_the_copy_runs() {
        let _lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        central_repo::set_test_home_dir_override(Some(tmp.path().to_path_buf()));
        let src_dir = tmp.path().join("bundle");
        std::fs::create_dir_all(&src_dir).unwrap();

        let source = fake_cli(&src_dir, "9.9.9");
        publish_from(&source, "9.9.9").expect("a runnable copy must publish");

        assert!(bridge_path().is_file());
        assert_eq!(read_stamp().as_deref(), Some("9.9.9"));

        central_repo::set_test_home_dir_override(None);
    }

    /// The publish must abandon rather than proceed when the old bridge cannot
    /// be made untrusted — otherwise it would leave a stamp vouching for a
    /// binary that is no longer the one the app ships.
    ///
    /// Calls `invalidate_bridge` directly: going through `publish_from` would
    /// also fail at the staged copy, and an assertion that cannot tell the two
    /// apart proves nothing about the step under test.
    #[cfg(unix)]
    #[test]
    fn a_bridge_that_cannot_be_invalidated_blocks_the_publish() {
        use std::os::unix::fs::PermissionsExt;
        let _lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        central_repo::set_test_home_dir_override(Some(tmp.path().to_path_buf()));
        let src_dir = tmp.path().join("bundle");
        std::fs::create_dir_all(&src_dir).unwrap();

        publish_from(&fake_cli(&src_dir, "9.9.9"), "9.9.9").unwrap();
        let stamp = bridge_dir().join(".version");

        // Nothing here can be removed (the directory denies writes) and the
        // stamp itself cannot be rewritten, so all three fallbacks are closed.
        std::fs::set_permissions(&stamp, std::fs::Permissions::from_mode(0o400)).unwrap();
        std::fs::set_permissions(bridge_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();

        let result = invalidate_bridge();
        let published_still_there = bridge_path().is_file() && stamp.is_file();

        std::fs::set_permissions(bridge_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&stamp, std::fs::Permissions::from_mode(0o600)).unwrap();

        result.expect_err("invalidation must fail when no fallback can take effect");
        assert!(
            published_still_there,
            "precondition: the stale pair is what could not be removed"
        );
        // And the publish that would follow must not run.
        std::fs::set_permissions(bridge_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let publish = publish_from(&fake_cli(&src_dir, "9.9.10"), "9.9.10");
        std::fs::set_permissions(bridge_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
        publish.expect_err("publishing must abandon rather than leave a lying stamp");

        central_repo::set_test_home_dir_override(None);
    }

    /// The invariant the stamp exists for: when a replace cannot complete, the
    /// binary left behind is not merely old, it may be one that deletes a
    /// user's directory where the current one refuses (#363). It must not be
    /// reported as usable, and the schema gate cannot catch this because such
    /// a fix carries no migration.
    #[cfg(unix)]
    #[test]
    fn a_failed_republish_leaves_the_previous_bridge_unusable() {
        let _lock = central_repo::test_base_dir_lock();
        let tmp = tempdir().unwrap();
        central_repo::set_test_home_dir_override(Some(tmp.path().to_path_buf()));
        let src_dir = tmp.path().join("bundle");
        std::fs::create_dir_all(&src_dir).unwrap();

        publish_from(&fake_cli(&src_dir, "9.9.9"), "9.9.9").unwrap();
        assert_eq!(
            read_stamp().as_deref(),
            Some("9.9.9"),
            "precondition: a good bridge exists"
        );

        // The new app version ships a CLI that cannot run — a truncated copy,
        // a blocked binary, the wrong architecture.
        let broken = src_dir.join("broken-cli");
        std::fs::write(&broken, "not executable").unwrap();
        publish_from(&broken, "9.9.10").expect_err("an unrunnable copy must not publish");

        assert!(
            read_stamp().is_none(),
            "a bridge that failed to republish must be left unstamped, so the \
             skill refuses it even though a binary is still on disk"
        );
        assert!(
            bridge_path().is_file(),
            "the old binary may well be unremovable; the stamp is what gates it"
        );

        central_repo::set_test_home_dir_override(None);
    }

    /// B1. Two binaries, two stamps. Each publish writes its own and leaves
    /// nothing behind: no staged copy, no file the other one owns.
    #[cfg(unix)]
    #[test]
    fn the_cli_and_sk_tui_each_publish_with_their_own_stamp() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();

        publish_binary_from(&CLI, &fake_cli(&bundle, "9.9.9"), "9.9.9").unwrap();
        publish_binary_from(&SK_TUI, &fake_tui(&bundle, "9.9.9"), "9.9.9").unwrap();

        let mut expected = [
            "skills-manager-cli",
            ".version",
            "sk-tui",
            ".sk-tui.version",
        ]
        .map(str::to_string)
        .to_vec();
        expected.sort();
        assert_eq!(entry_names(&bridge_dir()), expected);
        assert_eq!(read_stamp().as_deref(), Some("9.9.9"));
        assert_eq!(read_stamp_of(&SK_TUI).as_deref(), Some("9.9.9"));
    }

    /// B2. sk-tui fails to republish: its own stamp goes, the CLI's stays.
    /// `.version` keeps vouching for `skills-manager-cli`, so the agent does
    /// not lose its CLI over a TUI whose copy would not replace.
    #[cfg(unix)]
    #[test]
    fn a_failed_sk_tui_republish_leaves_the_cli_stamped() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();
        publish_binary_from(&CLI, &fake_cli(&bundle, "9.9.9"), "9.9.9").unwrap();
        publish_binary_from(&SK_TUI, &fake_tui(&bundle, "9.9.9"), "9.9.9").unwrap();

        let broken = bundle.join("broken-tui");
        std::fs::write(&broken, "not executable").unwrap();
        publish_binary_from(&SK_TUI, &broken, "9.9.10")
            .expect_err("an unrunnable copy must not publish");

        assert!(
            read_stamp_of(&SK_TUI).is_none(),
            "sk-tui's stamp must go with its failed publish"
        );
        assert!(
            SK_TUI.path().is_file(),
            "the old copy may remain on disk; the missing stamp is what makes it refuse to run"
        );
        assert!(!SK_TUI.staged_path().exists(), "the staged copy is removed");
        assert_eq!(
            read_stamp().as_deref(),
            Some("9.9.9"),
            "the CLI's stamp is not sk-tui's to take down"
        );
        assert!(bridge_path().is_file());
    }

    /// B3. The mirror image of B2: the CLI fails to republish and sk-tui's
    /// stamp is untouched, so the user keeps the TUI while the agent's CLI is
    /// (correctly) refused by the skill.
    #[cfg(unix)]
    #[test]
    fn a_failed_cli_republish_leaves_sk_tui_stamped() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();
        publish_binary_from(&CLI, &fake_cli(&bundle, "9.9.9"), "9.9.9").unwrap();
        publish_binary_from(&SK_TUI, &fake_tui(&bundle, "9.9.9"), "9.9.9").unwrap();

        let broken = bundle.join("broken-cli");
        std::fs::write(&broken, "not executable").unwrap();
        publish_binary_from(&CLI, &broken, "9.9.10")
            .expect_err("an unrunnable copy must not publish");

        assert!(
            read_stamp().is_none(),
            "the CLI's stamp must go with its failed publish"
        );
        assert!(
            bridge_path().is_file(),
            "the old binary may well be unremovable; the stamp is what gates it"
        );
        assert_eq!(
            read_stamp_of(&SK_TUI).as_deref(),
            Some("9.9.9"),
            "sk-tui's stamp is not the CLI's to take down"
        );
        assert!(SK_TUI.path().is_file());
    }

    /// B4. `central_repo::is_regenerable` takes `is_bridge_file` as the list
    /// of what the bridge may leave in the default home, so every file of
    /// either binary has to be on it — and a look-alike has to be off it, or
    /// moving the library home would sweep up something that is not ours.
    #[test]
    fn both_binaries_stamps_and_staged_copies_are_bridge_files() {
        let mut names: Vec<String> = [CLI, SK_TUI]
            .iter()
            .flat_map(|bin| {
                [
                    bin.file_name.to_string(),
                    bin.stamp_name.to_string(),
                    format!(".{}.staged", bin.file_name),
                ]
            })
            .collect();
        assert_eq!(names.len(), 6);
        for name in &names {
            assert!(is_bridge_file(name), "{name} must count as a bridge file");
        }

        names.extend(["other", ".sk-tui.version.bak", ".version.bak"].map(str::to_string));
        for name in names.drain(6..) {
            assert!(!is_bridge_file(&name), "{name} is not one of ours");
        }
    }

    /// B5. The check sk-tui runs at start-up. Only the file at the bridge path
    /// is the bridge copy — not the bundle's, not a download, and not the
    /// staged copy `verify` runs — and it is vouched only by a stamp naming
    /// the version this binary reports.
    #[test]
    fn sk_tui_copy_status_judges_only_the_bridge_copy() {
        let home = TestHome::new();
        let copy = SK_TUI.path();
        let stamp = SK_TUI.stamp_path();

        // Nothing published yet, and a path that does not resolve at all.
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.9"),
            BridgeCopyStatus::NotABridgeCopy
        );
        assert_eq!(
            sk_tui_copy_status(&home.tmp.path().join("nowhere"), "9.9.9"),
            BridgeCopyStatus::NotABridgeCopy
        );

        // Another sk-tui entirely: the bundle's, one from cargo, a download.
        let elsewhere = home.bundle_dir().join(SK_TUI.file_name);
        std::fs::write(&elsewhere, b"binary").unwrap();
        assert_eq!(
            sk_tui_copy_status(&elsewhere, "9.9.9"),
            BridgeCopyStatus::NotABridgeCopy
        );

        std::fs::create_dir_all(bridge_dir()).unwrap();
        std::fs::write(&copy, b"copy").unwrap();
        // The staged copy `verify` runs is a different file, which is why it
        // needs no exemption from this check.
        std::fs::write(SK_TUI.staged_path(), b"staged").unwrap();
        assert_eq!(
            sk_tui_copy_status(&SK_TUI.staged_path(), "9.9.9"),
            BridgeCopyStatus::NotABridgeCopy
        );

        // Unstamped: the copy of a publish that never completed.
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.9"),
            BridgeCopyStatus::Unvouched
        );
        // An empty stamp: all `invalidate` could do to it.
        std::fs::write(&stamp, "").unwrap();
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.9"),
            BridgeCopyStatus::Unvouched
        );
        // A stamp naming another version — the stale pair of #363 — vouches
        // for that version only.
        std::fs::write(&stamp, "9.9.8").unwrap();
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.9"),
            BridgeCopyStatus::Unvouched
        );
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.8"),
            BridgeCopyStatus::Vouched
        );

        // Vouched, with the whitespace `read_stamp_of` ignores.
        std::fs::write(&stamp, " 9.9.9\n").unwrap();
        assert_eq!(
            sk_tui_copy_status(&copy, "9.9.9"),
            BridgeCopyStatus::Vouched
        );

        #[cfg(unix)]
        {
            // A symlink on PATH that leads to the bridge copy is the bridge
            // copy, whatever it is called; one that leads elsewhere is not.
            let on_path = home.tmp.path().join("on-path");
            std::os::unix::fs::symlink(&copy, &on_path).unwrap();
            assert_eq!(
                sk_tui_copy_status(&on_path, "9.9.9"),
                BridgeCopyStatus::Vouched
            );
            std::fs::write(&stamp, "").unwrap();
            assert_eq!(
                sk_tui_copy_status(&on_path, "9.9.9"),
                BridgeCopyStatus::Unvouched
            );

            let download = home.tmp.path().join("download");
            std::os::unix::fs::symlink(&elsewhere, &download).unwrap();
            assert_eq!(
                sk_tui_copy_status(&download, "9.9.9"),
                BridgeCopyStatus::NotABridgeCopy
            );
        }
    }

    /// B7. What every ordinary launch goes through: `ensure_binary`, once per
    /// binary. The fast path is decided per binary, from its own stamp and its
    /// own file: a launch copies nothing, and one binary losing its stamp does
    /// not make the other one copy again either. A build without sk-tui beside
    /// the app (`tauri dev`, say) reports it before touching anything, which
    /// `ensure_bridge` logs as sk-tui being unavailable — and nothing else.
    #[cfg(unix)]
    #[test]
    fn ensure_binary_skips_a_current_copy_and_decides_per_binary() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();
        let contents = |path: &Path| std::fs::read_to_string(path).unwrap();

        // The first word tells a copy made now from one made earlier;
        // `verify` reads the last token, which stays the version.
        publish_binary_from(&CLI, &fake_cli(&bundle, "first 9.9.9"), "9.9.9").unwrap();
        publish_binary_from(&SK_TUI, &fake_tui(&bundle, "first 9.9.9"), "9.9.9").unwrap();
        fake_cli(&bundle, "second 9.9.9");
        fake_tui(&bundle, "second 9.9.9");

        // Both current: nothing is copied, although the bundle now holds
        // different files.
        assert_eq!(
            ensure_binary(&CLI, &bundle, "9.9.9").unwrap(),
            bridge_path()
        );
        assert_eq!(
            ensure_binary(&SK_TUI, &bundle, "9.9.9").unwrap(),
            SK_TUI.path()
        );
        assert!(contents(&bridge_path()).contains("first 9.9.9"));
        assert!(contents(&SK_TUI.path()).contains("first 9.9.9"));

        // The CLI's stamp is gone, sk-tui's is not: only the CLI is copied.
        std::fs::remove_file(CLI.stamp_path()).unwrap();
        assert_eq!(
            ensure_binary(&CLI, &bundle, "9.9.9").unwrap(),
            bridge_path()
        );
        assert_eq!(
            ensure_binary(&SK_TUI, &bundle, "9.9.9").unwrap(),
            SK_TUI.path()
        );
        assert!(contents(&bridge_path()).contains("second 9.9.9"));
        assert!(contents(&SK_TUI.path()).contains("first 9.9.9"));
        assert_eq!(read_stamp().as_deref(), Some("9.9.9"));

        // A stamp for this version but no file beside it — removed by hand, or
        // by `invalidate`'s last resort — is not current either.
        std::fs::remove_file(SK_TUI.path()).unwrap();
        assert_eq!(
            ensure_binary(&SK_TUI, &bundle, "9.9.9").unwrap(),
            SK_TUI.path()
        );
        assert!(contents(&SK_TUI.path()).contains("second 9.9.9"));

        // A new version copies both.
        fake_cli(&bundle, "third 9.9.10");
        fake_tui(&bundle, "third 9.9.10");
        ensure_binary(&CLI, &bundle, "9.9.10").unwrap();
        ensure_binary(&SK_TUI, &bundle, "9.9.10").unwrap();
        assert!(contents(&bridge_path()).contains("third 9.9.10"));
        assert!(contents(&SK_TUI.path()).contains("third 9.9.10"));
        assert_eq!(read_stamp_of(&SK_TUI).as_deref(), Some("9.9.10"));

        // This build ships no sk-tui: said so, and the published one is left
        // alone, stamp included.
        std::fs::remove_file(bundle.join("sk-tui")).unwrap();
        let err = ensure_binary(&SK_TUI, &bundle, "9.9.11")
            .unwrap_err()
            .to_string();
        assert!(err.contains("does not ship sk-tui"), "{err}");
        assert_eq!(read_stamp_of(&SK_TUI).as_deref(), Some("9.9.10"));
        assert!(SK_TUI.path().is_file());
    }

    /// B8. A helper forked by another thread while the copy was being written
    /// keeps the staged file open for writing until it execs, and the kernel
    /// refuses to exec a file that any process holds open for writing
    /// (`ETXTBSY`). `verify` waits for that helper instead of failing the
    /// publish. The holder here is a descriptor of this very test, which the
    /// kernel counts exactly the same way.
    ///
    /// Linux only: refusing the exec is Linux's rule (it was observed under
    /// strace there, see docs/sk-tui/M8-bridge-copy.md). XNU has no such
    /// check — on macOS the staged copy runs while the holder is still open,
    /// so there is nothing to wait out. `run_version` itself is harmless there:
    /// it never sees ETXTBSY and returns the first result as before.
    #[cfg(target_os = "linux")]
    #[test]
    fn verify_waits_out_a_staged_copy_still_held_open_for_writing() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();
        let staged = bridge_dir().join(".sk-tui.staged");
        std::fs::create_dir_all(bridge_dir()).unwrap();
        std::fs::copy(fake_tui(&bundle, "9.9.9"), &staged).unwrap();

        let inherited = std::fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .unwrap();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            drop(inherited);
        });

        let started = std::time::Instant::now();
        verify(&staged, "9.9.9")
            .expect("a copy held open for writing is waited out, not given up on");
        assert!(
            started.elapsed() >= std::time::Duration::from_millis(500),
            "it returned at {:?}, before the holder let go",
            started.elapsed()
        );
        helper.join().unwrap();
        // Waiting changes nothing else about the check.
        verify(&staged, "9.9.8").expect_err("the version is still compared");
    }

    /// B9. The wait is bounded: a holder that never lets go is reported, after
    /// the full wait, with the error the publish always had.
    /// Linux only, for the reason on B8.
    #[cfg(target_os = "linux")]
    #[test]
    fn verify_gives_up_on_a_staged_copy_held_open_for_good() {
        let home = TestHome::new();
        let bundle = home.bundle_dir();
        let staged = bridge_dir().join(".sk-tui.staged");
        std::fs::create_dir_all(bridge_dir()).unwrap();
        std::fs::copy(fake_tui(&bundle, "9.9.9"), &staged).unwrap();

        let holder = std::fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .unwrap();
        let started = std::time::Instant::now();
        let err = verify(&staged, "9.9.9")
            .expect_err("a copy held open for writing for good cannot be run");
        assert!(
            started.elapsed() >= std::time::Duration::from_millis(1800),
            "it gave up at {:?}, before the full wait",
            started.elapsed()
        );
        assert!(format!("{err:#}").contains("Text file busy"), "{err:#}");

        drop(holder);
        verify(&staged, "9.9.9").expect("once let go, it runs");
    }

    /// E. Not run by `cargo test` (`--ignored`): the desktop app's bridge step
    /// with the real binaries, which have to be copied next to this test
    /// executable, where the app has them. `scripts/ci-verify-m8.sh` does that
    /// and runs this under an isolated `HOME`, because `ensure_bridge` resolves
    /// the bridge from `HOME` — so no `TestHome` here, and a latch: it refuses
    /// to run unless `HOME` is the isolated one the script named.
    #[cfg(unix)]
    #[test]
    #[ignore = "needs the real skills-manager-cli and sk-tui beside the test executable; scripts/ci-verify-m8.sh arranges that"]
    fn the_real_binaries_publish_through_ensure_bridge() {
        // What `ensure_bridge` said, if this process had no logger yet.
        static LINES: LogLines = LogLines(std::sync::Mutex::new(Vec::new()));
        struct LogLines(std::sync::Mutex<Vec<String>>);
        impl log::Log for LogLines {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }

            fn log(&self, record: &log::Record) {
                self.0.lock().unwrap().push(record.args().to_string());
            }

            fn flush(&self) {}
        }

        let home = std::env::var_os("SKILLS_MANAGER_BRIDGE_E2E_HOME").expect(
            "run through scripts/ci-verify-m8.sh, which sets SKILLS_MANAGER_BRIDGE_E2E_HOME",
        );
        assert_eq!(
            std::env::var_os("HOME").as_deref(),
            Some(home.as_os_str()),
            "this test publishes to HOME, which must be the isolated one"
        );

        let logged = log::set_logger(&LINES).is_ok();
        log::set_max_level(log::LevelFilter::Info);
        let version = env!("CARGO_PKG_VERSION");
        ensure_bridge(version);

        assert_eq!(read_stamp().as_deref(), Some(version));
        assert_eq!(read_stamp_of(&SK_TUI).as_deref(), Some(version));
        let mut expected = [
            CLI.file_name.to_string(),
            CLI.stamp_name.to_string(),
            SK_TUI.file_name.to_string(),
            SK_TUI.stamp_name.to_string(),
        ];
        expected.sort();
        assert_eq!(entry_names(&bridge_dir()), expected);
        // And both copies really run: `verify` is what the publish relied on.
        verify(&bridge_path(), version).unwrap();
        verify(&SK_TUI.path(), version).unwrap();

        if logged {
            let lines = LINES.0.lock().unwrap().clone();
            for bin in [&CLI, &SK_TUI] {
                let ready = format!(
                    "bridge: {} ready at {}",
                    bin.file_name,
                    bin.path().display()
                );
                assert!(
                    lines.contains(&ready),
                    "not logged: {ready:?} (got {lines:?})"
                );
            }
        }
    }
}
