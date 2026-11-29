use ulid::Ulid;

use crate::error::PidgesError;
use crate::limits::MAX_NAME_LEN;

/// Validates destination names, keys, and `sent_by` identifiers.
pub fn validate_name(field: &str, value: &str) -> Result<(), PidgesError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return Err(PidgesError::invalid_name(format!(
            "{field} must not be empty"
        )));
    }
    if bytes.len() > MAX_NAME_LEN {
        return Err(PidgesError::invalid_name(format!(
            "{field} is {} characters; the maximum is {MAX_NAME_LEN}",
            bytes.len()
        )));
    }
    for (index, byte) in bytes.iter().enumerate() {
        let valid = if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            true
        } else if *byte == b'-' {
            index != 0 && index + 1 != bytes.len() && bytes[index - 1] != b'-'
        } else {
            false
        };
        if !valid {
            return Err(PidgesError::invalid_name(format!(
                "{field} must match ^[a-z0-9]+(?:-[a-z0-9]+)*$ with a maximum of \
                 {MAX_NAME_LEN} characters; got {value:?}"
            )));
        }
    }
    if is_windows_reserved(value) {
        return Err(PidgesError::invalid_name(format!(
            "{field} is a reserved Windows device name: {value:?}"
        )));
    }
    Ok(())
}

fn is_windows_reserved(value: &str) -> bool {
    if matches!(value, "con" | "prn" | "aux" | "nul") {
        return true;
    }
    for prefix in ["com", "lpt"] {
        if let Some(suffix) = value.strip_prefix(prefix) {
            if suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9') {
                return true;
            }
        }
    }
    false
}

/// Parses `dm/<name>` or `ch/<name>`.
pub fn parse_stream_path(path: &str) -> Result<(&'static str, String), PidgesError> {
    let Some((root, name)) = path.split_once('/') else {
        return Err(PidgesError::invalid_path(
            "message paths must be exactly dm/<name> or ch/<name>",
        ));
    };
    if name.contains('/') {
        return Err(PidgesError::invalid_path(
            "message paths must be exactly dm/<name> or ch/<name>",
        ));
    }
    let root = match root {
        "dm" => "dm",
        "ch" => "ch",
        "kb" => {
            return Err(PidgesError::invalid_path(
                "post, read and wait operate on dm/<name> or ch/<name>, not kb",
            ))
        }
        _ => return Err(PidgesError::invalid_path("path root must be dm or ch")),
    };
    validate_name("destination name", name)?;
    Ok((root, name.to_string()))
}

/// Parses `kb/<name>`.
pub fn parse_kb_path(path: &str) -> Result<String, PidgesError> {
    let Some((root, name)) = path.split_once('/') else {
        return Err(PidgesError::invalid_path(
            "knowledge paths must be exactly kb/<name>",
        ));
    };
    if root != "kb" || name.contains('/') {
        return Err(PidgesError::invalid_path(
            "knowledge paths must be exactly kb/<name>",
        ));
    }
    validate_name("knowledge destination name", name)?;
    Ok(name.to_string())
}

pub enum Reference {
    Stream {
        root: &'static str,
        name: String,
        id: String,
    },
    Knowledge {
        name: String,
        key: String,
    },
}

/// Parses `dm/<name>/<ULID>`, `ch/<name>/<ULID>`, or `kb/<name>/<key>`.
pub fn parse_reference(reference: &str) -> Result<Reference, PidgesError> {
    let Some((root, rest)) = reference.split_once('/') else {
        return Err(PidgesError::invalid_path(
            "references must be <root>/<name>/<id-or-key>",
        ));
    };
    let Some((name, tail)) = rest.split_once('/') else {
        return Err(PidgesError::invalid_path(
            "references must be <root>/<name>/<id-or-key>",
        ));
    };
    if tail.contains('/') {
        return Err(PidgesError::invalid_path(
            "references must be <root>/<name>/<id-or-key>",
        ));
    }
    match root {
        "dm" | "ch" => {
            validate_name("destination name", name)?;
            let id = canonical_ulid(tail)?;
            Ok(Reference::Stream {
                root: if root == "dm" { "dm" } else { "ch" },
                name: name.to_string(),
                id,
            })
        }
        "kb" => {
            validate_name("knowledge destination name", name)?;
            validate_name("knowledge key", tail)?;
            Ok(Reference::Knowledge {
                name: name.to_string(),
                key: tail.to_string(),
            })
        }
        _ => Err(PidgesError::invalid_path(
            "reference root must be dm, ch, or kb",
        )),
    }
}

