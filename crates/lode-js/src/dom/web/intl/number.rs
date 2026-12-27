//! Numbers: ECMA-402's `NumberFormat` on CLDR patterns, and the plural rules that need the same
//! digits.
use super::locales::Locale;
use std::{fmt::Write, rc::Rc};

pub type Parts = Vec<(&'static str, String)>;

/// A decimal number as it was written, not as the nearest binary one: `digits` are 0 to 9 with
/// the decimal point after the first `point` of them, without zeros at either end.
#[derive(Clone, Debug, PartialEq)]
pub struct Decimal {
    pub negative: bool,
    digits: Vec<u8>,
    point: i32,
    special: Option<Special>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Special {
    Nan,
    Infinity,
}

/// The longest number a page may have formatted, in characters or as a power of ten.
const MAX_DIGITS: usize = 4096;

impl Decimal {
    /// From what `String(number)`, a BigInt or a decimal literal looks like.
    pub fn parse(s: &str) -> Option<Self> {
        let (negative, s) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s.strip_prefix('+').unwrap_or(s)),
        };
        let special = match s {
            "NaN" => Some(Special::Nan),
            "Infinity" => Some(Special::Infinity),
            _ => None,
        };
        let mut d = Self {
            negative: negative && special != Some(Special::Nan),
            digits: vec![],
            point: 0,
            special,
        };
        if special.is_some() {
            return Some(d);
        }
        let (mantissa, exponent) = match s.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let bytes = whole.bytes().chain(fraction.bytes());
        if whole.len() + fraction.len() == 0
            || mantissa.len() > MAX_DIGITS
            || exponent.unsigned_abs() as usize > MAX_DIGITS
            || !bytes.clone().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        d.digits = bytes.map(|b| b - b'0').collect();
        d.point = whole.len() as i32 + exponent;
        d.trim();
        Some(d)
    }

    fn trim(&mut self) {
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        let zeros = self.digits.iter().take_while(|&&x| x == 0).count();
        self.digits.drain(..zeros);
        self.point = if self.digits.is_empty() {
            0
        } else {
            self.point - zeros as i32
        };
    }

    fn is_zero(&self) -> bool {
        self.special.is_none() && self.digits.is_empty()
    }

    fn is_nan(&self) -> bool {
        self.special == Some(Special::Nan)
    }

    /// The digit worth 10 to the power of `place`.
    fn digit(&self, place: i32) -> u8 {
        usize::try_from(self.point - 1 - place)
            .ok()
            .and_then(|i| self.digits.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// Rounds away what is worth less than 10 to the power of `place`.
    fn round(&mut self, place: i32, mode: Rounding) {
        let keep = self.point - place;
        if self.special.is_some() || keep >= self.digits.len() as i32 {
            return;
        }
        // How what is lost compares with half a unit.
        let half = if keep < 0 {
            std::cmp::Ordering::Less
        } else {
            let tail = &self.digits[keep as usize..];
            let more = tail[1..].iter().any(|&x| x != 0);
            tail[0].cmp(&5).then(if more {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            })
        };
        let odd = keep > 0 && self.digits[keep as usize - 1] % 2 == 1;
        let up = match mode {
            Rounding::Expand => true,
            Rounding::Trunc => false,
            Rounding::Ceil => !self.negative,
            Rounding::Floor => self.negative,
            _ if half.is_ne() => half.is_gt(),
            Rounding::HalfExpand => true,
            Rounding::HalfTrunc => false,
            Rounding::HalfCeil => !self.negative,
            Rounding::HalfFloor => self.negative,
            Rounding::HalfEven => odd,
        };
        self.digits.truncate(keep.max(0) as usize);
        if keep < 0 {
            self.point = place;
        }
        if up {
            let mut i = self.digits.len();
            loop {
                if i == 0 {
                    self.digits.insert(0, 1);
                    self.point += 1;
                    break;
                }
                i -= 1;
                if self.digits[i] < 9 {
                    self.digits[i] += 1;
                    break;
                }
                self.digits[i] = 0;
            }
        }
        self.trim();
    }

    /// As a number, for comparing and for picking a plural.
    fn value(&self) -> f64 {
        let mut s = String::from("0.");
        s.extend(self.digits.iter().map(|d| (d + b'0') as char));
        let _ = write!(s, "e{}", self.point);
        let v: f64 = match self.special {
            Some(Special::Nan) => f64::NAN,
            Some(Special::Infinity) => f64::INFINITY,
            None => s.parse().unwrap_or(0.),
        };
        if self.negative { -v } else { v }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Rounding {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    #[default]
    HalfExpand,
    HalfTrunc,
    HalfEven,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Notation {
    #[default]
    Standard,
    Scientific,
    Engineering,
    CompactShort,
    CompactLong,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sign {
    #[default]
    Auto,
    Always,
    Never,
    ExceptZero,
    Negative,
}

/// How many digits to show: ECMA-402's rounding types.
#[derive(Clone, Copy, Debug)]
pub enum Digits {
    Fraction,
    Significant,
    /// Both limits, keeping the one with more (`true`) or less precision.
    Both(bool),
}

/// Which symbol or name a currency or unit gets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Width {
    Long,
    #[default]
    Short,
    Narrow,
    Code,
}

#[derive(Clone, Debug)]
pub enum Style {
    Decimal,
    Percent,
    Currency {
        code: String,
        width: Width,
        accounting: bool,
    },
    Unit {
        name: String,
        width: Width,
    },
}

#[derive(Clone, Debug)]
pub struct Options {
    pub style: Style,
    pub notation: Notation,
    pub sign: Sign,
    /// Digits a number needs above its first group to be grouped; none when never.
    pub grouping: Option<usize>,
    pub integer: usize,
    pub fraction: (i32, i32),
    pub significant: (i32, i32),
    pub digits: Digits,
    pub rounding: Rounding,
    pub increment: u32,
    /// Leave out a fraction of zeros only.
    pub strip: bool,
    /// Digits from the `nu` extension or `numberingSystem`, when not the locale's.
    pub system: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            style: Style::Decimal,
            notation: Notation::Standard,
            sign: Sign::Auto,
            grouping: Some(1),
            integer: 1,
            fraction: (0, 3),
            significant: (1, 21),
            digits: Digits::Fraction,
            rounding: Rounding::HalfExpand,
            increment: 1,
            strip: false,
            system: None,
        }
    }
}

pub struct Format {
    pub locale: Rc<Locale>,
    pub options: Options,
    /// The ten digits.
    digits: Vec<char>,
    /// The key prefix of the symbols: the locale's own digits' or the Latin ones'.
    symbols: &'static str,
}

/// A number's digits after rounding, and what the plural rules need of them.
struct Shown {
    whole: String,
    fraction: String,
    exponent: i32,
}

impl Shown {
    fn plain(&self) -> String {
        if self.fraction.is_empty() {
            self.whole.clone()
        } else {
            format!("{}.{}", self.whole, self.fraction)
        }
    }
}

impl Format {
    /// `common` is the locale `und`.
    pub fn new(locale: Rc<Locale>, common: &Locale, options: Options) -> Self {
        let own = locale.get("ns").unwrap_or("latn");
        let system = options.system.as_deref().unwrap_or(own);
        let digits: Vec<char> = common.text(&format!("D.{system}")).chars().collect();
        Self {
            symbols: if system == own || locale.get("N.d").is_none() {
                "n."
            } else {
                "N."
            },
            digits: if digits.len() == 10 {
                digits
            } else {
                ('0'..='9').collect()
            },
            locale,
            options,
        }
    }

    fn symbol(&self, key: &str) -> &str {
        self.locale.text(&format!("{}{key}", self.symbols))
    }

    /// Latin digits in the locale's.
    pub fn localized(&self, s: &str) -> String {
        s.chars()
            .map(|c| c.to_digit(10).map_or(c, |d| self.digits[d as usize]))
            .collect()
    }

    fn rounded(&self, d: &Decimal) -> (Decimal, i32) {
        let o = &self.options;
        let by_fraction = |d: &Decimal| {
            let mut r = d.clone();
            if o.increment > 1 {
                round_to_increment(&mut r, -o.fraction.1, o.increment, o.rounding);
            } else {
                r.round(-o.fraction.1, o.rounding);
            }
            (r, o.fraction.0)
        };
        let by_significant = |d: &Decimal| {
            let mut r = d.clone();
            r.round(d.point - o.significant.1, o.rounding);
            let top = if r.is_zero() { 1 } else { r.point };
            (r, (o.significant.0 - top).max(0))
        };
        match o.digits {
            Digits::Fraction => by_fraction(d),
            Digits::Significant => by_significant(d),
            Digits::Both(more) => {
                let significant = d.point - o.significant.1;
                let fraction = -o.fraction.1;
                if (significant <= fraction) == more {
                    by_significant(d)
                } else {
                    by_fraction(d)
                }
            }
        }
    }

    fn shown(&self, d: &Decimal, exponent: i32) -> Shown {
        let (r, least) = self.rounded(d);
        let mut whole: String = (0..r.point.max(0))
            .rev()
            .map(|i| (r.digit(i) + b'0') as char)
            .collect();
        while whole.len() < self.options.integer {
            whole.insert(0, '0');
        }
        let len = (r.digits.len() as i32 - r.point).max(0);
        let len = if self.options.strip && len == 0 {
            0
        } else {
            len.max(least)
        };
        Shown {
            whole,
            fraction: (1..=len).map(|i| (r.digit(-i) + b'0') as char).collect(),
            exponent,
        }
    }

    /// The compact pattern for a number of `magnitude` (the power of ten of its first digit),
    /// and whether it has a place for the currency.
    fn compact(&self, magnitude: i32, alpha: bool, count: &str) -> Option<(&str, bool)> {
        let magnitude = magnitude.min(14);
        let find = |key: &str| {
            let of = |count: &str| {
                let k = format!("{}{key}.{magnitude}.{count}", self.symbols);
                self.locale.get(&k)
            };
            of(count).or_else(|| of("other"))
        };
        let money =
            matches!(&self.options.style, Style::Currency { width, .. } if *width != Width::Long);
        if money {
            let found = alpha.then(|| find("ma")).flatten().or_else(|| find("m"));
            if let Some(pattern) = found {
                return Some((pattern, true));
            }
        }
        let long = self.options.notation == Notation::CompactLong;
        let pattern = find(if long { "l" } else { "s" })?;
        // Few languages put the sign between the word and the number.
        match pattern.split_once(';') {
            Some(_) if matches!(self.options.style, Style::Decimal) => Some((pattern, true)),
            Some((positive, _)) => Some((positive, false)),
            None => Some((pattern, false)),
        }
    }

    /// The power of ten a compact, scientific or engineering number is divided by.
    fn scale(&self, magnitude: i32) -> i32 {
        match self.options.notation {
            Notation::Standard => 0,
            Notation::Scientific => magnitude,
            Notation::Engineering => magnitude.div_euclid(3) * 3,
            _ => {
                let magnitude = magnitude.min(14);
                let Some((pattern, _)) = self.compact(magnitude, false, "other") else {
                    return 0;
                };
                let pattern = pattern.split(';').next().unwrap_or_default();
                let zeros = pattern_zeros(pattern);
                if zeros == 0 || strip_quotes(pattern) == "0" {
                    0
                } else {
                    magnitude + 1 - zeros
                }
            }
        }
    }

    fn currency(&self) -> Option<(&str, Width)> {
        match &self.options.style {
            Style::Currency { code, width, .. } => Some((code, *width)),
            _ => None,
        }
    }

    fn currency_symbol<'a>(&'a self, code: &'a str, width: Width) -> &'a str {
        let find = |kind: &str| self.locale.get(&format!("{kind}.{code}"));
        match width {
            Width::Code => None,
            Width::Narrow => find("cn").or_else(|| find("c")),
            _ => find("c"),
        }
        .unwrap_or(code)
    }

    /// The category the number has in the locale's cardinal rules, as it is shown.
    pub fn plural(&self, d: &Decimal, rules: &str) -> &'static str {
        if d.special.is_some() {
            return "other";
        }
        let (shown, _) = self.scaled(d);
        category(&self.locale, rules, &shown.plain(), shown.exponent)
    }

    /// The digits, and whether they are of a compact number.
    fn scaled(&self, d: &Decimal) -> (Shown, bool) {
        let compact = matches!(
            self.options.notation,
            Notation::CompactShort | Notation::CompactLong
        );
        if d.is_zero() {
            return (self.shown(d, 0), compact);
        }
        let mut scale = self.scale(d.point - 1);
        let divided = |scale: i32| {
            let mut x = d.clone();
            x.point -= scale;
            x
        };
        // Rounding can carry into the next power, as 999,999 does into a million.
        let (r, _) = self.rounded(&divided(scale));
        if !r.is_zero() && r.point - 1 + scale > d.point - 1 {
            let next = self.scale(d.point);
            if next != scale {
                scale = next;
            }
        }
        (self.shown(&divided(scale), scale), compact)
    }

    pub fn parts(&self, d: &Decimal) -> Parts {
        let (out, count) = self.unnamed(d, false, None);
        self.named(out, count)
    }

    /// The number with its sign, currency symbol and compact unit, and its plural category. A
    /// range gives the category (`count`) of its words.
    fn unnamed(&self, d: &Decimal, about: bool, count: Option<&str>) -> (Parts, &'static str) {
        let forced = count;
        let mut d = d.clone();
        if matches!(self.options.style, Style::Percent) && !d.is_zero() {
            d.point += 2;
        }
        let (shown, compact) = if d.special.is_some() {
            (
                Shown {
                    whole: String::new(),
                    fraction: String::new(),
                    exponent: 0,
                },
                false,
            )
        } else {
            self.scaled(&d)
        };
        let count = if d.special.is_some() {
            "other"
        } else {
            category(&self.locale, "p", &shown.plain(), shown.exponent)
        };
        // A compact pattern is chosen by the digits shown, not by what they stand for.
        let mantissa = if d.special.is_some() {
            "other"
        } else {
            category(&self.locale, "p", &shown.plain(), 0)
        };
        let zero = d.special.is_none()
            && shown
                .whole
                .bytes()
                .chain(shown.fraction.bytes())
                .all(|b| b == b'0');
        let sign = match self.options.sign {
            Sign::Never => None,
            _ if d.is_nan() && self.options.sign != Sign::Always => None,
            Sign::Auto => d.negative.then_some('-'),
            Sign::Always => Some(if d.negative { '-' } else { '+' }),
            Sign::ExceptZero => (!zero).then_some(if d.negative { '-' } else { '+' }),
            Sign::Negative => (d.negative && !zero).then_some('-'),
        };
        let (accounting, symbol, width) = match &self.options.style {
            Style::Currency {
                code,
                width,
                accounting,
            } => (*accounting, self.currency_symbol(code, *width), *width),
            _ => (false, "", Width::Short),
        };
        let money = !symbol.is_empty() && width != Width::Long;
        let compact_pattern = if compact && shown.exponent > 0 {
            let magnitude = shown.exponent + shown.whole.len() as i32 - 1;
            let alpha = money && next_to_letter(symbol, self.symbol("C"));
            self.compact(magnitude, alpha, forced.unwrap_or(mantissa))
        } else {
            None
        };
        let pattern = if let Some((pattern, true)) = compact_pattern {
            pattern
        } else if money {
            let key = if accounting { "A" } else { "C" };
            let plain = self.symbol(key);
            if next_to_letter(symbol, plain) {
                self.symbol(if accounting { "Aa" } else { "Ca" })
            } else {
                plain
            }
        } else if matches!(self.options.style, Style::Percent) {
            self.symbol("Q")
        } else {
            self.symbol("P")
        };
        let grouped = if compact_pattern.is_some() {
            self.symbol("P")
        } else {
            pattern
        };
        let number = self.digits_of(&d, &shown, grouped);
        let sign = match (about, sign) {
            (false, None) => "",
            (true, None) => "~",
            (about, Some('-')) => ["-", "~-"][usize::from(about)],
            (about, _) => ["+", "~+"][usize::from(about)],
        };
        let mut out = self.affixed(pattern, sign, symbol, number);
        if let Some((_, true)) = compact_pattern {
            // The words of such a pattern are its compact unit.
            out = out
                .into_iter()
                .flat_map(|(k, v)| match k {
                    "literal" => affix(&v.replace('\'', "''")),
                    _ => vec![(k, v)],
                })
                .collect();
        }
        if let Some((p, false)) = compact_pattern {
            // The compact affix goes between the number and its sign, currency and percent.
            let (before, after) = split_number(p);
            let first = out.iter().position(|(k, _)| is_digits(k)).unwrap_or(0);
            let last = out.iter().rposition(|(k, _)| is_digits(k)).unwrap_or(0) + 1;
            let mut tail: Parts = out.split_off(last);
            let digits = out.split_off(first);
            out.extend(affix(before));
            out.extend(digits);
            out.extend(affix(after));
            out.append(&mut tail);
        }
        (out, count)
    }

    /// `out` with the name of its unit or currency.
    fn named(&self, out: Parts, count: &str) -> Parts {
        match &self.options.style {
            Style::Currency {
                code,
                width: Width::Long,
                ..
            } => {
                let find = |c: &str| self.locale.get(&format!("cd.{code}.{c}"));
                let name = find(count)
                    .or_else(|| find("other"))
                    .or_else(|| self.locale.get(&format!("cd.{code}")))
                    .unwrap_or(code);
                let u = |c: &str| self.locale.get(&format!("{}u.{c}", self.symbols));
                let pattern = u(count).or_else(|| u("other")).unwrap_or("{0} {1}");
                wrap(pattern, out, "currency", Some(name))
            }
            Style::Unit { name, width } => self.with_unit(out, name, *width, count),
            _ => out,
        }
    }

    fn with_unit(&self, number: Parts, name: &str, width: Width, count: &str) -> Parts {
        let w = match width {
            Width::Long => 'l',
            Width::Narrow => 'n',
            _ => 's',
        };
        let l = &self.locale;
        let pattern = |unit: &str| {
            let find = |c: &str| l.get(&format!("u.{unit}.{w}.{c}"));
            find(count).or_else(|| find("other"))
        };
        if let Some(p) = pattern(name) {
            return wrap(p, number, "unit", None);
        }
        let Some((unit, per)) = name.split_once("-per-") else {
            return number;
        };
        let inner = pattern(unit).unwrap_or("{0}");
        if let Some(p) = l.get(&format!("u.{per}.{w}.per")) {
            return wrap(&p.replace("{0}", inner), number, "unit", None);
        }
        let one = l
            .get(&format!("u.{per}.{w}.one"))
            .or_else(|| l.get(&format!("u.{per}.{w}.other")))
            .unwrap_or_default();
        let p = l.text(&format!("u.per.{w}")).replace("{0}", inner);
        let p = p.replace("{1}", one.replace("{0}", "").trim());
        wrap(&p, number, "unit", None)
    }

    fn digits_of(&self, d: &Decimal, shown: &Shown, pattern: &str) -> Parts {
        match d.special {
            Some(Special::Nan) => return vec![("nan", self.symbol("n").into())],
            Some(Special::Infinity) => return vec![("infinity", self.symbol("i").into())],
            None => (),
        }
        let mut out = Parts::new();
        let money = self.currency().is_some();
        let either = |special: &str, plain: &str| {
            let key = format!("{}{special}", self.symbols);
            let own = if money { self.locale.get(&key) } else { None };
            own.unwrap_or(self.symbol(plain)).to_owned()
        };
        let (first, other) = groups(pattern);
        let whole = &shown.whole;
        match self.options.grouping {
            Some(least) if first > 0 && whole.len() >= first + least => {
                let mut cuts = vec![whole.len() - first];
                while let Some(&c) = cuts.last().filter(|&&c| c > other) {
                    cuts.push(c - other);
                }
                let mut from = 0;
                for &cut in cuts.iter().rev() {
                    out.push(("integer", self.localized(&whole[from..cut])));
                    out.push(("group", either("cg", "g")));
                    from = cut;
                }
                out.push(("integer", self.localized(&whole[from..])));
            }
            _ => out.push(("integer", self.localized(whole))),
        }
        if !shown.fraction.is_empty() {
            out.push(("decimal", either("cd", "d")));
            out.push(("fraction", self.localized(&shown.fraction)));
        }
        if matches!(
            self.options.notation,
            Notation::Scientific | Notation::Engineering
        ) {
            out.push(("exponentSeparator", self.symbol("e").into()));
            if shown.exponent < 0 {
                out.push(("exponentMinusSign", self.symbol("m").into()));
            }
            let e = shown.exponent.unsigned_abs().to_string();
            out.push(("exponentInteger", self.localized(&e)));
        }
        out
    }

    /// The number inside the affixes of `pattern` for its sign.
    fn affixed(&self, pattern: &str, sign: &str, symbol: &str, number: Parts) -> Parts {
        let (positive, negative) = split_unquoted(pattern, ';');
        let mut chosen = match negative {
            Some(n) if !sign.is_empty() && n.contains('-') => n.replace('-', sign),
            // Parentheses stand for the minus sign.
            Some(n) if sign.contains('-') => format!("{}{n}", sign.replace('-', "")),
            _ => format!("{sign}{positive}"),
        };
        if chosen.is_empty() {
            chosen = "0".into();
        }
        let (before, after) = split_number(&chosen);
        let mut out = self.symbols_in(before, symbol);
        // CLDR's currency spacing: a letter does not touch a digit.
        if before.ends_with('¤') && symbol.chars().last().is_some_and(wants_space) {
            out.push(("literal", "\u{a0}".into()));
        }
        out.extend(number);
        if after.starts_with('¤') && symbol.chars().next().is_some_and(wants_space) {
            out.push(("literal", "\u{a0}".into()));
        }
        out.extend(self.symbols_in(after, symbol));
        out
    }

    fn symbols_in(&self, affix: &str, symbol: &str) -> Parts {
        let mut out = Parts::new();
        for (c, quoted) in unquoted(affix) {
            let (kind, key) = match c {
                '¤' if !quoted => {
                    out.push(("currency", symbol.to_owned()));
                    continue;
                }
                '%' if !quoted => ("percentSign", "c"),
                '~' if !quoted => ("approximatelySign", "x"),
                '-' if !quoted => ("minusSign", "m"),
                '+' if !quoted => ("plusSign", "p"),
                _ => {
                    literal(&mut out, c.encode_utf8(&mut [0; 4]));
                    continue;
                }
            };
            // The marks for right-to-left text are not part of the sign.
            let text = self.symbol(key);
            let sign = text.trim_matches(MARKS);
            let (before, after) = text.split_once(sign).unwrap_or_default();
            literal(&mut out, before);
            out.push((kind, sign.to_owned()));
            literal(&mut out, after);
        }
        out
    }

    /// `a` to `b`; what both have around their digits is said once, unless it is a single
    /// character, as ICU has it.
    pub fn range(&self, a: &Decimal, b: &Decimal) -> Vec<(&'static str, String, &'static str)> {
        let tag = |parts: Parts, source: &'static str| {
            parts.into_iter().map(move |(k, v)| (k, v, source))
        };
        let (x, from) = self.unnamed(a, false, None);
        let (y, to) = self.unnamed(b, false, None);
        if x == y {
            let (x, count) = self.unnamed(a, true, None);
            return tag(self.named(x, count), "shared").collect();
        }
        let count = self
            .locale
            .get(&format!("q.{from}.{to}"))
            .unwrap_or("other");
        let digits = |k: &str| k != "compact" && is_digits(k);
        let split = |mut p: Parts| {
            let last = p.iter().rposition(|(k, _)| digits(k)).map_or(0, |i| i + 1);
            let after = p.split_off(last);
            let first = p.iter().position(|(k, _)| digits(k)).unwrap_or(0);
            let number = p.split_off(first);
            (p, number, after)
        };
        let ends = |count| {
            let end = |d| split(self.unnamed(d, false, count).0);
            (end(a), end(b))
        };
        let (mut x, mut y) = ends(Some(count));
        let size = |p: &Parts| p.iter().map(|(_, v)| v.chars().count()).sum::<usize>();
        let around = size(&x.0) + size(&x.2);
        let once = around > 1 && x.0 == y.0 && x.2 == y.2;
        if !once {
            (x, y) = ends(None);
        }
        let exponent = |p: &Parts| p.iter().any(|(k, _)| k.starts_with("exponent"));
        let repeated = !once && around > 0 || exponent(&x.1);
        let between = self.symbol("r").replace("{0}", "").replace("{1}", "");
        // A symbol on both sides of the dash needs room.
        let between = if repeated && !between.contains(char::is_whitespace) {
            format!(" {between} ")
        } else {
            between
        };
        let mut out: Vec<(&'static str, String)> = Vec::new();
        // The sources of the parts, until the words of a unit are around them.
        let mut sources = Vec::new();
        let mut add = |parts: Parts, source: &'static str| {
            sources.extend(parts.iter().map(|_| source));
            out.extend(parts);
        };
        let (shared, start, end) = ("shared", "startRange", "endRange");
        add(x.0, if once { shared } else { start });
        add(x.1, start);
        if !once {
            add(x.2, start);
        }
        add(vec![("literal", between)], shared);
        if !once {
            add(y.0, end);
        }
        add(y.1, end);
        add(y.2, if once { shared } else { end });
        let inner = out.len();
        let first = out.first().cloned();
        let named = self.named(out, count);
        let from = named
            .iter()
            .position(|p| Some(p) == first.as_ref())
            .unwrap_or(0);
        let source = |i: usize| match i.checked_sub(from) {
            Some(i) if i < inner => sources[i],
            _ => shared,
        };
        named
            .into_iter()
            .enumerate()
            .map(|(i, (k, v))| (k, v, source(i)))
            .collect()
    }
}

/// Rounds to a multiple of `increment` units of 10 to the power of `place`.
fn round_to_increment(d: &mut Decimal, place: i32, increment: u32, mode: Rounding) {
    if d.special.is_some() || d.point - place > 15 {
        return;
    }
    // Two more digits and a sticky one decide every rounding mode.
    let mut scaled = d.clone();
    scaled.point -= place;
    let mut whole = scaled.clone();
    whole.round(0, Rounding::Trunc);
    let units = whole.value().abs() as u64;
    let below = units % u64::from(increment);
    let exact = below == 0 && whole.digits == scaled.digits;
    if exact {
        return;
    }
    let twice = 2 * below;
    let more = whole.digits != scaled.digits;
    // The distance to the lower multiple, written as a digit after the point.
    let tail = match twice.cmp(&u64::from(increment)) {
        std::cmp::Ordering::Greater => 9,
        std::cmp::Ordering::Equal if more => 9,
        std::cmp::Ordering::Equal => 5,
        std::cmp::Ordering::Less => 1,
    };
    let multiple = units / u64::from(increment);
    let text = format!("{}{multiple}.{tail}", if d.negative { "-" } else { "" });
    let Some(mut q) = Decimal::parse(&text) else {
        return;
    };
    q.round(0, mode);
    let result = q.value().abs() as u64 * u64::from(increment);
    if let Some(mut r) = Decimal::parse(&result.to_string()) {
        r.negative = d.negative;
        if !r.is_zero() {
            r.point += place;
        }
        *d = r;
    }
}

fn is_digits(kind: &str) -> bool {
    matches!(
        kind,
        "integer" | "group" | "decimal" | "fraction" | "nan" | "infinity" | "compact"
    ) || kind.starts_with("exponent")
}

/// Whether CLDR wants a space between a currency sign ending in `c` and a digit: `c` is neither
/// a symbol nor a space.
fn wants_space(c: char) -> bool {
    c.is_alphanumeric() || (c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c))
}

