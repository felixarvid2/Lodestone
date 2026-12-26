//! Dates: ECMA-402's `DateTimeFormat` for the Gregorian calendar, on CLDR patterns. A set of
//! fields becomes a pattern the way ICU's pattern generator does it: the locale's closest
//! skeleton, with its fields widened or narrowed to what was asked for.
use super::{
    super::time_zones,
    locales::Locale,
    number::{Parts, unquoted},
};
use std::rc::Rc;

/// A point in time.
#[derive(Clone, Copy)]
pub struct Moment {
    pub ms: i64,
    /// How far from UTC the clock is in seconds, when it is not for the table of zones to say.
    pub offset: Option<i64>,
}

/// A moment on the clock of a zone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    year: i64,
    month: u8,
    day: u8,
    weekday: u8,
    hour: u8,
    minute: u8,
    second: u8,
    milli: u16,
}

impl Clock {
    fn new(ms: i64) -> Self {
        let day = ms.div_euclid(86_400_000);
        let rest = ms.rem_euclid(86_400_000);
        // Civil from days (proleptic Gregorian, years from March).
        let z = day + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Self {
            year: yoe + era * 400 + i64::from(month <= 2),
            month: month as u8,
            day: (doy - (153 * mp + 2) / 5 + 1) as u8,
            weekday: (day + 4).rem_euclid(7) as u8,
            hour: (rest / 3_600_000) as u8,
            minute: (rest / 60_000 % 60) as u8,
            second: (rest / 1000 % 60) as u8,
            milli: (rest % 1000) as u16,
        }
    }
}

/// What a page asked for; a field is its letter repeated to its width, or nothing.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub fields: String,
    pub date_style: Option<String>,
    pub time_style: Option<String>,
    /// `K`, `h`, `H` or `k`: `h11`, `h12`, `h23` and `h24`.
    pub cycle: Option<char>,
    /// `hour12`.
    pub twelve: Option<bool>,
    pub zone: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Field(char, usize),
    Text(String),
}

pub struct Format {
    locale: Rc<Locale>,
    common: Rc<Locale>,
    tokens: Vec<Token>,
    zone: String,
    digits: Vec<char>,
    /// The hour letter of the pattern, when it has one.
    pub cycle: Option<char>,
}

fn tokens(pattern: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for (c, quoted) in unquoted(pattern) {
        let letter = !quoted && c.is_ascii_alphabetic();
        match out.last_mut() {
            Some(Token::Field(f, n)) if letter && *f == c => *n += 1,
            Some(Token::Text(s)) if !letter => s.push(c),
            _ if letter => out.push(Token::Field(c, 1)),
            _ => out.push(Token::Text(c.into())),
        }
    }
    out
}

/// The kind of a field, in the order ICU numbers them, and so in the order of a skeleton.
fn kind(c: char) -> usize {
    match c {
        'G' => 0,
        'y' | 'Y' | 'u' | 'U' => 1,
        'Q' | 'q' => 2,
        'M' | 'L' => 3,
        'E' | 'c' | 'e' => 4,
        'd' => 5,
        'a' | 'b' | 'B' => 6,
        'h' | 'H' | 'k' | 'K' => 7,
        'm' => 8,
        's' => 9,
        'S' => 10,
        'z' | 'O' | 'v' | 'V' | 'X' | 'x' | 'Z' => 11,
        _ => 12,
    }
}
const KINDS: usize = 13;
const DAY_PERIOD: usize = 6;
const HOUR: usize = 7;
const FRACTION: usize = 10;
const ZONE: usize = 11;

type Skeleton = [Option<(char, usize)>; KINDS];

fn skeleton(fields: &str) -> Skeleton {
    let mut out = [None; KINDS];
    for token in tokens(fields) {
        if let Token::Field(c, n) = token {
            let c = if c == 'L' { 'M' } else { c };
            out[kind(c)] = Some((c, n));
        }
    }
    // A clock of twelve hours implies the half of the day.
    if out[HOUR].is_some_and(|(c, _)| matches!(c, 'h' | 'K')) {
        if out[DAY_PERIOD].is_some_and(|(c, _)| c == 'a') {
            out[DAY_PERIOD] = None;
        }
    } else if out[DAY_PERIOD].is_some_and(|(c, _)| c == 'a') {
        out[DAY_PERIOD] = None;
    }
    out
}

