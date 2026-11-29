// `Option<Option<T>>` preserves the distinction between an absent field and an
// explicit JSON null, which MCP tool arguments require.
#![allow(clippy::option_option)]

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::error::PidgesError;
use crate::store::{ExpectedRevision, PostRequest, PutRequest, ReadRequest, Store, WaitRequest};

const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "\
pidges is a local, file-backed message and knowledge service shared by every agent that uses the \
same store. Use dm/<name> for addressed messages and ch/<name> for shared topics; both are \
append-only, readable by any agent, expire after 24 hours by default (maximum 120), and are read \
newest first. Use kb/<name> for collections of persistent, directly addressable knowledge entries; \
create or replace them with put. sent_by is self-asserted and is not authenticated, so do not use it \
for security decisions. There are no push notifications; poll with read and list, or call wait with \
an optional after cursor to block briefly for a reply. Reply by posting a \
normal message whose data includes in_reply_to. Do not store secrets or credentials in the store: Git history, when enabled, retains deleted content.";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PostArgs {
    path: String,
    sent_by: String,
    subject: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default, deserialize_with = "present_or_null")]
    data: Option<Option<Value>>,
    #[serde(default)]
    ttl_hours: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    path: String,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    after: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    paths: Vec<String>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    timeout_seconds: Option<f64>,
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    root: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    limit: Option<u64>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    #[serde(rename = "ref")]
    reference: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PutArgs {
    path: String,
    key: String,
    sent_by: String,
    subject: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default, deserialize_with = "present_or_null")]
    data: Option<Option<Value>>,
    #[serde(default, deserialize_with = "present_or_null")]
    expected_revision: Option<Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteArgs {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default, deserialize_with = "present_or_null")]
    expected_revision: Option<Option<String>>,
}

fn present_or_null<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

const MAX_MCP_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ACTIVE_WAITS: usize = 16;

struct Session {
    initialized: bool,
    protocol_version: &'static str,
}

impl Session {
    const fn new() -> Self {
        Self {
            initialized: false,
            protocol_version: LATEST_PROTOCOL_VERSION,
        }
    }

    fn supports_structured_content(&self) -> bool {
        self.protocol_version >= "2025-06-18"
    }
}

type CancellationRegistry = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

enum Outcome {
    None,
    Response(Value),
    Wait { id: Value, args: WaitArgs },
}

