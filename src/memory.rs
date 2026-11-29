use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PidgesError;
use crate::frontmatter::{self, FrontMatter};
use crate::limits;
use crate::names;
use crate::time;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Fact,
    Decision,
    Gotcha,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Decision => "decision",
            Self::Gotcha => "gotcha",
        }
    }

    pub fn parse(value: &str) -> Result<Self, PidgesError> {
        match value {
            "fact" => Ok(Self::Fact),
            "decision" => Ok(Self::Decision),
            "gotcha" => Ok(Self::Gotcha),
            _ => Err(PidgesError::invalid_data(format!(
                "kind must be fact, decision or gotcha; got {value:?}"
            ))),
        }
    }

    pub fn is_stale(self, updated_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        matches!(self, Self::Fact | Self::Gotcha)
            && (now - updated_at).num_days() >= limits::STALE_DAYS
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Active,
    Superseded,
    Deprecated,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Deprecated => "deprecated",
        }
    }

    pub fn parse(value: &str) -> Result<Self, PidgesError> {
        match value {
            "active" => Ok(Self::Active),
            "superseded" => Ok(Self::Superseded),
            "deprecated" => Ok(Self::Deprecated),
            _ => Err(PidgesError::yaml(format!(
                "status must be active, superseded or deprecated; got {value:?}"
            ))),
        }
    }
}

pub struct MemoryDoc<'a> {
    pub key: &'a str,
    pub subject: &'a str,
    pub kind: Kind,
    pub status: Status,
    pub tags: &'a [String],
    pub sources: &'a [String],
    pub data: Option<&'a Value>,
    pub updated_by: &'a str,
    pub updated_at: &'a str,
    pub supersedes: Option<&'a str>,
    pub superseded_by: Option<&'a str>,
    pub deprecated_reason: Option<&'a str>,
    pub body: &'a str,
}

#[must_use]
pub fn render(doc: &MemoryDoc<'_>) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    frontmatter::push_quoted_field(&mut out, "key", doc.key);
    frontmatter::push_quoted_field(&mut out, "subject", doc.subject);
    frontmatter::push_quoted_field(&mut out, "kind", doc.kind.as_str());
    frontmatter::push_quoted_field(&mut out, "status", doc.status.as_str());
    frontmatter::push_optional_quoted(&mut out, "supersedes", doc.supersedes);
    frontmatter::push_optional_quoted(&mut out, "superseded_by", doc.superseded_by);
    frontmatter::push_optional_quoted(&mut out, "deprecated_reason", doc.deprecated_reason);
    frontmatter::push_string_list(&mut out, "tags", doc.tags);
    frontmatter::push_string_list(&mut out, "sources", doc.sources);
    frontmatter::push_quoted_field(&mut out, "updated_by", doc.updated_by);
    frontmatter::push_quoted_field(&mut out, "updated_at", doc.updated_at);
    frontmatter::push_data_field(&mut out, doc.data);
    out.push_str("---\n");
    if !doc.body.is_empty() {
        out.push('\n');
        out.push_str(doc.body);
    }
    out
}

#[derive(Debug, Clone)]
pub struct MemoryContent {
    pub key: String,
    pub subject: String,
    pub kind: Kind,
    pub status: Status,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub data: Option<Value>,
    pub updated_by: String,
    pub updated_at: DateTime<Utc>,
    pub supersedes: Option<String>,
    pub superseded_by: Option<String>,
    pub deprecated_reason: Option<String>,
    pub body: String,
}

impl MemoryContent {
    pub fn parse(text: &str) -> Result<Self, PidgesError> {
        let FrontMatter { mut fields, body } = frontmatter::parse_document(text)?;
        let key = take_string(&mut fields, "key")?;
        names::validate_name("key", &key)?;
        let subject = take_string(&mut fields, "subject")?;
        limits::validate_subject(&subject)?;
        let kind = Kind::parse(&take_string(&mut fields, "kind")?)?;
        let status = Status::parse(&take_string(&mut fields, "status")?)?;
        let tags = take_string_list(&mut fields, "tags")?;
        validate_tags(&tags)?;
        let sources = take_string_list(&mut fields, "sources")?;
        limits::validate_sources(&sources)?;
        let data = fields.remove("data");
        if let Some(data) = &data {
            limits::validate_data(data)?;
        }
        let updated_by = take_string(&mut fields, "updated_by")?;
        names::validate_name("updated_by", &updated_by)?;
        let updated_at_text = take_string(&mut fields, "updated_at")?;
        let updated_at = time::parse_time(&updated_at_text)?;
        let supersedes = take_optional_string(&mut fields, "supersedes")?;
        if let Some(reference) = &supersedes {
            validate_ref("supersedes", reference)?;
        }
        let superseded_by = take_optional_string(&mut fields, "superseded_by")?;
        if let Some(reference) = &superseded_by {
            validate_ref("superseded_by", reference)?;
        }
        let deprecated_reason = take_optional_string(&mut fields, "deprecated_reason")?;
        if let Some(reason) = &deprecated_reason {
            limits::validate_deprecated_reason(reason)?;
        }
        match status {
            Status::Superseded if superseded_by.is_none() => {
                return Err(PidgesError::yaml(
                    "a superseded memory requires superseded_by",
                ));
            }
            Status::Active | Status::Deprecated if superseded_by.is_some() => {
                return Err(PidgesError::yaml(
                    "only a superseded memory may have superseded_by",
                ));
            }
            _ => {}
        }
        if status != Status::Deprecated && deprecated_reason.is_some() {
            return Err(PidgesError::yaml(
                "only a deprecated memory may have deprecated_reason",
            ));
        }
        limits::validate_body(&body)?;
        Ok(Self {
            key,
            subject,
            kind,
            status,
            tags,
            sources,
            data,
            updated_by,
            updated_at,
            supersedes,
            superseded_by,
            deprecated_reason,
            body,
        })
    }
}

