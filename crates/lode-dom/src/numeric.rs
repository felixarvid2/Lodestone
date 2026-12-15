//! HTML numeric and calendar controls. No host clock, locale or time zone.
//! Calendar arithmetic uses days since 1970-01-01. ISO week 1 contains Jan 4.
use crate::{ElementData, forms::parse_float};
const DAY: i64 = 86_400_000;
const LIMIT: i64 = 8_640_000_000_000_000;

fn jan(y: i64) -> i64 {
    let n = y - 1;
    n * 365 + n / 4 - n / 100 + n / 400 - 719162
}
fn start(y: i64) -> i64 {
    let fourth = jan(y) + 3;
    fourth - (fourth + 3).rem_euclid(7)
}
fn days(y: i64, m: i64) -> i64 {
    match m {
        2 => 28 + i64::from(jan(y + 1) - jan(y) == 366),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
fn fields(day: i64) -> Option<(i64, i64, i64)> {
    if !(jan(1)..=100_000_000).contains(&day) {
        return None;
    }
    let (mut y, mut end) = (1, 275761);
    while end - y > 1 {
        let m = (y + end) / 2;
        if jan(m) <= day { y = m } else { end = m }
    }
    let mut d = day - jan(y);
    let mut m = 1;
    while d >= days(y, m) {
        d -= days(y, m);
        m += 1
    }
    Some((y, m, d + 1))
}
fn digits(s: &str, n: usize) -> Option<i64> {
    (s.len() == n && s.bytes().all(|c| c.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}
fn month(s: &str) -> Option<(i64, i64)> {
    let (y, m) = s.split_once('-')?;
    let y = year(y)?;
    let m = digits(m, 2)?;
    (1..=12).contains(&m).then_some((y, m))
}
fn year(s: &str) -> Option<i64> {
    if !(4..=6).contains(&s.len()) {
        return None;
    }
    digits(s, s.len()).filter(|n| (1..=275760).contains(n))
}
fn date(s: &str) -> Option<i64> {
    let (ym, d) = s.rsplit_once('-')?;
    let (y, m) = month(ym)?;
    let d = digits(d, 2)?;
    if !(1..=days(y, m)).contains(&d) {
        return None;
    }
    Some((jan(y) + (1..m).map(|k| days(y, k)).sum::<i64>() + d - 1) * DAY)
}
fn time(s: &str) -> Option<i64> {
    let (h, rest) = s.split_once(':')?;
    let (m, ss) = rest.split_once(':').unwrap_or((rest, "00"));
    let (s, frac) = if let Some((s, f)) = ss.split_once('.') {
        if !(1..=3).contains(&f.len()) {
            return None;
        }
        (s, digits(f, f.len())? * 10_i64.pow(3 - f.len() as u32))
    } else {
        (ss, 0)
    };
    let (h, m, s) = (digits(h, 2)?, digits(m, 2)?, digits(s, 2)?);
    (h < 24 && m < 60 && s < 60).then_some(((h * 60 + m) * 60 + s) * 1000 + frac)
}
pub fn temporal(t: &str) -> bool {
    matches!(t, "date" | "datetime-local" | "week" | "month" | "time")
}
pub fn parse(t: &str, s: &str) -> Option<f64> {
    let n = match t {
        "number" | "range" => return if s.trim() == s { parse_float(s) } else { None },
        "date" => date(s)?,
        "time" => time(s)?,
        "datetime-local" => {
            let (d, x) = s.split_once(['T', ' '])?;
            date(d)? + time(x)?
        }
        "week" => {
            let (y, w) = s.split_once("-W")?;
            let y = year(y)?;
            let w = digits(w, 2)?;
            let monday = start(y) + 7 * (w - 1);
            if w == 0 || monday >= start(y + 1) {
                return None;
            }
            monday * DAY
        }
        "month" => {
            let (y, m) = month(s)?;
            (y - 1970) * 12 + m - 1
        }
        _ => return None,
    };
    (n.abs() <= LIMIT).then_some(n as f64)
}
fn clock(ms: i64) -> String {
    let mut s = format!("{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60);
    if ms % 60_000 != 0 {
        s += &format!(":{:02}", ms / 1000 % 60)
    }
    if ms % 1000 != 0 {
        s += format!(".{:03}", ms % 1000).trim_end_matches('0')
    }
    s
}
pub fn format(t: &str, n: f64) -> Option<String> {
    if !n.is_finite() {
        return None;
    }
    if matches!(t, "number" | "range") {
        return Some(if n == 0. { "0".into() } else { n.to_string() });
    }
    if n.abs() > LIMIT as f64 {
        return None;
    }
    let n = n as i64;
    if t == "month" {
        let y = 1970 + n.div_euclid(12);
        let m = n.rem_euclid(12) + 1;
        return (1..=275760).contains(&y).then(|| format!("{y:04}-{m:02}"));
    }
    if t == "time" {
        return (0..DAY).contains(&n).then(|| clock(n));
    }
    let day = n.div_euclid(DAY);
    let (y, m, d) = fields(day)?;
    Some(match t {
        "date" => format!("{y:04}-{m:02}-{d:02}"),
        "datetime-local" => format!("{y:04}-{m:02}-{d:02}T{}", clock(n.rem_euclid(DAY))),
        "week" => {
            let y = if day < start(y) {
                y - 1
            } else if day >= start(y + 1) {
                y + 1
            } else {
                y
            };
            format!("{y:04}-W{:02}", (day - start(y)) / 7 + 1)
        }
        _ => return None,
    })
}

pub fn sanitize(t: &str, value: &str) -> String {
    if !temporal(t) {
        return value.to_owned();
    }
    parse(t, value)
        .and_then(|n| format(t, n))
        .unwrap_or_default()
}

#[derive(Debug)]
pub struct Scale {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub base: f64,
}
impl Scale {
    pub fn new(e: &ElementData, t: &str) -> Self {
        let read = |k| e.attr(k).and_then(|s| parse(t, s));
        let min = read("min");
        let max = read("max");
        let base =
            min.or_else(|| read("value"))
                .unwrap_or(if t == "week" { -259200000. } else { 0. });
        let (unit, default) = match t {
            "date" => (DAY as f64, 1.),
            "week" => ((7 * DAY) as f64, 1.),
            "datetime-local" | "time" => (1000., 60.),
            _ => (1., 1.),
        };
        let step = if e
            .attr("step")
            .is_some_and(|s| s.eq_ignore_ascii_case("any"))
        {
            None
        } else {
            Some(
                e.attr("step")
                    .and_then(parse_float)
                    .filter(|n| *n > 0. && (n * unit).is_finite())
                    .unwrap_or(default)
                    * unit,
            )
        };
        Self {
            min,
            max,
            base,
            step,
        }
    }
    pub fn mismatch(&self, x: f64) -> bool {
        self.step.is_some_and(|step| {
            let v = (x - self.base) / step;
            (v - v.round()).abs() > 1e-8
        })
    }
    pub fn advance(&self, value: Option<f64>, count: i64) -> Option<f64> {
        let step = self.step?;
        let old = value.unwrap_or(0.);
        let mut index = (old - self.base) / step;
        if self.mismatch(old) && count != 0 {
            index = if count > 0 {
                index.floor()
            } else {
                index.ceil()
            };
        } else {
            index = index.round()
        }
        index += count as f64;
        if let Some(min) = self.min {
            index = index.max(((min - self.base) / step - 1e-9).ceil())
        }
        if let Some(max) = self.max {
            index = index.min(((max - self.base) / step + 1e-9).floor())
        }
        let result = self.base + index * step;
        if self.min.is_some_and(|min| result < min - 1e-8)
            || value.is_some() && ((count > 0 && result < old) || (count < 0 && result > old))
        {
            return value;
        }
        if result.is_finite() {
            Some(format!("{result:.14e}").parse().ok()?)
        } else {
            value
        }
    }
}
