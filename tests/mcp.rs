mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{error_code, payload, Server};
use serde_json::{json, Value};
use tempfile::TempDir;

fn temp_store() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let store = dir.path().join("store");
    (dir, store)
}

fn post_args(path: &str, sent_by: &str, subject: &str) -> Value {
    json!({
        "path": path,
        "sent_by": sent_by,
        "subject": subject
    })
}

fn seconds_between(start: &Value, end: &Value) -> i64 {
    let start = chrono::DateTime::parse_from_rfc3339(start.as_str().unwrap()).unwrap();
    let end = chrono::DateTime::parse_from_rfc3339(end.as_str().unwrap()).unwrap();
    (end - start).num_seconds()
}

fn message_ids(value: &Value) -> Vec<String> {
    value["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["id"].as_str().unwrap().to_string())
        .collect()
}

fn message_file(store: &Path, root: &str, destination: &str, id: &str) -> PathBuf {
    let directory = store.join(root).join(destination);
    for entry in fs::read_dir(&directory).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(id) && name.ends_with(".md") {
            return entry.path();
        }
    }
    panic!("message file for {id} not found in {}", directory.display());
}

#[test]
fn initialize_and_list_tools() {
    let (_dir, store) = temp_store();
    let mut server = Server::spawn(&store);
    let init = server.initialize("2025-06-18");
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "pidges");
    assert_eq!(init["capabilities"]["tools"]["listChanged"], false);
    assert!(init["instructions"].as_str().unwrap().contains("dm/"));
    server.notify("notifications/initialized", json!({}));

    let response = server.request("tools/list", json!({}));
    let tools = response["result"]["tools"].as_array().unwrap();
    let names: BTreeSet<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["post", "read", "wait", "list", "get", "put", "delete"]
            .into_iter()
            .collect()
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(
            tool["annotations"].is_object(),
            "missing annotations on {tool}"
        );
    }
}

#[test]
fn post_read_get_and_references() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let first = server.call(
        "post",
        json!({
            "path": "dm/copilot",
            "sent_by": "claude-code",
            "subject": "Please review the API changes",
            "body": "# Review\n\nI've updated the specification.",
            "data": {
                "repository": "provider-data",
                "pull_request": 142,
                "review_requested": true,
                "in_reply_to": "ch/architecture/01ARZ3NDEKTSV4RRFFQ69G5FAV"
            }
        }),
    );
    let id = first["id"].as_str().unwrap();
    assert_eq!(id.len(), 26);
    assert_eq!(first["ref"], format!("dm/copilot/{id}"));
    assert_eq!(
        seconds_between(&first["sent_at"], &first["expires_at"]),
        86400
    );
    let ulid = ulid::Ulid::from_string(id).unwrap();
    let ulid_time: chrono::DateTime<chrono::Utc> = ulid.datetime().into();
    let sent_at = chrono::DateTime::parse_from_rfc3339(first["sent_at"].as_str().unwrap()).unwrap();
    assert_eq!(
        ulid_time.timestamp_millis(),
        sent_at.timestamp_millis(),
        "ULID timestamp must match sent_at"
    );

    let second = server.call("post", post_args("dm/copilot", "copilot", "Second message"));
    let read = server.call("read", json!({ "path": "dm/copilot" }));
    let ids = message_ids(&read);
    assert_eq!(ids.len(), 2);
    let mut descending = ids.clone();
    descending.sort();
    descending.reverse();
    assert_eq!(ids, descending, "messages must be newest first");
    assert!(ids.contains(&id.to_string()));
    assert!(ids.contains(&second["id"].as_str().unwrap().to_string()));

    let message = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == id)
        .expect("posted message missing");
    assert_eq!(message["sent_by"], "claude-code");
    assert_eq!(message["subject"], "Please review the API changes");
    assert_eq!(
        message["body"],
        "# Review\n\nI've updated the specification."
    );
    assert_eq!(message["data"]["pull_request"], 142);
    assert_eq!(message["revision"].as_str().unwrap().len(), 64);

    let again = server.call("read", json!({ "path": "dm/copilot" }));
    assert_eq!(message_ids(&again), ids, "reads must be non-destructive");

    let got = server.call("get", json!({ "ref": first["ref"] }));
    assert_eq!(got["id"], id);
    assert_eq!(got["data"], message["data"]);

    let reply = server.call(
        "post",
        json!({
            "path": "dm/claude-code",
            "sent_by": "copilot",
            "subject": "Re: Please review the API changes",
            "data": { "in_reply_to": first["ref"] }
        }),
    );
    let reply = server.call("get", json!({ "ref": reply["ref"] }));
    assert_eq!(reply["data"]["in_reply_to"], first["ref"]);

    let missing = server.call(
        "get",
        json!({ "ref": "dm/copilot/01ARZ3NDEKTSV4RRFFQ69G5FAV" }),
    );
    assert_eq!(missing, Value::Null);

    let invalid = server.call_error("get", json!({ "ref": "dm/copilot/not-a-ulid" }));
    assert_eq!(error_code(&invalid), "invalid_path");

    let empty = server.call("read", json!({ "path": "ch/never-used" }));
    assert_eq!(empty["messages"], json!([]));
    assert_eq!(empty["next_cursor"], Value::Null);

    let channel = server.call(
        "post",
        json!({
            "path": "ch/architecture",
            "sent_by": "claude-code",
            "subject": "Module boundaries"
        }),
    );
    let channel_read = server.call("read", json!({ "path": "ch/architecture" }));
    assert_eq!(
        message_ids(&channel_read),
        vec![channel["id"].as_str().unwrap().to_string()]
    );
}

#[test]
fn message_ttl_and_expiry() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let default_ttl = server.call("post", post_args("dm/ttl", "a", "Default"));
    assert_eq!(
        seconds_between(&default_ttl["sent_at"], &default_ttl["expires_at"]),
        86400
    );

    let max_ttl = server.call(
        "post",
        json!({
            "path": "dm/ttl",
            "sent_by": "a",
            "subject": "Maximum",
            "ttl_hours": 120
        }),
    );
    assert_eq!(
        seconds_between(&max_ttl["sent_at"], &max_ttl["expires_at"]),
        120 * 3600
    );

    for ttl in [json!(0), json!(-1), json!(120.5), json!(0.000_000_1)] {
        let error = server.call_error(
            "post",
            json!({
                "path": "dm/ttl",
                "sent_by": "a",
                "subject": "Bad TTL",
                "ttl_hours": ttl
            }),
        );
        assert_eq!(error_code(&error), "invalid_ttl", "ttl: {ttl}");
    }

    let short = server.call(
        "post",
        json!({
            "path": "dm/ttl",
            "sent_by": "a",
            "subject": "Expires soon",
            "ttl_hours": 1
        }),
    );
    let id = short["id"].as_str().unwrap();
    let path = message_file(&store, "dm", "ttl", id);
    let content = fs::read_to_string(&path).unwrap();
    let old = format!("expires_at: \"{}\"", short["expires_at"].as_str().unwrap());
    assert!(content.contains(&old));
    fs::write(
        &path,
        content.replace(&old, "expires_at: \"2000-01-01T00:00:00.000Z\""),
    )
    .unwrap();

    let read = server.call("read", json!({ "path": "dm/ttl" }));
    assert!(!message_ids(&read).contains(&id.to_string()));
    assert_eq!(
        server.call("get", json!({ "ref": short["ref"] })),
        Value::Null
    );
    assert!(
        !path.exists(),
        "expired message should be cleaned up on get"
    );
}

