//! Credential handling for the git backup remote.
//!
//! Policy (backup redesign §3.7): tokens must never live in URLs on disk
//! (`.git/config`, SQLite settings). Credentials embedded in a remote URL are
//! extracted into the OS keychain and injected into git at call time through
//! a static askpass script that only echoes environment variables.

use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::central_repo;
use super::git_command::{credential_helper_command, git_command};

const KEYRING_SERVICE: &str = "skills-manager-git-backup";

/// Environment variable names consumed by the askpass script. The script
/// itself contains no secrets — it just echoes these back to git.
const ENV_USERNAME: &str = "SKILLS_MANAGER_ASKPASS_USERNAME";
const ENV_PASSWORD: &str = "SKILLS_MANAGER_ASKPASS_PASSWORD";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RemoteCredential {
    pub username: String,
    pub password: String,
}

/// Split userinfo credentials out of an http(s) URL.
///
/// Returns the extracted credential plus the sanitized URL (no userinfo).
/// `None` when the URL is not http(s) or carries no userinfo. A token-only
/// form (`https://TOKEN@host/...`) is kept faithful: username = token,
/// password = empty — exactly what git derived from the embedded URL.
pub fn split_credentials_from_url(url: &str) -> Option<(RemoteCredential, String)> {
    let trimmed = url.trim();
    let lower = trimmed.to_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return None;
    }
    let scheme_end = trimmed.find("://")? + 3;
    let rest = &trimmed[scheme_end..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];

    let at_pos = authority.rfind('@')?;
    let userinfo = &authority[..at_pos];
    let host_part = &authority[at_pos + 1..];

    let (raw_user, raw_pass) = match userinfo.split_once(':') {
        Some((u, p)) => (u, p),
        None => (userinfo, ""),
    };
    let decode = |s: &str| {
        urlencoding::decode(s)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| s.to_string())
    };

    let sanitized = format!(
        "{}{}{}",
        &trimmed[..scheme_end],
        host_part,
        &rest[authority_end..]
    );
    Some((
        RemoteCredential {
            username: decode(raw_user),
            password: decode(raw_pass),
        },
        sanitized,
    ))
}

/// Host (including port, if any) of an http(s) URL with userinfo stripped.
/// Used as the keychain account key.
pub fn https_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let lower = trimmed.to_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return None;
    }
    let scheme_end = trimmed.find("://")? + 3;
    let rest = &trimmed[scheme_end..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn keyring_entry(host: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, host).context("Failed to open keychain entry")
}

pub fn store_credential(host: &str, cred: &RemoteCredential) -> Result<()> {
    let payload = serde_json::to_string(cred)?;
    keyring_entry(host)?
        .set_password(&payload)
        .with_context(|| format!("Failed to store git credential for {host} in OS keychain"))?;
    log::info!("git credentials: stored credential for {host} in OS keychain");
    Ok(())
}

