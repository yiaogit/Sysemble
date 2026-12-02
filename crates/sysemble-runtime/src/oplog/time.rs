//! UTC timestamp formatting and parsing without a date-time dependency.
//!
//! Operation-log timestamps are fixed-width UTC with millisecond precision
//! (`2026-12-01T00:00:00.000Z`), which also sorts lexicographically. The
//! `since` filter additionally accepts a date (`2026-12-01`) and a relative
//! duration (`90s`, `15m`, `2h`, `7d`).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MILLIS_PER_SECOND: i64 = 1_000;
const SECONDS_PER_DAY: i64 = 86_400;

/// Format a [`SystemTime`] as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn format_timestamp(time: SystemTime) -> String {
    let since_epoch = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let seconds = since_epoch.as_secs() as i64;
    let millis = since_epoch.subsec_millis();
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let second_of_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Parse a UTC timestamp in the formats accepted by `history.query --since`.
/// Date-only input means midnight UTC. Returns milliseconds since the epoch.
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if bytes.len() == 10 {
        return Some(epoch_millis(year, month, day, 0, 0, 0, 0));
    }
    if bytes.get(10) != Some(&b'T') {
        return None;
    }
    let hour: i64 = text.get(11..13)?.parse().ok()?;
    let minute: i64 = text.get(14..16)?.parse().ok()?;
    let second: i64 = text.get(17..19)?.parse().ok()?;
    if bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':') {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut millis = 0i64;
    let mut position = 19;
    if bytes.get(position) == Some(&b'.') {
        position += 1;
        let start = position;
        while bytes.get(position).is_some_and(u8::is_ascii_digit) {
            position += 1;
        }
        if position == start {
            return None;
        }
        let fraction = &text[start..position];
        let mut padded = fraction.chars().take(3).collect::<String>();
        while padded.len() < 3 {
            padded.push('0');
        }
        millis = padded.parse().ok()?;
    }
    if bytes.get(position) != Some(&b'Z') || position + 1 != bytes.len() {
        return None;
    }
    Some(epoch_millis(year, month, day, hour, minute, second, millis))
}

/// Parse a `--since` value into an absolute epoch-millisecond threshold.
///
/// `now_ms` is the current time in milliseconds; it is only used by the
/// relative forms.
pub fn parse_since(text: &str, now_ms: i64) -> Result<i64, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("empty --since value".to_string());
    }
    if let Some(parsed) = parse_timestamp(trimmed) {
        return Ok(parsed);
    }
    let Some(unit) = trimmed.chars().last() else {
        return Err(format!("cannot parse --since value {trimmed:?}"));
    };
    let multiplier = match unit {
        's' => 1_000,
        'm' => 60_000,
        'h' => 3_600_000,
        'd' => 86_400_000,
        _ => {
            return Err(format!(
                "cannot parse --since value {trimmed:?}; use a UTC timestamp, a date, or a duration such as 15m"
            ))
        }
    };
    let amount: i64 = trimmed[..trimmed.len() - unit.len_utf8()]
        .parse()
        .map_err(|_| format!("cannot parse --since value {trimmed:?}"))?;
    if amount < 0 {
        return Err(format!("cannot parse --since value {trimmed:?}"));
    }
    let delta = amount
        .checked_mul(multiplier)
        .ok_or_else(|| format!("--since value {trimmed:?} is too large"))?;
    Ok(now_ms.saturating_sub(delta))
}

/// Current time in milliseconds since the epoch.
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as i64
}

fn epoch_millis(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millis: i64,
) -> i64 {
    let days = days_from_civil(year, month, day);
    days * SECONDS_PER_DAY * MILLIS_PER_SECOND
        + hour * 3_600 * MILLIS_PER_SECOND
        + minute * 60 * MILLIS_PER_SECOND
        + second * MILLIS_PER_SECOND
        + millis
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    (year + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_instants() {
        assert_eq!(format_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        let time = UNIX_EPOCH + Duration::from_millis(1_798_761_600_123);
        assert_eq!(format_timestamp(time), "2027-01-01T00:00:00.123Z");
        let leap = UNIX_EPOCH + Duration::from_millis(1_709_164_800_000);
        assert_eq!(format_timestamp(leap), "2024-02-29T00:00:00.000Z");
    }

    #[test]
    fn parses_the_formats_it_formats() {
        for text in [
            "2026-12-01T00:00:00.000Z",
            "2026-12-01T00:00:00Z",
            "2026-12-01",
            "2024-02-29T12:34:56.789Z",
        ] {
            let millis = parse_timestamp(text).unwrap_or_else(|| panic!("{text}"));
            let round_trip = format_timestamp(UNIX_EPOCH + Duration::from_millis(millis as u64));
            if text.len() == 10 {
                assert_eq!(round_trip, format!("{text}T00:00:00.000Z"));
            } else {
                let expected = if text.ends_with(":00Z") {
                    text.replace(":00Z", ":00.000Z")
                } else {
                    text.to_string()
                };
                assert_eq!(round_trip, expected);
            }
        }
        assert!(parse_timestamp("2026-13-01").is_none());
        assert!(parse_timestamp("not a time").is_none());
    }

    #[test]
    fn relative_since_forms() {
        let now = 1_800_000_000_000;
        assert_eq!(parse_since("90s", now).unwrap(), now - 90_000);
        assert_eq!(parse_since("15m", now).unwrap(), now - 900_000);
        assert_eq!(parse_since("2h", now).unwrap(), now - 7_200_000);
        assert_eq!(parse_since("7d", now).unwrap(), now - 604_800_000);
        assert!(parse_since("soon", now).is_err());
    }
}