#[test]
fn input_validation() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let cases = [
        (
            json!({"path": "kb/java", "sent_by": "a", "subject": "s"}),
            "invalid_path",
        ),
        (
            json!({"path": "dm/a/b", "sent_by": "a", "subject": "s"}),
            "invalid_path",
        ),
        (
            json!({"path": "dm/Bad_Name", "sent_by": "a", "subject": "s"}),
            "invalid_name",
        ),
        (
            json!({"path": "dm/con", "sent_by": "a", "subject": "s"}),
            "invalid_name",
        ),
        (
            json!({"path": "dm/x", "sent_by": "Not Valid", "subject": "s"}),
            "invalid_name",
        ),
        (
            json!({"path": "dm/x", "sent_by": "a", "subject": ""}),
            "invalid_argument",
        ),
        (
            json!({"path": "dm/x", "sent_by": "a", "subject": "x".repeat(257)}),
            "too_large",
        ),
        (
            json!({"path": "dm/x", "sent_by": "a", "subject": "s", "body": "x".repeat(64 * 1024 + 1)}),
            "too_large",
        ),
        (
            json!({"path": "dm/x", "sent_by": "a", "subject": "s", "data": "x".repeat(64 * 1024)}),
            "too_large",
        ),
    ];

    for (arguments, expected) in cases {
        let error = server.call_error("post", arguments);
        assert_eq!(error_code(&error), expected, "{error}");
    }

    let mut deep = json!(null);
    for _ in 0..33 {
        deep = json!([deep]);
    }
    let error = server.call_error(
        "post",
        json!({
            "path": "dm/x",
            "sent_by": "a",
            "subject": "s",
            "data": deep
        }),
    );
    assert_eq!(error_code(&error), "invalid_data");

    let error = server.call_error(
        "post",
        json!({
            "path": "dm/x",
            "sent_by": "a",
            "subject": "s",
            "ttl_hours": 121
        }),
    );
    assert_eq!(error_code(&error), "invalid_ttl");

    for limit in [0, 201] {
        let error = server.call_error("read", json!({"path": "dm/x", "limit": limit}));
        assert_eq!(error_code(&error), "invalid_argument");
    }
    let error = server.call_error("list", json!({"root": "nope"}));
    assert_eq!(error_code(&error), "invalid_argument");
    let error = server.call_error("list", json!({"root": "dm", "name": "x"}));
    assert_eq!(error_code(&error), "invalid_argument");
    let error = server.call_error(
        "put",
        json!({"path": "ch/x", "key": "k", "sent_by": "a", "subject": "s"}),
    );
    assert_eq!(error_code(&error), "invalid_path");
    let error = server.call_error(
        "put",
        json!({"path": "kb/x", "key": "Bad", "sent_by": "a", "subject": "s"}),
    );
    assert_eq!(error_code(&error), "invalid_name");
    let error = server.call_error("delete", json!({"ref": "dm/x"}));
    assert_eq!(error_code(&error), "invalid_path");
    let error = server.call_error(
        "post",
        json!({"path": "dm/x", "sent_by": "a", "subject": "s", "extra": 1}),
    );
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn knowledge_crud_and_revisions() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let created = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "gradle-conventions",
            "sent_by": "claude-code",
            "subject": "Gradle conventions",
            "body": "Use the Gradle wrapper for builds.\n",
            "data": {"java_version": 25}
        }),
    );
    let revision = created["revision"].as_str().unwrap().to_string();
    assert_eq!(revision.len(), 64);
    assert_eq!(created["ref"], "kb/java/gradle-conventions");

    let entry = server.call("get", json!({ "ref": created["ref"] }));
    assert_eq!(entry["key"], "gradle-conventions");
    assert_eq!(entry["subject"], "Gradle conventions");
    assert_eq!(entry["updated_by"], "claude-code");
    assert_eq!(entry["body"], "Use the Gradle wrapper for builds.\n");
    assert_eq!(entry["data"]["java_version"], 25);
    assert_eq!(entry["revision"], revision);
    assert!(entry.get("expires_at").is_none());

    let stale = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "gradle-conventions",
            "sent_by": "copilot",
            "subject": "Replacement",
            "expected_revision": "0000000000000000000000000000000000000000000000000000000000000000"
        }),
    );
    assert_eq!(error_code(&stale), "stale_revision");

    let replaced = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "gradle-conventions",
            "sent_by": "copilot",
            "subject": "Replacement",
            "body": "Updated.",
            "expected_revision": revision
        }),
    );
    let current = replaced["revision"].as_str().unwrap().to_string();
    assert_ne!(current, revision);

    let stale_again = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "gradle-conventions",
            "sent_by": "copilot",
            "subject": "Stale",
            "expected_revision": revision
        }),
    );
    assert_eq!(error_code(&stale_again), "stale_revision");

    let create_only_conflict = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "gradle-conventions",
            "sent_by": "copilot",
            "subject": "Create only",
            "expected_revision": null
        }),
    );
    assert_eq!(error_code(&create_only_conflict), "stale_revision");

    let created_only = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "formatting",
            "sent_by": "copilot",
            "subject": "Formatting",
            "expected_revision": null
        }),
    );
    assert_eq!(created_only["ref"], "kb/java/formatting");

    let missing_revision = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "missing",
            "sent_by": "a",
            "subject": "s",
            "expected_revision": "abc"
        }),
    );
    assert_eq!(error_code(&missing_revision), "stale_revision");

    let with_null = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "with-null",
            "sent_by": "a",
            "subject": "Null data",
            "data": null
        }),
    );
    let without_data = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "without-data",
            "sent_by": "a",
            "subject": "No data"
        }),
    );
    let with_null = server.call("get", json!({ "ref": with_null["ref"] }));
    assert_eq!(with_null["data"], Value::Null);
    let without_data = server.call("get", json!({ "ref": without_data["ref"] }));
    assert!(without_data.get("data").is_none());

    let wrong_delete = server.call_error(
        "delete",
        json!({ "ref": created["ref"], "expected_revision": revision }),
    );
    assert_eq!(error_code(&wrong_delete), "stale_revision");

    let deleted = server.call(
        "delete",
        json!({ "ref": created["ref"], "expected_revision": current }),
    );
    assert_eq!(deleted["deleted"], true);
    assert_eq!(
        server.call("get", json!({ "ref": created["ref"] })),
        Value::Null
    );
    let deleted_again = server.call("delete", json!({ "ref": created["ref"] }));
    assert_eq!(deleted_again["deleted"], false);

    let listed = server.call("list", json!({"root": "kb", "name": "java"}));
    let keys: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(keys.contains(&"formatting"));
    assert!(keys.contains(&"with-null"));
    assert!(keys.contains(&"without-data"));
    assert!(!keys.contains(&"gradle-conventions"));

    let ttl_error = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "no-ttl",
            "sent_by": "agent",
            "subject": "No TTL",
            "ttl_hours": 1
        }),
    );
    assert_eq!(error_code(&ttl_error), "invalid_argument");

    let expiring = server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "expiry-test",
            "sent_by": "agent",
            "subject": "Expiry test",
            "body": "should reject expires_at"
        }),
    );
    let path = store.join("kb").join("java").join("expiry-test.md");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replacen(
        "\n---\n",
        "\nexpires_at: \"2099-01-01T00:00:00.000Z\"\n---\n",
        1,
    );
    fs::write(&path, text).unwrap();
    let error = server.call_error("get", json!({ "ref": expiring["ref"] }));
    assert_eq!(error_code(&error), "yaml_error");
}

