mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};

use common::{error_code, git_commit_count, git_output, git_status, remember_args, Server};

const COLLECTION: &str = "repo-play-pidges";

fn temp_store() -> tempfile::TempDir {
    tempfile::tempdir().expect("cannot create a temporary directory")
}

fn remember(
    server: &mut Server,
    collection: &str,
    key: &str,
    subject: &str,
    kind: &str,
    body: &str,
) -> Value {
    let mut arguments = remember_args(collection, key, subject, kind);
    arguments["body"] = json!(body);
    server.call("remember", arguments)
}

fn memory_path(store: &Path, collection: &str, key: &str) -> std::path::PathBuf {
    store
        .join("vault")
        .join(collection)
        .join(format!("{key}.md"))
}

fn age_memory(store: &Path, collection: &str, key: &str, updated_at: &str, days: i64) {
    let path = memory_path(store, collection, key);
    let text = fs::read_to_string(&path).unwrap();
    let aged =
        (Utc::now() - chrono::Duration::days(days)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let needle = format!("updated_at: \"{updated_at}\"");
    assert!(
        text.contains(&needle),
        "timestamp missing from {}",
        path.display()
    );
    fs::write(
        &path,
        text.replace(&needle, &format!("updated_at: \"{aged}\"")),
    )
    .unwrap();
}

#[test]
fn publishes_exactly_the_five_tool_memory_surface() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let tools = server.tools();
    let names = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["remember", "recall", "get", "forget", "list"]);
    for tool in tools.as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(tool["description"].as_str().unwrap().len() > 20);
    }
    let instructions = server.request("initialize", json!({ "protocolVersion": "2025-06-18" }))
        ["result"]["instructions"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(instructions.contains("remember"));
    assert!(!instructions.contains("dm/"));
}

#[test]
fn rejects_tool_calls_before_initialization() {
    let directory = temp_store();
    let mut server = Server::spawn(directory.path());
    let response = server.request("tools/call", json!({ "name": "recall", "arguments": {} }));
    assert_eq!(response["error"]["code"], -32002);
}

#[test]
fn rejects_unknown_tools_as_protocol_errors() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let response = server.request("tools/call", json!({ "name": "post", "arguments": {} }));
    assert_eq!(response["error"]["code"], -32602);
    assert!(response["error"]["message"]
        .as_str()
        .unwrap()
        .contains("unknown tool"));
}

#[test]
fn remember_creates_and_get_returns_the_full_record() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let result = server.call(
        "remember",
        json!({
            "collection": COLLECTION,
            "key": "git-pathspec-windows",
            "subject": "Git pathspecs break from worktree subdirectories",
            "kind": "gotcha",
            "body": "Run Git with current_dir set to the worktree root.",
            "tags": ["git", "windows"],
            "sources": ["path:src/git.rs", "commit:3f2a1b0"],
            "data": { "os": "windows", "versions": [2, 3] },
            "updated_by": "test-agent"
        }),
    );
    assert_eq!(result["ref"], "repo-play-pidges/git-pathspec-windows");
    assert_eq!(result["revision"].as_str().unwrap().len(), 64);
    assert!(result["updated_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(result["index_stale"], false);

    let record = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "git-pathspec-windows" }),
    );
    assert_eq!(
        record["subject"],
        "Git pathspecs break from worktree subdirectories"
    );
    assert_eq!(record["kind"], "gotcha");
    assert_eq!(record["status"], "active");
    assert_eq!(record["tags"], json!(["git", "windows"]));
    assert_eq!(
        record["sources"],
        json!(["path:src/git.rs", "commit:3f2a1b0"])
    );
    assert_eq!(record["data"]["os"], "windows");
    assert_eq!(record["data"]["versions"], json!([2, 3]));
    assert_eq!(record["updated_by"], "test-agent");
    assert!(record["body"].as_str().unwrap().contains("current_dir"));
    assert_eq!(record["revision"], result["revision"]);

    let text = fs::read_to_string(memory_path(
        directory.path(),
        COLLECTION,
        "git-pathspec-windows",
    ))
    .unwrap();
    assert!(text.starts_with("---\n"));
    assert!(text.contains("key: \"git-pathspec-windows\""));
    assert!(text.contains("status: \"active\""));
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn remember_is_a_full_document_replace() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    server.call(
        "remember",
        json!({
            "collection": COLLECTION,
            "key": "one",
            "subject": "First",
            "kind": "fact",
            "body": "First body",
            "tags": ["alpha"],
            "sources": ["path:a"],
            "data": { "keep": true },
            "updated_by": "test-agent"
        }),
    );
    let result = server.call(
        "remember",
        json!({
            "collection": COLLECTION,
            "key": "one",
            "subject": "Second",
            "kind": "decision",
            "body": "Second body",
            "updated_by": "test-agent"
        }),
    );
    let record = server.call("get", json!({ "collection": COLLECTION, "key": "one" }));
    assert_eq!(record["subject"], "Second");
    assert_eq!(record["kind"], "decision");
    assert_eq!(record["body"], "Second body");
    assert_eq!(record["tags"], json!([]));
    assert_eq!(record["sources"], json!([]));
    assert!(record.get("data").is_none());
    assert_eq!(record["revision"], result["revision"]);
    assert_eq!(git_commit_count(directory.path()), 2);
}

