//! RFC 3339 timestamps, the contract's only time format.

use std::time::SystemTime;

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// Format as RFC 3339 UTC with whole seconds, e.g. `2026-12-12T09:41:00Z`.
pub fn to_rfc3339(t: SystemTime) -> String {
    let dt = OffsetDateTime::from(t)
        .replace_nanosecond(0)
        .unwrap_or_else(|_| OffsetDateTime::from(t));
    dt.format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

pub fn now() -> String {
    to_rfc3339(SystemTime::now())
}

/// Parse an RFC 3339 timestamp produced by [`to_rfc3339`].
pub fn parse(s: &str) -> Option<SystemTime> {
    OffsetDateTime::parse(s, &Rfc3339)
        .ok()
        .map(SystemTime::from)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn formats_whole_seconds_utc() {
        let t = UNIX_EPOCH + Duration::from_millis(1_765_532_460_789);
        assert_eq!(super::to_rfc3339(t), "2025-12-12T09:41:00Z");
    }

    #[test]
    fn round_trips() {
        let s = super::now();
        assert_eq!(super::to_rfc3339(super::parse(&s).unwrap()), s);
    }
}
