use serde_json::Value;

use crate::error::PidgesError;

use std::time::Duration;

pub const MAX_NAME_LEN: usize = 64;
pub const MAX_SUBJECT_CHARS: usize = 256;
pub const MESSAGE_BODY_LIMIT: usize = 64 * 1024;
pub const KB_BODY_LIMIT: usize = 256 * 1024;
pub const DATA_BYTE_LIMIT: usize = 64 * 1024;
pub const DATA_DEPTH_LIMIT: usize = 32;
pub const FRONT_MATTER_LIMIT: usize = 128 * 1024;
pub const FILE_SIZE_LIMIT: usize = 512 * 1024;
pub const DEFAULT_READ_LIMIT: usize = 50;
pub const MAX_READ_LIMIT: usize = 200;
pub const DEFAULT_LIST_LIMIT: usize = 100;
pub const MAX_LIST_LIMIT: usize = 1000;
pub const DEFAULT_WAIT_TIMEOUT_SECS: f64 = 25.0;
pub const MAX_WAIT_TIMEOUT_SECS: f64 = 55.0;
pub const MAX_WAIT_PATHS: usize = 16;
pub const DEFAULT_TTL_HOURS: f64 = 24.0;
pub const MAX_TTL_HOURS: f64 = 120.0;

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

pub fn validate_body(body: &str, limit: usize) -> Result<(), PidgesError> {
    if body.len() > limit {
        return Err(PidgesError::too_large(format!(
            "body is {} bytes; the maximum is {limit} bytes",
            body.len()
        )));
    }
    Ok(())
}

/// Validates that a value is JSON-compatible and within the configured data limits.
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
    match requested {
        None => Ok(default),
        Some(0) => Err(PidgesError::invalid_argument(format!(
            "limit must be between 1 and {maximum}"
        ))),
        Some(value) if value > maximum as u64 => Err(PidgesError::invalid_argument(format!(
            "limit must be between 1 and {maximum}"
        ))),
        Some(value) => usize::try_from(value).map_err(|_| {
            PidgesError::invalid_argument(format!("limit must be between 1 and {maximum}"))
        }),
    }
}

pub fn wait_timeout(requested: Option<f64>) -> Result<Duration, PidgesError> {
    let seconds = requested.unwrap_or(DEFAULT_WAIT_TIMEOUT_SECS);
    if !seconds.is_finite() || !(0.0..=MAX_WAIT_TIMEOUT_SECS).contains(&seconds) {
        return Err(PidgesError::invalid_argument(format!(
            "timeout_seconds must be between 0 and {MAX_WAIT_TIMEOUT_SECS}; got {seconds}"
        )));
    }
    Ok(Duration::from_secs_f64(seconds))
}

/// Checks a rendered Markdown document before it is published, so writes cannot
/// create files that later fail the reader's size limits.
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