/// ICU's measure of a field: numbers are positive, names negative; near values look alike.
fn weight(c: char, n: usize) -> i32 {
    let n = n as i32;
    match (c, n) {
        ('G' | 'a' | 'b' | 'B' | 'z' | 'v' | 'O', _) => {
            let letter = match c {
                'B' => 0x30,
                'b' => 0x10,
                'v' => 0x10,
                'O' => 0x20,
                _ => 0,
            };
            -(if n <= 3 { 0x103 } else { 0x104 } + letter)
        }
        ('M', 3) => -0x103,
        ('M', 4) => -0x104,
        ('M', _) if n > 4 => -0x101,
        ('E', 1..=3) => -0x103,
        ('E', 4) => -0x104,
        ('E', _) => -0x101,
        ('c' | 'e', ..=2) => 0x120 + n,
        ('c' | 'e', 3) => -0x123,
        ('c' | 'e', 4) => -0x124,
        ('c' | 'e', _) => -0x121,
        ('K', _) => 0x110 + n,
        ('H', _) => 0x1a0 + n,
        ('k', _) => 0x1b0 + n,
        _ => 0x100 + n,
    }
}

fn numeric(c: char, n: usize) -> bool {
    weight(c, n) > 0
}

/// Its fields, the pattern, and whether the locale named it by those fields.
type Pattern<'a> = (Skeleton, &'a str, bool);

struct Generator<'a> {
    locale: &'a Locale,
    /// Whether the page decides the width of the hour, or only the locale does (in a range).
    hour_width: bool,
    patterns: Vec<Pattern<'a>>,
}

impl<'a> Generator<'a> {
    fn new(locale: &'a Locale, hour_width: bool) -> Self {
        let mut patterns: Vec<Pattern> = Vec::new();
        // ICU's order decides between patterns that fit equally well: every field alone, the
        // styles from long to short, and then those the locale names by their fields. The last
        // replace the others.
        for single in ["G", "y", "M", "E", "d", "H", "h", "m", "s", "S", "v"] {
            patterns.push((skeleton(single), single, false));
        }
        for style in ["full", "long", "medium", "short"] {
            for family in ["df", "dt"] {
                if let Some(p) = locale.get(&format!("{family}.{style}")) {
                    let s = skeleton(p);
                    // The first style decides for those with the same fields.
                    let base = |s: &Skeleton| {
                        s.map(|f| f.map(|(c, n)| (c, if numeric(c, n) { 1 } else { n })))
                    };
                    if !patterns.iter().any(|(k, ..)| base(k) == base(&s)) {
                        patterns.push((s, p, false));
                    }
                }
            }
        }
        for (k, v) in locale.under("ds.") {
            let s = skeleton(k);
            match patterns.iter_mut().find(|(k, ..)| *k == s) {
                Some(have) => *have = (s, v, true),
                None => patterns.push((s, v, true)),
            }
        }
        patterns.sort_by_key(|(s, ..)| s.iter().flatten().next().map(|f| f.0));
        Self {
            locale,
            hour_width,
            patterns,
        }
    }

    /// The closest pattern for the fields `wanted`, its own skeleton, and the kinds it lacks.
    fn closest(&self, wanted: &Skeleton) -> Option<(&Pattern<'a>, bool, Vec<usize>)> {
        let mut best: Option<(i32, bool, usize)> = None;
        for (i, (have, ..)) in self.patterns.iter().enumerate() {
            let mut distance = 0;
            let mut extra = false;
            for (w, h) in wanted.iter().zip(have) {
                distance += match (w, h) {
                    (None, None) => 0,
                    (None, Some(_)) => {
                        extra = true;
                        0x10000
                    }
                    (Some(_), None) => 0x1000,
                    (Some(w), Some(h)) => (weight(w.0, w.1) - weight(h.0, h.1)).abs(),
                };
            }
            if best.is_none_or(|b| distance < b.0) {
                best = Some((distance, extra, i));
            }
        }
        let (_, extra, i) = best?;
        let pattern = &self.patterns[i];
        let missing = (0..KINDS)
            .filter(|&k| wanted[k].is_some() && pattern.0[k].is_none())
            .collect();
        Some((pattern, extra, missing))
    }