/// Whether `symbol` would have a letter against the number in `pattern`.
fn next_to_letter(symbol: &str, pattern: &str) -> bool {
    let (before, _) = split_number(pattern);
    if before.contains('¤') {
        symbol.chars().last().is_some_and(char::is_alphabetic)
    } else {
        symbol.chars().next().is_some_and(char::is_alphabetic)
    }
}

/// The characters of a pattern, and whether each was quoted.
pub fn unquoted(s: &str) -> impl Iterator<Item = (char, bool)> + '_ {
    let mut quoted = false;
    let mut chars = s.chars().peekable();
    std::iter::from_fn(move || {
        loop {
            let c = chars.next()?;
            if c != '\'' {
                return Some((c, quoted));
            }
            if chars.peek() == Some(&'\'') {
                chars.next();
                return Some(('\'', true));
            }
            quoted = !quoted;
        }
    })
}

fn strip_quotes(s: &str) -> String {
    unquoted(s).map(|(c, _)| c).collect()
}

fn pattern_zeros(pattern: &str) -> i32 {
    unquoted(pattern).filter(|&(c, q)| c == '0' && !q).count() as i32
}

fn split_unquoted(s: &str, at: char) -> (&str, Option<&str>) {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        if c == '\'' {
            quoted = !quoted;
        } else if c == at && !quoted {
            return (&s[..i], Some(&s[i + c.len_utf8()..]));
        }
    }
    (s, None)
}