#[test]
fn list_and_pagination() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    for destination in ["a", "b", "c", "d"] {
        server.call(
            "post",
            post_args(&format!("dm/{destination}"), "agent", destination),
        );
    }
    server.call("post", post_args("ch/topic", "agent", "topic"));

    let page1 = server.call("list", json!({"root": "dm", "limit": 2}));
    assert_eq!(page1["entries"], json!(["a", "b"]));
    assert_eq!(page1["next_cursor"], "b");
    let page2 = server.call(
        "list",
        json!({"root": "dm", "limit": 2, "cursor": page1["next_cursor"]}),
    );
    assert_eq!(page2["entries"], json!(["c", "d"]));
    assert_eq!(page2["next_cursor"], Value::Null);

    let ch = server.call("list", json!({"root": "ch"}));
    assert_eq!(ch["entries"], json!(["topic"]));

    server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "one",
            "sent_by": "a",
            "subject": "One"
        }),
    );
    server.call(
        "put",
        json!({
            "path": "kb/java",
            "key": "two",
            "sent_by": "a",
            "subject": "Two"
        }),
    );
    server.call(
        "put",
        json!({
            "path": "kb/provider-data",
            "key": "three",
            "sent_by": "a",
            "subject": "Three"
        }),
    );

    let roots = server.call("list", json!({"root": "kb"}));
    assert_eq!(roots["entries"], json!(["java", "provider-data"]));

    let keys1 = server.call("list", json!({"root": "kb", "name": "java", "limit": 1}));
    assert_eq!(keys1["entries"], json!(["one"]));
    assert_eq!(keys1["next_cursor"], "one");
    let keys2 = server.call(
        "list",
        json!({"root": "kb", "name": "java", "limit": 1, "cursor": keys1["next_cursor"]}),
    );
    assert_eq!(keys2["entries"], json!(["two"]));
    assert_eq!(keys2["next_cursor"], Value::Null);

    let message = server.call("read", json!({"path": "dm/a"}));
    let id = message["messages"][0]["id"].as_str().unwrap();
    server.call("delete", json!({ "ref": format!("dm/a/{id}") }));
    let after_delete = server.call("list", json!({"root": "dm"}));
    assert!(
        after_delete["entries"]
            .as_array()
            .unwrap()
            .contains(&json!("a")),
        "empty destinations remain discoverable"
    );
}

#[test]
fn read_pagination() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let mut posted = BTreeSet::new();
    for index in 0..5 {
        let message = server.call(
            "post",
            post_args("ch/log", "agent", &format!("Message {index}")),
        );
        posted.insert(message["id"].as_str().unwrap().to_string());
    }

    let mut seen = BTreeSet::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let mut arguments = json!({"path": "ch/log", "limit": 2});
        if let Some(cursor) = &cursor {
            arguments["before"] = json!(cursor);
        }
        let page = server.call("read", arguments);
        pages += 1;
        for id in message_ids(&page) {
            assert!(seen.insert(id), "duplicate message across pages");
        }
        cursor = page["next_cursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, posted);

    let error = server.call_error("read", json!({"path": "ch/log", "before": "nope"}));
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn json_data_round_trips() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let data = json!({
        "unicode": "héllo 世界 ✓",
        "null": null,
        "array": [1, 2.5, true, false, "yes"],
        "ambiguous": [
            "yes", "no", "null", "~", "true", "2026-11-27T09:00:00Z",
            "0x10", "0o17", "1e3", "-0x10", "# hash", "- dash", "a: b",
            "*alias", "&anchor", "!tag", "007", "1_000"
        ],
        "numbers": {
            "i64_min": i64::MIN,
            "u64_max": u64::MAX,
            "float": 1.25,
            "small": 5e-324,
            "big": 1e300
        },
        "keys": {
            "quoted \"key\"": "v",
            "unicode-🔑": "w",
            "control\u{1}": "x"
        },
        "controls": ["\u{7f}", "\u{85}", "\u{1}"]
    });
    let message = server.call(
        "post",
        json!({
            "path": "ch/data",
            "sent_by": "agent",
            "subject": "Structured data",
            "data": data
        }),
    );
    let read = server.call("read", json!({"path": "ch/data"}));
    assert_eq!(read["messages"][0]["data"], data);
    let got = server.call("get", json!({ "ref": message["ref"] }));
    assert_eq!(got["data"], data);

    let null_message = server.call(
        "post",
        json!({
            "path": "ch/data",
            "sent_by": "agent",
            "subject": "Explicit null",
            "data": null
        }),
    );
    let no_data_message = server.call("post", post_args("ch/data", "agent", "No data"));
    let explicit = server.call("get", json!({ "ref": null_message["ref"] }));
    assert_eq!(explicit["data"], Value::Null);
    let absent = server.call("get", json!({ "ref": no_data_message["ref"] }));
    assert!(absent.get("data").is_none());

    let entry = server.call(
        "put",
        json!({
            "path": "kb/data",
            "key": "round-trip",
            "sent_by": "agent",
            "subject": "Structured knowledge",
            "data": data
        }),
    );
    let entry = server.call("get", json!({ "ref": entry["ref"] }));
    assert_eq!(entry["data"], data);
}

#[test]
fn restart_persistence() {
    let (_dir, store) = temp_store();
    let message;
    let entry;
    {
        let mut server = Server::start(&store);
        message = server.call(
            "post",
            json!({
                "path": "ch/restart",
                "sent_by": "agent",
                "subject": "Survives restart",
                "body": "Still here."
            }),
        );
        entry = server.call(
            "put",
            json!({
                "path": "kb/restart",
                "key": "state",
                "sent_by": "agent",
                "subject": "Persistent",
                "body": "Remains."
            }),
        );
    }

    let mut server = Server::start(&store);
    let read = server.call("read", json!({"path": "ch/restart"}));
    assert_eq!(read["messages"][0]["id"], message["id"]);
    assert_eq!(read["messages"][0]["body"], "Still here.");
    assert_eq!(
        server.call("get", json!({ "ref": message["ref"] }))["body"],
        "Still here."
    );
    assert_eq!(
        server.call("get", json!({ "ref": entry["ref"] }))["body"],
        "Remains."
    );
    let roots = server.call("list", json!({"root": "kb"}));
    assert!(roots["entries"]
        .as_array()
        .unwrap()
        .contains(&json!("restart")));
}

