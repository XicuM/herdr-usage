//! Dates by hand: all the transcripts need is UTC days, ISO times and epoch milliseconds.

use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY: i64 = 86_400_000;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Days since the epoch of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn civil(ms: i64) -> (i64, i64, i64) {
    let z = ms.div_euclid(DAY) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// `YYYY-MM-DD`, in UTC.
pub fn date(ms: i64) -> String {
    let (y, m, d) = civil(ms);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso(ms: i64) -> String {
    let s = ms.rem_euclid(DAY) / 1000;
    format!("{}T{:02}:{:02}:{:02}Z", date(ms), s / 3600, s / 60 % 60, s % 60)
}

/// Midnight UTC six days ago: the start of a seven-day window ending today.
pub fn week_start(now: i64) -> i64 {
    now.div_euclid(DAY) * DAY - 6 * DAY
}

/// Epoch ms of an ISO date or time. Without an offset it's taken as UTC.
pub fn parse(s: &str) -> Option<i64> {
    let num = |s: &str| -> Option<i64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
    };
    let s = s.trim();
    let (y, m, d) = (num(s.get(0..4)?)?, num(s.get(5..7)?)?, num(s.get(8..10)?)?);
    if s.get(4..5)? != "-" || s.get(7..8)? != "-" || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = days_from_civil(y, m, d) * DAY;
    let rest = &s[10..];
    if rest.is_empty() {
        return Some(day);
    }
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let end = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(end);
    let mut parts = clock.trim_end().split(':');
    let (h, min) = (num(parts.next()?)?, num(parts.next()?)?);
    let (sec, frac) = parts.next().map_or(("0", ""), |p| p.split_once('.').unwrap_or((p, "")));
    let ms = if frac.is_empty() { 0 } else { num(&format!("{frac:0<3}")[..3])? };
    let sec = num(sec)?;
    if h > 24 || min > 59 || sec > 60 {
        return None;
    }
    let offset = if zone.is_empty() || zone.eq_ignore_ascii_case("z") {
        0
    } else {
        let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
        let hours = num(digits.get(0..2)?)?;
        let mins = digits.get(2..4).map_or(Some(0), num)?;
        (hours * 60 + mins) * if zone.starts_with('-') { -1 } else { 1 }
    };
    Some(day + ((h * 60 + min - offset) * 60 + sec) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times_round_trip() {
        assert_eq!(parse("2027-01-15T08:00:00Z"), Some(1_800_000_000_000));
        assert_eq!(iso(1_800_000_000_000), "2027-01-15T08:00:00Z");
        assert_eq!(parse("2027-01-15T10:00:00.25+02:00"), Some(1_800_000_000_250));
        assert_eq!(parse("2027-01-15T07:30:00-0030"), Some(1_800_000_000_000));
        assert_eq!(parse("1970-01-02"), Some(DAY));
        assert_eq!(date(parse("2024-02-29T23:59:59Z").unwrap()), "2024-02-29");
        assert_eq!(date(week_start(parse("2026-03-03T12:00:00Z").unwrap())), "2026-02-25");
        for bad in ["", "soon", "2026-13-01", "2026-01-01Tx", "2026-01-01T10", "é026-01-01"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
