use saphyr_parser::{Event, Parser, ScalarStyle};
use serde_json::{Map, Number, Value};

use crate::error::PidgesError;
use crate::limits::FRONT_MATTER_LIMIT;

const MAX_YAML_DEPTH: usize = 64;

pub struct FrontMatter {
    pub fields: Map<String, Value>,
    pub body: String,
}

pub struct MessageDoc<'a> {
    pub id: &'a str,
    pub sent_by: &'a str,
    pub sent_at: &'a str,
    pub subject: &'a str,
    pub expires_at: &'a str,
    pub data: Option<&'a Value>,
    pub body: &'a str,
}

pub struct KnowledgeDoc<'a> {
    pub key: &'a str,
    pub subject: &'a str,
    pub updated_by: &'a str,
    pub updated_at: &'a str,
    pub data: Option<&'a Value>,
    pub body: &'a str,
}

#[must_use]
pub fn render_message(doc: &MessageDoc<'_>) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    push_quoted_field(&mut out, "id", doc.id);
    push_quoted_field(&mut out, "sent_by", doc.sent_by);
    push_quoted_field(&mut out, "sent_at", doc.sent_at);
    push_quoted_field(&mut out, "subject", doc.subject);
    push_quoted_field(&mut out, "expires_at", doc.expires_at);
    push_data_field(&mut out, doc.data);
    finish_document(&mut out, doc.body);
    out
}

#[must_use]
pub fn render_knowledge(doc: &KnowledgeDoc<'_>) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    push_quoted_field(&mut out, "key", doc.key);
    push_quoted_field(&mut out, "subject", doc.subject);
    push_quoted_field(&mut out, "updated_by", doc.updated_by);
    push_quoted_field(&mut out, "updated_at", doc.updated_at);
    push_data_field(&mut out, doc.data);
    finish_document(&mut out, doc.body);
    out
}

fn push_quoted_field(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(": ");
    push_quoted(out, value);
    out.push('\n');
}

fn push_data_field(out: &mut String, data: Option<&Value>) {
    let Some(data) = data else {
        return;
    };
    match data {
        Value::Array(items) if !items.is_empty() => {
            out.push_str("data:\n");
            write_yaml_value(out, data, 2);
        }
        Value::Object(map) if !map.is_empty() => {
            out.push_str("data:\n");
            write_yaml_value(out, data, 2);
        }
        _ => {
            out.push_str("data: ");
            push_scalar(out, data);
            out.push('\n');
        }
    }
}

fn finish_document(out: &mut String, body: &str) {
    out.push_str("---\n");
    if !body.is_empty() {
        out.push('\n');
        out.push_str(body);
    }
}

fn push_quoted(out: &mut String, value: &str) {
    use std::fmt::Write as _;

    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            // YAML 1.2 forbids unescaped DEL and C1 control characters in a stream.
            ch if (ch as u32) < 0x20
                || (0x7f..=0x9f).contains(&(ch as u32))
                || (0xfffe..=0xffff).contains(&(ch as u32)) =>
            {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn push_scalar(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => {
            out.push_str(if *value { "true" } else { "false" });
        }
        Value::Number(value) => out.push_str(&value.to_string()),
        Value::String(value) => push_quoted(out, value),
        Value::Array(_) => out.push_str("[]"),
        Value::Object(_) => out.push_str("{}"),
    }
}

fn write_yaml_value(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::Array(items) if !items.is_empty() => {
            for item in items {
                out.extend(std::iter::repeat_n(' ', indent));
                out.push('-');
                write_yaml_child(out, item, indent + 2);
            }
        }
        Value::Object(map) if !map.is_empty() => {
            for (key, item) in map {
                out.extend(std::iter::repeat_n(' ', indent));
                push_quoted(out, key);
                out.push(':');
                write_yaml_child(out, item, indent + 2);
            }
        }
        _ => {
            out.extend(std::iter::repeat_n(' ', indent));
            push_scalar(out, value);
            out.push('\n');
        }
    }
}

fn write_yaml_child(out: &mut String, value: &Value, indent: usize) {
    let is_non_empty_container = match value {
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => false,
    };
    if is_non_empty_container {
        out.push('\n');
        write_yaml_value(out, value, indent);
    } else {
        out.push(' ');
        push_scalar(out, value);
        out.push('\n');
    }
}