/// What a pattern has before and after its number.
fn split_number(pattern: &str) -> (&str, &str) {
    let mut quoted = false;
    let mut range = None;
    for (i, c) in pattern.char_indices() {
        if c == '\'' {
            quoted = !quoted;
        } else if !quoted && "#0,.".contains(c) {
            // The point of a compact unit ("0 Tsd.") is not part of the number.
            match range {
                None if c == '#' || c == '0' => range = Some((i, i + 1)),
                Some((a, b)) if b == i => range = Some((a, i + 1)),
                _ => (),
            }
        }
    }
    range.map_or((pattern, ""), |(a, b)| (&pattern[..a], &pattern[b..]))
}

/// The sizes of the first group and the ones above it.
fn groups(pattern: &str) -> (usize, usize) {
    let (positive, _) = split_unquoted(pattern, ';');
    let whole = positive.split('.').next().unwrap_or_default();
    let mut sizes = whole
        .rsplit(',')
        .map(|g| g.chars().filter(|c| "#0".contains(*c)).count());
    let first = sizes.next().unwrap_or(0);
    match sizes.next() {
        None => (0, 0),
        Some(second) if whole.matches(',').count() > 1 => (first, second),
        Some(_) => (first, first),
    }
}

/// The invisible marks that set the direction of text.
const MARKS: [char; 3] = ['\u{200e}', '\u{200f}', '\u{61c}'];