#[test]
fn concurrent_posts_from_twenty_processes() {
    let (_dir, store) = temp_store();
    let mut handles = Vec::new();
    for index in 0..20 {
        let store = store.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start(&store);
            let message = server.call(
                "post",
                post_args(
                    "ch/concurrent",
                    &format!("agent-{index}"),
                    &format!("Concurrent {index}"),
                ),
            );
            message["id"].as_str().unwrap().to_string()
        }));
    }
    let posted: BTreeSet<String> = handles
        .into_iter()
        .map(|handle| handle.join().expect("posting thread panicked"))
        .collect();
    assert_eq!(posted.len(), 20);

    let mut server = Server::start(&store);
    let read = server.call("read", json!({"path": "ch/concurrent", "limit": 200}));
    let seen: BTreeSet<String> = message_ids(&read).into_iter().collect();
    assert_eq!(seen, posted, "lost or overwritten messages");

    let files: Vec<String> = fs::read_dir(store.join("ch").join("concurrent"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".md"))
        .collect();
    assert_eq!(files.len(), 20);
    for id in &posted {
        assert!(
            files.iter().any(|name| name.starts_with(id)),
            "missing file for {id}"
        );
    }
}

#[test]
fn concurrent_create_only_puts_choose_one_winner() {
    let (_dir, store) = temp_store();
    let mut handles = Vec::new();
    for index in 0..5 {
        let store = store.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start(&store);
            let result = server.call_raw(
                "put",
                json!({
                    "path": "kb/race",
                    "key": "singleton",
                    "sent_by": format!("agent-{index}"),
                    "subject": "Only one",
                    "expected_revision": null
                }),
            );
            payload(&result)
        }));
    }
    let outcomes: Vec<Value> = handles
        .into_iter()
        .map(|handle| handle.join().expect("putting thread panicked"))
        .collect();
    let winners = outcomes
        .iter()
        .filter(|payload| payload.get("error").is_none())
        .count();
    let conflicts = outcomes
        .iter()
        .filter(|payload| payload.get("error").is_some())
        .filter(|payload| error_code(payload) == "stale_revision")
        .count();
    assert_eq!(winners, 1, "outcomes: {outcomes:?}");
    assert_eq!(conflicts, 4, "outcomes: {outcomes:?}");

    let mut server = Server::start(&store);
    let entry = server.call("get", json!({ "ref": "kb/race/singleton" }));
    assert_eq!(entry["key"], "singleton");
}

#[test]
fn concurrent_reads_deletes_and_posts_do_not_crash() {
    let (_dir, store) = temp_store();
    let mut setup = Server::start(&store);
    let mut ids = Vec::new();
    for index in 0..30 {
        let message = setup.call(
            "post",
            post_args("ch/race", "seed", &format!("Seed {index}")),
        );
        ids.push(message["id"].as_str().unwrap().to_string());
    }
    drop(setup);
    let ids = std::sync::Arc::new(ids);

    let mut handles = Vec::new();
    for worker in 0..9 {
        let store = store.clone();
        let ids = ids.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start(&store);
            for round in 0..5 {
                match worker % 3 {
                    0 => {
                        let page = server.call("read", json!({"path": "ch/race", "limit": 200}));
                        for message in page["messages"].as_array().unwrap() {
                            assert!(message["id"].is_string());
                        }
                    }
                    1 => {
                        server.call(
                            "post",
                            post_args(
                                "ch/race",
                                &format!("writer-{worker}"),
                                &format!("Race {worker}-{round}"),
                            ),
                        );
                    }
                    2 => {
                        let index = (worker * 5 + round) % ids.len();
                        let result = server.call_raw(
                            "delete",
                            json!({ "ref": format!("ch/race/{}", ids[index]) }),
                        );
                        assert_eq!(result["isError"], false, "{result}");
                    }
                    _ => unreachable!(),
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("race worker panicked");
    }

    let mut server = Server::start(&store);
    let page = server.call("read", json!({"path": "ch/race", "limit": 200}));
    assert!(page["messages"].is_array());
}

#[test]
fn cleans_up_stale_temporary_files() {
    use std::time::{Duration, SystemTime};

    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    server.call("post", post_args("ch/temp", "agent", "Seed"));

    let directory = store.join("ch").join("temp");
    let stale = directory.join(".pidges-999-OLD.tmp");
    fs::write(&stale, "junk").unwrap();
    let old = SystemTime::now() - Duration::from_secs(7200);
    let file = fs::OpenOptions::new().write(true).open(&stale).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(old))
        .unwrap();
    drop(file);

    server.call("post", post_args("ch/temp", "agent", "Second message"));
    server.call("read", json!({"path": "ch/temp"}));
    assert!(!stale.exists(), "stale temporary file was not removed");

    let fresh = directory.join(".pidges-999-NEW.tmp");
    fs::write(&fresh, "junk").unwrap();
    let read = server.call("read", json!({"path": "ch/temp"}));
    assert_eq!(message_ids(&read).len(), 2);
    let listed = server.call("list", json!({"root": "ch"}));
    assert!(listed["entries"]
        .as_array()
        .unwrap()
        .contains(&json!("temp")));
    fs::remove_file(&fresh).ok();
}

#[test]
fn delete_revision_guards() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let message = server.call("post", post_args("ch/delete", "agent", "Delete me"));
    let entry = server.call("get", json!({ "ref": message["ref"] }));
    let revision = entry["revision"].as_str().unwrap().to_string();

    let stale = server.call_error(
        "delete",
        json!({
            "ref": message["ref"],
            "expected_revision": "0".repeat(64)
        }),
    );
    assert_eq!(error_code(&stale), "stale_revision");

    let deleted = server.call(
        "delete",
        json!({ "ref": message["ref"], "expected_revision": revision }),
    );
    assert_eq!(deleted["deleted"], true);
    let again = server.call(
        "delete",
        json!({ "ref": message["ref"], "expected_revision": revision }),
    );
    assert_eq!(again["deleted"], false);

    let missing = server.call(
        "delete",
        json!({ "ref": "kb/delete/missing", "expected_revision": revision }),
    );
    assert_eq!(missing["deleted"], false);

    let null_revision = server.call_error(
        "delete",
        json!({ "ref": message["ref"], "expected_revision": null }),
    );
    assert_eq!(error_code(&null_revision), "invalid_argument");
}

#[test]
fn rapid_posts_are_monotonic_within_one_process() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let first = server.call("post", post_args("ch/rapid", "agent", "First"));
    let second = server.call("post", post_args("ch/rapid", "agent", "Second"));
    assert!(
        second["id"].as_str().unwrap() > first["id"].as_str().unwrap(),
        "same-process ULIDs must be monotonic"
    );
    let read = server.call("read", json!({"path": "ch/rapid"}));
    assert_eq!(
        message_ids(&read),
        vec![
            second["id"].as_str().unwrap().to_string(),
            first["id"].as_str().unwrap().to_string()
        ]
    );
}