/// Splits a Markdown document into YAML front matter and body.
pub fn parse_document(text: &str) -> Result<FrontMatter, PidgesError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first_line = text
        .split_inclusive('\n')
        .next()
        .ok_or_else(|| PidgesError::yaml("document is empty"))?;
    if first_line.trim_end_matches(['\r', '\n']).trim_end() != "---" {
        return Err(PidgesError::yaml(
            "document must start with a '---' front matter delimiter",
        ));
    }

    let front_start = first_line.len();
    let mut offset = front_start;
    for line in text[front_start..].split_inclusive('\n') {
        let marker = line.trim_end_matches(['\r', '\n']).trim_end();
        if marker == "---" || marker == "..." {
            let front = &text[front_start..offset];
            if front.len() > FRONT_MATTER_LIMIT {
                return Err(PidgesError::too_large(format!(
                    "front matter is {} bytes; the maximum is {FRONT_MATTER_LIMIT}",
                    front.len()
                )));
            }
            let raw_body = &text[offset + line.len()..];
            let body = raw_body
                .strip_prefix("\r\n")
                .or_else(|| raw_body.strip_prefix('\n'))
                .unwrap_or(raw_body)
                .to_string();
            return Ok(FrontMatter {
                fields: parse_mapping(front)?,
                body,
            });
        }
        offset += line.len();
    }

    Err(PidgesError::yaml(
        "document has no closing '---' front matter delimiter",
    ))
}

/// Strictly parses the YAML 1.2 subset used by front matter into JSON-compatible values.
pub fn parse_mapping(yaml: &str) -> Result<Map<String, Value>, PidgesError> {
    let mut events = Vec::new();
    let mut documents = 0usize;
    for item in Parser::new_from_str(yaml) {
        let (event, _span) =
            item.map_err(|error| PidgesError::yaml(format!("invalid YAML: {error}")))?;
        match event {
            Event::Nothing | Event::StreamStart | Event::StreamEnd => {}
            Event::DocumentStart(_) => {
                documents += 1;
                events.push(Ev::DocStart);
            }
            Event::DocumentEnd => events.push(Ev::DocEnd),
            Event::Alias(_) => {
                return Err(PidgesError::yaml("YAML aliases are not supported"));
            }
            Event::Scalar(value, style, anchor, tag) => {
                if anchor != 0 {
                    return Err(PidgesError::yaml("YAML anchors are not supported"));
                }
                if tag.is_some() {
                    return Err(PidgesError::yaml("YAML tags are not supported"));
                }
                events.push(Ev::Scalar(
                    value.into_owned(),
                    matches!(style, ScalarStyle::Plain),
                ));
            }
            Event::SequenceStart(anchor, tag) => {
                if anchor != 0 {
                    return Err(PidgesError::yaml("YAML anchors are not supported"));
                }
                if tag.is_some() {
                    return Err(PidgesError::yaml("YAML tags are not supported"));
                }
                events.push(Ev::SeqStart);
            }
            Event::SequenceEnd => events.push(Ev::SeqEnd),
            Event::MappingStart(anchor, tag) => {
                if anchor != 0 {
                    return Err(PidgesError::yaml("YAML anchors are not supported"));
                }
                if tag.is_some() {
                    return Err(PidgesError::yaml("YAML tags are not supported"));
                }
                events.push(Ev::MapStart);
            }
            Event::MappingEnd => events.push(Ev::MapEnd),
        }
    }

    if documents != 1 {
        return Err(PidgesError::yaml(
            "front matter must contain exactly one YAML document",
        ));
    }

    let mut index = 0;
    while matches!(events.get(index), Some(Ev::DocStart)) {
        index += 1;
    }
    let value = parse_node(&events, &mut index, 0)?;
    while matches!(events.get(index), Some(Ev::DocEnd)) {
        index += 1;
    }
    if index != events.len() {
        return Err(PidgesError::yaml(
            "front matter contains unsupported trailing content",
        ));
    }
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(PidgesError::yaml(
            "front matter must be a YAML mapping at the top level",
        )),
    }
}

enum Ev {
    Scalar(String, bool),
    SeqStart,
    SeqEnd,
    MapStart,
    MapEnd,
    DocStart,
    DocEnd,
}