#[test]
fn remember_supports_create_only_and_compare_and_swap() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let mut create = remember_args(COLLECTION, "guarded", "Guarded", "fact");
    create["expected_revision"] = Value::Null;
    let created = server.call("remember", create);
    let revision = created["revision"].as_str().unwrap().to_string();

    let mut create_again = remember_args(COLLECTION, "guarded", "Guarded again", "fact");
    create_again["expected_revision"] = Value::Null;
    let error = server.call_error("remember", create_again);
    assert_eq!(error_code(&error), "stale_revision");

    let mut update = remember_args(COLLECTION, "guarded", "Updated", "fact");
    update["expected_revision"] = json!("0".repeat(64));
    let error = server.call_error("remember", update);
    assert_eq!(error_code(&error), "stale_revision");

    let mut update = remember_args(COLLECTION, "guarded", "Updated", "fact");
    update["expected_revision"] = json!(revision);
    let updated = server.call("remember", update);
    assert_ne!(updated["revision"], revision);
}

#[test]
fn remember_rejects_invalid_names_tags_and_arguments() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());

    let mut invalid_key = remember_args(COLLECTION, "Bad Key", "Subject", "fact");
    invalid_key["body"] = json!("body");
    let error = server.call_error("remember", invalid_key);
    assert_eq!(error_code(&error), "invalid_name");

    let mut too_many_tags = remember_args(COLLECTION, "tags", "Subject", "fact");
    too_many_tags["tags"] = json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    let error = server.call_error("remember", too_many_tags);
    assert_eq!(error_code(&error), "too_large");

    let mut invalid_tag = remember_args(COLLECTION, "tags", "Subject", "fact");
    invalid_tag["tags"] = json!(["Not-Lowercase"]);
    let error = server.call_error("remember", invalid_tag);
    assert_eq!(error_code(&error), "invalid_name");

    let mut invalid_kind = remember_args(COLLECTION, "kind", "Subject", "opinion");
    invalid_kind["body"] = json!("body");
    let error = server.call_error("remember", invalid_kind);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut unknown = remember_args(COLLECTION, "unknown", "Subject", "fact");
    unknown["colour"] = json!("blue");
    let error = server.call_error("remember", unknown);
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn supersedes_atomically_replaces_a_memory() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "git-pathspec-windows",
        "Use --git-dir for Git",
        "gotcha",
        "Old advice",
    );
    let old = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "git-pathspec-windows" }),
    );
    let old_revision = old["revision"].as_str().unwrap().to_string();

    let mut replacement = remember_args(
        COLLECTION,
        "git-pathspec-windows-current",
        "Set current_dir for Git commands",
        "gotcha",
    );
    replacement["body"] = json!("New advice");
    replacement["supersedes"] = json!("repo-play-pidges/git-pathspec-windows");
    replacement["supersedes_expected_revision"] = json!(old_revision);
    let result = server.call("remember", replacement);
    assert_eq!(
        result["ref"],
        "repo-play-pidges/git-pathspec-windows-current"
    );

    let old = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "git-pathspec-windows" }),
    );
    assert_eq!(old["status"], "superseded");
    assert_eq!(
        old["superseded_by"],
        "repo-play-pidges/git-pathspec-windows-current"
    );

    let replacement = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "git-pathspec-windows-current" }),
    );
    assert_eq!(replacement["status"], "active");
    assert_eq!(
        replacement["supersedes"],
        "repo-play-pidges/git-pathspec-windows"
    );

    let recent = server.call("recall", json!({ "collection": COLLECTION, "limit": 10 }));
    let refs = recent["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["ref"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(refs, ["repo-play-pidges/git-pathspec-windows-current"]);

    let superseded = server.call(
        "recall",
        json!({ "collection": COLLECTION, "status": "superseded" }),
    );
    assert_eq!(
        superseded["memories"][0]["ref"],
        "repo-play-pidges/git-pathspec-windows"
    );

    assert_eq!(git_commit_count(directory.path()), 2);
    let log = git_output(directory.path(), &["log", "--format=%s", "-1"]);
    assert!(log.contains("pidges: supersede repo-play-pidges/git-pathspec-windows-current"));
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn updating_a_replacement_preserves_its_supersedes_link() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, COLLECTION, "old", "Old", "fact", "Old body");
    let mut replacement = remember_args(COLLECTION, "new", "New", "fact");
    replacement["supersedes"] = json!("repo-play-pidges/old");
    server.call("remember", replacement);

    let mut update = remember_args(COLLECTION, "new", "New subject", "fact");
    update["body"] = json!("Updated body");
    server.call("remember", update);
    let record = server.call("get", json!({ "collection": COLLECTION, "key": "new" }));
    assert_eq!(record["supersedes"], "repo-play-pidges/old");
    assert_eq!(record["body"], "Updated body");
}