#[test]
fn failed_mutations_do_not_create_destinations() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let stale = server.call_error(
        "put",
        json!({
            "path": "kb/new-collection",
            "key": "entry",
            "sent_by": "agent",
            "subject": "Stale",
            "expected_revision": "0".repeat(64)
        }),
    );
    assert_eq!(error_code(&stale), "stale_revision");
    assert!(!store.join("kb").join("new-collection").exists());

    let too_big = server.call_error(
        "put",
        json!({
            "path": "kb/too-big",
            "key": "entry",
            "sent_by": "agent",
            "subject": "Too big",
            "body": "x".repeat(256 * 1024 + 1)
        }),
    );
    assert_eq!(error_code(&too_big), "too_large");
    assert!(!store.join("kb").join("too-big").exists());

    let mut data = json!((0..2000).collect::<Vec<u32>>());
    for _ in 0..31 {
        data = json!([data]);
    }
    let too_big = server.call_error(
        "post",
        json!({
            "path": "dm/oversized",
            "sent_by": "agent",
            "subject": "Expanded",
            "data": data
        }),
    );
    assert_eq!(error_code(&too_big), "too_large");
    assert!(!store.join("dm").join("oversized").exists());
}

#[test]
fn deleting_an_expired_message_returns_false() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let message = server.call(
        "post",
        json!({
            "path": "dm/expired-delete",
            "sent_by": "agent",
            "subject": "Expired",
            "ttl_hours": 1
        }),
    );
    let id = message["id"].as_str().unwrap();
    let path = message_file(&store, "dm", "expired-delete", id);
    let content = fs::read_to_string(&path).unwrap();
    let old = format!(
        "expires_at: \"{}\"",
        message["expires_at"].as_str().unwrap()
    );
    fs::write(
        &path,
        content.replace(&old, "expires_at: \"2000-01-01T00:00:00.000Z\""),
    )
    .unwrap();
    let deleted = server.call(
        "delete",
        json!({
            "ref": message["ref"],
            "expected_revision": "0".repeat(64)
        }),
    );
    assert_eq!(deleted["deleted"], false);
    assert!(!path.exists(), "expired file should still be cleaned up");
}

#[test]
fn ambiguous_identifier_names_round_trip() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let message = server.call(
        "post",
        json!({
            "path": "dm/true",
            "sent_by": "0",
            "subject": "Ambiguous sender",
            "body": "Still readable."
        }),
    );
    let got = server.call("get", json!({ "ref": message["ref"] }));
    assert_eq!(got["sent_by"], "0");
    assert_eq!(got["body"], "Still readable.");
    let read = server.call("read", json!({ "path": "dm/true" }));
    assert_eq!(read["messages"][0]["sent_by"], "0");

    let entry = server.call(
        "put",
        json!({
            "path": "kb/true",
            "key": "null",
            "sent_by": "0",
            "subject": "Ambiguous key",
            "body": "Still readable."
        }),
    );
    let got = server.call("get", json!({ "ref": entry["ref"] }));
    assert_eq!(got["key"], "null");
    assert_eq!(got["updated_by"], "0");
}

#[test]
fn read_after_and_wait_immediate() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let first = server.call("post", post_args("ch/wait-test", "agent", "First"));
    let second = server.call("post", post_args("ch/wait-test", "agent", "Second"));
    let read = server.call("read", json!({"path": "ch/wait-test"}));
    let ids = message_ids(&read);
    assert_eq!(ids.len(), 2);
    let oldest = ids.last().unwrap().clone();
    let newest = ids.first().unwrap().clone();

    let after = server.call("read", json!({"path": "ch/wait-test", "after": oldest}));
    assert_eq!(message_ids(&after), vec![newest.clone()]);

    let both = server.call_error(
        "read",
        json!({"path": "ch/wait-test", "before": oldest, "after": newest}),
    );
    assert_eq!(error_code(&both), "invalid_argument");

    let wait = server.call(
        "wait",
        json!({"paths": ["ch/wait-test"], "after": oldest, "timeout_seconds": 0}),
    );
    assert_eq!(wait["timed_out"], false);
    assert_eq!(wait["cancelled"], false);
    assert_eq!(message_ids(&wait), vec![newest.clone()]);
    assert_eq!(wait["cursor"], newest);
    assert_eq!(first["id"].as_str().unwrap().len(), 26);
    assert_eq!(second["id"].as_str().unwrap().len(), 26);

    let empty = server.call(
        "wait",
        json!({"paths": ["ch/wait-empty"], "timeout_seconds": 0}),
    );
    assert_eq!(empty["messages"], json!([]));
    assert_eq!(empty["timed_out"], true);
    assert_eq!(empty["cancelled"], false);
    assert_eq!(empty["cursor"], Value::Null);
}

#[test]
fn wait_blocks_for_a_message_across_paths() {
    let (_dir, store) = temp_store();
    let mut waiter = Server::start(&store);
    let mut poster = Server::start(&store);
    let wait_id = waiter.send_request(
        "tools/call",
        json!({
            "name": "wait",
            "arguments": {
                "paths": ["dm/waiter", "ch/new"],
                "timeout_seconds": 5
            }
        }),
    );
    std::thread::sleep(Duration::from_millis(300));
    let posted = poster.call("post", post_args("ch/new", "poster", "Wake up"));
    let response = waiter.read_until_id(&wait_id);
    assert!(response.get("error").is_none(), "{response}");
    let result = payload(&response["result"]);
    assert_eq!(result["timed_out"], false);
    assert_eq!(result["cancelled"], false);
    assert_eq!(result["messages"].as_array().unwrap().len(), 1);
    assert_eq!(result["messages"][0]["ref"], posted["ref"]);
    assert_eq!(result["cursor"], posted["id"]);
}

#[test]
fn wait_timeout_and_validation() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let timeout = server.call("wait", json!({"paths": ["dm/never"], "timeout_seconds": 0}));
    assert_eq!(timeout["messages"], json!([]));
    assert_eq!(timeout["timed_out"], true);

    let cases = [
        json!({"paths": []}),
        json!({"paths": ["kb/java"]}),
        json!({"paths": ["dm/x"], "timeout_seconds": 56}),
        json!({"paths": ["dm/x"], "timeout_seconds": -1}),
        json!({"paths": ["dm/x"], "after": "not-a-ulid"}),
        json!({"paths": ["dm/x"], "limit": 0}),
        json!({"paths": ["dm/x"], "limit": 201}),
    ];
    for arguments in cases {
        let error = server.call_error("wait", arguments.clone());
        let code = error_code(&error);
        assert!(
            code == "invalid_argument" || code == "invalid_path",
            "unexpected {code} for {arguments}"
        );
    }

    let paths: Vec<String> = (0..17).map(|index| format!("dm/x-{index}")).collect();
    let error = server.call_error("wait", json!({"paths": paths}));
    assert_eq!(error_code(&error), "invalid_argument");
}

