//! IANA time zones for `Intl.DateTimeFormat`. The table has the rule each zone follows from now
//! on (`tools/time_zones.py` writes it); it is applied to every date, so a date from before a
//! zone's last change of rules can be off by the difference. That does not touch the machine's own
//! zone, which has the offsets that `Date` has.

const TABLE: &str = include_str!("time_zones.txt");

/// The offset from UTC in seconds and the abbreviation of `zone` (as `find` returned it) at
/// `seconds` since the epoch.
pub(super) fn offset(zone: &str, seconds: i64) -> Option<(i64, &str)> {
    if let Some(fixed) = numeric(zone) {
        return Some((fixed, ""));
    }
    let (rule, _) = TABLE
        .lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(_, names)| names.split(' ').any(|n| n == zone))?;
    at(rule, seconds)
}

/// Whether clocks in `zone` are ahead of their winter time at `seconds`.
pub(super) fn daylight(zone: &str, seconds: i64) -> bool {
    // Half a year apart, one of the two is winter.
    let now = offset(zone, seconds).map_or(0, |o| o.0);
    [-91, 91, 182]
        .iter()
        .any(|days| offset(zone, seconds + days * 86400).is_some_and(|o| o.0 < now))
}

/// The zone named `name`, ASCII case-insensitively, with its usual spelling. Also `+hh:mm`.
pub(super) fn find(name: &str) -> Option<String> {
    if name.eq_ignore_ascii_case("UTC") {
        return Some("UTC".into());
    }
    if let Some(s) = numeric(name) {
        return Some(fixed(s));
    }
    TABLE
        .lines()
        .flat_map(|l| l.split(' ').skip(1))
        .find(|n| n.eq_ignore_ascii_case(name))
        .map(str::to_owned)
}

/// The name of the machine's zone, where `Date` is `offset` seconds from UTC at `seconds`. A name
/// that is not known, or not that far from UTC, says nothing about the clock: then it is `+hh:mm`.
pub(super) fn machine(offset: i64, seconds: i64) -> String {
    let file = |path: &str| Some(std::fs::read_link(path).ok()?.to_str()?.to_owned());
    let named = match std::env::var("TZ") {
        Ok(name) => find_path(&name),
        Err(_) => file("/etc/localtime")
            .and_then(|path| find_path(&path))
            // Where the first is a copy of the zone's file.
            .or_else(|| find_path(std::fs::read_to_string("/etc/timezone").ok()?.trim())),
    };
    match named.filter(|name| self::offset(name, seconds).is_some_and(|o| o.0 == offset)) {
        Some(name) => name,
        None if offset == 0 => "UTC".into(),
        None => fixed(offset),
    }
}

/// The zone of a name as the system writes it: also the path of its file.
fn find_path(name: &str) -> Option<String> {
    const ZERO: [&str; 7] = [
        "UTC",
        "UCT",
        "GMT",
        "Zulu",
        "Universal",
        "Greenwich",
        "GMT0",
    ];
    let name = name.strip_prefix(':').unwrap_or(name);
    let name = name.rsplit_once("zoneinfo/").map_or(name, |(_, name)| name);
    let name = name.strip_prefix("posix/").unwrap_or(name);
    match ZERO.contains(&name.strip_prefix("Etc/").unwrap_or(name)) {
        true => Some("UTC".into()),
        false => find(name),
    }
}

fn fixed(offset: i64) -> String {
    let m = offset.abs() / 60;
    let sign = if offset < 0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", m / 60, m % 60)
}

/// Every zone with a name of a place, and UTC, in order and with spaces between.
pub(super) fn all() -> String {
    let mut names: Vec<_> = TABLE
        .lines()
        .flat_map(|l| l.split(' ').skip(1))
        .filter(|n| n.contains('/') && !n.starts_with("Etc/"))
        .chain(["UTC"])
        .collect();
    names.sort_unstable();
    names.join(" ")
}

/// `+hh`, `+hhmm` or `+hh:mm` (or with `-`), in seconds.
fn numeric(name: &str) -> Option<i64> {
    let sign = match name.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let rest = name.get(1..)?;
    let (h, m) = match rest.len() {
        2 => (rest, "00"),
        4 => rest.split_at_checked(2)?,
        5 => rest.split_once(':').filter(|(h, _)| h.len() == 2)?,
        _ => return None,
    };
    let two = |s: &str, max: i64| -> Option<i64> {
        let digits = s.bytes().all(|b| b.is_ascii_digit());
        s.parse().ok().filter(|&n| digits && n <= max)
    };
    Some(sign * (two(h, 23)? * 3600 + two(m, 59)? * 60))
}