#[test]
fn supersedes_validates_targets_guards_and_lifecycle() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, COLLECTION, "old", "Old", "fact", "Old body");

    let mut missing = remember_args(COLLECTION, "new", "New", "fact");
    missing["body"] = json!("body");
    missing["supersedes"] = json!("repo-play-pidges/missing");
    let error = server.call_error("remember", missing);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut self_target = remember_args(COLLECTION, "old", "Self", "fact");
    self_target["body"] = json!("body");
    self_target["supersedes"] = json!("repo-play-pidges/old");
    let error = server.call_error("remember", self_target);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut wrong_guard = remember_args(COLLECTION, "new", "New", "fact");
    wrong_guard["body"] = json!("body");
    wrong_guard["supersedes"] = json!("repo-play-pidges/old");
    wrong_guard["supersedes_expected_revision"] = json!("0".repeat(64));
    let error = server.call_error("remember", wrong_guard);
    assert_eq!(error_code(&error), "stale_revision");

    let mut null_guard = remember_args(COLLECTION, "new", "New", "fact");
    null_guard["body"] = json!("body");
    null_guard["supersedes"] = json!("repo-play-pidges/old");
    null_guard["supersedes_expected_revision"] = Value::Null;
    let error = server.call_error("remember", null_guard);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut orphan_guard = remember_args(COLLECTION, "new", "New", "fact");
    orphan_guard["body"] = json!("body");
    orphan_guard["supersedes_expected_revision"] = json!("0".repeat(64));
    let error = server.call_error("remember", orphan_guard);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut replacement = remember_args(COLLECTION, "new", "New", "fact");
    replacement["body"] = json!("New body");
    replacement["supersedes"] = json!("repo-play-pidges/old");
    server.call("remember", replacement);

    let mut update_old = remember_args(COLLECTION, "old", "Edit old", "fact");
    update_old["body"] = json!("body");
    let error = server.call_error("remember", update_old);
    assert_eq!(error_code(&error), "invalid_argument");

    let mut supersede_old = remember_args(COLLECTION, "third", "Third", "fact");
    supersede_old["body"] = json!("body");
    supersede_old["supersedes"] = json!("repo-play-pidges/old");
    let error = server.call_error("remember", supersede_old);
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn similar_entries_are_advisory_and_never_merge() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "git-pathspec",
        "Git pathspec resolves from the wrong directory",
        "gotcha",
        "Set current_dir.",
    );
    remember(
        &mut server,
        COLLECTION,
        "git-worktree",
        "Git pathspec in a worktree needs the worktree root",
        "gotcha",
        "Run from the root.",
    );
    let mut third = remember_args(
        COLLECTION,
        "git-pathspec-windows",
        "Git pathspec on Windows worktrees",
        "gotcha",
    );
    third["body"] = json!("Another note.");
    let result = server.call("remember", third);
    let similar = result["similar_entries"].as_array().unwrap();
    assert!(!similar.is_empty());
    assert!(similar.len() <= 3);
    assert!(similar
        .iter()
        .all(|entry| entry["ref"] != "repo-play-pidges/git-pathspec-windows"));
    assert!(similar.iter().all(|entry| entry["score"].is_number()));
    assert!(similar[0]["score"].as_f64().unwrap() > 0.0);

    let listed = server.call("list", json!({ "collection": COLLECTION, "limit": 10 }));
    assert_eq!(listed["entries"].as_array().unwrap().len(), 3);
}

