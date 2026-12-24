//! Starting host programs (link handlers, file managers) from the app.
//!
//! Inside the Linux AppImage, `AppRun` puts the bundled libraries first on
//! `LD_LIBRARY_PATH`, and every process the app starts inherits it. Host
//! programs built against the newer system libraries then load the bundled
//! copies instead: `gio` fails with `undefined symbol:
//! g_unix_mount_entry_get_options`, and `kde-open` has failed the same way
//! through `libcurl` → `libnghttp2`, so links and folders silently do not
//! open (#708). `git_command` already drops the variable for git; this does
//! the same for the launchers that open URLs and folders.

use std::io;
use std::process::{Command, Stdio};

/// Whether the app runs from an AppImage. `AppRun` sets `APPDIR`, the same
/// signal `git_command` relies on.
pub fn in_appimage() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("APPDIR").is_some()
}

/// Drop the AppImage's library path from a command that runs a host program.
///
/// Outside an AppImage, `LD_LIBRARY_PATH` is the user's own and is kept.
pub fn use_host_libraries(cmd: &mut Command) {
    use_host_libraries_if(cmd, in_appimage());
}

fn use_host_libraries_if(cmd: &mut Command, in_appimage: bool) {
    if in_appimage {
        cmd.env_remove("LD_LIBRARY_PATH");
    }
}

/// Schemes the app hands to the desktop. The links it opens are web pages,
/// and the opener plugin's default scope allows the same plus `tel:`.
const EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// Check that `url` is an absolute URL the desktop should open.
///
/// Launchers get the parsed form, not the text that came in: the parser skips
/// leading spaces and drops line breaks, while a launcher that sees them no
/// longer recognizes a URL and takes the text for a file path.
pub fn parse_external_url(url: &str) -> Result<tauri::Url, String> {
    let parsed = tauri::Url::parse(url).map_err(|e| format!("Invalid URL {url:?}: {e}"))?;
    if EXTERNAL_SCHEMES.contains(&parsed.scheme()) {
        Ok(parsed)
    } else {
        Err(format!(
            "Refusing to open {url:?}: scheme {:?} is not allowed",
            parsed.scheme()
        ))
    }
}

/// Open a URL with the desktop's default handler.
///
/// In an AppImage, runs the launchers the opener plugin uses (`xdg-open`,
/// then `gio open`, …, in the `open` crate's order) without the bundled
/// library path. Everywhere else it is the opener plugin's own `open_url`,
/// unchanged.
pub fn open_url(url: &tauri::Url) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if in_appimage() {
        return spawn_first(open::commands(url.as_str()), true);
    }
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(io::Error::other)
}

/// Start the first launcher that can be spawned, as `open::that_detached`
/// does, without waiting for it: `xdg-open` can block until the browser it
/// started exits. A thread reaps the child so it does not linger as a zombie.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn spawn_first(commands: Vec<Command>, in_appimage: bool) -> io::Result<()> {
    let mut last_err = None;
    for mut cmd in commands {
        use_host_libraries_if(&mut cmd, in_appimage);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no launcher to open the URL")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn library_path_entry(cmd: &Command) -> Option<Option<&OsStr>> {
        cmd.get_envs()
            .find(|(key, _)| *key == "LD_LIBRARY_PATH")
            .map(|(_, value)| value)
    }

    #[test]
    fn inside_an_appimage_the_library_path_is_removed() {
        let mut cmd = Command::new("xdg-open");
        use_host_libraries_if(&mut cmd, true);
        // `Some(None)`: explicitly removed, so the child does not inherit it.
        assert_eq!(library_path_entry(&cmd), Some(None));
    }

    #[test]
    fn outside_an_appimage_the_environment_is_left_alone() {
        let mut cmd = Command::new("xdg-open");
        use_host_libraries_if(&mut cmd, false);
        assert_eq!(library_path_entry(&cmd), None);
    }

    #[test]
    fn web_and_mail_links_are_accepted() {
        for url in [
            "https://github.com/xingkongliang/skills-manager",
            "http://example.com/a?b=c#d",
            "mailto:someone@example.com",
        ] {
            assert_eq!(parse_external_url(url).unwrap().as_str(), url);
        }
    }

    #[test]
    fn a_launcher_never_gets_text_it_could_take_for_a_path() {
        for (url, opened) in [
            (" https://example.com/a", "https://example.com/a"),
            ("h\nttps://example.com/a", "https://example.com/a"),
            ("http:/etc/passwd", "http://etc/passwd"),
        ] {
            assert_eq!(parse_external_url(url).unwrap().as_str(), opened);
        }
    }

    #[test]
    fn other_schemes_and_relative_links_are_refused() {
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "smb://host/share",
            "/relative/path",
            "github.com/no-scheme",
            "",
        ] {
            assert!(parse_external_url(url).is_err(), "{url}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_first_launcher_that_starts_gets_the_url_without_the_library_path() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let record = temp.path().join("record");
        let launcher = temp.path().join("launcher");
        std::fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nprintf '%s|%s' \"$1\" \"${{LD_LIBRARY_PATH-unset}}\" > '{}.tmp'\nmv '{0}.tmp' '{0}'\n",
                record.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();

        // A launcher that is not installed is skipped, as in `open::that_detached`.
        let missing = Command::new(temp.path().join("not-installed"));
        let mut present = Command::new(&launcher);
        present
            .arg("https://example.com/")
            .env("LD_LIBRARY_PATH", "/tmp/.mount_skills/usr/lib");

        spawn_first(vec![missing, present], true).unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !record.exists() {
            assert!(std::time::Instant::now() < deadline, "launcher never ran");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            "https://example.com/|unset"
        );
    }

    #[test]
    fn with_no_launcher_the_spawn_error_is_returned() {
        let temp = tempfile::tempdir().unwrap();
        let missing = Command::new(temp.path().join("not-installed"));
        let err = spawn_first(vec![missing], true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }
}
