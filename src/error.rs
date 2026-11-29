use std::fmt;

use serde::Serialize;
use serde_json::{json, Value};

/// Machine-readable error codes returned by tool calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArgument,
    InvalidPath,
    InvalidName,
    InvalidTtl,
    InvalidData,
    TooLarge,
    StaleRevision,
    StorageError,
    GitError,
    YamlError,
    InternalError,
}

#[derive(Debug, Clone)]
pub struct PidgesError {
    pub code: ErrorCode,
    pub message: String,
}

impl PidgesError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }

    pub fn invalid_path(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidPath, message)
    }

    pub fn invalid_name(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidName, message)
    }

    pub fn invalid_ttl(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidTtl, message)
    }

    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidData, message)
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TooLarge, message)
    }

    pub fn stale_revision(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::StaleRevision, message)
    }

    pub fn storage(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::StorageError, message)
    }

    pub fn git(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::GitError, message)
    }

    pub fn yaml(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::YamlError, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, message)
    }

    #[must_use]
    pub fn io(context: &str, error: std::io::Error) -> Self {
        Self::storage(format!("{context}: {error}"))
    }

    #[must_use]
    pub fn payload(&self) -> Value {
        json!({
            "error": {
                "code": self.code,
                "message": self.message,
            }
        })
    }
}

impl fmt::Display for PidgesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for PidgesError {}