#[test]
fn recall_ranks_the_relevant_memory_first() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "git-pathspec",
        "Git pathspecs break in worktree subdirectories on Windows",
        "gotcha",
        "Setting git dir and work tree without current_dir makes pathspecs resolve from the caller directory.",
    );
    remember(
        &mut server,
        COLLECTION,
        "windows-path-limit",
        "Windows long path limit",
        "fact",
        "Enable long paths before cloning deep repositories.",
    );
    remember(
        &mut server,
        COLLECTION,
        "cargo-colour",
        "Cargo colour output",
        "fact",
        "Set CARGO_TERM_COLOR for readable logs.",
    );

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "git pathspec windows" }),
    );
    assert_eq!(
        result["memories"][0]["ref"],
        "repo-play-pidges/git-pathspec"
    );
    assert!(result["memories"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("pathspec"));
    assert_eq!(result["corrupt_count"], 0);
    assert_eq!(result["index_stale"], false);
}

#[test]
fn recall_matches_porter_stems_and_escapes_operators() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "deploy",
        "Container deployment steps",
        "fact",
        "Deploying containers requires a rebuilt image.",
    );
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "deploy" }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/deploy");

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "\" OR * NEAR(" }),
    );
    assert_eq!(result["memories"], json!([]));
}

#[test]
fn recall_snippets_are_utf8_safe() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let body = format!("{} needle {}", "é".repeat(200), "é".repeat(200));
    remember(
        &mut server,
        COLLECTION,
        "unicode",
        "Unicode body",
        "fact",
        &body,
    );
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "needle" }),
    );
    let snippet = result["memories"][0]["snippet"].as_str().unwrap();
    assert!(snippet.contains("needle"));
    assert!(snippet.starts_with('…'));
}

#[test]
fn rejected_remember_does_not_create_a_collection() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let mut arguments = remember_args("repo-new", "key", "Subject", "fact");
    arguments["expected_revision"] = json!("0".repeat(64));
    let error = server.call_error("remember", arguments);
    assert_eq!(error_code(&error), "stale_revision");
    assert!(!directory.path().join("vault").join("repo-new").exists());
}

#[test]
fn tag_only_overlap_does_not_warn() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());

    let mut first = remember_args(COLLECTION, "kafka", "Kafka rebalance strategy", "decision");
    first["tags"] = json!(["topic/shared"]);
    server.call("remember", first);

    let mut second = remember_args(
        COLLECTION,
        "graphql",
        "GraphQL schema federation",
        "decision",
    );
    second["tags"] = json!(["topic/shared"]);
    server.call("remember", second);

    let mut probe = remember_args(COLLECTION, "wireguard", "WireGuard key rotation", "gotcha");
    probe["tags"] = json!(["topic/shared"]);
    let result = server.call("remember", probe);
    assert_eq!(result["similar_entries"], Value::Null);
}