fn literal(out: &mut Parts, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(("literal", s)) => s.push_str(text),
        _ => out.push(("literal", text.into())),
    }
}

/// The text beside a compact number: words are `compact`, the spaces around them `literal`.
fn affix(s: &str) -> Parts {
    let text = strip_quotes(s);
    let word = text.trim_matches(|c: char| c.is_whitespace() || MARKS.contains(&c));
    if word.is_empty() {
        return if text.is_empty() {
            vec![]
        } else {
            vec![("literal", text)]
        };
    }
    let start = text.find(word).unwrap_or(0);
    let mut out = Parts::new();
    for (kind, piece) in [
        ("literal", &text[..start]),
        ("compact", word),
        ("literal", &text[start + word.len()..]),
    ] {
        if !piece.is_empty() {
            out.push((kind, piece.into()));
        }
    }
    out
}

/// `number` in place of `{0}`, with the words around it as `kind`; `{1}` is `name`.
fn wrap(pattern: &str, number: Parts, kind: &'static str, name: Option<&str>) -> Parts {
    let mut out = Parts::new();
    let (before, after) = pattern.split_once("{0}").unwrap_or((pattern, ""));
    let push = |out: &mut Parts, s: &str| {
        let s = s.replace("{1}", name.unwrap_or_default());
        for (k, v) in affix(&s.replace('\'', "''")) {
            out.push((if k == "compact" { kind } else { k }, v));
        }
    };
    push(&mut out, before);
    if pattern.contains("{0}") {
        out.extend(number);
    }
    push(&mut out, after);
    out
}