    /// `pattern`, made for `have`, with the widths of `wanted`.
    fn adjusted(&self, (have, pattern, named): &Pattern<'_>, wanted: &Skeleton) -> Vec<Token> {
        tokens(pattern)
            .into_iter()
            .map(|token| {
                let Token::Field(c, n) = token else {
                    return token;
                };
                let k = kind(c);
                let Some((wc, wn)) = wanted[k] else {
                    // Without a part of the day asked for, the clock shows AM or PM.
                    let c = if k == DAY_PERIOD { 'a' } else { c };
                    return Token::Field(c, n);
                };
                let len = if matches!(c, 'm' | 's') {
                    n
                } else if k == HOUR {
                    let own = *named && have[k].is_some_and(|(_, n)| n == wn);
                    if own || !self.hour_width { n } else { wn }
                } else if let Some((hc, hn)) = have[k] {
                    let pattern = numeric(if c == 'L' { 'M' } else { c }, n);
                    let own = numeric(hc, hn);
                    let short = c == 'E' && wn <= 3 && n <= 3;
                    if hn == wn || pattern != own || short {
                        n
                    } else {
                        wn
                    }
                } else {
                    n
                };
                let keep = matches!(k, 1 | 3 | 4 | HOUR);
                Token::Field(if keep { c } else { wc }, len)
            })
            .collect()
    }

    /// The best pattern for some of the wanted fields, with the others appended.
    fn appended(&self, wanted: &Skeleton) -> Vec<Token> {
        let Some((pattern, _, missing)) = self.closest(wanted) else {
            return vec![];
        };
        let mut out = self.adjusted(pattern, wanted);
        for k in missing {
            let (c, n) = wanted[k].unwrap_or(('?', 0));
            if k == FRACTION {
                // Fractions belong to the seconds.
                if let Some(i) = out.iter().position(|t| matches!(t, Token::Field('s', _))) {
                    let point = self.locale.text("n.d").to_owned();
                    out.splice(i + 1..i + 1, [Token::Text(point), Token::Field('S', n)]);
                } else {
                    out.push(Token::Field('S', n));
                }
                continue;
            }
            let glue = match k {
                ZONE => self.locale.text("dz"),
                0 => self.locale.text("de"),
                _ => "{0} {1}",
            };
            let mut only: Skeleton = [None; KINDS];
            only[k] = wanted[k];
            let field = match self.closest(&only) {
                Some((p, false, rest)) if rest.is_empty() => self.adjusted(p, &only),
                _ => vec![Token::Field(c, n)],
            };
            out = glued(glue, out, field);
        }
        out
    }

    fn best(&self, wanted: &Skeleton) -> Vec<Token> {
        if let Some((pattern, false, missing)) = self.closest(wanted)
            && missing.is_empty()
        {
            return self.adjusted(pattern, wanted);
        }
        let (mut date, mut time) = (*wanted, *wanted);
        date[DAY_PERIOD..].fill(None);
        time[..DAY_PERIOD].fill(None);
        let has = |s: &Skeleton| s.iter().any(Option::is_some);
        match (has(&date), has(&time)) {
            (true, true) => {
                let style = match (wanted[3], wanted[4]) {
                    (Some((_, 4)), Some(_)) => "full",
                    (Some((_, 4)), None) => "long",
                    (Some((_, 3)), _) => "medium",
                    _ => "short",
                };
                let glue = self.locale.text(&format!("dD.{style}"));
                glued(glue, self.appended(&time), self.appended(&date))
            }
            (true, false) => self.appended(&date),
            _ => self.appended(&time),
        }
    }
}

/// `pattern` with `{0}` and `{1}` replaced.
fn glued(pattern: &str, zero: Vec<Token>, one: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut text = String::new();
    let mut inserts = [Some(zero), Some(one)];
    let mut chars = unquoted(pattern);
    let push = |out: &mut Vec<Token>, text: &mut String| {
        if !text.is_empty() {
            out.push(Token::Text(std::mem::take(text)));
        }
    };
    while let Some((c, quoted)) = chars.next() {
        if c == '{' && !quoted {
            let which = chars.next().map_or('0', |(c, _)| c);
            chars.next();
            push(&mut out, &mut text);
            out.extend(
                inserts[usize::from(which == '1')]
                    .take()
                    .unwrap_or_default(),
            );
        } else {
            text.push(c);
        }
    }
    push(&mut out, &mut text);
    out
}