#[test]
fn corrupt_index_is_rebuilt_on_open() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "survivor",
        "Survivor",
        "fact",
        "Durable body",
    );
    drop(server);

    let index = directory.path().join(".index.sqlite");
    let _ = fs::remove_file(directory.path().join(".index.sqlite-wal"));
    let _ = fs::remove_file(directory.path().join(".index.sqlite-shm"));
    let file = fs::OpenOptions::new().write(true).open(&index).unwrap();
    file.set_len(128).unwrap();
    drop(file);

    let mut server = Server::start(directory.path());
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "durable" }),
    );
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/survivor");
}

#[test]
fn recall_prefers_all_terms_and_reports_the_total() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "both",
        "Alpha beta",
        "fact",
        "Both terms.",
    );
    remember(
        &mut server,
        COLLECTION,
        "alpha",
        "Alpha gamma",
        "fact",
        "Only alpha.",
    );
    remember(
        &mut server,
        COLLECTION,
        "delta",
        "Delta only",
        "fact",
        "Only delta.",
    );

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "alpha beta", "limit": 1 }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/both");
    assert_eq!(result["total_matches"], 1);

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "alpha", "limit": 1 }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["total_matches"], 2);

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "alpha delta", "limit": 10 }),
    );
    let refs = result["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["ref"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(refs.contains(&"repo-play-pidges/alpha"));
    assert!(refs.contains(&"repo-play-pidges/delta"));
}

#[test]
fn recall_applies_kind_tag_collection_and_status_filters() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let mut fact = remember_args("global", "style", "Error message style", "fact");
    fact["body"] = json!("Use lower-case error messages.");
    fact["tags"] = json!(["style", "errors"]);
    server.call("remember", fact);

    let mut decision = remember_args(COLLECTION, "git-dir", "Avoid --git-dir", "decision");
    decision["body"] = json!("Set the current directory instead.");
    decision["tags"] = json!(["style", "git"]);
    server.call("remember", decision);

    let mut gotcha = remember_args(COLLECTION, "git-lock", "Git index lock", "gotcha");
    gotcha["body"] = json!("Remove a stale index.lock after a crash.");
    gotcha["tags"] = json!(["topic/git/lock"]);
    server.call("remember", gotcha);

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "kinds": ["decision"] }),
    );
    let refs = result["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["ref"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(refs, ["repo-play-pidges/git-dir"]);

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["style", "git"] }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/git-dir");

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["style"] }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 2);

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["topic/git"] }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/git-lock");

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["topic"] }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/git-lock");

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["git"] }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/git-dir");
}

#[test]
fn tag_filters_track_updates_and_index_rebuilds() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let mut memory = remember_args(COLLECTION, "taxonomy", "Taxonomy", "fact");
    memory["tags"] = json!(["topic/old", "misc"]);
    server.call("remember", memory);

    let mut update = remember_args(COLLECTION, "taxonomy", "Taxonomy", "fact");
    update["body"] = json!("No tags now.");
    server.call("remember", update);
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["topic"] }),
    );
    assert_eq!(result["memories"], json!([]));

    let mut update = remember_args(COLLECTION, "taxonomy", "Taxonomy", "fact");
    update["tags"] = json!(["topic/new/deep"]);
    server.call("remember", update);
    drop(server);
    fs::remove_file(directory.path().join(".index.sqlite")).unwrap();
    let _ = fs::remove_file(directory.path().join(".index.sqlite-wal"));
    let _ = fs::remove_file(directory.path().join(".index.sqlite-shm"));

    let mut server = Server::start(directory.path());
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "tags": ["topic/new"] }),
    );
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/taxonomy");
}

#[test]
fn recall_includes_global_by_default_and_can_exclude_it() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let mut global = remember_args("global", "preference", "Prefer Rust", "fact");
    global["body"] = json!("Use Rust for new local tools.");
    server.call("remember", global);
    remember(
        &mut server,
        COLLECTION,
        "local",
        "This repository uses Rust",
        "fact",
        "Cargo workspace.",
    );

    let included = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "rust" }),
    );
    assert_eq!(included["memories"].as_array().unwrap().len(), 2);

    let excluded = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "rust", "include_global": false }),
    );
    assert_eq!(excluded["memories"].as_array().unwrap().len(), 1);
    assert_eq!(excluded["memories"][0]["ref"], "repo-play-pidges/local");
}