/// The plural category of `shown` (Latin digits with a point) by the locale's rules under
/// `rules`: `p` cardinal, `o` ordinal. `exponent` is the power of ten of a compact, scientific or engineering number.
pub fn category(locale: &Locale, rules: &str, shown: &str, exponent: i32) -> &'static str {
    // The rules see the value of such a number, not its digits: `1E4 bits`.
    let (whole, fraction) = shown.split_once('.').unwrap_or((shown, ""));
    let mut whole = whole.to_owned();
    let mut fraction = fraction.to_owned();
    for _ in 0..exponent.clamp(0, 30) {
        whole.push(if fraction.is_empty() {
            '0'
        } else {
            fraction.remove(0)
        });
    }
    for _ in 0..exponent.saturating_neg().clamp(0, 30) {
        fraction.insert(0, whole.pop().unwrap_or('0'));
    }
    if whole.is_empty() {
        whole.push('0');
    }
    let trimmed = fraction.trim_end_matches('0');
    // Every rule is about remainders of at most a million, so the last digits decide.
    let short = |s: &str| -> f64 {
        let tail = &s[s.len().saturating_sub(15)..];
        let v: f64 = tail.parse().unwrap_or(0.);
        if s.len() > 15 && v == 0. { 1e15 } else { v }
    };
    let i = short(&whole);
    let operand = |c: &str| match c {
        "n" if trimmed.is_empty() => Some(i),
        // No rule lists a number with a fraction that is not zero.
        "n" => None,
        "i" => Some(i),
        "v" => Some(fraction.len() as f64),
        "w" => Some(trimmed.len() as f64),
        "f" => Some(short(&fraction)),
        "t" => Some(short(trimmed)),
        "c" | "e" => Some(f64::from(exponent)),
        _ => None,
    };
    let relation = |s: &str| -> bool {
        let (left, equal, right) = if let Some((l, r)) = s.split_once("!=") {
            (l, false, r)
        } else if let Some((l, r)) = s.split_once('=') {
            (l, true, r)
        } else {
            return false;
        };
        let (name, modulus) = left.split_once('%').unwrap_or((left, ""));
        let value = operand(name).map(|v| match modulus.parse::<f64>() {
            Ok(m) => v % m,
            Err(_) => v,
        });
        let within = value.is_some_and(|v| {
            right.split(',').any(|r| {
                let (low, high) = r.split_once("..").unwrap_or((r, r));
                low.parse::<f64>().is_ok_and(|l| v >= l)
                    && high.parse::<f64>().is_ok_and(|h| v <= h)
            })
        });
        within == equal
    };
    // Only `many` can hold beside another: French and others have it for every power of ten below 0.
    for name in ["many", "zero", "one", "two", "few"] {
        if let Some(rule) = locale.get(&format!("{rules}.{name}"))
            && rule
                .split(" or ")
                .any(|all| all.split(" and ").all(relation))
        {
            return name;
        }
    }
    "other"
}
