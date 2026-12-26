use std::process::Command;

pub(super) fn git_command() -> Command {
    git_command_with_env(&[])
}

pub(super) fn git_command_with_env(env: &[(String, String)]) -> Command {
    let mut cmd = git_process("git", env);
    // Git tries askpass before consulting GIT_TERMINAL_PROMPT. Keep helpers
    // enabled, but only allow prompts answered by our own keychain script.
    if !env.iter().any(|(key, _)| key.eq_ignore_ascii_case("GIT_ASKPASS")) {
        cmd.args(["-c", "credential.interactive=never"]);
        // Older Git for Windows doesn't know credential.interactive. An empty
        // value also blocks fallback to core.askPass and SSH_ASKPASS.
        #[cfg(target_os = "windows")]
        cmd.env("GIT_ASKPASS", "");
    }
    cmd
}

/// Pass options directly to the executable. No shell or PATH lookup.
pub(super) fn credential_helper_command(
    path: &std::path::Path,
    args: &[String],
) -> Option<Command> {
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None; // Never launch a batch file via cmd.exe.
    }
    // Do not turn an explicit shell invocation into a standalone helper.
    let name = path.file_stem()?.to_str()?.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "sh" | "bash" | "dash" | "zsh" | "fish" | "cmd" | "powershell" | "pwsh"
    ) {
        return None;
    }
    let mut cmd = git_process(path, &[]);
    cmd.args(args).arg("get");
    Some(cmd)
}

// Standalone credential helpers need the same launch policy, but not Git's -c flags.
fn git_process(program: impl AsRef<std::ffi::OsStr>, env: &[(String, String)]) -> Command {
    let mut cmd = Command::new(program);
    cmd.envs(env.iter().map(|(k, v)| (k, v)))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPDIR").is_some() {
        cmd.env_remove("LD_LIBRARY_PATH");
    }
    cmd
}

#[test]
fn git_disables_interactive_prompts() {
    let cmd = git_command();
    let helper = credential_helper_command(&std::env::current_exe().unwrap(), &[]).unwrap();
    for command in [&cmd, &helper] {
        for (key, expected) in [
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GCM_INTERACTIVE", "never"),
            ("SSH_ASKPASS_REQUIRE", "never"),
        ] {
            assert!(command
                .get_envs()
                .any(|(k, v)| k == key && v == Some(expected.as_ref())));
        }
    }
    assert!(helper.get_args().eq(["get"]));
    assert!(cmd.get_args().eq(["-c", "credential.interactive=never"]));
    #[cfg(target_os = "windows")]
    assert!(cmd
        .get_envs()
        .any(|(k, v)| k == "GIT_ASKPASS" && v == Some("".as_ref())));
}

#[test]
fn managed_askpass_is_preserved() {
    let cmd = git_command_with_env(&[
        ("GIT_ASKPASS".into(), "managed".into()),
        ("GIT_TERMINAL_PROMPT".into(), "1".into()),
    ]);
    assert_eq!(cmd.get_args().count(), 0);
    let mixed = git_command_with_env(&[("git_askpass".into(), "managed".into())]);
    assert_eq!(mixed.get_args().count(), 0);
    assert!(cmd.get_envs().any(|(key, value)| {
        key == "GIT_ASKPASS" && value == Some("managed".as_ref())
    }));
    assert!(cmd
        .get_envs()
        .any(|(key, value)| key == "GIT_TERMINAL_PROMPT" && value == Some("0".as_ref())));
}

#[cfg(all(test, target_os = "linux"))]
mod command_environment_tests {
    use super::git_command;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    #[test]
    fn git_child_environment() {
        let temp = tempfile::tempdir().unwrap();
        let git = temp.path().join("git");
        std::fs::write(&git, r#"#!/bin/sh
if [ "$EXPECT_LIBRARY_PATH" = absent ]; then
    [ "${LD_LIBRARY_PATH+x}" != x ] || { echo 'LD_LIBRARY_PATH unexpectedly inherited' >&2; exit 1; }
else
    [ "$LD_LIBRARY_PATH" = '/nonexistent/skills-manager-test:custom path' ] || exit 2
fi
[ "$HTTPS_PROXY" = 'http://proxy.invalid:8080' ] || exit 3
[ "$GIT_ASKPASS" = '/sentinel/askpass' ] || exit 4
[ "$GIT_CONFIG_COUNT" = 1 ] || exit 5
[ "$GIT_CONFIG_KEY_0" = 'credential.helper' ] || exit 6
[ "$GIT_CONFIG_VALUE_0" = '/sentinel/credential-helper' ] || exit 7
[ "$PATH" = "$EXPECTED_PATH" ] || exit 8
[ "$GIT_TERMINAL_PROMPT" = 0 ] || exit 9
[ "$GCM_INTERACTIVE" = never ] || exit 10
[ "$SSH_ASKPASS_REQUIRE" = never ] || exit 11
"#).unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(std::iter::once(temp.path().to_path_buf()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
        .unwrap();
        for (appdir, appimage, library_path) in [
            (Some("/appdir"), None, true),
            (None, None, true),
            (None, Some("/app.AppImage"), true),
            (Some("/appdir"), None, false),
            (Some(""), None, true),
        ] {
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    concat!(module_path!(), "::git_environment_probe")
                        .split_once("::")
                        .unwrap()
                        .1,
                    "--nocapture",
                ])
                .env("SKILLS_MANAGER_GIT_ENV_PROBE", "1")
                .env("PATH", &path)
                .env("EXPECTED_PATH", &path)
                .env("HTTPS_PROXY", "http://proxy.invalid:8080")
                .env("GIT_ASKPASS", "/sentinel/askpass")
                .env("GIT_TERMINAL_PROMPT", "1")
                .env("GCM_INTERACTIVE", "always")
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "credential.helper")
                .env("GIT_CONFIG_VALUE_0", "/sentinel/credential-helper")
                .env(
                    "EXPECT_LIBRARY_PATH",
                    if appdir.is_some() || !library_path {
                        "absent"
                    } else {
                        "present"
                    },
                );
            for (key, value) in [
                ("APPDIR", appdir),
                ("APPIMAGE", appimage),
                (
                    "LD_LIBRARY_PATH",
                    library_path.then_some("/nonexistent/skills-manager-test:custom path"),
                ),
            ] {
                match value {
                    Some(value) => {
                        child.env(key, value);
                    }
                    None => {
                        child.env_remove(key);
                    }
                }
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success(),
                "APPDIR={appdir:?}, APPIMAGE={appimage:?}, library_path={library_path}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn git_environment_probe() {
        if std::env::var_os("SKILLS_MANAGER_GIT_ENV_PROBE").is_none() {
            return;
        }
        let parent_library_path = std::env::var_os("LD_LIBRARY_PATH");
        let output = git_command().output().unwrap();
        assert_eq!(std::env::var_os("LD_LIBRARY_PATH"), parent_library_path);
        assert!(
            output.status.success(),
            "Git child failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
