use serde_json::Value;

use crate::error::PidgesError;

pub const MAX_NAME_LEN: usize = 64;
pub const MAX_TAG_LEN: usize = 64;
pub const MAX_TAG_COMPONENT_LEN: usize = 32;
pub const MAX_TAG_DEPTH: usize = 3;
pub const MAX_TAGS: usize = 8;
pub const MAX_SOURCES: usize = 20;
pub const MAX_SOURCE_LEN: usize = 512;
pub const MAX_SUBJECT_CHARS: usize = 256;
pub const MAX_DEPRECATED_REASON_CHARS: usize = 256;
pub const BODY_LIMIT: usize = 256 * 1024;
pub const DATA_BYTE_LIMIT: usize = 64 * 1024;
pub const DATA_DEPTH_LIMIT: usize = 32;
pub const FRONT_MATTER_LIMIT: usize = 128 * 1024;
pub const FILE_SIZE_LIMIT: usize = 512 * 1024;
pub const DEFAULT_LIST_LIMIT: usize = 50;
pub const MAX_LIST_LIMIT: usize = 200;
pub const DEFAULT_RECALL_LIMIT: usize = 10;
pub const MAX_RECALL_LIMIT: usize = 50;
pub const DEFAULT_RECALL_CHARS: usize = 4000;
pub const MAX_RECALL_CHARS: usize = 32000;
pub const STALE_DAYS: i64 = 90;

pub fn validate_subject(subject: &str) -> Result<(), PidgesError> {
    if subject.trim().is_empty() {
        return Err(PidgesError::invalid_argument("subject must not be empty"));
    }
    let chars = subject.chars().count();
    if chars > MAX_SUBJECT_CHARS {
        return Err(PidgesError::too_large(format!(
            "subject is {chars} characters; the maximum is {MAX_SUBJECT_CHARS}"
        )));
    }
    Ok(())
}

pub fn validate_body(body: &str) -> Result<(), PidgesError> {
    if body.len() > BODY_LIMIT {
        return Err(PidgesError::too_large(format!(
            "body is {} bytes; the maximum is {BODY_LIMIT} bytes",
            body.len()
        )));
    }
    Ok(())
}

pub fn validate_deprecated_reason(reason: &str) -> Result<(), PidgesError> {
    let chars = reason.chars().count();
    if chars > MAX_DEPRECATED_REASON_CHARS {
        return Err(PidgesError::too_large(format!(
            "deprecated reason is {chars} characters; the maximum is {MAX_DEPRECATED_REASON_CHARS}"
        )));
    }
    Ok(())
}

pub fn validate_sources(sources: &[String]) -> Result<(), PidgesError> {
    if sources.len() > MAX_SOURCES {
        return Err(PidgesError::too_large(format!(
            "sources has {} entries; the maximum is {MAX_SOURCES}",
            sources.len()
        )));
    }
    for source in sources {
        if source.chars().count() > MAX_SOURCE_LEN {
            return Err(PidgesError::too_large(format!(
                "a source is longer than {MAX_SOURCE_LEN} characters"
            )));
        }
    }
    Ok(())
}

pub fn validate_data(value: &Value) -> Result<(), PidgesError> {
    let depth = data_depth(value, 0);
    if depth > DATA_DEPTH_LIMIT {
        return Err(PidgesError::invalid_data(format!(
            "data nesting depth is {depth}; the maximum is {DATA_DEPTH_LIMIT}"
        )));
    }
    let size = serde_json::to_vec(value)
        .map_err(|error| {
            PidgesError::invalid_data(format!("data is not JSON-compatible: {error}"))
        })?
        .len();
    if size > DATA_BYTE_LIMIT {
        return Err(PidgesError::too_large(format!(
            "data is {size} bytes serialised; the maximum is {DATA_BYTE_LIMIT}"
        )));
    }
    Ok(())
}

fn data_depth(value: &Value, level: usize) -> usize {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| data_depth(item, level + 1))
            .max()
            .unwrap_or(level + 1),
        Value::Object(map) => map
            .values()
            .map(|item| data_depth(item, level + 1))
            .max()
            .unwrap_or(level + 1),
        _ => level,
    }
}

pub fn page_limit(
    requested: Option<u64>,
    default: usize,
    maximum: usize,
) -> Result<usize, PidgesError> {
    let Some(value) = requested else {
        return Ok(default);
    };
    usize::try_from(value)
        .ok()
        .filter(|value| (1..=maximum).contains(value))
        .ok_or_else(|| {
            PidgesError::invalid_argument(format!("limit must be between 1 and {maximum}"))
        })
}

pub fn recall_chars(requested: Option<u64>) -> Result<usize, PidgesError> {
    let Some(value) = requested else {
        return Ok(DEFAULT_RECALL_CHARS);
    };
    usize::try_from(value)
        .ok()
        .filter(|value| (1..=MAX_RECALL_CHARS).contains(value))
        .ok_or_else(|| {
            PidgesError::invalid_argument(format!(
                "max_chars must be between 1 and {MAX_RECALL_CHARS}"
            ))
        })
}

pub fn validate_rendered_document(content: &str) -> Result<(), PidgesError> {
    if content.len() > FILE_SIZE_LIMIT {
        return Err(PidgesError::too_large(format!(
            "rendered document is {} bytes; the maximum is {FILE_SIZE_LIMIT}",
            content.len()
        )));
    }
    if let Some(front_len) = rendered_front_matter_len(content) {
        if front_len > FRONT_MATTER_LIMIT {
            return Err(PidgesError::too_large(format!(
                "rendered front matter is {front_len} bytes; the maximum is {FRONT_MATTER_LIMIT}"
            )));
        }
    }
    Ok(())
}

fn rendered_front_matter_len(content: &str) -> Option<usize> {
    let rest = content.strip_prefix("---\n")?;
    if rest.starts_with("---\n") {
        return Some(0);
    }
    rest.find("\n---\n").map(|index| index + 1)
}
