mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{error_code, payload, Server};
use serde_json::{json, Value};
use tempfile::TempDir;

fn temp_store() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let store = dir.path().join("store");
    (dir, store)
}

fn skip_if_no_git() -> bool {
    let available = Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if available {
        return false;
    }
    if std::env::var_os("PIDGES_SKIP_GIT_TESTS").is_some() {
        eprintln!("skipping Git tests because git is unavailable");
        return true;
    }
    panic!(
        "git is required for the Git integration tests; install Git or set PIDGES_SKIP_GIT_TESTS=1"
    );
}

fn git(kb: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(kb)
        .args(args)
        .output()
        .expect("failed to run git in test");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn put_args(key: &str, subject: &str) -> Value {
    json!({
        "path": "kb/java",
        "key": key,
        "sent_by": "claude-code",
        "subject": subject,
        "body": "Body for the entry.",
        "data": {"key": key}
    })
}

fn run_server_once(store: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pidges"))
        .arg("--store")
        .arg(store)
        .output()
        .expect("failed to run pidges")
}

#[cfg(unix)]
fn make_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn make_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return Ok(());
    }
    let status = Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("mklink /J failed"))
    }
}

#[test]
fn git_init_put_and_delete_history() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    assert!(kb.join(".git").is_dir());

    let created = server.call("put", put_args("rules", "Rules"));
    let log = git(&kb, &["log", "--format=%s"]);
    assert!(log.contains("pidges: put kb/java/rules by claude-code: Rules"));
    assert_eq!(
        git(&kb, &["log", "-1", "--format=%an"]).trim(),
        "claude-code"
    );
    assert_eq!(git(&kb, &["remote"]).trim(), "");
    assert!(git(&kb, &["show", "HEAD:java/rules.md"]).contains("Body for the entry."));

    let deleted = server.call("delete", json!({ "ref": created["ref"] }));
    assert_eq!(deleted["deleted"], true);
    let log = git(&kb, &["log", "--format=%s", "-2"]);
    assert!(log.contains("pidges: delete kb/java/rules"));
    assert!(!kb.join("java").join("rules.md").exists());
}

#[test]
fn imports_existing_knowledge_base() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let destination = store.join("kb").join("java");
    fs::create_dir_all(&destination).unwrap();
    fs::write(
        destination.join("legacy.md"),
        "---\nkey: legacy\nsubject: Legacy\nupdated_by: agent\nupdated_at: \"2026-11-27T09:00:00.000Z\"\n---\n\nImported.",
    )
    .unwrap();

    let _server = Server::start_git(&store);
    let kb = store.join("kb");
    assert!(git(&kb, &["log", "--format=%s"]).contains("pidges: import existing knowledge base"));
    assert_eq!(git(&kb, &["ls-files"]).trim(), "java/legacy.md");
}

#[test]
fn recovers_dirty_knowledge_entries() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    server.call("put", put_args("first", "First"));
    let path = kb.join("java").join("first.md");
    let mut content = fs::read_to_string(&path).unwrap();
    content = content.replace("Body for the entry.", "Edited outside pidges.");
    fs::write(&path, content).unwrap();

    server.call("put", put_args("second", "Second"));
    let log = git(&kb, &["log", "--format=%s"]);
    assert!(log.contains("pidges: recover uncommitted knowledge changes"));
    assert!(git(&kb, &["show", "HEAD:java/first.md"]).contains("Edited outside pidges."));
    assert!(git(&kb, &["show", "HEAD:java/second.md"]).contains("Body for the entry."));
}

#[test]
fn fatal_git_state_blocks_mutation() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    server.call("put", put_args("protected", "Protected"));
    let path = kb.join("java").join("protected.md");
    let before = fs::read_to_string(&path).unwrap();

    fs::write(kb.join(".git").join("index.lock"), "").unwrap();
    let error = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "protected",
            "sent_by": "copilot",
            "subject": "Replacement",
            "body": "This must not be written."
        }),
    );
    assert_eq!(error_code(&error), "git_error");
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    fs::remove_file(kb.join(".git").join("index.lock")).unwrap();
    server.call("put", put_args("protected", "Recovered"));
    assert!(git(&kb, &["log", "--format=%s"]).contains("pidges: put kb/java/protected"));
}