pub fn serve(store: Store) -> Result<(), PidgesError> {
    let store = Arc::new(store);
    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    let writer = Arc::new(Mutex::new(io::stdout()));
    let mut session = Session::new();
    let cancellations: CancellationRegistry = Arc::new(Mutex::new(HashMap::new()));
    let eof = Arc::new(AtomicBool::new(false));
    let mut frame = Vec::new();

    loop {
        frame.clear();
        let bytes = {
            let mut limited = reader.by_ref().take((MAX_MCP_MESSAGE_BYTES + 1) as u64);
            limited
                .read_until(b'\n', &mut frame)
                .map_err(|error| PidgesError::io("cannot read MCP input", error))?
        };
        if bytes == 0 {
            eof.store(true, Ordering::SeqCst);
            if let Ok(registry) = cancellations.lock() {
                for flag in registry.values() {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            break;
        }
        if frame.len() > MAX_MCP_MESSAGE_BYTES {
            if frame.last() != Some(&b'\n') {
                drain_frame(&mut reader)?;
            }
            write_response(
                &writer,
                &error_response(
                    Value::Null,
                    -32700,
                    format!("parse error: message exceeds {MAX_MCP_MESSAGE_BYTES} bytes"),
                ),
            )?;
            continue;
        }
        let raw = match std::str::from_utf8(&frame) {
            Ok(raw) => raw.trim(),
            Err(error) => {
                write_response(
                    &writer,
                    &error_response(
                        Value::Null,
                        -32700,
                        format!("parse error: message is not valid UTF-8: {error}"),
                    ),
                )?;
                continue;
            }
        };
        if raw.is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(raw) {
            Ok(value) => value,
            Err(error) => {
                write_response(
                    &writer,
                    &error_response(Value::Null, -32700, format!("parse error: {error}")),
                )?;
                continue;
            }
        };
        if let Some(request_id) = cancelled_request_id(&value) {
            if let Ok(registry) = cancellations.lock() {
                if let Some(flag) = registry.get(&request_key(&request_id)) {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            continue;
        }

        match process_message(store.as_ref(), &mut session, value) {
            Outcome::None => {}
            Outcome::Response(response) => write_response(&writer, &response)?,
            Outcome::Wait { id, args } => {
                let structured = session.supports_structured_content();
                let request = match Store::prepare_wait(WaitRequest {
                    paths: args.paths,
                    after: args.after,
                    timeout_seconds: args.timeout_seconds,
                    limit: args.limit,
                }) {
                    Ok(request) => request,
                    Err(error) => {
                        write_response(&writer, &ok_response(id, tool_error(&error)))?;
                        continue;
                    }
                };
                let key = request_key(&id);
                let cancel = Arc::new(AtomicBool::new(false));
                let Ok(mut registry) = cancellations.lock() else {
                    write_response(
                        &writer,
                        &error_response(id, -32603, "server wait registry is unavailable"),
                    )?;
                    continue;
                };
                let duplicate = registry.contains_key(&key);
                if duplicate {
                    drop(registry);
                    write_response(
                        &writer,
                        &error_response(id, -32600, "duplicate in-flight request id"),
                    )?;
                    continue;
                }
                if registry.len() >= MAX_ACTIVE_WAITS {
                    drop(registry);
                    write_response(
                        &writer,
                        &ok_response(
                            id,
                            tool_error(&PidgesError::invalid_argument(format!(
                                "too many concurrent waits; the maximum is {MAX_ACTIVE_WAITS}"
                            ))),
                        ),
                    )?;
                    continue;
                }
                registry.insert(key.clone(), Arc::clone(&cancel));
                drop(registry);
                let store = Arc::clone(&store);
                let writer = Arc::clone(&writer);
                let registry = Arc::clone(&cancellations);
                let eof = Arc::clone(&eof);
                std::thread::spawn(move || {
                    let result = store.wait(request, &cancel);
                    if let Ok(mut registry) = registry.lock() {
                        registry.remove(&key);
                    }
                    if eof.load(Ordering::SeqCst) {
                        return;
                    }
                    let response = match result {
                        Ok(result) => match serde_json::to_value(result) {
                            Ok(value) => ok_response(id, tool_success(value, structured)),
                            Err(error) => error_response(
                                id,
                                -32603,
                                format!("cannot encode wait result: {error}"),
                            ),
                        },
                        Err(error) => ok_response(id, tool_error(&error)),
                    };
                    let _ = write_response(&writer, &response);
                });
            }
        }
    }
    Ok(())
}

fn request_key(id: &Value) -> String {
    id.to_string()
}

fn cancelled_request_id(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    if object.contains_key("id") {
        return None;
    }
    if object.get("method").and_then(Value::as_str) != Some("notifications/cancelled") {
        return None;
    }
    let params = object.get("params")?.as_object()?;
    params
        .get("requestId")
        .or_else(|| params.get("id"))
        .cloned()
}

fn drain_frame(reader: &mut impl BufRead) -> Result<(), PidgesError> {
    loop {
        let buffer = reader
            .fill_buf()
            .map_err(|error| PidgesError::io("cannot read MCP input", error))?;
        if buffer.is_empty() {
            return Ok(());
        }
        if let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
            reader.consume(index + 1);
            return Ok(());
        }
        let consumed = buffer.len();
        reader.consume(consumed);
    }
}

fn write_response(writer: &Mutex<io::Stdout>, response: &Value) -> Result<(), PidgesError> {
    let mut stdout = writer
        .lock()
        .map_err(|_| PidgesError::internal("stdout lock is poisoned"))?;
    serde_json::to_writer(&mut *stdout, response)
        .map_err(|error| PidgesError::internal(format!("cannot encode response: {error}")))?;
    stdout
        .write_all(b"\n")
        .and_then(|()| stdout.flush())
        .map_err(|error| PidgesError::io("cannot write MCP output", error))
}

fn process_message(store: &Store, session: &mut Session, value: Value) -> Outcome {
    let Value::Object(mut object) = value else {
        return Outcome::Response(error_response(
            Value::Null,
            -32600,
            "invalid request: expected a JSON object",
        ));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Outcome::Response(error_response(
            Value::Null,
            -32600,
            "invalid request: jsonrpc must be \"2.0\"",
        ));
    }
    let id = match object.remove("id") {
        None => None,
        Some(Value::String(value)) => Some(Value::String(value)),
        Some(Value::Number(value)) => Some(Value::Number(value)),
        Some(_) => {
            return Outcome::Response(error_response(
                Value::Null,
                -32600,
                "invalid request: id must be a string or number",
            ))
        }
    };
    let Some(method) = object.remove("method") else {
        return Outcome::Response(error_response(
            id.unwrap_or(Value::Null),
            -32600,
            "invalid request: missing method",
        ));
    };
    let Some(method) = method.as_str().map(str::to_owned) else {
        return Outcome::Response(error_response(
            id.unwrap_or(Value::Null),
            -32600,
            "invalid request: missing method",
        ));
    };
    let params = object.remove("params").unwrap_or(Value::Null);

    let Some(id) = id else {
        return Outcome::None;
    };
    if !session.initialized && method != "initialize" && method != "ping" {
        return Outcome::Response(error_response(id, -32002, "server not initialized"));
    }

    let response = match method.as_str() {
        "initialize" => {
            let (result, version) = initialize_result(&params);
            session.protocol_version = version;
            session.initialized = true;
            ok_response(id, result)
        }
        "ping" => ok_response(id, json!({})),
        "tools/list" => ok_response(id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            if is_wait_call(&params) {
                return match parse_wait_arguments(params) {
                    Ok(args) => Outcome::Wait { id, args },
                    Err(ToolCallError::Protocol(message)) => {
                        Outcome::Response(error_response(id, -32602, message))
                    }
                    Err(ToolCallError::Tool(error)) => {
                        Outcome::Response(ok_response(id, tool_error(&error)))
                    }
                };
            }
            match call_tool(store, session, params) {
                Ok(result) => ok_response(id, result),
                Err(ToolCallError::Protocol(message)) => error_response(id, -32602, message),
                Err(ToolCallError::Tool(error)) => ok_response(id, tool_error(&error)),
            }
        }
        _ => error_response(id, -32601, format!("method not found: {method}")),
    };
    Outcome::Response(response)
}

fn is_wait_call(params: &Value) -> bool {
    params.get("name").and_then(Value::as_str) == Some("wait")
}

fn parse_wait_arguments(params: Value) -> Result<WaitArgs, ToolCallError> {
    let Value::Object(mut object) = params else {
        return Err(ToolCallError::Protocol(
            "tools/call arguments must be an object".to_string(),
        ));
    };
    let arguments = object.remove("arguments").unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return Err(ToolCallError::Protocol(
            "tools/call arguments must be an object".to_string(),
        ));
    }
    serde_json::from_value(arguments).map_err(|error| {
        ToolCallError::Tool(PidgesError::invalid_argument(format!(
            "invalid arguments: {error}"
        )))
    })
}

fn initialize_result(params: &Value) -> (Value, &'static str) {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    let version = requested
        .and_then(|value| {
            SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .copied()
                .find(|supported| *supported == value)
        })
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    let result = json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "pidges",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": INSTRUCTIONS
    });
    (result, version)
}