fn parse_node(events: &[Ev], index: &mut usize, depth: usize) -> Result<Value, PidgesError> {
    if depth > MAX_YAML_DEPTH {
        return Err(PidgesError::yaml(format!(
            "YAML nesting exceeds the maximum depth of {MAX_YAML_DEPTH}"
        )));
    }
    let Some(event) = events.get(*index) else {
        return Err(PidgesError::yaml("unexpected end of YAML"));
    };
    match event {
        Ev::Scalar(text, plain) => {
            *index += 1;
            resolve_scalar(text, *plain)
        }
        Ev::SeqStart => {
            *index += 1;
            let mut items = Vec::new();
            loop {
                match events.get(*index) {
                    Some(Ev::SeqEnd) => {
                        *index += 1;
                        break;
                    }
                    None => return Err(PidgesError::yaml("unterminated YAML sequence")),
                    _ => items.push(parse_node(events, index, depth + 1)?),
                }
            }
            Ok(Value::Array(items))
        }
        Ev::MapStart => {
            *index += 1;
            let mut map = Map::new();
            loop {
                match events.get(*index) {
                    Some(Ev::MapEnd) => {
                        *index += 1;
                        break;
                    }
                    None => return Err(PidgesError::yaml("unterminated YAML mapping")),
                    _ => {
                        let key = parse_node(events, index, depth + 1)?;
                        let Value::String(key) = key else {
                            return Err(PidgesError::yaml("YAML mapping keys must be strings"));
                        };
                        if map.contains_key(&key) {
                            return Err(PidgesError::yaml(format!(
                                "duplicate YAML mapping key {key:?}"
                            )));
                        }
                        let value = parse_node(events, index, depth + 1)?;
                        map.insert(key, value);
                    }
                }
            }
            Ok(Value::Object(map))
        }
        Ev::SeqEnd => Err(PidgesError::yaml("unexpected end of YAML sequence")),
        Ev::MapEnd => Err(PidgesError::yaml("unexpected end of YAML mapping")),
        Ev::DocStart | Ev::DocEnd => Err(PidgesError::yaml(
            "multiple YAML documents are not supported in front matter",
        )),
    }
}

fn resolve_scalar(text: &str, plain: bool) -> Result<Value, PidgesError> {
    if !plain {
        return Ok(Value::String(text.to_string()));
    }
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        _ => {}
    }

    if [".inf", "+.inf", "-.inf", ".nan"]
        .iter()
        .any(|value| text.eq_ignore_ascii_case(value))
    {
        return Err(PidgesError::invalid_data(format!(
            "non-finite YAML number {text:?} is not supported"
        )));
    }

    if let Some(value) = parse_integer(text)? {
        return Ok(value);
    }
    if let Some(value) = parse_float(text)? {
        return Ok(value);
    }
    Ok(Value::String(text.to_string()))
}

fn split_sign(text: &str) -> (bool, &str) {
    match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    }
}

fn parse_integer(text: &str) -> Result<Option<Value>, PidgesError> {
    let (negative, body) = split_sign(text);
    let signed = text.starts_with('-') || text.starts_with('+');
    let (digits, radix) = if let Some(hex) = body.strip_prefix("0x") {
        // YAML 1.2 Core Schema allows signs only for decimal integers.
        if signed {
            return Ok(None);
        }
        (hex, 16)
    } else if let Some(octal) = body.strip_prefix("0o") {
        if signed {
            return Ok(None);
        }
        (octal, 8)
    } else {
        (body, 10)
    };

    if digits.is_empty() {
        return Ok(None);
    }
    if radix == 10 {
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(None);
        }
    } else if radix == 16 {
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok(None);
        }
    } else if !digits.bytes().all(|byte| matches!(byte, b'0'..=b'7')) {
        return Ok(None);
    }

    let magnitude = u128::from_str_radix(digits, radix).map_err(|_| numeric_range_error(text))?;

    if negative {
        let value = i128::try_from(magnitude)
            .ok()
            .and_then(|magnitude| i64::try_from(-magnitude).ok())
            .ok_or_else(|| numeric_range_error(text))?;
        return Ok(Some(Value::Number(Number::from(value))));
    }

    let number = i64::try_from(magnitude)
        .ok()
        .map(Number::from)
        .or_else(|| u64::try_from(magnitude).ok().map(Number::from))
        .ok_or_else(|| numeric_range_error(text))?;
    Ok(Some(Value::Number(number)))
}

