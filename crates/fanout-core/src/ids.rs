//! Identifier and timestamp helpers.

use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

/// New time-ordered identifier (UUID v7).
pub fn new_id() -> Uuid {
    Uuid::now_v7()
}

/// Current UTC time as RFC 3339, the storage format for every timestamp column.
pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::from("1970-01-01T00:00:00Z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_time_ordered() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert!(a < b, "v7 ids must sort by creation time");
        assert_eq!(a.get_version_num(), 7);
    }

    #[test]
    fn timestamps_are_rfc3339_utc() {
        let ts = now_rfc3339();
        let parsed = OffsetDateTime::parse(&ts, &Rfc3339).expect("parses");
        assert_eq!(parsed.offset(), time::UtcOffset::UTC);
    }
}
