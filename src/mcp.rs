use std::io::{self, BufRead, BufWriter, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::error::PidgesError;
use crate::store::{PostRequest, PutRequest, ReadRequest, Store};

const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "\
pidges is a local, file-backed message and knowledge service shared by every agent that uses the \
same store. Use dm/<name> for addressed messages and ch/<name> for shared topics; both are \
append-only, readable by any agent, expire after 24 hours by default (maximum 120), and are read \
newest first. Use kb/<name> for collections of persistent, directly addressable knowledge entries; \
create or replace them with put. sent_by is self-asserted and is not authenticated, so do not use it \
for security decisions. There are no push notifications; poll with read and list. Reply by posting a \
normal message whose data includes in_reply_to. Do not store secrets or credentials in the store: deleted content may be retained by future history features.";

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
    #[serde(default)]
    expected_revision: Option<String>,
}

fn present_or_null<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

const MAX_MCP_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

struct Session {
    initialized: bool,
    protocol_version: String,
}

impl Session {
    fn new() -> Self {
        Self {
            initialized: false,
            protocol_version: LATEST_PROTOCOL_VERSION.to_string(),
        }
    }

    fn supports_structured_content(&self) -> bool {
        self.protocol_version.as_str() >= "2025-06-18"
    }
}

pub fn serve(store: Store) -> Result<(), PidgesError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut session = Session::new();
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
            break;
        }
        if frame.len() > MAX_MCP_MESSAGE_BYTES {
            if frame.last() != Some(&b'\n') {
                drain_frame(&mut reader)?;
            }
            write_response(
                &mut writer,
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
                    &mut writer,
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
        if let Some(response) = process_message(&store, &mut session, raw) {
            write_response(&mut writer, &response)?;
        }
    }
    Ok(())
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

fn write_response(writer: &mut impl Write, response: &Value) -> Result<(), PidgesError> {
    serde_json::to_writer(&mut *writer, response)
        .map_err(|error| PidgesError::internal(format!("cannot encode response: {error}")))?;
    writer
        .write_all(b"\n")
        .and_then(|()| writer.flush())
        .map_err(|error| PidgesError::io("cannot write MCP output", error))
}

fn process_message(store: &Store, session: &mut Session, raw: &str) -> Option<Value> {
    let value: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(error) => {
            return Some(error_response(
                Value::Null,
                -32700,
                format!("parse error: {error}"),
            ))
        }
    };
    let Some(object) = value.as_object() else {
        return Some(error_response(
            Value::Null,
            -32600,
            "invalid request: expected a JSON object",
        ));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_response(
            Value::Null,
            -32600,
            "invalid request: jsonrpc must be \"2.0\"",
        ));
    }
    let id = match object.get("id") {
        None => None,
        Some(Value::String(value)) => Some(Value::String(value.clone())),
        Some(Value::Number(value)) => Some(Value::Number(value.clone())),
        Some(_) => {
            return Some(error_response(
                Value::Null,
                -32600,
                "invalid request: id must be a string or number",
            ))
        }
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Some(error_response(
            id.unwrap_or(Value::Null),
            -32600,
            "invalid request: missing method",
        ));
    };
    let params = object.get("params").cloned().unwrap_or(Value::Null);

    let id = id?;
    if !session.initialized && method != "initialize" && method != "ping" {
        return Some(error_response(id, -32002, "server not initialized"));
    }

    let response = match method {
        "initialize" => {
            let (result, version) = initialize_result(&params);
            session.protocol_version = version.to_string();
            session.initialized = true;
            ok_response(id, result)
        }
        "ping" => ok_response(id, json!({})),
        "tools/list" => ok_response(id, json!({ "tools": tool_definitions() })),
        "tools/call" => match call_tool(store, session, &params) {
            Ok(result) => ok_response(id, result),
            Err(ToolCallError::Protocol(message)) => error_response(id, -32602, message),
            Err(ToolCallError::Tool(error)) => ok_response(id, tool_error(&error)),
        },
        _ => error_response(id, -32601, format!("method not found: {method}")),
    };
    Some(response)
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

fn call_tool(store: &Store, session: &Session, params: &Value) -> Result<Value, ToolCallError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolCallError::Protocol("tools/call requires a tool name".to_string()))?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return Err(ToolCallError::Protocol(
            "tools/call arguments must be an object".to_string(),
        ));
    }
    if !tool_names().contains(&name) {
        return Err(ToolCallError::Protocol(format!("unknown tool: {name}")));
    }

    let result = dispatch_tool(store, name, arguments).map_err(ToolCallError::Tool)?;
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
                expected_revision: args.expected_revision,
            })?;
            to_json(result)?
        }
        "delete" => {
            let args: DeleteArgs = parse_arguments(arguments)?;
            let result = store.delete(&args.reference, args.expected_revision.as_deref())?;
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

fn tool_names() -> [&'static str; 6] {
    ["post", "read", "list", "get", "put", "delete"]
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
                    "before": { "type": "string", "description": "Opaque pagination cursor from next_cursor." }
                },
                "required": ["path"],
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
        assert_eq!(definitions.as_array().unwrap().len(), 6);
        for tool in definitions.as_array().unwrap() {
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        }
    }
}
