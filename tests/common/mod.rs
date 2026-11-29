#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

pub struct Server {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    pub protocol_version: String,
}

impl Server {
    pub fn spawn(store: &Path) -> Self {
        Self::spawn_with(store, &[])
    }

    pub fn spawn_with_env(store: &Path, environment: &[(&str, &str)]) -> Self {
        Self::spawn_with(store, environment)
    }

    fn spawn_with(store: &Path, environment: &[(&str, &str)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pidges"));
        command
            .arg("--store")
            .arg(store)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (key, value) in environment {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("failed to start pidges");
        let stdin = child.stdin.take().expect("missing child stdin");
        let stdout = child.stdout.take().expect("missing child stdout");
        Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            next_id: 0,
            protocol_version: String::new(),
        }
    }

    pub fn start(store: &Path) -> Self {
        let mut server = Self::spawn(store);
        server.initialize("2025-06-18");
        server.notify("notifications/initialized", json!({}));
        server
    }

    pub fn start_with_version(store: &Path, version: &str) -> Self {
        let mut server = Self::spawn(store);
        server.initialize(version);
        server.notify("notifications/initialized", json!({}));
        server
    }

    pub fn initialize(&mut self, version: &str) -> Value {
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": { "name": "pidges-tests", "version": "0" }
            }),
        );
        assert!(result.get("error").is_none(), "initialize failed: {result}");
        let result = result["result"].clone();
        self.protocol_version = result["protocolVersion"]
            .as_str()
            .expect("protocolVersion missing")
            .to_string();
        result
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }));
    }

    pub fn send_raw(&mut self, raw: &str) {
        self.send_bytes(raw.as_bytes());
        let stdin = self.stdin.as_mut().expect("server stdin is closed");
        stdin.write_all(b"\n").unwrap();
    }

    pub fn send_bytes(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().expect("server stdin is closed");
        stdin
            .write_all(bytes)
            .and_then(|()| stdin.flush())
            .expect("failed to write to child stdin");
    }

    fn send(&mut self, message: Value) {
        let encoded = serde_json::to_string(&message).expect("cannot encode request");
        self.send_raw(&encoded);
    }

    pub fn read_response(&mut self) -> Value {
        let mut line = String::new();
        let bytes = self
            .stdout
            .read_line(&mut line)
            .expect("failed to read child stdout");
        assert!(bytes > 0, "pidges exited before sending a response");
        serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("invalid JSON from pidges: {error}; line: {line:?}"))
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        self.read_until_id(&id)
    }

    pub fn send_request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = json!(self.next_id);
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        id
    }

    pub fn read_until_id(&mut self, id: &Value) -> Value {
        loop {
            let response = self.read_response();
            if response.get("id") == Some(id) {
                return response;
            }
        }
    }

    pub fn call_raw(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        assert!(
            response.get("error").is_none(),
            "unexpected JSON-RPC error calling {tool}: {response}"
        );
        response["result"].clone()
    }

    pub fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call_raw(tool, arguments);
        assert_eq!(
            result["isError"], false,
            "tool {tool} returned an error: {result}"
        );
        payload(&result)
    }

    pub fn call_error(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call_raw(tool, arguments);
        assert_eq!(
            result["isError"], true,
            "tool {tool} unexpectedly succeeded: {result}"
        );
        let payload = payload(&result);
        assert!(
            payload["error"]["code"].is_string(),
            "error payload has no code: {payload}"
        );
        payload
    }

    pub fn tools(&mut self) -> Value {
        self.request("tools/list", json!({}))["result"]["tools"].clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn payload(result: &Value) -> Value {
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("tool result has no text content: {result}"));
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("tool text is not JSON: {error}; text: {text:?}"))
}

pub fn error_code(payload: &Value) -> String {
    payload["error"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("missing error code in {payload}"))
        .to_string()
}

pub fn remember_args(collection: &str, key: &str, subject: &str, kind: &str) -> Value {
    json!({
        "collection": collection,
        "key": key,
        "subject": subject,
        "kind": kind,
        "updated_by": "test-agent"
    })
}

pub fn git_output(store: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(store.join("vault"))
        .args(arguments)
        .output()
        .expect("failed to run git");
    assert!(
        output.status.success(),
        "git {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git output is not UTF-8")
}

pub fn git_commit_count(store: &Path) -> usize {
    git_output(store, &["rev-list", "--all", "--count"])
        .trim()
        .parse()
        .expect("commit count is not a number")
}

pub fn git_status(store: &Path) -> String {
    git_output(store, &["status", "--porcelain"])
}