#[test]
fn wait_can_be_cancelled_and_ping_still_answers() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let wait_id = server.send_request(
        "tools/call",
        json!({
            "name": "wait",
            "arguments": {"paths": ["dm/never"], "timeout_seconds": 30}
        }),
    );
    let ping_id = server.send_request("ping", json!({}));
    let ping = server.read_until_id(&ping_id);
    assert_eq!(ping["result"], json!({}));

    server.cancel_request(&wait_id);
    let response = server.read_until_id(&wait_id);
    assert!(response.get("error").is_none(), "{response}");
    let result = payload(&response["result"]);
    assert_eq!(result["cancelled"], true);
    assert_eq!(result["timed_out"], false);
    assert_eq!(result["messages"], json!([]));
}

#[test]
fn wait_ignores_expired_messages() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let message = server.call(
        "post",
        json!({
            "path": "dm/expired",
            "sent_by": "agent",
            "subject": "Expired",
            "ttl_hours": 1
        }),
    );
    let id = message["id"].as_str().unwrap();
    let path = message_file(&store, "dm", "expired", id);
    let content = fs::read_to_string(&path).unwrap();
    let old = format!(
        "expires_at: \"{}\"",
        message["expires_at"].as_str().unwrap()
    );
    fs::write(
        &path,
        content.replace(&old, "expires_at: \"2000-01-01T00:00:00.000Z\""),
    )
    .unwrap();

    let result = server.call(
        "wait",
        json!({"paths": ["dm/expired"], "timeout_seconds": 0}),
    );
    assert_eq!(result["messages"], json!([]));
    assert_eq!(result["timed_out"], true);
}

#[test]
fn after_cursors_catch_up_without_losing_messages() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let base = server.call("post", post_args("ch/burst", "agent", "Base"));
    std::thread::sleep(Duration::from_millis(2));
    let mut expected = Vec::new();
    for index in 0..5 {
        let message = server.call(
            "post",
            post_args("ch/burst", "agent", &format!("Burst {index}")),
        );
        expected.push(message["id"].as_str().unwrap().to_string());
        std::thread::sleep(Duration::from_millis(2));
    }
    expected.sort();

    let mut seen = Vec::new();
    let mut after = base["id"].as_str().unwrap().to_string();
    loop {
        let page = server.call(
            "read",
            json!({"path": "ch/burst", "after": after, "limit": 2}),
        );
        let ids = message_ids(&page);
        if ids.is_empty() {
            break;
        }
        seen.extend(ids);
        match page["next_cursor"].as_str() {
            Some(cursor) => after = cursor.to_string(),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, expected, "read after cursor lost messages");

    let mut seen = Vec::new();
    let mut after = base["id"].as_str().unwrap().to_string();
    loop {
        let page = server.call(
            "wait",
            json!({
                "paths": ["ch/burst"],
                "after": after,
                "limit": 2,
                "timeout_seconds": 0
            }),
        );
        let ids = message_ids(&page);
        if ids.is_empty() {
            break;
        }
        seen.extend(ids);
        match page["cursor"].as_str() {
            Some(cursor) => after = cursor.to_string(),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, expected, "wait after cursor lost messages");
}

#[test]
fn wait_rejects_duplicate_in_flight_request_ids() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let wait_id = server.send_request(
        "tools/call",
        json!({
            "name": "wait",
            "arguments": {"paths": ["dm/never"], "timeout_seconds": 30}
        }),
    );
    server.send_raw(
        &serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": wait_id,
            "method": "tools/call",
            "params": {
                "name": "wait",
                "arguments": {"paths": ["dm/never"], "timeout_seconds": 30}
            }
        }))
        .unwrap(),
    );
    let duplicate = server.read_until_id(&wait_id);
    assert_eq!(duplicate["error"]["code"], -32600);
    server.cancel_request(&wait_id);
    let response = server.read_until_id(&wait_id);
    assert!(response.get("error").is_none(), "{response}");
    assert_eq!(payload(&response["result"])["cancelled"], true);
}

#[test]
fn wait_timed_timeout_is_observed() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let started = Instant::now();
    let result = server.call(
        "wait",
        json!({"paths": ["dm/never"], "timeout_seconds": 0.2}),
    );
    let elapsed = started.elapsed();
    assert_eq!(result["timed_out"], true);
    assert_eq!(result["messages"], json!([]));
    assert!(
        elapsed >= Duration::from_millis(150),
        "wait returned before its timeout: {elapsed:?}"
    );
}

#[test]
fn wait_catches_up_across_multiple_paths() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let base = server.call("post", post_args("ch/base", "agent", "Base"));
    std::thread::sleep(Duration::from_millis(2));
    let mut expected = Vec::new();
    for index in 0..3 {
        for path in ["ch/catch-a", "ch/catch-b"] {
            let message = server.call("post", post_args(path, "agent", &format!("{path}-{index}")));
            expected.push(message["id"].as_str().unwrap().to_string());
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    expected.sort();

    let mut seen = Vec::new();
    let mut after = base["id"].as_str().unwrap().to_string();
    loop {
        let page = server.call(
            "wait",
            json!({
                "paths": ["ch/catch-a", "ch/catch-b"],
                "after": after,
                "limit": 2,
                "timeout_seconds": 0
            }),
        );
        let ids = message_ids(&page);
        if ids.is_empty() {
            break;
        }
        seen.extend(ids);
        match page["cursor"].as_str() {
            Some(cursor) => after = cursor.to_string(),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, expected);
}

#[test]
fn wait_rejects_duplicate_paths_without_duplicating_messages() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    server.call("post", post_args("ch/duplicate", "agent", "One"));
    let result = server.call(
        "wait",
        json!({
            "paths": ["ch/duplicate", "ch/duplicate"],
            "timeout_seconds": 0
        }),
    );
    assert_eq!(result["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn wait_rejects_non_object_arguments_as_protocol_error() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let response = server.request("tools/call", json!({"name": "wait", "arguments": []}));
    assert_eq!(response["error"]["code"], -32602);
}

#[test]
fn wait_has_a_concurrency_cap() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    for index in 0..16 {
        server.send_request(
            "tools/call",
            json!({
                "name": "wait",
                "arguments": {
                    "paths": [format!("dm/never-{index}")],
                    "timeout_seconds": 30
                }
            }),
        );
    }
    let id = server.send_request(
        "tools/call",
        json!({
            "name": "wait",
            "arguments": {"paths": ["dm/overflow"], "timeout_seconds": 30}
        }),
    );
    let response = server.read_until_id(&id);
    assert_eq!(response["result"]["isError"], true);
    let error = payload(&response["result"]);
    assert_eq!(error_code(&error), "invalid_argument");
    assert!(error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("too many concurrent waits"));
}

#[test]
fn eof_cancels_active_wait_and_exits_cleanly() {
    let (_dir, store) = temp_store();
    let mut child = Command::new(env!("CARGO_BIN_EXE_pidges"))
        .arg("--store")
        .arg(&store)
        .arg("--no-git")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"test","version":"0"}}}}}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized","params":{{}}}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"wait","arguments":{{"paths":["dm/never"],"timeout_seconds":30}}}}}}"#
    )
    .unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "pidges exited with {status}");
            break;
        }
        if start.elapsed() > Duration::from_secs(2) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("pidges did not exit promptly after stdin EOF");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn wait_limit_and_multiple_paths() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    server.call("post", post_args("ch/wait-a", "agent", "A1"));
    server.call("post", post_args("ch/wait-a", "agent", "A2"));
    server.call("post", post_args("ch/wait-b", "agent", "B1"));

    let result = server.call(
        "wait",
        json!({
            "paths": ["ch/wait-a", "ch/wait-b"],
            "timeout_seconds": 0,
            "limit": 2
        }),
    );
    assert_eq!(result["timed_out"], false);
    let messages = result["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert!(messages[0]["id"].as_str().unwrap() > messages[1]["id"].as_str().unwrap());
    assert_eq!(result["cursor"], messages[0]["id"]);
}

