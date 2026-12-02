//! The anonymous daily ping's protocol (Mac `Fork/Ping.swift`,
//! `docs/telemetry.md`): at most one GET per UTC day to
//! `https://copper.exowatt.com/ping?v=<version>&os=<os>&chip=<cpu>&d=1`,
//! plus `w=1` / `m=1` on the first ping of an ISO week / calendar month and
//! `new=1` on the very first. No ID of any kind: the only thing kept is the
//! day of the last ping the server took (`ping.last`). Pure; the sending
//! lives in `copper-shell-core::ping`.

use crate::date::{civil_from_days, days_from_civil};

/// Where the ping goes.
pub const ENDPOINT: &str = "https://copper.exowatt.com/ping";

/// `yyyy-MM-dd` of a Unix time, in UTC.
pub fn day(unix: i64) -> String {
    let (y, m, d) = civil_from_days(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// A `yyyy-MM-dd` back to its day number, if it reads as a date.
fn parse_day(text: &str) -> Option<i64> {
    let mut parts = text.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m as u32, d as u32))
}

/// The ISO week (its year, its number) a day number falls in: Monday
/// first, and the week holding Jan 1–3 may belong to the year before.
fn iso_week(days: i64) -> (i64, i64) {
    // 1970-01-01 was a Thursday: Monday is 0.
    let thursday = days - (days + 3).rem_euclid(7) + 3;
    let year = civil_from_days(thursday).0;
    (year, (thursday - days_from_civil(year, 1, 1)) / 7 + 1)
}

fn month(days: i64) -> (i64, u32) {
    let (y, m, _) = civil_from_days(days);
    (y, m)
}

/// The flags a ping sent at `now` (Unix seconds) carries, given the day of
/// the last one; `None` when one already went today.
pub fn flags(now: i64, last: Option<&str>) -> Option<Vec<&'static str>> {
    let today = now.div_euclid(86_400);
    if last == Some(day(now).as_str()) {
        return None;
    }
    let before = last.and_then(parse_day);
    let mut out = vec!["d"];
    if before.is_none_or(|b| iso_week(b) != iso_week(today)) {
        out.push("w");
    }
    if before.is_none_or(|b| month(b) != month(today)) {
        out.push("m");
    }
    if last.is_none() {
        out.push("new");
    }
    Some(out)
}

/// The CPU as the Mac's ping names it: `arm64` or `x86_64`.
pub fn chip() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    }
}

/// The whole address of one ping.
pub fn url(version: &str, os: &str, chip: &str, flags: &[&str]) -> String {
    let mut url = url::Url::parse(ENDPOINT).expect("ping endpoint");
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("v", version)
            .append_pair("os", os)
            .append_pair("chip", chip);
        for f in flags {
            q.append_pair(f, "1");
        }
    }
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noon UTC on that day, or `hour` o'clock.
    fn at(day: &str, hour: i64) -> i64 {
        parse_day(day).unwrap() * 86_400 + hour * 3600
    }

    #[test]
    fn first_ping_ever_carries_every_flag() {
        assert_eq!(
            flags(at("2026-11-25", 12), None),
            Some(vec!["d", "w", "m", "new"])
        );
    }

    #[test]
    fn nothing_twice_in_one_utc_day() {
        assert_eq!(flags(at("2026-11-25", 23), Some("2026-11-25")), None);
        assert_eq!(flags(at("2026-11-25", 0), Some("2026-11-25")), None);
    }

    #[test]
    fn day_keys_are_utc() {
        assert_eq!(day(at("2026-11-25", 0)), "2026-11-25");
        assert_eq!(day(at("2026-11-25", 23)), "2026-11-25");
        assert_eq!(day(at("2027-01-01", 0)), "2027-01-01");
    }

    #[test]
    fn flags_across_week_month_and_year_lines() {
        let cases: [(&str, &str, &[&str]); 12] = [
            // Wed → Thu, same week and month
            ("2026-11-25", "2026-11-26", &["d"]),
            // Sun → Mon: a new ISO week, same month
            ("2026-11-22", "2026-11-23", &["d", "w"]),
            // Mon → Sun of the same ISO week
            ("2026-11-23", "2026-11-29", &["d"]),
            // Mon Nov 30 → Tue Dec 1: same ISO week, new month
            ("2026-11-30", "2026-12-01", &["d", "m"]),
            // Sat Oct 31 → Sun Nov 1: same week, new month
            ("2026-10-31", "2026-11-01", &["d", "m"]),
            // Thu Dec 31 2026 → Fri Jan 1 2027: 2026-W53 both days
            ("2026-12-31", "2027-01-01", &["d", "m"]),
            // Sun Jan 3 2027 (still 2026-W53) → Mon Jan 4 2027 (2027-W01)
            ("2027-01-03", "2027-01-04", &["d", "w"]),
            // Mon Dec 29 2025 (2026-W01) → Thu Jan 1 2026 (2026-W01)
            ("2025-12-29", "2026-01-01", &["d", "m"]),
            // Same week number a year apart is not the same week
            ("2025-11-25", "2026-11-25", &["d", "w", "m"]),
            // Same month a year apart is not the same month
            ("2025-11-30", "2026-11-01", &["d", "w", "m"]),
            // Leap day → next day: new month
            ("2028-02-29", "2028-03-01", &["d", "m"]),
            // A clock set back still counts the day, never twice
            ("2026-11-26", "2026-11-25", &["d"]),
        ];
        for (last, now, want) in cases {
            assert_eq!(
                flags(at(now, 12), Some(last)).as_deref(),
                Some(want),
                "{last} → {now}"
            );
        }
    }

    #[test]
    fn an_unreadable_last_day_is_not_a_new_install() {
        assert_eq!(
            flags(at("2026-11-25", 12), Some("junk")),
            Some(vec!["d", "w", "m"])
        );
    }

    #[test]
    fn the_address() {
        assert_eq!(
            url("0.4.0", "windows-10.0.26100", "x86_64", &["d", "new"]),
            "https://copper.exowatt.com/ping?v=0.4.0&os=windows-10.0.26100&chip=x86_64&d=1&new=1"
        );
        assert!(["arm64", "x86_64"].contains(&chip()) || !chip().is_empty());
    }
}