impl Format {
    pub fn new(locale: Rc<Locale>, common: Rc<Locale>, digits: Vec<char>, o: &Options) -> Self {
        let generator = Generator::new(&locale, true);
        let own = locale.text("dh").chars().next().unwrap_or('H');
        let hour = match (o.twelve, o.cycle) {
            (Some(true), _) => {
                if matches!(own, 'K')
                    || locale.text("dH").contains('K')
                        && own != 'h'
                        && !locale.text("dH").contains('h')
                {
                    'K'
                } else {
                    'h'
                }
            }
            (Some(false), _) => 'H',
            (None, Some(c)) => c,
            (None, None) => own,
        };
        let mut tokens = if o.date_style.is_some() || o.time_style.is_some() {
            let date = o
                .date_style
                .as_deref()
                .map(|s| self::tokens(locale.text(&format!("df.{s}"))));
            let time = o.time_style.as_deref().map(|s| {
                let own = self::tokens(locale.text(&format!("dt.{s}")));
                let clock = |c: char| matches!(c, 'h' | 'K');
                let has = own.iter().find_map(|t| match t {
                    Token::Field(c, _) if kind(*c) == HOUR => Some(*c),
                    _ => None,
                });
                let asked = o.twelve.is_some() || o.cycle.is_some();
                match has {
                    Some(c) if asked && clock(c) != clock(hour) => {
                        let mut wanted = [None; KINDS];
                        for t in &own {
                            if let Token::Field(c, n) = t {
                                wanted[kind(*c)] = Some((*c, *n));
                            }
                        }
                        wanted[DAY_PERIOD] = None;
                        wanted[HOUR] = Some((if clock(hour) { 'h' } else { 'H' }, 1));
                        generator.best(&wanted)
                    }
                    _ => own,
                }
            });
            match (date, time) {
                (Some(d), Some(t)) => {
                    let style = o.date_style.as_deref().unwrap_or_default();
                    glued(locale.text(&format!("dD.{style}")), t, d)
                }
                (d, t) => d.or(t).unwrap_or_default(),
            }
        } else {
            let mut wanted = skeleton(&o.fields);
            if let Some((_, n)) = wanted[HOUR] {
                wanted[HOUR] = Some((if matches!(hour, 'h' | 'K') { 'h' } else { 'H' }, n));
            }
            generator.best(&wanted)
        };
        let mut cycle = None;
        for token in &mut tokens {
            if let Token::Field(c, _) = token
                && kind(*c) == HOUR
            {
                if o.twelve.is_some()
                    || o.cycle.is_some()
                    || matches!(own, 'K') == matches!(*c, 'K' | 'h')
                {
                    *c = hour;
                }
                cycle = Some(*c);
            }
        }
        Self {
            locale,
            common,
            tokens,
            zone: o.zone.clone(),
            digits,
            cycle,
        }
    }

    /// The field letters and widths of the pattern, for `resolvedOptions`.
    pub fn fields(&self) -> String {
        let mut out = String::new();
        for t in &self.tokens {
            if let Token::Field(c, n) = t {
                out.extend(std::iter::repeat_n(*c, *n));
                out.push(' ');
            }
        }
        out
    }

    fn number(&self, n: i64, width: usize) -> String {
        format!("{n:0width$}")
            .chars()
            .map(|c| c.to_digit(10).map_or(c, |d| self.digits[d as usize]))
            .collect()
    }

    fn offset(&self, at: Moment) -> i64 {
        at.offset.unwrap_or_else(|| {
            time_zones::offset(&self.zone, at.ms.div_euclid(1000)).map_or(0, |o| o.0)
        })
    }

    fn local(&self, at: Moment) -> Clock {
        Clock::new(at.ms + self.offset(at) * 1000)
    }

    pub fn parts(&self, at: Moment) -> Parts {
        self.write(&self.tokens, at)
    }

    fn write(&self, tokens: &[Token], at: Moment) -> Parts {
        let t = self.local(at);
        let mut out = Parts::new();
        for token in tokens {
            let (kind, text) = match token {
                Token::Text(s) => ("literal", s.clone()),
                Token::Field(c, n) => self.field(*c, *n, &t, at),
            };
            match out.last_mut() {
                Some((last, value)) if *last == "literal" && kind == "literal" => {
                    value.push_str(&text);
                }
                _ if text.is_empty() => (),
                _ => out.push((kind, text)),
            }
        }
        out
    }

