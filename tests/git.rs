mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;

use common::{git_commit_count, git_output, git_status, remember_args, Server};

const COLLECTION: &str = "repo-play-pidges";

fn temp_store() -> tempfile::TempDir {
    tempfile::tempdir().expect("cannot create a temporary directory")
}

fn memory_path(store: &Path, collection: &str, key: &str) -> std::path::PathBuf {
    store
        .join("vault")
        .join(collection)
        .join(format!("{key}.md"))
}

fn memory_document(key: &str, subject: &str, body: &str) -> String {
    format!(
        "---\n\
         key: \"{key}\"\n\
         subject: \"{subject}\"\n\
         kind: \"fact\"\n\
         status: \"active\"\n\
         tags: [\"imported\"]\n\
         sources:\n  - \"path:manual\"\n\
         updated_by: \"manual\"\n\
         updated_at: \"2026-11-29T09:00:00.000Z\"\n\
         ---\n\n\
         {body}\n"
    )
}

#[test]
fn every_mutation_leaves_a_clean_committed_tree() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());

    server.call("remember", remember_args(COLLECTION, "old", "Old", "fact"));
    let mut replacement = remember_args(COLLECTION, "new", "New", "fact");
    replacement["body"] = json!("New body");
    replacement["supersedes"] = json!("repo-play-pidges/old");
    server.call("remember", replacement);
    server.call(
        "forget",
        json!({ "collection": COLLECTION, "key": "new", "updated_by": "test-agent" }),
    );
    server.call(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "new",
            "mode": "delete",
            "updated_by": "test-agent"
        }),
    );

    assert_eq!(git_status(directory.path()), "");
    assert_eq!(git_commit_count(directory.path()), 4);
    let log = git_output(directory.path(), &["log", "--format=%s"]);
    assert!(log.contains("pidges: remember repo-play-pidges/old by test-agent: Old"));
    assert!(log.contains("pidges: supersede repo-play-pidges/new by test-agent: New"));
    assert!(log.contains("pidges: deprecate repo-play-pidges/new by test-agent"));
    assert!(log.contains("pidges: delete repo-play-pidges/new by test-agent"));
}

#[test]
fn supersede_commits_both_files_in_one_commit() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    server.call("remember", remember_args(COLLECTION, "old", "Old", "fact"));
    let before = git_commit_count(directory.path());
    let mut replacement = remember_args(COLLECTION, "new", "New", "fact");
    replacement["supersedes"] = json!("repo-play-pidges/old");
    server.call("remember", replacement);

    assert_eq!(git_commit_count(directory.path()), before + 1);
    let changed = git_output(
        directory.path(),
        &["show", "--pretty=format:", "--name-only", "HEAD"],
    );
    let files = changed.lines().collect::<Vec<_>>();
    assert!(files.contains(&"repo-play-pidges/new.md"));
    assert!(files.contains(&"repo-play-pidges/old.md"));
    let committed = git_output(directory.path(), &["show", "HEAD:repo-play-pidges/old.md"]);
    assert!(committed.contains("superseded_by: \"repo-play-pidges/new\""));
}

#[test]
fn startup_imports_existing_markdown() {
    let directory = temp_store();
    let collection = directory.path().join("vault").join("repo-imported");
    fs::create_dir_all(&collection).unwrap();
    fs::write(
        collection.join("existing.md"),
        memory_document(
            "existing",
            "Existing memory",
            "Imported before first start.",
        ),
    )
    .unwrap();

    let mut server = Server::start(directory.path());
    let result = server.call(
        "recall",
        json!({ "collection": "repo-imported", "query": "imported" }),
    );
    assert_eq!(result["memories"][0]["ref"], "repo-imported/existing");
    assert_eq!(git_commit_count(directory.path()), 1);
    let log = git_output(directory.path(), &["log", "--format=%s", "-1"]);
    assert!(log.contains("pidges: import existing memory vault"));
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn a_later_mutation_recovers_uncommitted_vault_files() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    server.call(
        "remember",
        remember_args(COLLECTION, "first", "First", "fact"),
    );
    fs::write(
        memory_path(directory.path(), COLLECTION, "manual"),
        memory_document("manual", "Manual edit", "Written outside pidges."),
    )
    .unwrap();

    server.call(
        "remember",
        remember_args(COLLECTION, "third", "Third", "fact"),
    );
    assert_eq!(git_status(directory.path()), "");
    let log = git_output(directory.path(), &["log", "--format=%s", "--max-count=3"]);
    assert!(
        log.contains("pidges: recover uncommitted memory changes"),
        "log was: {log}"
    );
    let tracked = git_output(directory.path(), &["ls-files"]);
    assert!(tracked.contains("repo-play-pidges/manual.md"));
    assert!(tracked.contains("repo-play-pidges/third.md"));
    assert_eq!(git_commit_count(directory.path()), 3);
}

#[test]
fn interrupted_git_state_is_rejected() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    server.call("remember", remember_args(COLLECTION, "one", "One", "fact"));
    drop(server);
    fs::write(
        directory
            .path()
            .join("vault")
            .join(".git")
            .join("MERGE_HEAD"),
        "0",
    )
    .unwrap();

    let error = match pidges::store::Store::open(directory.path()) {
        Ok(_) => panic!("store opened with an interrupted Git state"),
        Err(error) => error,
    };
    assert_eq!(error.code, pidges::error::ErrorCode::GitError);
    assert!(error.message.contains("interrupted Git state"));
}

#[test]
fn a_foreign_git_path_is_rejected() {
    let directory = temp_store();
    let vault = directory.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join(".git"), "gitdir: elsewhere").unwrap();

    let error = match pidges::store::Store::open(directory.path()) {
        Ok(_) => panic!("store opened with a .git file"),
        Err(error) => error,
    };
    assert_eq!(error.code, pidges::error::ErrorCode::GitError);
    assert!(error.message.contains(".git"));
}

#[test]
fn the_index_is_disposable_and_outside_git() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    server.call("remember", remember_args(COLLECTION, "one", "One", "fact"));
    assert!(directory.path().join(".index.sqlite").is_file());
    let tracked = git_output(directory.path(), &["ls-files"]);
    assert!(!tracked.contains(".index.sqlite"));
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn git_is_required_and_no_no_git_flag_exists() {
    let directory = temp_store();
    let output = Command::new(env!("CARGO_BIN_EXE_pidges"))
        .arg("--store")
        .arg(directory.path())
        .arg("--no-git")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--no-git"), "unexpected stderr: {stderr}");
}