pub fn canonical_ulid(value: &str) -> Result<String, PidgesError> {
    let ulid = Ulid::from_string(value)
        .map_err(|error| PidgesError::invalid_path(format!("invalid ULID {value:?}: {error}")))?;
    Ok(ulid.to_string().to_ascii_uppercase())
}

/// Extracts the canonical ULID from a `{ULID}-{slug}.md` filename.
#[must_use]
pub fn filename_ulid(filename: &str) -> Option<String> {
    let stem = filename.strip_suffix(".md")?;
    if stem.len() < 26 || !stem.is_char_boundary(26) {
        return None;
    }
    let (prefix, rest) = stem.split_at(26);
    if !prefix.is_ascii() {
        return None;
    }
    if !rest.is_empty() && !rest.starts_with('-') {
        return None;
    }
    let ulid = Ulid::from_string(prefix).ok()?;
    Some(ulid.to_string().to_ascii_uppercase())
}

#[must_use]
pub fn slugify(subject: &str) -> String {
    let ascii = deunicode::deunicode(subject).to_ascii_lowercase();
    let mut slug = String::with_capacity(ascii.len());
    let mut pending_dash = false;
    for ch in ascii.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch);
        } else {
            pending_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let truncated = if slug.len() > 64 { &slug[..64] } else { slug };
    let truncated = truncated.trim_matches('-');
    if truncated.is_empty() {
        "message".to_string()
    } else {
        truncated.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_names() {
        for name in ["a", "claude-code", "a1-b2-c3", "0", &"a".repeat(64)] {
            validate_name("name", name).unwrap();
        }
    }

    #[test]
    fn rejects_invalid_names() {
        for name in [
            "",
            "-a",
            "a-",
            "a--b",
            "A",
            "a_b",
            "a/b",
            "a b",
            "é",
            "con",
            "aux",
            "com1",
            "lpt9",
            &"a".repeat(65),
        ] {
            assert!(validate_name("name", name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn parses_paths_strictly() {
        assert!(parse_stream_path("ch/architecture").is_ok());
        assert!(parse_stream_path("dm/copilot").is_ok());
        for path in ["kb/java", "ch/a/b", "ch/", "/ch/a", "ch", "xx/a"] {
            assert!(parse_stream_path(path).is_err(), "{path:?}");
        }
        assert!(parse_kb_path("kb/java").is_ok());
        for path in ["ch/java", "kb/a/b", "kb"] {
            assert!(parse_kb_path(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn slugifies_subjects() {
        assert_eq!(slugify("Hello, World!"), "hello-world");
        assert_eq!(slugify("  ---  "), "message");
        assert_eq!(slugify("Café API"), "cafe-api");
        assert_eq!(slugify(&"a".repeat(100)), "a".repeat(64));
        assert_eq!(slugify("Module Boundaries v2"), "module-boundaries-v2");
    }

    #[test]
    fn round_trips_references() {
        match parse_reference("ch/architecture/01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap() {
            Reference::Stream { root, name, id } => {
                assert_eq!(root, "ch");
                assert_eq!(name, "architecture");
                assert_eq!(id, "01ARZ3NDEKTSV4RRFFQ69G5FAV");
            }
            Reference::Knowledge { .. } => panic!("expected stream reference"),
        }
        assert!(matches!(
            parse_reference("kb/java/gradle-conventions").unwrap(),
            Reference::Knowledge { .. }
        ));
        assert!(parse_reference("kb/java").is_err());
        assert!(parse_reference("ch/a/not-a-ulid").is_err());
    }

    #[test]
    fn ignores_non_ascii_filenames() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        let mut straddling = "a".repeat(25);
        straddling.push('é');
        straddling.push_str(".md");
        assert!(filename_ulid(&straddling).is_none());
        assert!(filename_ulid(&format!("{id}-é.md")).is_some());
    }

    #[test]
    fn extracts_ulids_from_filenames() {
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        assert_eq!(
            filename_ulid(&format!("{id}-hello.md")).as_deref(),
            Some(id)
        );
        assert_eq!(filename_ulid(&format!("{id}.md")).as_deref(), Some(id));
        assert!(filename_ulid("hello.md").is_none());
        assert!(filename_ulid(&format!("{id}-hello.tmp")).is_none());
        assert!(filename_ulid(&format!("{id}x-hello.md")).is_none());
    }
}
