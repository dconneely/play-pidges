mod common;

use std::thread;

use serde_json::json;

use common::{git_commit_count, git_status, remember_args, Server};

const WRITERS: usize = 10;
const READERS: usize = 3;

#[test]
fn ten_concurrent_writers_and_readers_leave_no_lost_commits() {
    let directory = tempfile::tempdir().unwrap();
    let store = directory.path().to_path_buf();

    let mut workers = Vec::new();
    for index in 0..WRITERS {
        let store = store.clone();
        workers.push(thread::spawn(move || {
            let mut server = Server::start(&store);
            server.call(
                "remember",
                remember_args(
                    "repo-concurrency",
                    &format!("writer-{index}"),
                    &format!("Writer {index}"),
                    "fact",
                ),
            );
        }));
    }
    for _ in 0..READERS {
        let store = store.clone();
        workers.push(thread::spawn(move || {
            let mut server = Server::start(&store);
            for _ in 0..20 {
                let _ = server.call_raw(
                    "recall",
                    json!({ "collection": "repo-concurrency", "limit": 50 }),
                );
            }
        }));
    }
    for worker in workers {
        worker.join().expect("worker panicked");
    }

    assert_eq!(git_commit_count(&store), WRITERS);
    assert_eq!(git_status(&store), "");
    let mut server = Server::start(&store);
    let result = server.call(
        "recall",
        json!({ "collection": "repo-concurrency", "limit": 50 }),
    );
    assert_eq!(result["memories"].as_array().unwrap().len(), WRITERS);
    assert_eq!(
        store
            .join("vault")
            .join("repo-concurrency")
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "md"))
            .count(),
        WRITERS
    );
}