#[test]
fn parent_repository_is_not_used() {
    if skip_if_no_git() {
        return;
    }
    let (dir, store) = temp_store();
    let parent = dir.path().join("parent");
    fs::create_dir_all(&parent).unwrap();
    let init = Command::new("git")
        .arg("init")
        .arg("--quiet")
        .arg(&parent)
        .status()
        .unwrap();
    assert!(init.success());
    let parent_commits_before = git(&parent, &["rev-list", "--all", "--count"]);

    let mut server = Server::start_git(&store);
    server.call("put", put_args("isolated", "Isolated"));
    let kb = store.join("kb");
    let top = git(&kb, &["rev-parse", "--show-toplevel"]);
    assert_eq!(
        dunce::canonicalize(top.trim()).unwrap(),
        dunce::canonicalize(&kb).unwrap()
    );
    assert_eq!(
        git(&parent, &["rev-list", "--all", "--count"]),
        parent_commits_before
    );
    assert!(git(&kb, &["log", "--format=%s"]).contains("isolated"));
}

#[test]
fn inherited_git_environment_is_ignored() {
    if skip_if_no_git() {
        return;
    }
    let (dir, store) = temp_store();
    let parent = dir.path().join("parent");
    fs::create_dir_all(&parent).unwrap();
    assert!(Command::new("git")
        .arg("init")
        .arg("--quiet")
        .arg(&parent)
        .status()
        .unwrap()
        .success());
    let parent_git_dir = parent.join(".git");
    let parent_git_dir = parent_git_dir.to_str().unwrap().to_string();
    let parent_work_tree = parent.to_str().unwrap().to_string();

    let mut server = Server::spawn_git_with_env(
        &store,
        &[
            ("GIT_DIR", &parent_git_dir),
            ("GIT_WORK_TREE", &parent_work_tree),
        ],
    );
    server.initialize("2025-06-18");
    server.notify("notifications/initialized", json!({}));
    server.call("put", put_args("inherited", "Inherited"));
    assert!(git(&store.join("kb"), &["log", "--format=%s"]).contains("inherited"));
    assert_eq!(git(&parent, &["rev-list", "--all", "--count"]).trim(), "0");
}

#[test]
fn temporary_files_are_not_committed() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    server.call("put", put_args("first", "First"));
    let temp = kb.join("java").join(".pidges-999-ORPHAN.tmp");
    fs::write(&temp, "temporary").unwrap();
    server.call("put", put_args("second", "Second"));
    let files = git(&kb, &["ls-files"]);
    assert!(!files.contains(".tmp"));
    assert!(files.contains("java/first.md"));
    assert!(files.contains("java/second.md"));
    assert!(temp.exists(), "the ignored temporary file should remain");
}

#[test]
fn no_git_flag_disables_history() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    server.call("put", put_args("plain", "Plain"));
    assert!(!store.join("kb").join(".git").exists());
}

#[test]
fn env_no_git_disables_history() {
    let (_dir, store) = temp_store();
    let mut server = Server::spawn_git_with_env(&store, &[("PIDGES_NO_GIT", "1")]);
    server.initialize("2025-06-18");
    server.notify("notifications/initialized", json!({}));
    server.call("put", put_args("plain", "Plain"));
    assert!(!store.join("kb").join(".git").exists());
}

#[test]
fn env_no_git_false_enables_history() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::spawn_git_with_env(&store, &[("PIDGES_NO_GIT", "false")]);
    server.initialize("2025-06-18");
    server.notify("notifications/initialized", json!({}));
    server.call("put", put_args("plain", "Plain"));
    assert!(store.join("kb").join(".git").is_dir());
}