#[test]
fn recall_without_a_query_browses_newest_first() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, COLLECTION, "older", "Older", "fact", "First");
    sleep(Duration::from_millis(5));
    remember(&mut server, COLLECTION, "newer", "Newer", "fact", "Second");
    let result = server.call("recall", json!({ "collection": COLLECTION }));
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/newer");
    assert_eq!(result["memories"][1]["ref"], "repo-play-pidges/older");
}

#[test]
fn recall_respects_the_character_budget() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let body = "word ".repeat(200);
    for index in 0..10 {
        remember(
            &mut server,
            COLLECTION,
            &format!("budget-{index}"),
            &format!("Budget {index}"),
            "fact",
            &body,
        );
    }
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "max_chars": 600, "limit": 10 }),
    );
    let used: usize = result["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["snippet"].as_str().unwrap().len())
        .sum();
    assert!(used <= 600, "used {used} characters");
    assert!(result["memories"].as_array().unwrap().len() < 10);
}

#[test]
fn recall_flags_stale_facts_and_gotchas_but_not_decisions() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let fact = remember(&mut server, COLLECTION, "fact", "Fact", "fact", "Fact body");
    let gotcha = remember(
        &mut server,
        COLLECTION,
        "gotcha",
        "Gotcha",
        "gotcha",
        "Gotcha body",
    );
    let decision = remember(
        &mut server,
        COLLECTION,
        "decision",
        "Decision",
        "decision",
        "Decision body",
    );
    for (key, created) in [
        ("fact", &fact),
        ("gotcha", &gotcha),
        ("decision", &decision),
    ] {
        age_memory(
            directory.path(),
            COLLECTION,
            key,
            created["updated_at"].as_str().unwrap(),
            100,
        );
    }
    let result = server.call("recall", json!({ "collection": COLLECTION, "limit": 10 }));
    let stale = result["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| {
            (
                memory["key"].as_str().unwrap().to_string(),
                memory["stale"].as_bool().unwrap(),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    assert!(stale["fact"]);
    assert!(stale["gotcha"]);
    assert!(!stale["decision"]);
}

#[test]
fn corrupt_markdown_is_counted_reported_and_does_not_block_writes() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, COLLECTION, "good", "Good", "fact", "Good body");
    fs::write(
        directory
            .path()
            .join("vault")
            .join(COLLECTION)
            .join("broken.md"),
        "not front matter",
    )
    .unwrap();

    let result = server.call("recall", json!({ "collection": COLLECTION }));
    assert_eq!(result["corrupt_count"], 1);
    assert_eq!(result["memories"].as_array().unwrap().len(), 1);

    let listed = server.call("list", json!({ "collection": COLLECTION, "limit": 10 }));
    let errors = listed["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["key"], "broken");
    assert_eq!(errors[0]["code"], "yaml_error");

    remember(
        &mut server,
        COLLECTION,
        "still-writable",
        "Works",
        "fact",
        "Yes",
    );
    let record = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "still-writable" }),
    );
    assert_eq!(record["subject"], "Works");
}

#[test]
fn external_markdown_edits_are_picked_up_by_recall() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "external",
        "Original",
        "fact",
        "Original body",
    );
    let path = memory_path(directory.path(), COLLECTION, "external");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replace("Original body", "Edited body with quokka"),
    )
    .unwrap();

    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "quokka" }),
    );
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/external");
    assert!(result["memories"][0]["snippet"]
        .as_str()
        .unwrap()
        .contains("quokka"));

    remember(
        &mut server,
        COLLECTION,
        "trigger",
        "Trigger",
        "fact",
        "Recovery",
    );
    let log = git_output(directory.path(), &["log", "--format=%s", "--max-count=3"]);
    assert!(log.contains("recover uncommitted memory changes"));
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn recall_repairs_a_deleted_index() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "survivor",
        "Survivor",
        "fact",
        "Durable body",
    );
    drop(server);
    fs::remove_file(directory.path().join(".index.sqlite")).unwrap();
    let _ = fs::remove_file(directory.path().join(".index.sqlite-wal"));
    let _ = fs::remove_file(directory.path().join(".index.sqlite-shm"));

    let mut server = Server::start(directory.path());
    let result = server.call(
        "recall",
        json!({ "collection": COLLECTION, "query": "durable" }),
    );
    assert_eq!(result["memories"][0]["ref"], "repo-play-pidges/survivor");
    assert_eq!(result["corrupt_count"], 0);
}