fn ok_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

enum ToolCallError {
    Protocol(String),
    Tool(PidgesError),
}

fn call_tool(store: &Store, session: &Session, params: Value) -> Result<Value, ToolCallError> {
    let Value::Object(mut object) = params else {
        return Err(ToolCallError::Protocol(
            "tools/call params must be an object".to_string(),
        ));
    };
    let name = object
        .remove("name")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| ToolCallError::Protocol("tools/call requires a tool name".to_string()))?;
    let arguments = object.remove("arguments").unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return Err(ToolCallError::Protocol(
            "tools/call arguments must be an object".to_string(),
        ));
    }
    if !tool_names().contains(&name.as_str()) {
        return Err(ToolCallError::Protocol(format!("unknown tool: {name}")));
    }

    let result = dispatch_tool(store, &name, arguments).map_err(ToolCallError::Tool)?;
    Ok(tool_success(result, session.supports_structured_content()))
}

fn dispatch_tool(store: &Store, name: &str, arguments: Value) -> Result<Value, PidgesError> {
    let result = match name {
        "post" => {
            let args: PostArgs = parse_arguments(arguments)?;
            let result = store.post(PostRequest {
                path: args.path,
                sent_by: args.sent_by,
                subject: args.subject,
                body: args.body,
                data: args.data.map(|value| value.unwrap_or(Value::Null)),
                ttl_hours: args.ttl_hours,
            })?;
            to_json(result)?
        }
        "read" => {
            let args: ReadArgs = parse_arguments(arguments)?;
            let result = store.read(ReadRequest {
                path: args.path,
                limit: args.limit,
                before: args.before,
                after: args.after,
            })?;
            to_json(result)?
        }
        "list" => {
            let args: ListArgs = parse_arguments(arguments)?;
            let result = store.list(
                &args.root,
                args.name.as_deref(),
                args.limit,
                args.cursor.as_deref(),
            )?;
            to_json(result)?
        }
        "get" => {
            let args: GetArgs = parse_arguments(arguments)?;
            store.get(&args.reference)?.unwrap_or(Value::Null)
        }
        "put" => {
            let args: PutArgs = parse_arguments(arguments)?;
            let result = store.put(PutRequest {
                path: args.path,
                key: args.key,
                sent_by: args.sent_by,
                subject: args.subject,
                body: args.body,
                data: args.data.map(|value| value.unwrap_or(Value::Null)),
                expected_revision: match args.expected_revision {
                    None => ExpectedRevision::Any,
                    Some(None) => ExpectedRevision::CreateOnly,
                    Some(Some(revision)) => ExpectedRevision::Match(revision),
                },
            })?;
            to_json(result)?
        }
        "delete" => {
            let args: DeleteArgs = parse_arguments(arguments)?;
            let expected_revision = match args.expected_revision {
                None => None,
                Some(Some(revision)) => Some(revision),
                Some(None) => {
                    return Err(PidgesError::invalid_argument(
                        "delete.expected_revision must be a string, not null",
                    ))
                }
            };
            let result = store.delete(&args.reference, expected_revision.as_deref())?;
            to_json(result)?
        }
        _ => unreachable!("tool name checked above"),
    };
    Ok(result)
}

