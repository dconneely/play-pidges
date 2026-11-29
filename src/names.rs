use crate::error::PidgesError;
use crate::limits;
use crate::limits::MAX_NAME_LEN;

pub fn validate_name(field: &str, value: &str) -> Result<(), PidgesError> {
    validate_component(field, value, MAX_NAME_LEN)?;
    if is_windows_reserved(value) {
        return Err(PidgesError::invalid_name(format!(
            "{field} is a reserved Windows device name: {value:?}"
        )));
    }
    Ok(())
}

pub fn validate_tag(value: &str) -> Result<(), PidgesError> {
    if value.len() > limits::MAX_TAG_LEN {
        return Err(PidgesError::invalid_name(format!(
            "tag is {} characters; the maximum is {}",
            value.len(),
            limits::MAX_TAG_LEN
        )));
    }
    let components = value.split('/').collect::<Vec<_>>();
    if components.len() > limits::MAX_TAG_DEPTH {
        return Err(PidgesError::invalid_name(format!(
            "tag has {} levels; the maximum is {}",
            components.len(),
            limits::MAX_TAG_DEPTH
        )));
    }
    for component in components {
        validate_component("tag component", component, limits::MAX_TAG_COMPONENT_LEN)?;
    }
    Ok(())
}

fn validate_component(field: &str, value: &str, maximum: usize) -> Result<(), PidgesError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return Err(PidgesError::invalid_name(format!(
            "{field} must not be empty"
        )));
    }
    if bytes.len() > maximum {
        return Err(PidgesError::invalid_name(format!(
            "{field} is {} characters; the maximum is {maximum}",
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
                 {maximum} characters; got {value:?}"
            )));
        }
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

pub fn memory_ref(collection: &str, key: &str) -> String {
    format!("{collection}/{key}")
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
    fn validates_tags_separately() {
        validate_tag("windows").unwrap();
        validate_tag("topic/git").unwrap();
        validate_tag("topic/git/pathspec").unwrap();
        validate_tag(&"a".repeat(32)).unwrap();
        assert!(validate_tag(&"a".repeat(33)).is_err());
        assert!(validate_tag("Windows").is_err());
        assert!(validate_tag("/git").is_err());
        assert!(validate_tag("git/").is_err());
        assert!(validate_tag("topic//git").is_err());
        assert!(validate_tag("topic/git/pathspec/deep").is_err());
        assert!(validate_tag("topic/Not-Lowercase").is_err());
        assert!(validate_tag(&format!(
            "{}/{}/{}",
            "a".repeat(21),
            "b".repeat(21),
            "c".repeat(21)
        ))
        .is_err());
        validate_tag(&format!(
            "{}/{}/{}",
            "a".repeat(21),
            "b".repeat(21),
            "c".repeat(20)
        ))
        .unwrap();
    }

    #[test]
    fn builds_refs() {
        assert_eq!(
            memory_ref("repo-play-pidges", "git-pathspec"),
            "repo-play-pidges/git-pathspec"
        );
    }
}