#[test]
fn get_returns_null_for_missing_memories() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let missing = server.call("get", json!({ "collection": COLLECTION, "key": "missing" }));
    assert_eq!(missing, Value::Null);
    let error = server.call_error("get", json!({ "collection": "Bad", "key": "x" }));
    assert_eq!(error_code(&error), "invalid_name");
}

#[test]
fn forget_deprecates_idempotently_and_persists_the_reason() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(
        &mut server,
        COLLECTION,
        "obsolete",
        "Obsolete",
        "fact",
        "Old body",
    );
    let result = server.call(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "obsolete",
            "reason": "Replaced by a newer procedure",
            "updated_by": "test-agent"
        }),
    );
    assert_eq!(result["changed"], true);
    assert_eq!(result["status"], "deprecated");
    assert!(result["revision"].is_string());

    let record = server.call(
        "get",
        json!({ "collection": COLLECTION, "key": "obsolete" }),
    );
    assert_eq!(record["status"], "deprecated");
    assert_eq!(record["deprecated_reason"], "Replaced by a newer procedure");

    let active = server.call("recall", json!({ "collection": COLLECTION }));
    assert_eq!(active["memories"], json!([]));
    let deprecated = server.call(
        "recall",
        json!({ "collection": COLLECTION, "status": "deprecated" }),
    );
    assert_eq!(
        deprecated["memories"][0]["ref"],
        "repo-play-pidges/obsolete"
    );

    let again = server.call(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "obsolete",
            "reason": "Different reason",
            "updated_by": "test-agent"
        }),
    );
    assert_eq!(again["changed"], false);
    assert_eq!(again["status"], "deprecated");
    assert_eq!(again["revision"], result["revision"]);
    assert_eq!(git_commit_count(directory.path()), 2);
    assert_eq!(git_status(directory.path()), "");
}

#[test]
fn forget_rejects_superseded_records_and_null_revisions() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, COLLECTION, "old", "Old", "fact", "Old body");
    let mut replacement = remember_args(COLLECTION, "new", "New", "fact");
    replacement["body"] = json!("New body");
    replacement["supersedes"] = json!("repo-play-pidges/old");
    server.call("remember", replacement);

    let error = server.call_error(
        "forget",
        json!({ "collection": COLLECTION, "key": "old", "updated_by": "test-agent" }),
    );
    assert_eq!(error_code(&error), "invalid_argument");

    let error = server.call_error(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "new",
            "updated_by": "test-agent",
            "expected_revision": Value::Null
        }),
    );
    assert_eq!(error_code(&error), "invalid_argument");

    let error = server.call_error(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "new",
            "mode": "delete",
            "reason": "unused",
            "updated_by": "test-agent"
        }),
    );
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn forget_deletes_idempotently_and_guards_revisions() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    let created = remember(
        &mut server,
        COLLECTION,
        "delete-me",
        "Delete me",
        "fact",
        "Body",
    );
    let revision = created["revision"].as_str().unwrap().to_string();

    let error = server.call_error(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "delete-me",
            "mode": "delete",
            "updated_by": "test-agent",
            "expected_revision": "0".repeat(64)
        }),
    );
    assert_eq!(error_code(&error), "stale_revision");
    assert!(memory_path(directory.path(), COLLECTION, "delete-me").exists());

    let result = server.call(
        "forget",
        json!({
            "collection": COLLECTION,
            "key": "delete-me",
            "mode": "delete",
            "updated_by": "test-agent",
            "expected_revision": revision
        }),
    );
    assert_eq!(result["changed"], true);
    assert_eq!(result["status"], "deleted");
    assert_eq!(result["revision"], Value::Null);
    assert!(!memory_path(directory.path(), COLLECTION, "delete-me").exists());
    assert_eq!(
        server.call(
            "get",
            json!({ "collection": COLLECTION, "key": "delete-me" })
        ),
        Value::Null
    );

    let again = server.call(
        "forget",
        json!({ "collection": COLLECTION, "key": "delete-me", "mode": "delete", "updated_by": "test-agent" }),
    );
    assert_eq!(again["changed"], false);
    assert_eq!(again["status"], "not_found");
    assert_eq!(git_status(directory.path()), "");
    let log = git_output(directory.path(), &["log", "--format=%s", "-1"]);
    assert!(log.contains("pidges: delete repo-play-pidges/delete-me"));
}

