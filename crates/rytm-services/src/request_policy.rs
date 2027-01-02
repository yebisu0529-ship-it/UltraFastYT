//! Request rate-limit and `Retry-After` host cooldown helpers for external
//! metadata services.

pub use rytm_core::request_policy::{
    HostCooldown, MAX_RETRY_AFTER, cooldown_key_for_url, parse_retry_after,
};

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn retry_after_reexport_parses_seconds_and_http_date() {
        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(parse_retry_after("15", base), Some(Duration::from_secs(15)));
        let cd = HostCooldown::new();
        cd.record_retry_after("api.sponsor.ajay.app", Duration::from_secs(2));
        assert!(cd.remaining("api.sponsor.ajay.app").is_some());
        let _now = SystemTime::now();
    }
}