#[test]
fn deletes_untracked_entries_without_git_error() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut git_server = Server::start_git(&store);
    let mut plain_server = Server::start(&store);
    let created = plain_server.call("put", put_args("untracked", "Untracked"));
    let deleted = git_server.call("delete", json!({ "ref": created["ref"] }));
    assert_eq!(deleted["deleted"], true);
    assert!(!store.join("kb").join("java").join("untracked.md").exists());
    assert_eq!(git(&store.join("kb"), &["ls-files"]).trim(), "");
    assert_eq!(
        git(&store.join("kb"), &["rev-list", "--all", "--count"]).trim(),
        "0"
    );
}

#[test]
fn missing_git_fails_with_clear_message() {
    if !skip_if_no_git() {
        // A missing git executable must fail clearly rather than silently disabling history.
        let (_dir, store) = temp_store();
        let output = Command::new(env!("CARGO_BIN_EXE_pidges"))
            .arg("--store")
            .arg(&store)
            .env("PATH", "")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("Git"), "stderr: {stderr}");
        assert!(stderr.contains("--no-git"), "stderr: {stderr}");
    }
}

#[test]
fn startup_rejects_git_pointer_file() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    fs::create_dir_all(store.join("kb")).unwrap();
    fs::write(store.join("kb").join(".git"), "gitdir: elsewhere").unwrap();
    let output = run_server_once(&store);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("must be a real directory"),
        "stderr: {stderr}"
    );
}

#[test]
fn startup_rejects_fatal_git_state() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    {
        let mut server = Server::start_git(&store);
        server.call("put", put_args("seed", "Seed"));
    }
    fs::write(store.join("kb").join(".git").join("MERGE_HEAD"), "0").unwrap();
    let output = run_server_once(&store);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("interrupted Git state"), "stderr: {stderr}");
}

#[test]
fn multiline_subject_is_collapsed_in_commit_message() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "multiline",
            "sent_by": "claude-code",
            "subject": "# Heading\nsecond line",
            "body": "Body"
        }),
    );
    let subject = git(&store.join("kb"), &["log", "-1", "--format=%s"]);
    assert_eq!(
        subject.trim(),
        "pidges: put kb/java/multiline by claude-code: # Heading second line"
    );
}

#[test]
fn ignores_inherited_git_config_and_identity() {
    if skip_if_no_git() {
        return;
    }
    let (dir, store) = temp_store();
    let config = dir.path().join("gitconfig");
    fs::write(
        &config,
        "[user]\n\tname = wrong-name\n[commit]\n\tgpgSign = true\n[gpg]\n\tprogram = no-such-gpg-program\n",
    )
    .unwrap();
    let mut server = Server::spawn_git_with_env(
        &store,
        &[
            ("GIT_CONFIG_GLOBAL", config.to_str().unwrap()),
            ("GIT_AUTHOR_NAME", "wrong-name"),
        ],
    );
    server.initialize("2025-06-18");
    server.notify("notifications/initialized", json!({}));
    server.call("put", put_args("isolated-config", "Isolated config"));
    let kb = store.join("kb");
    assert_eq!(
        git(&kb, &["log", "-1", "--format=%an"]).trim(),
        "claude-code"
    );
    assert!(git(&kb, &["log", "-1", "--format=%s"]).contains("Isolated config"));
}