#[test]
fn list_pages_collections_and_entries_lexically() {
    let directory = temp_store();
    let mut server = Server::start(directory.path());
    remember(&mut server, "repo-a", "b-key", "B", "fact", "Body");
    remember(&mut server, "repo-a", "a-key", "A", "fact", "Body");
    remember(&mut server, "repo-a", "c-key", "C", "fact", "Body");
    remember(&mut server, "repo-b", "only", "Only", "fact", "Body");
    fs::create_dir(directory.path().join("vault").join("repo-empty")).unwrap();

    let collections = server.call("list", json!({}));
    assert_eq!(
        collections["collections"],
        json!(["repo-a", "repo-b", "repo-empty"])
    );
    assert_eq!(collections["next_cursor"], Value::Null);

    let first = server.call("list", json!({ "collection": "repo-a", "limit": 2 }));
    let keys = first["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["key"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["a-key", "b-key"]);
    assert_eq!(first["next_cursor"], "b-key");

    let second = server.call(
        "list",
        json!({ "collection": "repo-a", "limit": 2, "cursor": "b-key" }),
    );
    let keys = second["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["key"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["c-key"]);
    assert_eq!(second["next_cursor"], Value::Null);
}

#[test]
fn two_servers_share_one_store() {
    let directory = temp_store();
    let mut first = Server::start(directory.path());
    let mut second = Server::start(directory.path());
    remember(
        &mut first,
        COLLECTION,
        "from-first",
        "From first",
        "fact",
        "One",
    );
    remember(
        &mut second,
        COLLECTION,
        "from-second",
        "From second",
        "fact",
        "Two",
    );
    let result = first.call("recall", json!({ "collection": COLLECTION, "limit": 10 }));
    let mut refs = result["memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|memory| memory["ref"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    refs.sort();
    assert_eq!(
        refs,
        [
            "repo-play-pidges/from-first",
            "repo-play-pidges/from-second"
        ]
    );
    assert_eq!(git_commit_count(directory.path()), 2);
}

#[test]
fn structured_content_follows_the_protocol_version() {
    let directory = temp_store();
    let mut modern = Server::start(directory.path());
    let result = modern.call_raw(
        "remember",
        remember_args(COLLECTION, "structured", "Structured", "fact"),
    );
    assert_eq!(
        result["structuredContent"]["ref"],
        "repo-play-pidges/structured"
    );
    drop(modern);

    let mut legacy = Server::start_with_version(directory.path(), "2025-03-26");
    let result = legacy.call_raw("recall", json!({ "collection": COLLECTION }));
    assert!(result.get("structuredContent").is_none());
    assert_eq!(result["isError"], false);
}

#[test]
fn store_rejects_a_v1_layout() {
    let directory = temp_store();
    fs::create_dir_all(directory.path().join("kb").join("global")).unwrap();
    fs::write(
        directory.path().join("kb").join("global").join("old.md"),
        "old",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pidges"))
        .arg("--store")
        .arg(directory.path())
        .arg("--print-store")
        .output()
        .unwrap();
    assert!(output.status.success());

    let error = match pidges::store::Store::open(directory.path()) {
        Ok(_) => panic!("store opened with a v1 layout"),
        Err(error) => error,
    };
    assert_eq!(error.code, pidges::error::ErrorCode::StorageError);
    assert!(error.message.contains("v1"));
}
