//! Points in time as Swift's `Date`, and the ISO-8601 text of
//! `ISO8601DateFormatter` with `.withInternetDateTime` used in every file
//! (CoworkCodec.swift): "2026-11-01T10:00:00Z", UTC, whole seconds.

use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970-01-01 UTC. Fractions are kept (an edit made now has
/// them) but never written: files hold whole seconds.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Date(pub f64);

const SECS_PER_DAY: i64 = 86_400;

impl Date {
    /// Swift's `Date.distantPast` (0001-01-01 in the Julian calendar), the
    /// fallback for a missing `created`.
    pub const DISTANT_PAST: Date = Date(-62_135_769_600.0);

    pub fn now() -> Date {
        let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Date(d.as_secs_f64())
    }

    pub fn from_unix(secs: f64) -> Date {
        Date(secs)
    }

    pub fn unix(self) -> f64 {
        self.0
    }

    pub fn adding(self, secs: f64) -> Date {
        Date(self.0 + secs)
    }

    /// Total order for sorting (dates are never NaN in practice).
    pub fn total_cmp(&self, other: &Date) -> Ordering {
        self.0.total_cmp(&other.0)
    }

    /// `CoworkCodec.date`: strict internet date-time with "Z" or "+HH:MM";
    /// anything else (fractions, missing zone) is None, as in Swift.
    pub fn parse_iso(s: &str) -> Option<Date> {
        let b = s.as_bytes();
        if b.len() < 20 || !s.is_ascii() {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<i64> {
            let part = &s[r];
            if part.bytes().all(|c| c.is_ascii_digit()) { part.parse().ok() } else { None }
        };
        if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
        let offset = match &s[19..] {
            "Z" => 0,
            tz if tz.len() == 6 && tz.as_bytes()[3] == b':' => {
                let sign = match tz.as_bytes()[0] {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                let (oh, om) = (num(20..22)?, num(23..25)?);
                if oh > 23 || om > 59 {
                    return None;
                }
                sign * (oh * 3600 + om * 60)
            }
            _ => return None,
        };
        if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || sec > 59 {
            return None;
        }
        let days = days_from_civil(y, mo, d);
        Some(Date((days * SECS_PER_DAY + h * 3600 + mi * 60 + sec - offset) as f64))
    }

    /// `CoworkCodec.string`: UTC, fractions dropped.
    pub fn iso(self) -> String {
        let secs = self.0.floor() as i64;
        let days = secs.div_euclid(SECS_PER_DAY);
        let rem = secs.rem_euclid(SECS_PER_DAY);
        let (y, m, d) = civil_from_days(days);
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, rem / 3600, rem / 60 % 60, rem % 60)
    }
}

// Foundation formats with ICU's Gregorian calendar, which switches to the
// Julian calendar before 1582-10-15. Only `DISTANT_PAST` is ever that old,
// but it does get written when a task has no `created`.

fn gregorian_start() -> i64 {
    gregorian_days(1582, 10, 15)
}

fn is_julian(y: i64, m: i64, d: i64) -> bool {
    (y, m, d) < (1582, 10, 15)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    let leap = if is_julian(y, m, 1) { y % 4 == 0 } else { (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 };
    match m {
        2 => 28 + leap as i64,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    if is_julian(y, m, d) { julian_days(y, m, d) } else { gregorian_days(y, m, d) }
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    if days >= gregorian_start() { gregorian_civil(days) } else { julian_civil(days) }
}

// Howard Hinnant's algorithms, days since 1970-01-01.
fn gregorian_days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn gregorian_civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    (y, m, d)
}

// Julian calendar via the Julian Day Number (JDN of 1970-01-01 is 2440588).
fn julian_days(y: i64, m: i64, d: i64) -> i64 {
    let a = (14 - m) / 12;
    let yy = y + 4800 - a;
    let mm = m + 12 * a - 3;
    d + (153 * mm + 2) / 5 + 365 * yy + yy / 4 - 32_083 - 2_440_588
}

fn julian_civil(days: i64) -> (i64, i64, i64) {
    let c = days + 2_440_588 + 32_082;
    let d = (4 * c + 3) / 1461;
    let e = c - 1461 * d / 4;
    let m = (5 * e + 2) / 153;
    let day = e - (153 * m + 2) / 5 + 1;
    let month = m + 3 - 12 * (m / 10);
    let year = d - 4800 + m / 10;
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_round_trip() {
        let d = Date::from_unix(1_700_000_000.0);
        assert_eq!(d.iso(), "2023-11-14T22:13:20Z");
        assert_eq!(Date::parse_iso("2023-11-14T22:13:20Z"), Some(d));
        assert_eq!(Date::parse_iso("2023-11-15T00:13:20+02:00"), Some(d));
        assert_eq!(Date::from_unix(1_700_000_000.9).iso(), "2023-11-14T22:13:20Z");
        assert_eq!(Date::parse_iso("2026-01-01T00:00:00.5Z"), None);
        assert_eq!(Date::parse_iso("2026-01-01T00:00:00"), None);
        assert_eq!(Date::parse_iso("2026-02-30T00:00:00Z"), None);
        assert_eq!(Date::parse_iso("1970-01-01T00:00:00Z"), Some(Date(0.0)));
        assert_eq!(Date::from_unix(-1.0).iso(), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn distant_past_is_year_one() {
        assert_eq!(Date::DISTANT_PAST.iso(), "0001-01-01T00:00:00Z");
        assert_eq!(Date::parse_iso("0001-01-01T00:00:00Z"), Some(Date::DISTANT_PAST));
        assert_eq!(Date::parse_iso("1582-10-15T00:00:00Z").unwrap().iso(), "1582-10-15T00:00:00Z");
        assert_eq!(Date::parse_iso("1582-10-04T00:00:00Z").unwrap().iso(), "1582-10-04T00:00:00Z");
        assert_eq!(
            Date::parse_iso("1582-10-15T00:00:00Z").unwrap().0 - Date::parse_iso("1582-10-04T00:00:00Z").unwrap().0,
            86_400.0
        );
    }
}