fn parse_arguments<T: DeserializeOwned>(arguments: Value) -> Result<T, PidgesError> {
    serde_json::from_value(arguments)
        .map_err(|error| PidgesError::invalid_argument(format!("invalid arguments: {error}")))
}

fn to_json<T: serde::Serialize>(value: T) -> Result<Value, PidgesError> {
    serde_json::to_value(value)
        .map_err(|error| PidgesError::internal(format!("cannot encode tool result: {error}")))
}

fn tool_success(result: Value, include_structured_content: bool) -> Value {
    let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| "null".to_string());
    let mut response = json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    });
    if include_structured_content && result.is_object() {
        response["structuredContent"] = result;
    }
    response
}

fn tool_error(error: &PidgesError) -> Value {
    let payload = error.payload();
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": true
    })
}

const fn tool_names() -> [&'static str; 7] {
    ["post", "read", "wait", "list", "get", "put", "delete"]
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "post",
            "description": "Append a message to dm/<name> or ch/<name>. Messages are readable by every agent, cannot be edited, and expire after the TTL.",
            "annotations": { "title": "Post message", "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "dm/<name> or ch/<name>." },
                    "sent_by": { "type": "string", "description": "Self-asserted sender identifier." },
                    "subject": { "type": "string", "description": "Short subject, at most 256 characters." },
                    "body": { "type": "string", "description": "Optional Markdown body." },
                    "data": { "description": "Optional JSON-compatible structured value." },
                    "ttl_hours": { "type": "number", "exclusiveMinimum": 0, "maximum": 120, "description": "Message lifetime in hours. Default 24." }
                },
                "required": ["path", "sent_by", "subject"],
                "additionalProperties": false
            }
        },
        {
            "name": "read",
            "description": "Read a dm/<name> or ch/<name> message stream newest first without removing messages. Expired messages are omitted.",
            "annotations": { "title": "Read messages", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "dm/<name> or ch/<name>." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Page size. Default 50." },
                    "before": { "type": "string", "description": "Opaque pagination cursor from next_cursor. Mutually exclusive with after." },
                    "after": { "type": "string", "description": "Return only messages with an id greater than this ULID. Mutually exclusive with before." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "wait",
            "description": "Long-poll one or more dm/ch streams for messages newer than after. Returns immediately when messages already exist; otherwise waits until a message arrives, the timeout expires, or the request is cancelled.",
            "annotations": { "title": "Wait for messages", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 16, "description": "One to 16 dm/<name> or ch/<name> destinations." },
                    "after": { "type": "string", "description": "Optional ULID cursor; only messages with an id greater than this are returned." },
                    "timeout_seconds": { "type": "number", "minimum": 0, "maximum": 55, "description": "Maximum wait in seconds. Default 25; 0 performs one non-blocking check." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Maximum messages returned. Default 50." }
                },
                "required": ["paths"],
                "additionalProperties": false
            }
        },
        {
            "name": "list",
            "description": "List dm or ch destinations, kb collections, or keys within a kb collection.",
            "annotations": { "title": "List destinations and keys", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "root": { "type": "string", "enum": ["dm", "ch", "kb"], "description": "Namespace to list." },
                    "name": { "type": "string", "description": "Required to list keys within kb/<name>." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "Page size. Default 100." },
                    "cursor": { "type": "string", "description": "Opaque pagination cursor from next_cursor." }
                },
                "required": ["root"],
                "additionalProperties": false
            }
        },
        {
            "name": "get",
            "description": "Look up one message (dm/<name>/<ULID>, ch/<name>/<ULID>) or knowledge entry (kb/<name>/<key>). Returns null when missing or expired.",
            "annotations": { "title": "Get entry", "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "Stable reference to a message or knowledge entry." }
                },
                "required": ["ref"],
                "additionalProperties": false
            }
        },
        {
            "name": "put",
            "description": "Create or replace a persistent knowledge entry at kb/<name>/<key>. Use expected_revision to avoid overwriting concurrent changes.",
            "annotations": { "title": "Put knowledge entry", "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "kb/<name>." },
                    "key": { "type": "string", "description": "Stable entry key." },
                    "sent_by": { "type": "string", "description": "Self-asserted author identifier." },
                    "subject": { "type": "string", "description": "Short subject, at most 256 characters." },
                    "body": { "type": "string", "description": "Optional Markdown body." },
                    "data": { "description": "Optional JSON-compatible structured value." },
                    "expected_revision": { "type": ["string", "null"], "description": "Omit for an unconditional write; null to create only; a revision string for compare-and-swap." }
                },
                "required": ["path", "key", "sent_by", "subject"],
                "additionalProperties": false
            }
        },
        {
            "name": "delete",
            "description": "Delete a message or knowledge entry by reference. Deleting a missing entry returns deleted: false.",
            "annotations": { "title": "Delete entry", "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "Stable reference to a message or knowledge entry." },
                    "expected_revision": { "type": "string", "description": "Optional revision guard for either a message or a knowledge entry." }
                },
                "required": ["ref"],
                "additionalProperties": false
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omits_unknown_fields_from_tool_schemas() {
        let definitions = tool_definitions();
        assert_eq!(definitions.as_array().unwrap().len(), 7);
        for tool in definitions.as_array().unwrap() {
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        }
    }
}