fn validate_ref(field: &str, value: &str) -> Result<(), PidgesError> {
    let Some((collection, key)) = value.split_once('/') else {
        return Err(PidgesError::yaml(format!(
            "front matter field {field:?} must have the form <collection>/<key>"
        )));
    };
    if key.contains('/')
        || names::validate_name("collection", collection).is_err()
        || names::validate_name("key", key).is_err()
    {
        return Err(PidgesError::yaml(format!(
            "front matter field {field:?} must have the form <collection>/<key>; got {value:?}"
        )));
    }
    Ok(())
}

fn take_string(
    fields: &mut serde_json::Map<String, Value>,
    key: &str,
) -> Result<String, PidgesError> {
    match fields.remove(key) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(PidgesError::yaml(format!(
            "front matter field {key:?} must be a string"
        ))),
        None => Err(PidgesError::yaml(format!(
            "front matter is missing required field {key:?}"
        ))),
    }
}

fn take_optional_string(
    fields: &mut serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, PidgesError> {
    match fields.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(PidgesError::yaml(format!(
            "front matter field {key:?} must be a string"
        ))),
    }
}

fn take_string_list(
    fields: &mut serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, PidgesError> {
    let Some(value) = fields.remove(key) else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = value else {
        return Err(PidgesError::yaml(format!(
            "front matter field {key:?} must be an array of strings"
        )));
    };
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        let Value::String(item) = item else {
            return Err(PidgesError::yaml(format!(
                "front matter field {key:?} must be an array of strings"
            )));
        };
        values.push(item);
    }
    Ok(values)
}

pub fn validate_tags(tags: &[String]) -> Result<(), PidgesError> {
    if tags.len() > limits::MAX_TAGS {
        return Err(PidgesError::too_large(format!(
            "tags has {} entries; the maximum is {}",
            tags.len(),
            limits::MAX_TAGS
        )));
    }
    for tag in tags {
        names::validate_tag(tag)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryRecord {
    #[serde(rename = "ref")]
    pub reference: String,
    pub collection: String,
    pub key: String,
    pub subject: String,
    pub kind: String,
    pub status: String,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    pub updated_by: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated_reason: Option<String>,
    pub body: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemorySummary {
    #[serde(rename = "ref")]
    pub reference: String,
    pub collection: String,
    pub key: String,
    pub subject: String,
    pub kind: String,
    pub status: String,
    pub updated_at: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecallItem {
    #[serde(rename = "ref")]
    pub reference: String,
    pub collection: String,
    pub key: String,
    pub kind: String,
    pub status: String,
    pub subject: String,
    pub snippet: String,
    pub tags: Vec<String>,
    pub sources: Vec<String>,
    pub updated_by: String,
    pub updated_at: String,
    pub stale: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(extra: &str) -> String {
        format!(
            "---
key: \"one\"
subject: \"Subject\"
kind: \"fact\"
status: \"active\"
{extra}updated_by: \"test-agent\"
updated_at: \"2026-11-29T09:00:00.000Z\"
---

Body
"
        )
    }

    #[test]
    fn rejects_inconsistent_lifecycle_metadata() {
        assert!(MemoryContent::parse(&document("")).is_ok());
        assert!(MemoryContent::parse(&document("superseded_by: \"repo-x/two\"\n")).is_err());
        assert!(MemoryContent::parse(&document("deprecated_reason: \"old\"\n")).is_err());
        assert!(MemoryContent::parse(&document("supersedes: \"not-a-ref\"\n")).is_err());
        assert!(MemoryContent::parse(&document("supersedes: \"Bad/ref\"\n")).is_err());

        let superseded = document("").replace("status: \"active\"", "status: \"superseded\"");
        assert!(MemoryContent::parse(&superseded).is_err());
        let superseded = document("superseded_by: \"repo-x/two\"\n")
            .replace("status: \"active\"", "status: \"superseded\"");
        assert!(MemoryContent::parse(&superseded).is_ok());
    }
}