#[test]
fn stale_revision_does_not_run_git_recovery() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    server.call("put", put_args("first", "First"));
    let path = kb.join("java").join("first.md");
    let mut content = fs::read_to_string(&path).unwrap();
    content = content.replace("Body for the entry.", "Edited outside pidges.");
    fs::write(&path, content).unwrap();
    let count_before: usize = git(&kb, &["rev-list", "--all", "--count"])
        .trim()
        .parse()
        .unwrap();

    let stale = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "second",
            "sent_by": "claude-code",
            "subject": "Second",
            "expected_revision": "0".repeat(64)
        }),
    );
    assert_eq!(error_code(&stale), "stale_revision");
    let count_after: usize = git(&kb, &["rev-list", "--all", "--count"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(count_after, count_before, "stale put created a Git commit");

    server.call("put", put_args("second", "Second"));
    assert!(
        git(&kb, &["log", "--format=%s"]).contains("pidges: recover uncommitted knowledge changes")
    );
}

#[test]
fn concurrent_git_replace_get_delete_races() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    {
        let mut setup = Server::start_git(&store);
        setup.call("put", put_args("state", "State"));
    }
    let reference = "kb/java/state";
    let mut handles = Vec::new();
    for worker in 0..3 {
        let store = store.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start_git(&store);
            for round in 0..2 {
                match worker {
                    0 => {
                        let current = payload(&server.call_raw("get", json!({ "ref": reference })));
                        let mut arguments = json!({
                            "path": "kb/java",
                            "key": "state",
                            "sent_by": "writer",
                            "subject": format!("Round {round}"),
                            "body": format!("Body {round}")
                        });
                        if let Some(revision) = current
                            .get("revision")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                        {
                            arguments["expected_revision"] = json!(revision);
                        }
                        let result = server.call_raw("put", arguments);
                        if result["isError"] == true {
                            assert_eq!(error_code(&payload(&result)), "stale_revision");
                        }
                    }
                    1 => {
                        let result = server.call_raw("get", json!({ "ref": reference }));
                        assert_eq!(result["isError"], false);
                    }
                    2 => {
                        let result = server.call_raw("delete", json!({ "ref": reference }));
                        assert_eq!(result["isError"], false);
                    }
                    _ => unreachable!(),
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("Git race worker panicked");
    }
    let mut server = Server::start_git(&store);
    let result = server.call_raw("get", json!({ "ref": reference }));
    assert_eq!(result["isError"], false);
    assert!(
        git(&store.join("kb"), &["status", "--porcelain"])
            .trim()
            .is_empty(),
        "worktree should be clean after Git race"
    );
}

#[test]
fn recovery_skips_symlinks_and_unrelated_staged_files() {
    if skip_if_no_git() {
        return;
    }
    let (dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    server.call("put", put_args("first", "First"));

    fs::write(kb.join("unrelated.txt"), "unrelated").unwrap();
    assert!(Command::new("git")
        .arg("-C")
        .arg(&kb)
        .args(["add", "--", "unrelated.txt"])
        .status()
        .unwrap()
        .success());

    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let link = kb.join("java").join("symlink.md");
    if make_dir_symlink(&outside, &link).is_err() {
        return;
    }

    server.call("put", put_args("second", "Second"));
    let log = git(&kb, &["log", "--format=%s"]);
    assert!(!log.contains("recover uncommitted"));
    let committed_paths = git(&kb, &["log", "--all", "--name-only", "--format="]);
    assert!(!committed_paths.contains("unrelated.txt"));
    assert!(!committed_paths.contains("symlink.md"));
    assert!(committed_paths.contains("java/second.md"));
    let status = git(&kb, &["status", "--porcelain"]);
    assert!(
        status.contains("unrelated.txt"),
        "unrelated staged file should remain staged: {status}"
    );
}

#[test]
fn git_commands_work_from_a_worktree_subdirectory() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    {
        let mut server = Server::start_git(&store);
        server.call("put", put_args("seed", "Seed"));
    }
    let subdirectory = store.join("kb").join("java");
    assert!(subdirectory.is_dir());
    let mut server = Server::start_git_in(&store, &subdirectory);
    server.call("put", put_args("nested", "Nested working directory"));
    assert!(git(&store.join("kb"), &["log", "--format=%s"]).contains("pidges: put kb/java/nested"));
}

#[test]
fn failed_commit_is_reported_and_recovered() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let kb = store.join("kb");
    {
        let mut server = Server::start_git(&store);
        server.call("put", put_args("seed", "Seed"));
    }
    let edit_message = kb.join(".git").join("COMMIT_EDITMSG");
    fs::remove_file(&edit_message).unwrap();
    fs::create_dir(&edit_message).unwrap();
    {
        let mut server = Server::start_git(&store);
        let error = server.call_error(
            "put",
            json!({
                "path": "kb/java",
                "key": "failed",
                "sent_by": "claude-code",
                "subject": "Failed commit",
                "body": "Written before the commit failed."
            }),
        );
        assert_eq!(error_code(&error), "git_error");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("revision"),
            "error should include the new revision: {error}"
        );
        assert!(kb.join("java").join("failed.md").exists());
    }
    fs::remove_dir(&edit_message).unwrap();

    let mut server = Server::start_git(&store);
    server.call("put", put_args("after-failure", "After failure"));
    let log = git(&kb, &["log", "--format=%s"]);
    assert!(log.contains("pidges: recover uncommitted knowledge changes"));
    assert!(log.contains("pidges: put kb/java/after-failure"));
    let history = git(&kb, &["log", "--all", "--name-only", "--format="]);
    assert!(history.contains("java/failed.md"));
    assert!(history.contains("java/after-failure.md"));
}

