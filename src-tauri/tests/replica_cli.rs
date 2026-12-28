//! `replica apply` through the real binary, each machine in its own HOME.
//! Unix only: Windows does not take the home folder from `HOME`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

/// Programs in the home's `bin` come first on the PATH.
fn cli(home: &Path, args: &[&str]) -> Output {
    let path = std::env::var("PATH").unwrap_or_default();
    Command::new(env!("CARGO_BIN_EXE_skills-manager-cli"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", format!("{}/bin:{path}", home.display()))
        .arg("--json")
        .args(args)
        .output()
        .unwrap()
}

fn ok(home: &Path, args: &[&str]) -> serde_json::Value {
    let out = cli(home, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_default()
}

#[test]
fn a_failed_item_makes_apply_fail_after_printing_the_report() {
    let tmp = tempfile::tempdir().unwrap();
    let path = |name: &str| tmp.path().join(name).to_str().unwrap().to_string();
    let (source, replica) = (tmp.path().join("source"), tmp.path().join("replica"));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&replica).unwrap();
    std::fs::create_dir_all(path("demo")).unwrap();
    std::fs::write(
        path("demo/SKILL.md"),
        "---\nname: demo\ndescription: d\n---\n",
    )
    .unwrap();

    ok(
        &source,
        &[
            "agents",
            "add-custom",
            "alpha",
            "--path",
            &path("source/alpha"),
        ],
    );
    ok(&source, &["skills", "install", &path("demo")]);
    ok(&source, &["skills", "deploy", "demo", "--agent", "alpha"]);
    ok(&source, &["replicas", "pack", &path("package.zip")]);
    // The replica's agent folder cannot be written.
    std::fs::create_dir_all(path("locked")).unwrap();
    ok(
        &replica,
        &["agents", "add-custom", "alpha", "--path", &path("locked")],
    );
    let mode = |mode| std::fs::set_permissions(path("locked"), PermissionsExt::from_mode(mode));
    mode(0o555).unwrap();

    let preview = ok(
        &replica,
        &["replica", "apply", &path("package.zip"), "--dry-run"],
    );
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["skills"][0]["action"], "add", "{preview}");
    assert!(ok(&replica, &["replica", "status"])["source"].is_null());
    assert_eq!(ok(&replica, &["skills", "list"]), serde_json::json!([]));

    let out = cli(&replica, &["replica", "apply", &path("package.zip")]);
    mode(0o755).unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["failed"][0]["name"], "demo", "{report}");
    assert_eq!(report["git_paused"], true);
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["ok"], false);

    assert_eq!(ok(&replica, &["replica", "status"])["git_paused"], true);
    assert_eq!(ok(&replica, &["replica", "leave"])["left"], true);
    assert_eq!(ok(&replica, &["replica", "status"])["git_paused"], false);
}

fn write_program(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

fn message(out: &Output) -> String {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    error["message"].as_str().unwrap().to_string()
}

/// `ssh` is a script that runs the command with the other machine's HOME, and
/// without this machine's PATH, which may have the CLI installed.
#[test]
fn a_library_is_synced_over_ssh() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, vps) = (tmp.path().join("source"), tmp.path().join("vps"));
    let sent = tmp.path().join("sent.zip");
    let program = env!("CARGO_BIN_EXE_skills-manager-cli");
    std::fs::create_dir_all(&vps).unwrap();
    let ssh = format!(
        r#"#!/bin/sh
while [ $# -gt 2 ]; do shift; done
[ "$1" = me@down ] && {{ echo "No route to host" >&2; exit 255; }}
echo "Welcome to $1"
export HOME='{}'
case "$2" in
  *"apply -"*) tee '{}' | PATH=/none /bin/sh -c "$2" ;;
  *) PATH=/none exec /bin/sh -c "$2" ;;
