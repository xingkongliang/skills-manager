//! `replica apply` through the real binary, each machine in its own HOME.
//! Unix only: Windows does not take the home folder from `HOME`.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skills-manager-cli"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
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