    fn field(&self, c: char, n: usize, t: &Clock, at: Moment) -> (&'static str, String) {
        let l = &self.locale;
        let name = |family: &str, i: usize| -> String {
            let w = match n {
                4 => 'w',
                5 => 'n',
                6 => 's',
                _ => 'a',
            };
            l.item(&format!("{family}.{w}"), i).to_owned()
        };
        let month = usize::from(t.month) - 1;
        let weekday = usize::from(t.weekday);
        match c {
            'G' => ("era", name("dG", usize::from(t.year > 0))),
            'y' | 'Y' | 'u' => {
                let year = if t.year > 0 { t.year } else { 1 - t.year };
                let year = if n == 2 { year % 100 } else { year };
                ("year", self.number(year, n))
            }
            'M' | 'L' if n < 3 => ("month", self.number(i64::from(t.month), n)),
            'M' => ("month", name("dM.f", month)),
            'L' => ("month", name("dM.s", month)),
            'E' => ("weekday", name("dE.f", weekday)),
            'c' | 'e' => ("weekday", name("dE.s", weekday)),
            'd' => ("day", self.number(i64::from(t.day), n)),
            'a' | 'b' => ("dayPeriod", name("da", usize::from(t.hour >= 12))),
            'B' => ("dayPeriod", self.day_period(n, t)),
            'h' | 'H' | 'K' | 'k' => {
                let hour = i64::from(t.hour);
                let hour = match c {
                    'H' => hour,
                    'K' => hour % 12,
                    'k' => (hour + 23) % 24 + 1,
                    _ => (hour + 11) % 12 + 1,
                };
                ("hour", self.number(hour, n))
            }
            'm' => ("minute", self.number(i64::from(t.minute), n)),
            's' => ("second", self.number(i64::from(t.second), n)),
            'S' => {
                let digits = format!("{:03}", t.milli);
                let value = digits[..n.min(3)].parse().unwrap_or(0);
                ("fractionalSecond", self.number(value, n.min(3)))
            }
            _ => ("timeZoneName", self.zone_name(c, n, at)),
        }
    }

    fn day_period(&self, n: usize, t: &Clock) -> String {
        let w = match n {
            4 => 'w',
            5 => 'n',
            _ => 'a',
        };
        let l = &self.locale;
        let now = u32::from(t.hour) * 60 + u32::from(t.minute);
        if now == 12 * 60
            && let Some(noon) = l.get(&format!("dB.{w}.noon"))
        {
            return noon.to_owned();
        }
        let rules: Vec<&str> = l.text("dP").split(' ').collect();
        let found = rules.chunks_exact(3).find_map(|r| {
            let (from, to) = (r[1].parse().ok()?, r[2].parse().ok()?);
            let within = if from < to {
                (from..to).contains(&now)
            } else {
                !(to..from).contains(&now)
            };
            within.then(|| l.get(&format!("dB.{w}.{}", r[0]))).flatten()
        });
        found.map_or_else(
            || {
                l.item(&format!("da.{w}"), usize::from(t.hour >= 12))
                    .to_owned()
            },
            str::to_owned,
        )
    }

    fn zone_name(&self, c: char, n: usize, at: Moment) -> String {
        let l = &self.locale;
        let offset = self.offset(at);
        let long = n >= 4;
        let w = if long { 'l' } else { 's' };
        if c != 'O' {
            if self.zone == "UTC" {
                if let Some(name) = l.get(&format!("zu.{w}")) {
                    return name.to_owned();
                }
                if !long {
                    return "UTC".into();
                }
            }
            let kind = match c {
                'v' => 'g',
                _ if time_zones::daylight(&self.zone, at.ms.div_euclid(1000)) => 'd',
                _ => 's',
            };
            let meta = self
                .common
                .get(&format!("Z.{}", self.zone))
                .or_else(|| self.common.get(&format!("Z.{}", old_name(&self.zone))));
            if let Some(meta) = meta {
                let find = |kind: char| l.get(&format!("zm.{meta}.{w}.{kind}"));
                // A zone without summer time has one name.
                if let Some(name) =
                    find(kind).or_else(|| (kind == 'g').then(|| find('s')).flatten())
                {
                    return name.to_owned();
                }
            }
        }
        if offset == 0 {
            return l.text("z0").to_owned();
        }
        let (plus, minus) = l.text("zh").split_once(';').unwrap_or(("+HH:mm", "-HH:mm"));
        let pattern = if offset < 0 { minus } else { plus };
        let (hours, minutes) = (offset.abs() / 3600, offset.abs() / 60 % 60);
        let mut text = String::new();
        let mut fields = tokens(pattern);
        if !long && minutes == 0 {
            // `GMT+1`: nothing after the hour.
            let hour = fields
                .iter()
                .position(|t| matches!(t, Token::Field('H', _)));
            fields.truncate(hour.map_or(0, |i| i + 1));
        }
        for t in &fields {
            match t {
                Token::Text(s) => text.push_str(s),
                Token::Field('H', _) => {
                    text.push_str(&self.number(hours, if long { 2 } else { 1 }));
                }
                Token::Field(..) => text.push_str(&self.number(minutes, 2)),
            }
        }
        l.text("zg").replace("{0}", &text)
    }