esac
"#,
        vps.display(),
        sent.display()
    );
    write_program(&source.join("bin/ssh"), &ssh);
    let skill = |home: &Path, name: &str, body: &str| {
        let folder = tmp.path().join("new").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nname: {name}\ndescription: d\n---\n{body}");
        std::fs::write(folder.join("SKILL.md"), text).unwrap();
        ok(home, &["skills", "install", folder.to_str().unwrap()]);
    };
    let file = |home: &Path, name: &str| home.join(".skills-manager/skills").join(name);
    let read = |home: &Path, name: &str| {
        std::fs::read_to_string(file(home, name).join("SKILL.md")).unwrap()
    };
    let sent_files = || {
        let zip = zip::ZipArchive::new(std::fs::File::open(&sent).unwrap()).unwrap();
        let count = zip.file_names().filter(|n| n.starts_with("files/")).count();
        count
    };
    let actions = |report: &serde_json::Value| -> Vec<(String, String)> {
        let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
        let steps = report["skills"].as_array().unwrap().iter();
        let mut actions: Vec<_> = steps
            .map(|step| (text(&step["name"]), text(&step["action"])))
            .collect();
        actions.sort();
        actions
    };
    let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        let owned = list.iter().map(|(a, b)| (a.to_string(), b.to_string()));
        owned.collect()
    };
    skill(&source, "one", "source");
    skill(&source, "same", "both");
    skill(&source, "two", "source");
    skill(&vps, "same", "both");
    skill(&vps, "two", "vps");

    // Not reachable, no CLI, an old CLI.
    let add = |target| cli(&source, &["replicas", "add", target]);
    let down = message(&add("me@down"));
    assert!(down.contains("No route to host"), "{down}");
    let missing = message(&add("me@vps"));
    assert!(missing.contains("install it there"), "{missing}");
    let place = vps.join(".local/bin/skills-manager-cli");
    write_program(
        &place,
        "#!/bin/sh\necho '{\"ok\":false,\"code\":\"INVALID_ARGUMENT\",\"message\":\"m\"}' >&2\nexit 2\n",
    );
    let old = message(&add("me@vps"));
    assert!(old.contains("too old"), "{old}");
    assert_eq!(ok(&source, &["replicas", "list"]), serde_json::json!([]));
    std::fs::remove_file(&place).unwrap();
    std::os::unix::fs::symlink(program, &place).unwrap();

    // Adding shows what a sync would do, and does nothing.
    let first = pairs(&[("one", "add"), ("same", "adopt"), ("two", "conflict")]);
    let preview = ok(&source, &["replicas", "add", "me@vps"]);
    assert_eq!(preview["dry_run"], true);
    assert_eq!(actions(&preview), first);
    assert_eq!(sent_files(), 0);
    assert!(!file(&vps, "one").exists());
    let again = message(&add("me@vps"));
    assert!(again.contains("already added"), "{again}");

    // Only what differs is sent.
    let report = ok(&source, &["replicas", "sync", "vps"]);
    assert_eq!(actions(&report), first);
    assert_eq!(sent_files(), 2);
    assert_eq!(read(&vps, "one"), read(&source, "one"));
    assert!(read(&vps, "two").ends_with("vps"));
    let listed = ok(&source, &["replicas", "list"]);
    assert_eq!(listed[0]["name"], "vps");
    assert_eq!(listed[0]["differing"], serde_json::json!(["two"]));
    assert!(listed[0]["last_synced_at"].is_i64(), "{listed}");

    let report = ok(&source, &["replicas", "sync", "vps", "--replace", "two"]);
    assert_eq!(report["skills"].as_array().unwrap().len(), 3);
    assert_eq!(read(&vps, "two"), read(&source, "two"));
    let saved = Path::new(report["saved_to"].as_str().unwrap());
    assert!(saved.starts_with(&vps) && saved.exists());
    ok(&source, &["replicas", "sync", "vps"]);
    assert_eq!(sent_files(), 0);
    let listed = ok(&source, &["replicas", "list"]);
    assert_eq!(listed[0]["differing"], serde_json::json!([]));

    // A failed sync is remembered until one works.
    let refused = message(&cli(
        &source,
        &["replicas", "sync", "vps", "--replace", "none"],
    ));
    let listed = ok(&source, &["replicas", "list"]);
    assert_eq!(listed[0]["last_error"], refused.as_str());
    ok(&source, &["replicas", "sync", "vps"]);
    assert!(ok(&source, &["replicas", "list"])[0]["last_error"].is_null());

    ok(&source, &["replicas", "remove", "vps"]);
    assert_eq!(ok(&source, &["replicas", "list"]), serde_json::json!([]));
    assert!(file(&vps, "one").exists());
}
