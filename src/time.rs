use std::time::{Duration, SystemTime};

use chrono::{DateTime, SecondsFormat, Utc};

use crate::error::PidgesError;
use crate::limits::{DEFAULT_TTL_HOURS, MAX_TTL_HOURS};

/// Samples the clock once, for use by both the timestamp and the ULID.
#[must_use]
pub fn sample_now() -> (DateTime<Utc>, SystemTime) {
    let system_time = SystemTime::now();
    (DateTime::<Utc>::from(system_time), system_time)
}

#[must_use]
pub fn format_time(value: &DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn parse_time(value: &str) -> Result<DateTime<Utc>, PidgesError> {
    DateTime::parse_from_rfc3339(value)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|error| PidgesError::yaml(format!("invalid timestamp {value:?}: {error}")))
}

pub fn ttl_duration(hours: Option<f64>) -> Result<Duration, PidgesError> {
    let hours = hours.unwrap_or(DEFAULT_TTL_HOURS);
    if !hours.is_finite() || hours <= 0.0 || hours > MAX_TTL_HOURS {
        return Err(PidgesError::invalid_ttl(format!(
            "ttl_hours must be greater than 0 and at most {MAX_TTL_HOURS}; got {hours}"
        )));
    }
    let duration = Duration::from_secs_f64(hours * 3600.0);
    if duration < Duration::from_millis(1) {
        return Err(PidgesError::invalid_ttl(
            "ttl_hours is too small; it must be at least 1 millisecond",
        ));
    }
    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ttls() {
        assert_eq!(ttl_duration(None).unwrap(), Duration::from_secs(24 * 3600));
        assert!(ttl_duration(Some(0.0)).is_err());
        assert!(ttl_duration(Some(-1.0)).is_err());
        assert!(ttl_duration(Some(120.5)).is_err());
        assert!(ttl_duration(Some(f64::NAN)).is_err());
        assert!(ttl_duration(Some(f64::INFINITY)).is_err());
        assert!(ttl_duration(Some(0.5)).is_ok());
    }

    #[test]
    fn formats_timestamps_consistently() {
        let (now, _) = sample_now();
        let text = format_time(&now);
        assert!(text.ends_with('Z'));
        assert_eq!(format_time(&parse_time(&text).unwrap()), text);
    }
}