    /// `a` to `b`, saying what they share once.
    pub fn range(&self, a: Moment, b: Moment) -> Vec<(&'static str, String, &'static str)> {
        let tag = |parts: Parts, source: &'static str| {
            parts.into_iter().map(move |(k, v)| (k, v, source))
        };
        let (x, y) = (self.local(a), self.local(b));
        let mut mine: Skeleton = [None; KINDS];
        for t in &self.tokens {
            if let Token::Field(c, n) = t {
                mine[kind(*c)] = Some((if *c == 'L' { 'M' } else { *c }, *n));
            }
        }
        if matches!(mine[DAY_PERIOD], Some(('a', _))) {
            mine[DAY_PERIOD] = None;
        }
        // A difference above the fields shown has to be shown as well.
        let day = (x.year, x.month, x.day) != (y.year, y.month, y.day);
        let dated = mine[..DAY_PERIOD].iter().any(Option::is_some);
        let timed = mine[HOUR..].iter().any(Option::is_some);
        let before = mine;
        if timed && !dated && day {
            for (k, c) in [(1, 'y'), (3, 'M'), (5, 'd')] {
                mine[k] = Some((c, 1));
            }
        } else if dated && mine[1].is_none() && x.year != y.year {
            mine[1] = Some(('y', 1));
            mine[3] = mine[3].or(Some(('M', 1)));
        } else if dated && mine[3].is_none() && x.month != y.month {
            mine[3] = Some(('M', 1));
        }
        let widened = if mine != before || mine[HOUR].is_some() {
            Some(Generator::new(&self.locale, false).best(&mine))
        } else {
            None
        };
        let whole = |at: Moment| match &widened {
            Some(tokens) => self.write(tokens, at),
            None => self.write(&self.tokens, at),
        };
        let half = |t: &Clock| t.hour >= 12;
        let differing = [
            (1, 'y', x.year != y.year),
            (3, 'M', x.month != y.month),
            (5, 'd', x.day != y.day),
            (DAY_PERIOD, 'a', half(&x) != half(&y)),
            (HOUR, 'H', x.hour != y.hour),
            (8, 'm', x.minute != y.minute),
            (9, 's', x.second != y.second),
            (FRACTION, 'S', x.milli != y.milli),
        ];
        let Some(&(k, letter, _)) = differing.iter().find(|d| d.2) else {
            return tag(whole(a), "shared").collect();
        };
        let shown = (k..=FRACTION).any(|k| mine[k].is_some()) || k == 5 && mine[4].is_some();
        if whole(a) == whole(b) || !shown {
            return tag(whole(a), "shared").collect();
        }
        let has_time = mine[HOUR..].iter().any(Option::is_some);
        let has_date = mine[..DAY_PERIOD].iter().any(Option::is_some);
        let twelve = mine[HOUR].is_some_and(|(c, _)| matches!(c, 'h' | 'K'));
        let letter = match letter {
            'H' | 'a' if !twelve => 'H',
            'H' => 'h',
            c => c,
        };
        if has_date && has_time && k < DAY_PERIOD {
            return self.fallback(tag(whole(a), "startRange"), tag(whole(b), "endRange"));
        }
        // Within a day the date is said once, before the times.
        let mut part = mine;
        if has_time {
            part[..DAY_PERIOD].fill(None);
            part[DAY_PERIOD] = None;
        }
        let Some((first, second)) = self.interval(&part, letter) else {
            return self.fallback(tag(whole(a), "startRange"), tag(whole(b), "endRange"));
        };
        let mut out: Vec<_> = Vec::new();
        let start = self.write(&first, a);
        let end = self.write(&second, b);
        let glue = |s: &str| ("literal", s.to_owned(), "shared");
        let range: Vec<_> = tag(start, "startRange")
            .chain(tag(end, "endRange"))
            .collect();
        if has_date && has_time {
            let mut date = mine;
            date[DAY_PERIOD..].fill(None);
            let date = self.write(&Generator::new(&self.locale, false).best(&date), a);
            let pattern = self.locale.text("dd.short");
            let zero = pattern.find("{0}").unwrap_or(0);
            let one = pattern.find("{1}").unwrap_or(0);
            let (low, high) = (zero.min(one), zero.max(one));
            let between = glue(pattern.get(low + 3..high).unwrap_or(" "));
            if one < zero {
                out.extend(tag(date, "shared"));
                out.push(between);
                out.extend(range);
            } else {
                out.extend(range);
                out.push(between);
                out.extend(tag(date, "shared"));
            }
        } else {
            out = range;
        }
        out
    }

    fn fallback(
        &self,
        a: impl Iterator<Item = (&'static str, String, &'static str)>,
        b: impl Iterator<Item = (&'static str, String, &'static str)>,
    ) -> Vec<(&'static str, String, &'static str)> {
        let between = self.locale.text("dI").replace("{0}", "").replace("{1}", "");
        a.chain([("literal", between, "shared")]).chain(b).collect()
    }

    /// The locale's pattern for a range over the fields `wanted` that differ from `letter` on,
    /// cut where the second date starts.
    fn interval(&self, wanted: &Skeleton, letter: char) -> Option<(Vec<Token>, Vec<Token>)> {
        let mut best: Option<(i32, Skeleton, &str)> = None;
        for (key, pattern) in self.locale.under("di.") {
            let (name, field) = key.split_once('.')?;
            let have = skeleton(name);
            let same = wanted
                .iter()
                .zip(&have)
                .all(|(w, h)| w.is_some() == h.is_some());
            if field != letter.to_string() || !same {
                continue;
            }
            let distance = wanted
                .iter()
                .zip(&have)
                .filter_map(|(w, h)| Some((w.as_ref()?, h.as_ref()?)))
                .map(|(w, h)| (weight(w.0, w.1) - weight(h.0, h.1)).abs())
                .sum();
            if best.as_ref().is_none_or(|b| distance < b.0) {
                best = Some((distance, have, pattern));
            }
        }
        let (_, have, pattern) = best?;
        let generator = Generator::new(&self.locale, false);
        let mut tokens = generator.adjusted(&(have, pattern, true), wanted);
        for t in &mut tokens {
            if let (Token::Field(c, _), Some(cycle)) = (t, self.cycle)
                && kind(*c) == HOUR
            {
                *c = cycle;
            }
        }
        let mut seen = [false; KINDS];
        let cut = tokens.iter().position(|t| match t {
            Token::Field(c, _) => std::mem::replace(&mut seen[kind(*c)], true),
            Token::Text(_) => false,
        })?;
        let second = tokens.split_off(cut);
        Some((tokens, second))
    }
}

/// The names CLDR still has for zones that were renamed.
fn old_name(zone: &str) -> &str {
    match zone {
        "Asia/Kolkata" => "Asia/Calcutta",
        "Asia/Ho_Chi_Minh" => "Asia/Saigon",
        "Asia/Kathmandu" => "Asia/Katmandu",
        "Asia/Yangon" => "Asia/Rangoon",
        "Europe/Kyiv" => "Europe/Kiev",
        "Atlantic/Faroe" => "Atlantic/Faeroe",
        "Pacific/Pohnpei" => "Pacific/Ponape",
        "Pacific/Chuuk" => "Pacific/Truk",
        "Africa/Asmara" => "Africa/Asmera",
        "America/Nuuk" => "America/Godthab",
        "US/Eastern" => "America/New_York",
        "US/Central" => "America/Chicago",
        "US/Mountain" => "America/Denver",
        "US/Pacific" => "America/Los_Angeles",
        "America/Argentina/Buenos_Aires" => "America/Buenos_Aires",
        "America/Argentina/Cordoba" => "America/Cordoba",
        "America/Indiana/Indianapolis" => "America/Indianapolis",
        "America/Kentucky/Louisville" => "America/Louisville",
        other => other,
    }
}
