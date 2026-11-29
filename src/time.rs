use chrono::{DateTime, SecondsFormat, Utc};

use crate::error::PidgesError;

#[must_use]
pub fn format_time(value: &DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn parse_time(value: &str) -> Result<DateTime<Utc>, PidgesError> {
    DateTime::parse_from_rfc3339(value)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|error| PidgesError::yaml(format!("invalid timestamp {value:?}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_consistently() {
        let now = Utc::now();
        let text = format_time(&now);
        assert!(text.ends_with('Z'));
        assert_eq!(format_time(&parse_time(&text).unwrap()), text);
    }
}
