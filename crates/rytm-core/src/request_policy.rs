use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Hard upper bound on honoured `Retry-After` delays (seconds).
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(120);

/// Parses an HTTP `Retry-After` header value (delta-seconds or HTTP-date per
/// RFC 9110 §10.2.3) relative to `now`, clamping delays to [`MAX_RETRY_AFTER`].
pub fn parse_retry_after(header_value: &str, now: SystemTime) -> Option<Duration> {
    let trimmed = header_value.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let secs = trimmed.parse::<u64>().ok()?;
        return Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER));
    }

    let target_unix_secs = parse_http_date_unix(trimmed)?;
    let target_time = if target_unix_secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(target_unix_secs as u64))?
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(target_unix_secs.unsigned_abs()))?
    };

    match target_time.duration_since(now) {
        Ok(delta) => Some(delta.min(MAX_RETRY_AFTER)),
        Err(_) => Some(Duration::ZERO),
    }
}

/// Extracts a normalized `host` or `host:port` key from an HTTP(S) URL.
pub fn cooldown_key_for_url(raw_url: &str) -> Option<String> {
    let after_scheme = raw_url.trim().split_once("://")?.1;
    let authority = after_scheme.split(['/', '?', '#']).next()?.trim();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if authority.is_empty() {
        None
    } else {
        Some(authority.to_ascii_lowercase())
    }
}

/// Per-host `Retry-After` cooldown tracker.
///
/// The internal mutex only guards `Instant` map reads/updates and is never held
/// across `.await` points.
#[derive(Debug, Default)]
pub struct HostCooldown {
    deadlines: Mutex<HashMap<String, Instant>>,
}

impl HostCooldown {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the remaining cooldown for `host`, or `None` when requests may
    /// proceed immediately.
    pub fn remaining(&self, host: &str) -> Option<Duration> {
        let key = normalize_host_key(host)?;
        let now = Instant::now();
        let mut map = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = *map.get(&key)?;
        match deadline.checked_duration_since(now) {
            Some(rem) if !rem.is_zero() => Some(rem),
            _ => {
                map.remove(&key);
                None
            }
        }
    }

    /// Records a cooldown deadline for `host`, capped at [`MAX_RETRY_AFTER`].
    pub fn record_retry_after(&self, host: &str, duration: Duration) {
        let Some(key) = normalize_host_key(host) else {
            return;
        };
        let clamped = duration.min(MAX_RETRY_AFTER);
        if clamped.is_zero() {
            return;
        }
        let now = Instant::now();
        let Some(new_deadline) = now.checked_add(clamped) else {
            return;
        };
        let mut map = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, &mut deadline| deadline > now);
        map.entry(key)
            .and_modify(|existing| {
                if new_deadline > *existing {
                    *existing = new_deadline;
                }
            })
            .or_insert(new_deadline);
    }
}

fn normalize_host_key(host: &str) -> Option<String> {
    let key = host.trim().to_ascii_lowercase();
    (!key.is_empty()).then_some(key)
}

fn parse_http_date_unix(raw: &str) -> Option<i64> {
    // 1) IMF-fixdate / RFC 1123: "Wed, 21 Oct 2015 07:28:00 GMT"
    // 2) RFC 850: "Wednesday, 21-Oct-15 07:28:00 GMT"
    if let Some((_, rest)) = raw.split_once(',') {
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() == 5 && parts[4].eq_ignore_ascii_case("GMT") {
            let day: u32 = parts[0].parse().ok()?;
            let month = parse_month(parts[1])?;
            let year: i64 = parts[2].parse().ok()?;
            let (hour, min, sec) = parse_hms(parts[3])?;
            return to_unix_secs(year, month, day, hour, min, sec);
        }
        if parts.len() == 3 && parts[2].eq_ignore_ascii_case("GMT") {
            let mut dmy = parts[0].split('-');
            let day: u32 = dmy.next()?.parse().ok()?;
            let month = parse_month(dmy.next()?)?;
            let yy: i64 = dmy.next()?.parse().ok()?;
            if dmy.next().is_some() {
                return None;
            }
            let year = if yy >= 70 { 1900 + yy } else { 2000 + yy };
            let (hour, min, sec) = parse_hms(parts[1])?;
            return to_unix_secs(year, month, day, hour, min, sec);
        }
        return None;
    }

    // 3) ANSI C asctime(): "Wed Oct 21 07:28:00 2015"
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() == 5 {
        let month = parse_month(parts[1])?;
        let day: u32 = parts[2].parse().ok()?;
        let (hour, min, sec) = parse_hms(parts[3])?;
        let year: i64 = parts[4].parse().ok()?;
        return to_unix_secs(year, month, day, hour, min, sec);
    }

    None
}

fn parse_month(m: &str) -> Option<u32> {
    match m.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn parse_hms(hms: &str) -> Option<(u32, u32, u32)> {
    let mut parts = hms.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some((h, m, s))
}

/// Howard Hinnant civil-from-days algorithm in reverse (Gregorian calendar).
fn to_unix_secs(year: i64, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1970 || year > 9999 {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_retry_after_handles_delta_and_http_dates() {
        let now = UNIX_EPOCH + Duration::from_secs(1_445_412_450); // 2015-10-21T07:27:30Z
        assert_eq!(parse_retry_after("7", now), Some(Duration::from_secs(7)));
        assert_eq!(parse_retry_after("999", now), Some(MAX_RETRY_AFTER));
        assert_eq!(parse_retry_after("0", now), Some(Duration::ZERO));
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT", now),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:27:00 GMT", now),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 08:28:00 GMT", now),
            Some(MAX_RETRY_AFTER)
        );
        assert_eq!(parse_retry_after("not-a-delay", now), None);
        assert_eq!(parse_retry_after("-5", now), None);
    }

    #[test]
    fn host_cooldown_tracks_and_caps_deadlines() {
        let cooldown = HostCooldown::new();
        assert!(cooldown.remaining("lrclib.net").is_none());

        cooldown.record_retry_after("LRCLIB.NET", Duration::from_secs(5));
        let rem = cooldown.remaining("lrclib.net").expect("cooldown active");
        assert!(rem <= Duration::from_secs(5) && rem > Duration::ZERO);

        cooldown.record_retry_after("lrclib.net", Duration::from_secs(999));
        let capped = cooldown.remaining("lrclib.net").expect("capped active");
        assert!(capped <= MAX_RETRY_AFTER);
    }
}
