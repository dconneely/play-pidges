mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::Server;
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
        .map(|output| output.status.success())
        .unwrap_or(false);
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

fn git_status(kb: &Path, args: &[&str]) -> std::process::ExitStatus {
    Command::new("git")
        .arg("-C")
        .arg(kb)
        .args(args)
        .status()
        .expect("failed to run git in test")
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
    assert!(log.contains("pidges: put kb/java/rules.md by claude-code: Rules"));
    assert_eq!(
        git(&kb, &["log", "-1", "--format=%an"]).trim(),
        "claude-code"
    );
    assert_eq!(git(&kb, &["remote"]).trim(), "");
    assert!(git(&kb, &["show", "HEAD:java/rules.md"]).contains("Body for the entry."));

    let deleted = server.call("delete", json!({ "ref": created["ref"] }));
    assert_eq!(deleted["deleted"], true);
    let log = git(&kb, &["log", "--format=%s", "-2"]);
    assert!(log.contains("pidges: delete kb/java/rules.md"));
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
    assert_eq!(common::error_code(&error), "git_error");
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    fs::remove_file(kb.join(".git").join("index.lock")).unwrap();
    server.call("put", put_args("protected", "Recovered"));
    assert!(git(&kb, &["log", "--format=%s"]).contains("pidges: put kb/java/protected.md"));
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
    assert!(!git(&store.join("kb"), &["ls-files"]).contains("untracked.md"));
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
    assert_eq!(
        git_status(&kb, &["status", "--porcelain"]).code(),
        Some(0),
        "worktree should be clean after all commits"
    );
}