fn numeric_range_error(text: &str) -> PidgesError {
    PidgesError::invalid_data(format!(
        "YAML integer {text:?} is outside the supported JSON numeric range"
    ))
}

fn parse_float(text: &str) -> Result<Option<Value>, PidgesError> {
    let looks_float = (text.contains('.') || text.contains('e') || text.contains('E'))
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.' | b'e' | b'E'));
    if !looks_float {
        return Ok(None);
    }
    let Ok(value) = text.parse::<f64>() else {
        return Ok(None);
    };
    Number::from_f64(value)
        .map(|number| Some(Value::Number(number)))
        .ok_or_else(|| {
            PidgesError::invalid_data(format!("non-finite YAML number {text:?} is not supported"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_a_message() {
        let data = json!({
            "repository": "provider-data",
            "pull_request": 142,
            "review_requested": true,
            "nested": {"unicode": "héllo 世界", "null": null, "array": [1, 2.5, "yes"]},
            "ambiguous": ["yes", "null", "2026-11-27T09:00:00Z", "# comment", "- dash", "1e3"],
        });
        let text = render_message(&MessageDoc {
            id: "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            sent_by: "copilot",
            sent_at: "2026-11-27T09:00:00.000Z",
            subject: "Please review: \"API\" changes\nsecond line",
            expires_at: "2026-11-28T09:00:00.000Z",
            data: Some(&data),
            body: "# Body\n\nText with: colons, --- dashes, and unicode ✓",
        });
        let parsed = parse_document(&text).unwrap();
        assert_eq!(
            parsed.fields.get("subject").unwrap(),
            "Please review: \"API\" changes\nsecond line"
        );
        assert_eq!(parsed.fields.get("data").unwrap(), &data);
        assert_eq!(
            parsed.body,
            "# Body\n\nText with: colons, --- dashes, and unicode ✓"
        );
    }

    #[test]
    fn round_trips_knowledge_documents() {
        let data = json!({"java_version": 25});
        let text = render_knowledge(&KnowledgeDoc {
            key: "gradle-conventions",
            subject: "Gradle conventions",
            updated_by: "claude-code",
            updated_at: "2026-11-27T09:00:00.000Z",
            data: Some(&data),
            body: "Use the Gradle wrapper for builds.\n",
        });
        let parsed = parse_document(&text).unwrap();
        assert_eq!(parsed.fields.get("key").unwrap(), "gradle-conventions");
        assert_eq!(parsed.fields.get("data").unwrap(), &data);
        assert_eq!(parsed.body, "Use the Gradle wrapper for builds.\n");
    }

    #[test]
    fn round_trips_scalar_and_empty_data() {
        for data in [
            json!(null),
            json!(true),
            json!(42),
            json!("a: b"),
            json!([]),
            json!({}),
        ] {
            let text = render_knowledge(&KnowledgeDoc {
                key: "k",
                subject: "s",
                updated_by: "a",
                updated_at: "2026-11-27T09:00:00.000Z",
                data: Some(&data),
                body: "",
            });
            let parsed = parse_document(&text).unwrap();
            assert_eq!(parsed.fields.get("data").unwrap(), &data, "{text}");
        }
    }

    #[test]
    fn rejects_duplicate_keys() {
        assert!(parse_mapping("a: 1\na: 2\n").is_err());
    }

    #[test]
    fn rejects_aliases_anchors_and_tags() {
        assert!(parse_mapping("a: &x 1\nb: 2\n").is_err());
        assert!(parse_mapping("a: &x 1\nb: *x\n").is_err());
        assert!(parse_mapping("a: !!str 1\n").is_err());
    }

    #[test]
    fn rejects_non_string_keys() {
        assert!(parse_mapping("true: 1\n").is_err());
        assert!(parse_mapping("1: value\n").is_err());
        assert!(parse_mapping("null: value\n").is_err());
    }

    #[test]
    fn rejects_non_finite_numbers() {
        assert!(parse_mapping("a: .inf\n").is_err());
        assert!(parse_mapping("a: -.inf\n").is_err());
        assert!(parse_mapping("a: .nan\n").is_err());
    }

    #[test]
    fn rejects_deep_nesting() {
        let deep = format!("a: {}{}\n", "[".repeat(80), "]".repeat(80));
        assert!(parse_mapping(&deep).is_err());
    }

    #[test]
    fn resolves_yaml_12_scalars() {
        let map = parse_mapping(
            "plain: yes\nnullish: ~\nhex: 0x10\noctal: 0o17\nfloat: 1e3\nquoted: \"true\"\ntime: 2026-11-27T09:00:00Z\n",
        )
        .unwrap();
        assert_eq!(map["plain"], json!("yes"));
        assert_eq!(map["nullish"], json!(null));
        assert_eq!(map["hex"], json!(16));
        assert_eq!(map["octal"], json!(15));
        assert_eq!(map["float"], json!(1000.0));
        assert_eq!(map["quoted"], json!("true"));
        assert_eq!(map["time"], json!("2026-11-27T09:00:00Z"));
    }

    #[test]
    fn rejects_malformed_documents() {
        assert!(parse_document("no front matter").is_err());
        assert!(parse_document("---\na: 1\n").is_err());
        assert!(parse_document("---\na: [\n---\nbody").is_err());
    }

    #[test]
    fn escapes_yaml_forbidden_control_characters() {
        let data = json!({"del": "a\u{7f}b", "c1": "x\u{85}y", "control": "\u{1}"});
        let text = render_knowledge(&KnowledgeDoc {
            key: "k",
            subject: "s",
            updated_by: "a",
            updated_at: "2026-11-27T09:00:00.000Z",
            data: Some(&data),
            body: "",
        });
        assert!(text.contains("\\u007f"));
        assert!(text.contains("\\u0085"));
        assert!(text.contains("\\u0001"));
        let parsed = parse_document(&text).unwrap();
        assert_eq!(parsed.fields.get("data").unwrap(), &data);
    }

    #[test]
    fn quotes_ambiguous_identifier_fields() {
        let text = render_message(&MessageDoc {
            id: "0",
            sent_by: "true",
            sent_at: "2026-11-27T09:00:00.000Z",
            subject: "Non-character \u{ffff}",
            expires_at: "2026-11-28T09:00:00.000Z",
            data: None,
            body: "",
        });
        let parsed = parse_document(&text).unwrap();
        assert_eq!(parsed.fields.get("id").unwrap(), "0");
        assert_eq!(parsed.fields.get("sent_by").unwrap(), "true");
        assert_eq!(
            parsed.fields.get("subject").unwrap(),
            "Non-character \u{ffff}"
        );

        let text = render_knowledge(&KnowledgeDoc {
            key: "null",
            subject: "Ambiguous",
            updated_by: "0",
            updated_at: "2026-11-27T09:00:00.000Z",
            data: Some(&json!({"non_character": "\u{fffe}"})),
            body: "",
        });
        let parsed = parse_document(&text).unwrap();
        assert_eq!(parsed.fields.get("key").unwrap(), "null");
        assert_eq!(parsed.fields.get("updated_by").unwrap(), "0");
        assert_eq!(
            parsed.fields.get("data").unwrap(),
            &json!({"non_character": "\u{fffe}"})
        );
    }

    #[test]
    fn handles_numeric_boundaries() {
        let map = parse_mapping(
            "min: -9223372036854775808\nmax: 18446744073709551615\nplus: +42\nsigned_hex: -0x10\nsigned_octal: +0o7\n",
        )
        .unwrap();
        assert_eq!(map["min"], json!(i64::MIN));
        assert_eq!(map["max"], json!(u64::MAX));
        assert_eq!(map["plus"], json!(42));
        assert_eq!(map["signed_hex"], json!("-0x10"));
        assert_eq!(map["signed_octal"], json!("+0o7"));
        assert!(parse_mapping("big: 18446744073709551616\n").is_err());
        assert!(parse_mapping("small: -9223372036854775809\n").is_err());
    }

    #[test]
    fn normalises_absent_and_empty_bodies() {
        let parsed = parse_document("---\na: 1\n---\n").unwrap();
        assert_eq!(parsed.body, "");
        let parsed = parse_document("---\na: 1\n---\n\nbody").unwrap();
        assert_eq!(parsed.body, "body");
    }
}