#[test]
fn recovery_skips_collection_junctions() {
    if skip_if_no_git() {
        return;
    }
    let (dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "top-secret").unwrap();
    let link = kb.join("evil");
    if make_dir_symlink(&outside, &link).is_err() {
        return;
    }
    server.call(
        "put",
        json!({
            "path": "kb/safe",
            "key": "entry",
            "sent_by": "agent",
            "subject": "Safe"
        }),
    );
    let committed = git(&kb, &["log", "--all", "--name-only", "--format="]);
    assert!(!committed.contains("secret.md"));
    assert!(!committed.contains("evil/"));
    assert!(committed.contains("safe/entry.md"));
    assert!(!git(&kb, &["ls-files"]).contains("evil/"));
}

#[test]
fn deleting_tracked_dirty_entry_recovers_edits() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut server = Server::start_git(&store);
    let kb = store.join("kb");
    let created = server.call("put", put_args("dirty", "Dirty"));
    let path = kb.join("java").join("dirty.md");
    let mut content = fs::read_to_string(&path).unwrap();
    content = content.replace("Body for the entry.", "Edited outside pidges.");
    fs::write(&path, content).unwrap();

    let deleted = server.call("delete", json!({ "ref": created["ref"] }));
    assert_eq!(deleted["deleted"], true);
    let log = git(&kb, &["log", "--format=%s", "-2"]);
    assert!(log.contains("pidges: recover uncommitted knowledge changes"));
    assert!(log.contains("pidges: delete kb/java/dirty"));
    let history = git(&kb, &["log", "--all", "-p", "--format="]);
    assert!(history.contains("Edited outside pidges."));
}

#[test]
fn concurrent_git_puts_commit_and_preserve_all_entries() {
    if skip_if_no_git() {
        return;
    }
    let (_dir, store) = temp_store();
    let mut handles = Vec::new();
    for index in 0..5 {
        let store = store.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start_git(&store);
            server.call(
                "put",
                json!({
                    "path": "kb/concurrent",
                    "key": format!("entry-{index}"),
                    "sent_by": format!("agent-{index}"),
                    "subject": format!("Entry {index}")
                }),
            );
        }));
    }
    for handle in handles {
        handle.join().expect("git put worker panicked");
    }
    let kb = store.join("kb");
    let files = git(&kb, &["ls-files"]);
    for index in 0..5 {
        assert!(files.contains(&format!("concurrent/entry-{index}.md")));
    }
    let count: usize = git(&kb, &["rev-list", "--all", "--count"])
        .trim()
        .parse()
        .unwrap();
    assert!(count >= 5, "expected at least 5 commits, got {count}");
    assert!(
        git(&kb, &["status", "--porcelain"]).trim().is_empty(),
        "worktree should be clean after all commits"
    );
}