#[test]
fn size_limits_and_yaml_expansion() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let error = server.call_error(
        "put",
        json!({
            "path": "kb/size",
            "key": "too-big",
            "sent_by": "agent",
            "subject": "Too big",
            "body": "x".repeat(256 * 1024 + 1)
        }),
    );
    assert_eq!(error_code(&error), "too_large");

    let mut data = json!((0..2000).collect::<Vec<u32>>());
    for _ in 0..31 {
        data = json!([data]);
    }
    let error = server.call_error(
        "post",
        json!({
            "path": "dm/size",
            "sent_by": "agent",
            "subject": "Expanded YAML",
            "data": data
        }),
    );
    assert_eq!(error_code(&error), "too_large");

    let directory = store.join("kb").join("size");
    fs::create_dir_all(&directory).unwrap();
    let content = format!(
        "---\nkey: on-disk\nsubject: On disk\nupdated_by: agent\nupdated_at: \"2026-11-27T09:00:00.000Z\"\n---\n\n{}",
        "x".repeat(600 * 1024)
    );
    fs::write(directory.join("on-disk.md"), content).unwrap();
    let error = server.call_error("get", json!({ "ref": "kb/size/on-disk" }));
    assert_eq!(error_code(&error), "too_large");
}

#[test]
fn oversized_and_invalid_utf8_frames() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let huge = "x".repeat(2 * 1024 * 1024 + 64);
    server.send_raw(&huge);
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32700);
    let ping = server.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));

    server.send_bytes(&[0xff, b'\n']);
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32700);
    let ping = server.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn concurrent_kb_replace_get_delete_races() {
    let (_dir, store) = temp_store();
    {
        let mut setup = Server::start(&store);
        setup.call(
            "put",
            json!({
                "path": "kb/race-live",
                "key": "state",
                "sent_by": "seed",
                "subject": "Initial"
            }),
        );
    }

    let reference = "kb/race-live/state";
    let mut handles = Vec::new();
    for worker in 0..6 {
        let store = store.clone();
        handles.push(std::thread::spawn(move || {
            let mut server = Server::start(&store);
            for round in 0..5 {
                match worker % 3 {
                    0 => {
                        let current = payload(&server.call_raw("get", json!({ "ref": reference })));
                        let revision = current
                            .get("revision")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        let mut arguments = json!({
                            "path": "kb/race-live",
                            "key": "state",
                            "sent_by": format!("writer-{worker}"),
                            "subject": "Live",
                            "body": format!("{worker}-{round}")
                        });
                        if let Some(revision) = revision {
                            arguments["expected_revision"] = json!(revision);
                        }
                        let _ = server.call_raw("put", arguments);
                    }
                    1 => {
                        let _ = server.call_raw("get", json!({ "ref": reference }));
                    }
                    2 => {
                        let _ = server.call_raw("delete", json!({ "ref": reference }));
                    }
                    _ => unreachable!(),
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("race worker panicked");
    }

    let mut server = Server::start(&store);
    let result = server.call_raw("get", json!({ "ref": reference }));
    assert_eq!(result["isError"], false, "{result}");
}

#[test]
fn strict_front_matter_and_corruption() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);

    let created = server.call(
        "put",
        json!({
            "path": "kb/notes",
            "key": "entry",
            "sent_by": "agent",
            "subject": "Entry",
            "body": "ok"
        }),
    );
    let path = store.join("kb").join("notes").join("entry.md");
    assert!(path.exists());

    let variants = [
        "---\nkey: entry\nkey: other\n---\nbody",
        "---\nkey: &x entry\nsubject: s\nupdated_by: a\nupdated_at: \"2026-11-27T09:00:00Z\"\n---\n",
        "---\nkey: entry\nsubject: s\nupdated_by: a\nupdated_at: \"2026-11-27T09:00:00Z\"\ndata: .inf\n---\n",
        "---\nkey: entry\nsubject: s\nupdated_by: a\nupdated_at: not-a-time\n---\n",
        "---\nkey: entry\nsubject: [unterminated\n---\n",
        "no front matter",
    ];
    for variant in variants {
        fs::write(&path, variant).unwrap();
        let error = server.call_error("get", json!({ "ref": created["ref"] }));
        let code = error_code(&error);
        assert!(
            code == "yaml_error" || code == "invalid_data",
            "unexpected code {code} for {variant:?}: {error}"
        );
    }

    fs::remove_file(&path).unwrap();
    let valid = server.call("post", post_args("ch/strict", "agent", "Valid"));
    let bad_id = "01ARZ3NDEKTSV4RRFFQ69G5FAW";
    let bad_path = store
        .join("ch")
        .join("strict")
        .join(format!("{bad_id}-bad.md"));
    fs::write(
        &bad_path,
        "---\nid: 01ARZ3NDEKTSV4RRFFQ69G5FAW\nid: duplicate\n---\n",
    )
    .unwrap();

    let read = server.call("read", json!({"path": "ch/strict"}));
    assert_eq!(
        message_ids(&read),
        vec![valid["id"].as_str().unwrap().to_string()]
    );
    let error = server.call_error("get", json!({ "ref": format!("ch/strict/{bad_id}") }));
    assert_eq!(error_code(&error), "yaml_error");
    let deleted = server.call("delete", json!({ "ref": format!("ch/strict/{bad_id}") }));
    assert_eq!(deleted["deleted"], true);
    assert!(!bad_path.exists());
}

#[test]
fn rejects_case_insensitive_kb_collisions() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    let directory = store.join("kb").join("notes");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("Foo.md"), "junk").unwrap();

    let error = server.call_error("get", json!({ "ref": "kb/notes/foo" }));
    assert_eq!(error_code(&error), "storage_error");
    let error = server.call_error(
        "put",
        json!({
            "path": "kb/notes",
            "key": "foo",
            "sent_by": "agent",
            "subject": "Collision"
        }),
    );
    assert_eq!(error_code(&error), "storage_error");

    let listed = server.call("list", json!({"root": "kb", "name": "notes"}));
    assert_eq!(listed["entries"], json!([]));
}

#[test]
fn protocol_conformance() {
    let (_dir, store) = temp_store();
    let mut server = Server::spawn(&store);

    let ping = server.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));

    let early = server.request("tools/list", json!({}));
    assert_eq!(early["error"]["code"], -32002);

    let init = server.initialize("2025-06-18");
    assert_eq!(init["protocolVersion"], "2025-06-18");
    server.notify("notifications/initialized", json!({}));

    server.send_raw("{");
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32700);
    assert_eq!(response["id"], Value::Null);

    server.send_raw("{}");
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32600);

    server.send_raw(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#);
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32600);

    server.send_raw(r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#);
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32600);

    server.send_raw("[]");
    let response = server.read_response();
    assert_eq!(response["error"]["code"], -32600);

    let unknown_method = server.request("tools/nope", json!({}));
    assert_eq!(unknown_method["error"]["code"], -32601);

    let unknown_tool = server.request("tools/call", json!({"name": "nope", "arguments": {}}));
    assert_eq!(unknown_tool["error"]["code"], -32602);

    let non_object_arguments =
        server.request("tools/call", json!({"name": "post", "arguments": []}));
    assert_eq!(non_object_arguments["error"]["code"], -32602);

    let bad_arguments = server.call_raw("post", json!({"path": "dm/x"}));
    assert_eq!(bad_arguments["isError"], true);
    assert_eq!(error_code(&payload(&bad_arguments)), "invalid_argument");

    let message = server.call("post", post_args("ch/protocol", "agent", "Structured"));
    let result = server.call_raw("get", json!({ "ref": message["ref"] }));
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"], payload(&result));

    let missing = server.call_raw(
        "get",
        json!({ "ref": "ch/protocol/01ARZ3NDEKTSV4RRFFQ69G5FAV" }),
    );
    assert_eq!(missing["isError"], false);
    assert!(missing.get("structuredContent").is_none());
    assert_eq!(payload(&missing), Value::Null);

    server.send_raw(r#"{"jsonrpc":"2.0","id":"abc","method":"ping"}"#);
    let response = server.read_response();
    assert_eq!(response["id"], "abc");
    assert_eq!(response["result"], json!({}));
}
#[test]
fn older_protocol_omits_structured_content() {
    let (_dir, store) = temp_store();
    let mut server = Server::spawn(&store);
    let init = server.initialize("2024-11-05");
    assert_eq!(init["protocolVersion"], "2024-11-05");
    server.notify("notifications/initialized", json!({}));

    let result = server.call_raw("post", post_args("dm/legacy", "agent", "Old protocol"));
    assert!(result.get("structuredContent").is_none());
    assert_eq!(payload(&result)["id"].as_str().unwrap().len(), 26);

    let mut unknown = Server::spawn(&store);
    let init = unknown.initialize("2099-01-01");
    assert_eq!(init["protocolVersion"], "2025-06-18");

    let mut mid = Server::spawn(&store);
    let init = mid.initialize("2025-03-26");
    assert_eq!(init["protocolVersion"], "2025-03-26");
    mid.notify("notifications/initialized", json!({}));
    let result = mid.call_raw("post", post_args("dm/mid", "agent", "Mid protocol"));
    assert!(result.get("structuredContent").is_none());
}
#[test]
fn cli_store_resolution() {
    let (_dir, store) = temp_store();
    fs::create_dir_all(&store).unwrap();
    let binary = env!("CARGO_BIN_EXE_pidges");

    let output = Command::new(binary)
        .arg("--store")
        .arg(&store)
        .arg("--print-store")
        .output()
        .unwrap();
    assert!(output.status.success());
    let printed = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    assert_eq!(printed, dunce::canonicalize(&store).unwrap());

    let output = Command::new(binary)
        .arg("--print-store")
        .env("PIDGES_STORE", &store)
        .output()
        .unwrap();
    assert!(output.status.success());
    let printed = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    assert_eq!(printed, dunce::canonicalize(&store).unwrap());

    let home = dirs::home_dir().unwrap();
    let output = Command::new(binary)
        .args(["--store", "~", "--print-store"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let printed = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    assert_eq!(printed, dunce::canonicalize(&home).unwrap());

    let output = Command::new(binary)
        .args([
            "--store",
            "~/pidges-tilde-test-do-not-create",
            "--print-store",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let printed = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    assert_eq!(
        printed,
        std::path::absolute(home.join("pidges-tilde-test-do-not-create")).unwrap()
    );
}

#[test]
fn rejects_symlinked_destination() {
    let (dir, store) = temp_store();
    let mut server = Server::start(&store);
    server.call("post", post_args("dm/real", "agent", "Real"));

    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let link = store.join("dm").join("evil");
    if make_dir_symlink(&outside, &link).is_err() {
        return;
    }

    let error = server.call_error("read", json!({"path": "dm/evil"}));
    assert_eq!(error_code(&error), "invalid_path");
    let error = server.call_error("wait", json!({"paths": ["dm/evil"], "timeout_seconds": 0}));
    assert_eq!(error_code(&error), "invalid_path");
    let listed = server.call("list", json!({"root": "dm"}));
    assert!(
        !listed["entries"]
            .as_array()
            .unwrap()
            .contains(&json!("evil")),
        "symlinked destinations must not be listed"
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn rejects_case_insensitive_destination_directories() {
    let (_dir, store) = temp_store();
    let mut server = Server::start(&store);
    fs::create_dir_all(store.join("kb").join("Java")).unwrap();
    let error = server.call_error(
        "put",
        json!({
            "path": "kb/java",
            "key": "entry",
            "sent_by": "agent",
            "subject": "Collision"
        }),
    );
    assert_eq!(error_code(&error), "storage_error");
    let roots = server.call("list", json!({"root": "kb"}));
    assert!(!roots["entries"]
        .as_array()
        .unwrap()
        .contains(&json!("java")));
}

#[test]
fn rejects_reparse_points_in_kb() {
    let (dir, store) = temp_store();
    let mut server = Server::start(&store);

    let notes = store.join("kb").join("notes");
    fs::create_dir_all(&notes).unwrap();
    let outside = dir.path().join("outside-kb");
    fs::create_dir_all(&outside).unwrap();
    let entry_link = notes.join("entry.md");
    if make_dir_symlink(&outside, &entry_link).is_err() {
        return;
    }
    let error = server.call_error("get", json!({ "ref": "kb/notes/entry" }));
    assert_eq!(error_code(&error), "invalid_path");
    remove_link(&entry_link);

    let lock = store.join(".kb.lock");
    fs::remove_file(&lock).unwrap();
    let lock_target = dir.path().join("lock-target");
    fs::create_dir_all(&lock_target).unwrap();
    if make_dir_symlink(&lock_target, &lock).is_err() {
        return;
    }
    let error = server.call_error(
        "put",
        json!({
            "path": "kb/lock",
            "key": "key",
            "sent_by": "agent",
            "subject": "Locked"
        }),
    );
    assert_eq!(error_code(&error), "invalid_path");
}

fn remove_link(path: &Path) {
    if fs::remove_file(path).is_err() {
        let _ = fs::remove_dir(path);
    }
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