pub fn load_credential(host: &str) -> Result<Option<RemoteCredential>> {
    match keyring_entry(host)?.get_password() {
        Ok(payload) => Ok(Some(serde_json::from_str(&payload).with_context(|| {
            format!("Corrupted keychain entry for {host}")
        })?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Failed to read git credential for {host}")),
    }
}

pub fn delete_credential(host: &str) -> Result<()> {
    match keyring_entry(host)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {
            log::info!("git credentials: removed credential for {host}");
            Ok(())
        }
        Err(e) => Err(e).with_context(|| format!("Failed to delete git credential for {host}")),
    }
}

const MAX_CREDENTIAL_BYTES: u64 = 64 * 1024;

// Git's credential protocol has no escaping for line breaks. Check before
// parsing (URL parsers strip newlines) and after percent decoding.
fn credential_request(url: &str, username: Option<&str>, use_http_path: bool) -> Option<String> {
    let unsafe_field = |s: &str| s.contains(['\r', '\n', '\0']);
    if unsafe_field(url) || unsafe_field(&urlencoding::decode(url).ok()?) || url.contains('\\') {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    let protocol = parsed.scheme();
    // Keep explicit ports, including :443, as part of Git's lookup key.
    let host = https_host(url)?;
    let mut request = format!("protocol={protocol}\nhost={host}\n");
    let path = urlencoding::decode(parsed.path().trim_matches('/')).ok()?;
    if use_http_path && !path.is_empty() {
        request.push_str(&format!("path={path}\n"));
    }
    let user = urlencoding::decode(parsed.username()).ok()?;
    let user = username.unwrap_or(&user);
    if unsafe_field(user) {
        return None;
    }
    if !user.is_empty() {
        request.push_str(&format!("username={user}\n"));
    }
    request.push('\n');
    (request.len() as u64 <= MAX_CREDENTIAL_BYTES).then_some(request)
}

fn parse_credential(output: &[u8], known_user: Option<&str>) -> Option<RemoteCredential> {
    let mut username = None;
    let mut password = None;
    for line in std::str::from_utf8(output).ok()?.lines() {
        if line.is_empty() {
            break;
        }
        if line.contains(['\r', '\0']) {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        match key {
            "username" => username = Some(value.to_owned()),
            "password" => password = Some(value.to_owned()),
            _ => {}
        }
    }
    // A token can be the username with an explicitly empty password.
    Some(RemoteCredential {
        username: username.or_else(|| known_user.map(str::to_owned))?,
        password: password?,
    })
}

// A desktop PATH may lack Git even when a standalone helper is installed
// (#379). Match the original git2-rs scopes, never a checkout's .git/config.
fn standalone_helper(config: &git2::Config, url: &str) -> Option<(Command, bool, Option<String>)> {
    let (scheme, _) = url.split_once("://")?;
    let host = https_host(url)?;
    let scopes = [
        format!("credential.{url}"),
        format!("credential.{}://{host}", scheme.to_ascii_lowercase()),
        "credential".to_owned(),
    ];
    let setting = |key: &str| {
        scopes
            .iter()
            .find_map(|scope| config.get_string(&format!("{scope}.{key}")).ok())
    };
    let mut helper = setting("helper")?;
    if helper.contains(['\r', '\n', '\0']) {
        return None;
    }
    // `gh auth setup-git` uses !/absolute/gh auth git-credential. Only accept
    // simple words and quoting after `!`, never shell operators or expansions.
    if helper.starts_with('!') {
        helper.remove(0);
        let literal = |c: char| c.is_alphanumeric() || " \t'\"/\\:._-+=,@~".contains(c);
        helper.chars().all(literal).then_some(())?;
    }
    // Try the complete path first in case it contains spaces.
    let command = credential_helper_command(helper.as_ref(), &[]).or_else(|| {
        #[cfg(windows)]
        let helper = helper.replace('\\', "\\\\"); // Preserve native path separators.
        let words = shlex::split(&helper)?;
        let (program, args) = words.split_first()?;
        credential_helper_command(program.as_ref(), args)
    })?;
    let use_http_path = scopes
        .iter()
        .find_map(|scope| config.get_bool(&format!("{scope}.useHttpPath")).ok())
        .unwrap_or(false);
    Some((command, use_http_path, setting("username")))
}

fn spawn_credential(cmd: &mut Command) -> std::io::Result<Child> {
    // The remote is unrelated to any repository in the app's working directory.
    cmd.env("GIT_DIR", "")
        .env("GIT_ASKPASS", "") // Also suppress askpass on older Git.
        .env("SSH_ASKPASS", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

/// Use Git's own helper selection (including credential.useHttpPath), not
/// git2-rs's direct shell spawn, which bypasses our Windows creation flags.
fn fill_credential(
    mut cmd: Command,
    url: &str,
    username: Option<&str>,
    timeout: Duration,
) -> Option<RemoteCredential> {
    let mut request = credential_request(url, username, true)?;
    let deadline = Instant::now() + timeout;
    let mut known_user = None;
    let mut child = match spawn_credential(cmd.args(["credential", "fill"])) {
        Ok(child) => child,
        // Never retry a rejection, malformed output or timeout via another helper.
        Err(_) => {
            let (mut helper, use_path, configured_user) =
                standalone_helper(&git2::Config::open_default().ok()?, url)?;
            // URL credentials take precedence. A helper may return only the password.
            known_user = request
                .lines()
                .find_map(|l| l.strip_prefix("username="))
                .map(str::to_owned)
                .or(configured_user);
            request = credential_request(url, known_user.as_deref(), use_path)?;
            spawn_credential(&mut helper).ok()?
        }
    };
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let mut stderr = child.stderr.take()?;
    // Bound the entire exchange: a helper may never read, flood either pipe,
    // or keep a pipe open even after Git exits. Never log credential output.
    let writer = std::thread::spawn(move || stdin.write_all(request.as_bytes()));
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(MAX_CREDENTIAL_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_CREDENTIAL_BYTES).then_some(bytes)
    });
    let drain = std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
    loop {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => return None,
            Ok(Some(_)) if writer.is_finished() && reader.is_finished() && drain.is_finished() => {
                writer.join().ok()?.ok()?;
                return parse_credential(&reader.join().ok()??, known_user.as_deref());
            }
            Ok(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Attach a credentials callback to libgit2 network operations against `url`.
///
/// Sources, in order: the credential this app stored in the OS keychain for the
/// host, then the user's git credential helper (osxkeychain, Git Credential
/// Manager, libsecret) — the same place system git would have looked — then an
/// ssh-agent key for ssh remotes.
///
/// The helper fallback is the one that matters for skill sources. The keychain
/// only holds hosts this app connected itself, which in practice means the
/// backup remote; a skill living on a private GitLab or Gitea has no entry
/// there and would still fail with a keychain-only callback.
///
/// Without any callback libgit2 reports "no callback set" (#379). A desktop
/// launch hits that whenever the system-git attempt fails first: a GUI process
/// has a leaner PATH than a shell and cannot prompt, so it falls through to
/// libgit2 — which is why the same skill checks fine from the CLI.
///
/// Each source is offered once. libgit2 re-invokes this callback after every
/// rejection, so a source that answers unconditionally would spin forever.
pub fn install_git2_credentials(callbacks: &mut git2::RemoteCallbacks<'_>, url: &str) {
    callbacks.credentials(credential_callback(url, git_command));
}

fn credential_callback(
    url: &str,
    command: impl FnOnce() -> Command,
) -> impl FnMut(&str, Option<&str>, git2::CredentialType) -> Result<git2::Cred, git2::Error> {
    // Resolve the host now, but read the keychain only from inside the callback:
    // libgit2 invokes it solely when the remote actually demands credentials, and
    // almost every skill source is a public repository that never will. Reading
    // eagerly would touch the keychain on every update check for nothing — and on
    // macOS each unsigned build that does so raises an authorization prompt.
    let host = https_host(url);
    let host_label = host.clone().unwrap_or_else(|| "this remote".to_string());
    let mut tried_stored = false;
    let mut helper = Some(command);
    let mut tried_agent = false;
    let mut tried_default = false;

    move |url, username_from_url, allowed| {
        if allowed.contains(git2::CredentialType::USER_PASS_PLAINTEXT) {
            if !tried_stored {
                tried_stored = true;
                if let Some(cred) = host
                    .as_deref()
                    .and_then(|h| load_credential(h).ok().flatten())
                {
                    return git2::Cred::userpass_plaintext(&cred.username, &cred.password);
                }
            }
            if let Some(command) = helper.take() {
                if let Some(cred) =
                    fill_credential(command(), url, username_from_url, Duration::from_secs(5))
                {
                    return git2::Cred::userpass_plaintext(&cred.username, &cred.password);
                }
            }
        }
        if allowed.contains(git2::CredentialType::SSH_KEY) && !tried_agent {
            tried_agent = true;
            if let Some(user) = username_from_url {
                return git2::Cred::ssh_key_from_agent(user);
            }
        }
        if allowed.contains(git2::CredentialType::DEFAULT) && !tried_default {
            tried_default = true;
            return git2::Cred::default();
        }
        // Phrased for the user, not for libgit2: this string reaches the UI.
        Err(git2::Error::from_str(&format!(
            "Authentication failed: no credentials available for {host_label}. \
             Sign in to that host with git (for example `gh auth setup-git` for \
             GitHub), then check for updates again."
        )))
    }
}

/// The askpass script git invokes for username/password prompts. Static
/// content, no secrets — safe on disk. Git for Windows executes shebang
/// scripts through its bundled sh, so a single POSIX script covers all
/// platforms.
const ASKPASS_SCRIPT: &str = "#!/bin/sh\n\
# Managed by Skills Manager. Supplies git credentials from the environment.\n\
case \"$1\" in\n\
  *[Uu]sername*) printf '%s\\n' \"${SKILLS_MANAGER_ASKPASS_USERNAME}\" ;;\n\
  *) printf '%s\\n' \"${SKILLS_MANAGER_ASKPASS_PASSWORD}\" ;;\n\
esac\n";

fn askpass_script_path() -> PathBuf {
    central_repo::base_dir().join("git-askpass.sh")
}

fn ensure_askpass_script() -> Result<PathBuf> {
    let path = askpass_script_path();
    let up_to_date = std::fs::read_to_string(&path)
        .map(|current| current == ASKPASS_SCRIPT)
        .unwrap_or(false);
    if !up_to_date {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, ASKPASS_SCRIPT).context("Failed to write askpass script")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(path)
}

/// Environment to inject into a git subprocess so it can authenticate against
/// `url` without credentials on disk. Empty when not applicable: non-http(s)
/// URL, URL still carrying embedded userinfo (git uses it directly), or no
/// stored credential for the host.
pub fn credential_env_for_url(url: &str) -> Vec<(String, String)> {
    let Some(host) = https_host(url) else {
        return Vec::new();
    };
    if split_credentials_from_url(url).is_some() {
        return Vec::new();
    }
    let cred = match load_credential(&host) {
        Ok(Some(cred)) => cred,
        Ok(None) => return Vec::new(),
        Err(e) => {
            log::warn!("git credentials: keychain lookup failed for {host}: {e:#}");
            return Vec::new();
        }
    };
    let script = match ensure_askpass_script() {
        Ok(path) => path,
        Err(e) => {
            log::warn!("git credentials: could not prepare askpass script: {e:#}");
            return Vec::new();
        }
    };
    vec![
        (
            "GIT_ASKPASS".to_string(),
            script.to_string_lossy().to_string(),
        ),
        (ENV_USERNAME.to_string(), cred.username),
        (ENV_PASSWORD.to_string(), cred.password),
    ]
}

/// Route all keyring access in this test process to keyring's in-memory mock
/// store, so tests never touch the developer's real OS keychain.
#[cfg(test)]
pub(crate) fn use_mock_keyring() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
    });
}

#[cfg(test)]
mod tests {
    /// The regression #379 reports: libgit2 got `None` for callbacks and
    /// answered "no callback set", which reached the user verbatim.
    ///
    /// Uses a host this app never stores credentials for, so it exercises the
    /// helper fallback and the final message without reading the app's own
    /// keychain entry — a test binary is unsigned and reading that entry would
    /// block on a macOS authorization prompt.
    #[test]
    #[ignore = "hits the network"]
    fn libgit2_is_given_a_credentials_callback() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init_bare(dir.path()).unwrap();
        let url = "https://gitlab.com/skills-manager-no-such-owner/nope.git";
        let mut remote = repo.remote_anonymous(url).unwrap();
        let mut callbacks = git2::RemoteCallbacks::new();
        install_git2_credentials(&mut callbacks, url);

        // RemoteConnection is not Debug, so unwrap the error by hand.
        let msg = match remote.connect_auth(git2::Direction::Fetch, Some(callbacks), None) {
            Ok(_) => panic!("a private remote must not connect anonymously"),
            Err(e) => e.to_string(),
        };

        assert!(
            !msg.contains("no callback set"),
            "libgit2 still has no credentials callback: {msg}"
        );
    }

    use super::*;

    #[test]
    fn credential_fill_formats_only_lookup_fields() {
        assert_eq!(
            credential_request(
                "https://a%3Db:secret@Host.invalid:8443/org/a%20b.git?token=secret#ref",
                None,
                true
            )
            .unwrap(),
            "protocol=https\nhost=host.invalid:8443\npath=org/a b.git\nusername=a=b\n\n"
        );
        assert_eq!(
            credential_request("https://[::1]:443/", Some("u=ser"), true).unwrap(),
            "protocol=https\nhost=[::1]:443\nusername=u=ser\n\n"
        );
        assert_eq!(
            credential_request("http://host.invalid/ignored.git", None, false).unwrap(),
            "protocol=http\nhost=host.invalid\n\n"
        );
    }

    #[test]
    fn credential_fill_rejects_injected_fields() {
        for url in [
            "ssh://git@host.invalid/repo",
            "https:///missing-host",
            "https://host.invalid\nhost=other.invalid/repo",
            "https://host.invalid/repo\rusername=other",
            "https://user%0Apassword=bad@host.invalid/",
            "https://host.invalid/%0d%0ahost=other.invalid",
            "https://host.invalid/%00",
        ] {
            assert!(credential_request(url, None, true).is_none());
        }
        for user in ["a\rb", "a\npassword=fake", "a\0b"] {
            assert!(credential_request("https://host.invalid/", Some(user), true).is_none());
        }
    }

    #[test]
    fn credential_fill_reads_one_complete_record() {
        let cred = parse_credential(
            b"host=h\r\nusername=u=s\r\npassword= p== \r\n\r\npassword=other\n",
            None,
        )
        .unwrap();
        assert_eq!(cred.username, "u=s");
        assert_eq!(cred.password, " p== ");
        assert_eq!(
            parse_credential(b"password=p\n", Some("known"))
                .unwrap()
                .username,
            "known"
        );
        assert_eq!(
            parse_credential(b"username=token\npassword=\n", None)
                .unwrap()
                .password,
            ""
        );
        for invalid in [
            "username=user\n\npassword=other\n",
            "password=only\n",
            "username=u\npassword=p\0x\n",
            "username=u\rpassword=p\npassword=x\n",
        ] {
            assert!(parse_credential(invalid.as_bytes(), None).is_none());
        }
    }

    // Do not read the developer's helpers or credentials, even in a checkout.
    fn isolated_git(dir: &std::path::Path, env: &[(String, String)]) -> Command {
        let mut cmd = crate::core::git_command::git_command_with_env(env);
        cmd.current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", dir.join("empty.config"))
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("LC_ALL", "C")
            .args(["-c", "credential.helper="]);
        cmd
    }

    #[test]
    fn standalone_helper_respects_scopes_and_only_accepts_literal_executables() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config");
        std::fs::write(&file, "").unwrap();
        let mut config = git2::Config::open(&file).unwrap();
        let exe = dir.path().join("credential helper.exe");
        std::fs::write(&exe, "").unwrap();
        let url = "https://host.invalid:8443/team/repo.git";
        let path = exe.to_str().unwrap();
        for op in [";", "|", "&&", ">", "$(echo x)", "`echo x`", "$USER"] {
            let complex = format!(r#"!"{path}" {op} x"#);
            config.set_str("credential.helper", &complex).unwrap();
            assert!(standalone_helper(&config, url).is_none());
        }
        for unsupported in ["!echo x", "!/bin/sh -c true", "store", "./helper", ""] {
            config.set_str("credential.helper", unsupported).unwrap();
            assert!(standalone_helper(&config, url).is_none());
        }
        let host = "credential.https://host.invalid:8443";
        config.set_str(&format!("{host}.helper"), path).unwrap();
        config
            .set_bool(&format!("{host}.useHttpPath"), true)
            .unwrap();
        config.set_str("credential.username", "default").unwrap();
        let (command, use_path, user) = standalone_helper(&config, url).unwrap();
        assert_eq!(command.get_program(), exe);
        assert_eq!(user.as_deref(), Some("default"));
        assert!(use_path);
        assert!(standalone_helper(&config, "https://host.invalid:9443/team/repo.git").is_none());
        let key = |field: &str| format!("credential.{url}.{field}");
        config.set_bool(&key("useHttpPath"), false).unwrap();
        let option = format!(r#""{path}" --profile 'work team' --key=$USER"#);
        config.set_str(&key("helper"), &option).unwrap();
        config.set_str(&key("username"), "work").unwrap();
        let (command, use_path, user) = standalone_helper(&config, url).unwrap();
        assert_eq!(command.get_program(), exe);
        assert!(command
            .get_args()
            .eq(["--profile", "work team", "--key=$USER", "get"]));
        assert_eq!(user.as_deref(), Some("work"));
        assert!(!use_path);
        let gh = format!(r#"!"{path}" auth git-credential"#);
        config.set_str(&key("helper"), &gh).unwrap();
        let (command, ..) = standalone_helper(&config, url).unwrap();
        assert!(command.get_args().eq(["auth", "git-credential", "get"]));
        config.set_str(&key("helper"), "").unwrap();
        assert!(standalone_helper(&config, url).is_none());
        assert!(standalone_helper(&config, "https://host.invalid:8443/other.git").is_some());
    }

    #[test]
    fn credential_fill_ignores_repository_local_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        repo.config()
            .unwrap()
            .set_str(
                "credential.helper",
                "!f() { echo yes > invoked; echo username=u; echo password=p; }; f",
            )
            .unwrap();
        let mut cmd = git_command();
        cmd.current_dir(dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", dir.path().join("empty.config"))
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS");
        assert!(
            fill_credential(cmd, "https://host.invalid/", None, Duration::from_secs(5)).is_none()
        );
        assert!(!dir.path().join("invoked").exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_skill_uses_standalone_helper_without_git_on_path() {
        use crate::core::git_fetcher::resolve_remote_revision;
        use std::io::{BufRead, BufReader};

        // libgit2 caches HOME, so exercise the desktop's thin PATH in a fresh
        // process with an isolated global config and the real credential store.
        if std::env::var_os("SKILLS_MANAGER_THIN_PATH_PROBE").is_none() {
            let exec = git_command().arg("--exec-path").output().unwrap();
            let helper = PathBuf::from(String::from_utf8(exec.stdout).unwrap().trim())
                .join("git-credential-store");
            assert!(helper.is_file());
            let work = "work.store";
            for (file, prefix) in [(".git-credentials", ""), (work, ""), (work, "!")] {
                let home = tempfile::tempdir().unwrap();
                let mut value = helper.display().to_string();
                if file == work {
                    let store = home.path().join(file);
                    value = format!("{prefix}'{value}' --file='{}'", store.display());
                }
                let config = format!(
                    "[credential]\nhelper = \"{value}\"\nusername = fixture\nuseHttpPath = false\n"
                );
                std::fs::write(home.path().join(".gitconfig"), config).unwrap();
                let name = concat!(
                    module_path!(),
                    "::private_skill_uses_standalone_helper_without_git_on_path"
                );
                let output = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
                    .current_dir(home.path())
                    .env("SKILLS_MANAGER_THIN_PATH_PROBE", file)
                    .env("HOME", home.path())
                    .env("TMPDIR", home.path())
                    .env("XDG_CONFIG_HOME", home.path())
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env_remove("GIT_CONFIG_GLOBAL")
                    .env_remove("GIT_CONFIG_COUNT")
                    .env_remove("GIT_CONFIG_PARAMETERS")
                    .env("PATH", "")
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed"),
                    "{stdout}{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        }

        use_mock_keyring();
        assert!(git_command().output().is_err());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/private.git");
        std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                let authorized = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .any(|line| line == "Authorization: Basic Zml4dHVyZTp0ZXN0");
                let response = if authorized {
                    let row = "1111111111111111111111111111111111111111 HEAD\0multi_ack\n";
                    let body = format!(
                        "001e# service=git-upload-pack\n0000{:04x}{row}0000",
                        4 + row.len()
                    );
                    format!(
                        "HTTP/1.1 200 OK\r\n\
                         Content-Type: application/x-git-upload-pack-advertisement\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\n\
                     Content-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                };
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        let probe = std::env::var("SKILLS_MANAGER_THIN_PATH_PROBE").unwrap();
        let file = if probe == "work.store" {
            "work.store"
        } else {
            ".git-credentials"
        };
        let mut store = std::fs::File::create_new(file).unwrap();
        if probe == ".git-credentials" {
            // A host-only lookup would pick the wrong account first.
            writeln!(store, "http://other:wrong@{addr}").unwrap();
        }
        writeln!(store, "http://fixture:test@{addr}").unwrap();
        drop(store);
        if probe == ".git-credentials" {
            let explicit =
                fill_credential(git_command(), &url, Some("other"), Duration::from_secs(5));
            assert_eq!(explicit.unwrap().username, "other");
        }
        assert_eq!(
            resolve_remote_revision(&url, None, None).unwrap(),
            "1".repeat(40)
        );
        // A Git process that started and refused the request is authoritative,
        // even though the standalone helper could supply a password.
        let mut rejecting = Command::new("/bin/sh");
        rejecting.args(["-c", "exit 1"]);
        assert!(fill_credential(rejecting, &url, None, Duration::from_secs(5)).is_none());
        std::fs::remove_file(file).unwrap();
        let error = resolve_remote_revision(&url, None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Authentication failed") && error.contains("Sign in"));
    }

    #[test]
    fn credential_fill_uses_cached_helper_without_prompting() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = isolated_git(dir.path(), &[]);
        cmd.args(["-c", "credential.useHttpPath=true", "-c", r#"credential.helper=!f() {
            test "$1" = get && test "$GIT_TERMINAL_PROMPT" = 0 && test "$GCM_INTERACTIVE" = never || exit 1
            while IFS= read -r line; do
                case "$line" in
                    host=host.invalid:8443) host=ok ;;
                    path=org/repo.git) path=ok ;;
                esac
            done
            test "$host:$path" = ok:ok && echo 'password=cached=='
        }; f"#]);
        use_mock_keyring();
        let url = "https://host.invalid:8443/org/repo.git";
        let mut callback = credential_callback(url, || cmd);
        let allowed = git2::CredentialType::USER_PASS_PLAINTEXT;
        assert!(callback(url, Some("user"), allowed).unwrap().has_username());
        // A rejected cached credential must not start the helper again.
        assert!(callback(url, Some("user"), allowed).is_err());
    }

    fn write_askpass(dir: &std::path::Path, content: &str) {
        let script = dir.join("askpass.sh");
        std::fs::write(&script, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn credential_fill_miss_does_not_run_askpass() {
        let dir = tempfile::tempdir().unwrap();
        write_askpass(
            dir.path(),
            "#!/bin/sh\necho yes > prompted\necho unexpected\n",
        );
        let mut cmd = isolated_git(dir.path(), &[]);
        cmd.env("GIT_ASKPASS", "./askpass.sh")
            .env("SSH_ASKPASS", "./askpass.sh")
            .args(["-c", "core.askPass=./askpass.sh"]);
        cmd.args([
            "-c",
            "credential.helper=!f() { echo secret-diagnostic >&2; exit 1; }; f",
        ]);
        use_mock_keyring();
        let url = "https://secret-user:secret-password@host.invalid/repo";
        let mut callback = credential_callback(url, || cmd);
        let allowed = git2::CredentialType::USER_PASS_PLAINTEXT | git2::CredentialType::DEFAULT;
        assert!(callback(url, None, allowed).is_ok()); // One default attempt.
        let error = callback(url, None, allowed).err().unwrap();
        assert!(error.message().contains("Authentication failed"));
        assert!(error.message().contains("Sign in"));
        assert!(!error.message().contains("secret"));
        assert!(!dir.path().join("prompted").exists());
    }

    #[test]
    fn backup_can_still_use_the_managed_keychain_askpass() {
        let dir = tempfile::tempdir().unwrap();
        write_askpass(dir.path(), ASKPASS_SCRIPT);
        let env = [
            ("GIT_ASKPASS".into(), "./askpass.sh".into()),
            (ENV_USERNAME.into(), "stored".into()),
            (ENV_PASSWORD.into(), "keychain".into()),
        ];
        let mut child = isolated_git(dir.path(), &env)
            .args(["credential", "fill"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"protocol=https\nhost=host.invalid\n\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let cred = parse_credential(&output.stdout, None).unwrap();
        assert_eq!(cred.username, "stored");
        assert_eq!(cred.password, "keychain");
    }

    #[cfg(unix)]
    #[test]
    fn credential_fill_bounds_io_and_rejects_unsuccessful_output() {
        let run = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            fill_credential(
                cmd,
                "https://host.invalid/",
                None,
                Duration::from_millis(500),
            )
        };
        assert!(run("cat >/dev/null; echo username=u; echo password=p; exit 1").is_none());
        assert!(run(
            "cat >/dev/null; echo username=u; echo password=p; echo; head -c 100000 /dev/zero"
        )
        .is_none());
        assert!(run(
            "cat >/dev/null; head -c 100000 /dev/zero >&2; echo username=u; echo password=p"
        )
        .is_some());
        for script in ["exec sleep 3", "sleep 3 & echo username=u; echo password=p"] {
            let start = Instant::now();
            assert!(run(script).is_none());
            assert!(start.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn split_extracts_user_and_password() {
        let (cred, sanitized) =
            split_credentials_from_url("https://alice:s3cret@github.com/acme/repo.git").unwrap();
        assert_eq!(cred.username, "alice");
        assert_eq!(cred.password, "s3cret");
        assert_eq!(sanitized, "https://github.com/acme/repo.git");
    }

    #[test]
    fn split_extracts_token_only_form() {
        let (cred, sanitized) =
            split_credentials_from_url("https://ghp_token123@github.com/acme/repo.git").unwrap();
        assert_eq!(cred.username, "ghp_token123");
        assert_eq!(cred.password, "");
        assert_eq!(sanitized, "https://github.com/acme/repo.git");
    }

    #[test]
    fn split_decodes_percent_encoding() {
        let (cred, _) =
            split_credentials_from_url("https://user:p%40ss%2Fword@example.com/r.git").unwrap();
        assert_eq!(cred.password, "p@ss/word");
    }

    #[test]
    fn split_none_without_userinfo() {
        assert!(split_credentials_from_url("https://github.com/acme/repo.git").is_none());
    }

    #[test]
    fn split_none_for_ssh() {
        assert!(split_credentials_from_url("git@github.com:acme/repo.git").is_none());
        assert!(split_credentials_from_url("ssh://git@github.com/acme/repo.git").is_none());
    }

    #[test]
    fn split_keeps_port_and_path() {
        let (_, sanitized) =
            split_credentials_from_url("https://u:p@gitlab.example.com:8443/g/r.git").unwrap();
        assert_eq!(sanitized, "https://gitlab.example.com:8443/g/r.git");
    }

    #[test]
    fn https_host_strips_userinfo_and_lowercases() {
        assert_eq!(
            https_host("https://u:p@GitHub.com/acme/repo.git").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            https_host("https://gitlab.example.com:8443/g/r.git").as_deref(),
            Some("gitlab.example.com:8443")
        );
        assert_eq!(https_host("git@github.com:acme/repo.git"), None);
    }

    #[test]
    fn askpass_script_answers_by_prompt() {
        // Verify the script routes "Username"/"Password" prompts to the right
        // environment variable — the contract git relies on.
        assert!(ASKPASS_SCRIPT.contains("*[Uu]sername*"));
        assert!(ASKPASS_SCRIPT.contains(ENV_USERNAME));
        assert!(ASKPASS_SCRIPT.contains(ENV_PASSWORD));
        // No secrets baked into the script itself.
        assert!(!ASKPASS_SCRIPT.contains("token"));
    }
}