/// A POSIX TZ string of the table at a point in time.
fn at(rule: &str, now: i64) -> Option<(i64, &str)> {
    let (standard, rest) = name(rule)?;
    let (west, rest) = time(rest)?;
    if rest.is_empty() {
        return Some((-west, standard));
    }
    let (summer, rest) = name(rest)?;
    let (summer_west, rest) = if rest.starts_with(',') {
        (west - 3600, rest)
    } else {
        time(rest)?
    };
    let (from, to) = rest.strip_prefix(',')?.split_once(',')?;
    let year = year_of((now - west).div_euclid(86400));
    let from = transition(from, year)? + west;
    let to = transition(to, year)? + summer_west;
    let in_summer = if from < to {
        (from..to).contains(&now)
    } else {
        !(to..from).contains(&now)
    };
    Some(if in_summer {
        (-summer_west, summer)
    } else {
        (-west, standard)
    })
}

fn name(s: &str) -> Option<(&str, &str)> {
    if let Some(s) = s.strip_prefix('<') {
        return s.split_once('>');
    }
    let end = s
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

/// `[+-]h[:mm]` in seconds, and what follows.
fn time(s: &str) -> Option<(i64, &str)> {
    let (sign, s) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let number = |s: &str| -> Option<(i64, usize)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        Some((s[..end].parse().ok()?, end))
    };
    let (hours, end) = number(s)?;
    let rest = &s[end..];
    let (minutes, rest) = match rest.strip_prefix(':') {
        Some(m) => {
            let (minutes, end) = number(m)?;
            (minutes, &m[end..])
        }
        None => (0, rest),
    };
    Some((sign * (hours * 3600 + minutes * 60), rest))
}

/// `Mm.w.d[/time]` in `year`: seconds since the epoch on the local clock.
fn transition(s: &str, year: i64) -> Option<i64> {
    let (day, clock) = s.split_once('/').unwrap_or((s, "2"));
    let mut parts = day.strip_prefix('M')?.split('.');
    let mut part = || parts.next()?.parse::<i64>().ok();
    let (month, week, weekday) = (part()?, part()?, part()?);
    let first = days(year, month);
    let mut date = first + (weekday - (first + 4)).rem_euclid(7) + (week - 1) * 7;
    let next = if month == 12 {
        days(year + 1, 1)
    } else {
        days(year, month + 1)
    };
    while date >= next {
        date -= 7;
    }
    Some(date * 86400 + time(clock)?.0)
}

/// Days from the epoch to the first of `month` (proleptic Gregorian).
fn days(year: i64, month: i64) -> i64 {
    let (y, m) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 - 719_468
}

fn year_of(day: i64) -> i64 {
    // Exact on average, so at most one step remains.
    let mut year = 1970 + (day * 400).div_euclid(146_097);
    while days(year + 1, 1) <= day {
        year += 1;
    }
    while days(year, 1) > day {
        year -= 1;
    }
    year
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_parses_and_known_zones_switch_on_time() {
        for (rule, _) in TABLE.lines().filter_map(|l| l.split_once(' ')) {
            for t in [0, 1_800_000_000, -8_640_000_000_000, 8_640_000_000_000] {
                assert!(at(rule, t).is_some(), "{rule}");
            }
        }
        // 2026-03-29T01:00Z and 2026-10-25T01:00Z.
        let s = "Europe/Stockholm";
        assert_eq!(offset(s, 1_774_745_999), Some((3600, "CET")));
        assert_eq!(offset(s, 1_774_746_000), Some((7200, "CEST")));
        assert_eq!(offset(s, 1_792_889_999), Some((7200, "CEST")));
        assert_eq!(offset(s, 1_792_890_000), Some((3600, "CET")));
        // Southern summer spans the new year.
        assert_eq!(
            offset("Australia/Sydney", 1_767_225_600),
            Some((39600, "AEDT"))
        );
        assert_eq!(offset("Asia/Kolkata", 0), Some((19800, "IST")));
        assert_eq!(offset("+05:30", 0), Some((19800, "")));
        assert_eq!(find("europe/STOCKHOLM").as_deref(), Some(s));
        assert_eq!(find("-0330").as_deref(), Some("-03:30"));
        for bad in ["", "Mars/Base", "+24:00", "+1", "CEST", "CET-1", "é+5"] {
            assert_eq!(find(bad), None, "{bad}");
        }
        for (name, zone) in [
            ("/usr/share/zoneinfo/Europe/Stockholm", Some(s)),
            ("../usr/share/zoneinfo/posix/Europe/Stockholm", Some(s)),
            ("/var/db/timezone/zoneinfo/Europe/Stockholm", Some(s)),
            (":Europe/Stockholm", Some(s)),
            ("/usr/share/zoneinfo/Etc/UTC", Some("UTC")),
            ("GMT", Some("UTC")),
            ("CET-1CEST,M3.5.0,M10.5.0/3", None),
            ("", None),
        ] {
            assert_eq!(find_path(name).as_deref(), zone, "{name}");
        }
        for (y, d) in [(1970, 0), (1969, -1), (2000, 11_016), (2026, 20_808)] {
            assert_eq!(year_of(d), y);
        }
    }
}
