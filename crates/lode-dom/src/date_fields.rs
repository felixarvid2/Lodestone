//! What a date or time input shows and how it is edited: one field for each part of its value
//! (month, day, year, hour ...), in the order and with the separators of US English, the
//! language the engine reports to pages.
//!
//! The value of the control is the one of HTML (`2026-12-24`) while every field is filled and
//! the date exists, else empty: what the user entered so far is kept beside it.

use crate::forms::{current_text, input_type};
use crate::{Document, ElementData, Mutation, Namespace, NodeId, numeric};

/// A part of a date or time that the user edits on its own.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Year,
    Month,
    Day,
    Week,
    Hour,
    Minute,
    Second,
    Milli,
    /// AM or PM.
    Half,
}

const FIELDS: usize = Field::Half as usize + 1;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The types of `<input>` with fields.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Date,
    Time,
    Local,
    Month,
    Week,
}

impl Kind {
    /// The kind of the `<input>` `d`, if it has one.
    pub fn of(d: &ElementData) -> Option<Kind> {
        if d.namespace != Namespace::Html || d.name != "input" {
            return None;
        }
        let ty = d.attr("type")?;
        [Kind::Date, Kind::Time, Kind::Local, Kind::Month, Kind::Week]
            .into_iter()
            .find(|k| ty.eq_ignore_ascii_case(k.name()))
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Date => "date",
            Kind::Time => "time",
            Kind::Local => "datetime-local",
            Kind::Month => "month",
            Kind::Week => "week",
        }
    }
}

/// A piece of what the control shows: a field, or the text between two of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub field: Option<Field>,
    pub text: String,
}

/// The fields of one control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateFields {
    pub kind: Kind,
    values: [Option<u32>; FIELDS],
    /// Whether it shows seconds, and thousandths of a second.
    seconds: bool,
    millis: bool,
    /// Which field, counted from the first, takes the keys, and how many digits it got since.
    active: usize,
    typed: u32,
}

/// A step of the user's editing.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FieldEdit<'a> {
    /// Typed or pasted text.
    Insert(&'a str),
    /// Empties the field.
    Clear,
    Previous,
    Next,
    First,
    Last,
    /// One up or down, around at the ends; an empty year starts at `year`.
    Step {
        up: bool,
        year: u32,
    },
}

/// What an edit changed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FieldChange {
    None,
    /// What is shown, or which field is active.
    Shown,
    Value,
}

impl DateFields {
    /// The fields of `value`, which is sanitized: a value of the kind, or empty.
    fn new(kind: Kind, d: &ElementData, value: &str) -> Self {
        let scale = numeric::Scale::new(d, kind.name());
        // Seconds are there when the steps or the value have some.
        let off = |unit: f64| {
            matches!(kind, Kind::Time | Kind::Local) && scale.step.is_some_and(|s| s % unit != 0.0)
        };
        let mut f = DateFields {
            kind,
            values: [None; FIELDS],
            seconds: off(60_000.0),
            millis: off(1_000.0),
            active: 0,
            typed: 0,
        };
        let (date, time) = match kind {
            Kind::Time => ("", value),
            Kind::Local => value.split_once('T').unwrap_or_default(),
            _ => (value, ""),
        };
        let mut date = date.split('-');
        f.put(Field::Year, date.next());
        if kind == Kind::Week {
            f.put(Field::Week, date.next().and_then(|w| w.strip_prefix('W')));
        } else {
            f.put(Field::Month, date.next());
            f.put(Field::Day, date.next());
        }
        let mut time = time.split([':', '.']);
        f.put(Field::Hour, time.next());
        f.put(Field::Minute, time.next());
        let (second, milli) = (time.next(), time.next());
        if let Some(h) = f.values[Field::Hour as usize] {
            f.values[Field::Hour as usize] = Some((h + 11) % 12 + 1);
            f.values[Field::Half as usize] = Some(h / 12);
            f.put(Field::Second, Some(second.unwrap_or("0")));
            f.put(Field::Milli, Some(&format!("{:0<3}", milli.unwrap_or(""))));
        }
        f.seconds |= second.is_some();
        f.millis |= milli.is_some();
        f.seconds |= f.millis;
        f
    }

    fn put(&mut self, field: Field, digits: Option<&str>) {
        self.values[field as usize] = digits.and_then(|d| d.parse().ok());
    }

    fn get(&self, field: Field) -> Option<u32> {
        self.values[field as usize]
    }

    /// The fields and the texts around them, in order.
    fn layout(&self) -> Vec<Result<Field, &'static str>> {
        use Field as F;
        let mut out = Vec::new();
        match self.kind {
            Kind::Date | Kind::Local => {
                out.extend([Ok(F::Month), Err("/"), Ok(F::Day), Err("/"), Ok(F::Year)])
            }
            Kind::Month => out.extend([Ok(F::Month), Err(" "), Ok(F::Year)]),
            Kind::Week => out.extend([Err("Week "), Ok(F::Week), Err(", "), Ok(F::Year)]),
            Kind::Time => {}
        }
        if self.kind == Kind::Local {
            out.push(Err(", "));
        }
        if matches!(self.kind, Kind::Time | Kind::Local) {
            out.extend([Ok(F::Hour), Err(":"), Ok(F::Minute)]);
            if self.seconds {
                out.extend([Err(":"), Ok(F::Second)]);
            }
            if self.millis {
                out.extend([Err("."), Ok(F::Milli)]);
            }
            out.extend([Err(" "), Ok(F::Half)]);
        }
        out
    }

    fn fields(&self) -> Vec<Field> {
        self.layout().into_iter().flatten().collect()
    }

    /// The smallest and the largest number of `field`.
    fn range(field: Field) -> (u32, u32) {
        match field {
            Field::Year => (1, 275_760),
            Field::Month | Field::Hour => (1, 12),
            Field::Day => (1, 31),
            Field::Week => (1, 53),
            Field::Minute | Field::Second => (0, 59),
            Field::Milli => (0, 999),
            Field::Half => (0, 1),
        }
    }

    /// `field` with the number `n`, or empty.
    fn text(&self, field: Field, n: Option<u32>) -> String {
        let letters = matches!(self.kind, Kind::Date | Kind::Local);
        let Some(n) = n else {
            return match field {
                Field::Year if letters => "yyyy",
                Field::Month if letters => "mm",
                Field::Day => "dd",
                Field::Month => "---------",
                Field::Year => "----",
                Field::Milli => "---",
                _ => "--",
            }
            .to_owned();
        };
        match field {
            Field::Year => format!("{n:04}"),
            Field::Milli => format!("{n:03}"),
            Field::Half => ["AM", "PM"][usize::from(n > 0)].to_owned(),
            Field::Month if self.kind == Kind::Month => {
                MONTHS[(n.clamp(1, 12) - 1) as usize].to_owned()
            }
            _ => format!("{n:02}"),
        }
    }

    /// What the control shows.
    pub fn pieces(&self) -> Vec<Piece> {
        let piece = |p| match p {
            Ok(f) => Piece {
                field: Some(f),
                text: self.text(f, self.get(f)),
            },
            Err(text) => Piece {
                field: None,
                text: String::from(text),
            },
        };
        self.layout().into_iter().map(piece).collect()
    }

    /// The longest text of each field, for the width of the control.
    pub fn widest(&self) -> Vec<Piece> {
        let mut pieces = self.pieces();
        for p in &mut pieces {
            let Some(f) = p.field else { continue };
            let longest = match f {
                Field::Month if self.kind == Kind::Month => Some(9),
                Field::Half => Some(1),
                Field::Year => Some(p.text.len().max(4) as u32),
                _ => None,
            };
            p.text = match (f, longest) {
                (Field::Year, Some(n)) => "0".repeat(n as usize),
                _ => self.text(f, longest.or(Some(0))),
            };
        }
        pieces
    }

    /// Whether some fields are filled, but not all, or there is no such date.
    pub fn is_unfinished(&self) -> bool {
        self.fields().into_iter().any(|f| self.get(f).is_some()) && self.value().is_none()
    }

    /// The characters of what is shown that the active field has.
    pub fn active_range(&self) -> (usize, usize) {
        let mut at = 0;
        let mut index = 0;
        for p in self.pieces() {
            let end = at + p.text.chars().count();
            if p.field.is_some() {
                if index == self.active {
                    return (at, end);
                }
                index += 1;
            }
            at = end;
        }
        (0, 0)
    }

    /// The HTML value, if every field has a number and there is such a date.
    fn value(&self) -> Option<String> {
        use Field as F;
        let n = |f| self.get(f);
        let date = match self.kind {
            Kind::Time => String::new(),
            Kind::Week => format!("{:04}-W{:02}", n(F::Year)?, n(F::Week)?),
            Kind::Month => format!("{:04}-{:02}", n(F::Year)?, n(F::Month)?),
            Kind::Date | Kind::Local => {
                format!("{:04}-{:02}-{:02}", n(F::Year)?, n(F::Month)?, n(F::Day)?)
            }
        };
        let time = match self.kind {
            Kind::Time | Kind::Local => {
                let hour = n(F::Hour)?;
                if hour == 0 {
                    return None;
                }
                let hour = hour % 12 + 12 * n(F::Half)?;
                let part = |shown: bool, f| if shown { n(f) } else { Some(0) };
                format!(
                    "{hour:02}:{:02}:{:02}.{:03}",
                    n(F::Minute)?,
                    part(self.seconds, F::Second)?,
                    part(self.millis, F::Milli)?
                )
            }
            _ => String::new(),
        };
        let all = match self.kind {
            Kind::Local => format!("{date}T{time}"),
            _ => date + &time,
        };
        let v = numeric::sanitize(self.kind.name(), &all);
        let number = numeric::parse(self.kind.name(), &v)?;
        numeric::format(self.kind.name(), number)
    }

    /// Makes the field at `index` the active one. A number begun with 0 is one the field has.
    fn go(&mut self, index: usize) {
        let fields = self.fields();
        if let Some(&f) = fields.get(self.active) {
            let (min, max) = Self::range(f);
            let v = &mut self.values[f as usize];
            *v = v.map(|n| n.clamp(min, max));
        }
        self.active = index.min(fields.len().saturating_sub(1));
        self.typed = 0;
    }

    fn digit(&mut self, field: Field, digit: u32) {
        let (_, max) = Self::range(field);
        let room = match field {
            Field::Year => 6,
            Field::Milli => 3,
            _ => 2,
        };
        let before = self.get(field).filter(|_| self.typed > 0).unwrap_or(0);
        let longer = before * 10 + digit;
        let fits = self.typed < room && longer <= max;
        let n = if fits { longer } else { digit };
        self.typed = if fits { self.typed + 1 } else { 1 };
        self.values[field as usize] = Some(n);
        // Nothing more fits: on to the next field.
        if self.typed == room || n * 10 > max {
            let next = self.active + 1;
            if next < self.fields().len() {
                self.go(next);
            }
        }
    }

    fn letter(&mut self, field: Field, c: char) {
        let c = c.to_ascii_uppercase();
        match field {
            Field::Half => match c {
                'A' => self.values[field as usize] = Some(0),
                'P' => self.values[field as usize] = Some(1),
                _ => {}
            },
            Field::Month if self.kind == Kind::Month => {
                // The next month that begins with the letter.
                let now = self.get(field).unwrap_or(0);
                let next = (1..=12)
                    .map(|k| (now + k - 1) % 12 + 1)
                    .find(|&m| MONTHS[(m - 1) as usize].starts_with(c));
                if next.is_some() {
                    self.values[field as usize] = next;
                }
            }
            _ => {}
        }
    }

    fn edit(&mut self, edit: FieldEdit<'_>) {
        let fields = self.fields();
        let Some(&field) = fields.get(self.active) else {
            return;
        };
        match edit {
            FieldEdit::Previous => self.go(self.active.saturating_sub(1)),
            FieldEdit::Next => self.go(self.active + 1),
            FieldEdit::First => self.go(0),
            FieldEdit::Last => self.go(usize::MAX),
            FieldEdit::Clear => {
                self.values[field as usize] = None;
                self.typed = 0;
            }
            FieldEdit::Step { up, year } => {
                let (min, max) = Self::range(field);
                let n = match self.get(field) {
                    None if field == Field::Year => year,
                    None => {
                        if up {
                            min
                        } else {
                            max
                        }
                    }
                    Some(n) if up => {
                        if n >= max {
                            min
                        } else {
                            n + 1
                        }
                    }
                    Some(n) if n <= min => max,
                    Some(n) => n - 1,
                };
                self.values[field as usize] = Some(n);
                self.typed = 0;
            }
            FieldEdit::Insert(text) => {
                for c in text.chars().take(64) {
                    let Some(&field) = fields.get(self.active) else {
                        return;
                    };
                    match c.to_digit(10) {
                        Some(d) if field != Field::Half => self.digit(field, d),
                        Some(_) => {}
                        None if c.is_ascii_alphabetic() => self.letter(field, c),
                        // A separator ends the field that got a number.
                        None if self.typed > 0 => self.go(self.active + 1),
                        None => {}
                    }
                }
            }
        }
    }
}

/// The fields of the date or time input `node`; `None` for any other node.
pub fn date_fields(doc: &Document, node: NodeId) -> Option<DateFields> {
    let d = doc.element(node)?;
    let kind = Kind::of(d)?;
    debug_assert!(input_type(d).is_some_and(|t| t.is_text_field()));
    let value = current_text(doc, node);
    let name = kind.name();
    // What the user entered counts while the value is the one it gave.
    if let Some(f) = doc.form.fields.get(&node)
        && f.kind == kind
        && numeric::parse(name, &f.value().unwrap_or_default()) == numeric::parse(name, &value)
    {
        return Some((**f).clone());
    }
    Some(DateFields::new(kind, d, &value))
}

impl Document {
    /// Applies `edit` to the active field of the date or time input `node`.
    pub fn edit_date_field(&mut self, node: NodeId, edit: FieldEdit<'_>) -> FieldChange {
        let (Some(old), Some(d)) = (date_fields(self, node), self.element(node)) else {
            return FieldChange::None;
        };
        let mut new = old.clone();
        // A whole value is pasted as one.
        let pasted = match edit {
            FieldEdit::Insert(t) => {
                let v = numeric::sanitize(old.kind.name(), t.trim());
                (!v.is_empty()).then(|| DateFields::new(old.kind, d, &v))
            }
            _ => None,
        };
        match pasted {
            Some(p) => new = p,
            None => new.edit(edit),
        }
        if new == old {
            return FieldChange::None;
        }
        let before = current_text(self, node);
        let value = new.value().unwrap_or_default();
        let shown = new.values != old.values;
        self.form.fields.insert(node, Box::new(new));
        if value != before {
            self.form.values.insert(node, value);
        }
        if shown {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        if current_text(self, node) == before {
            FieldChange::Shown
        } else {
            FieldChange::Value
        }
    }

    /// Makes the field at, or nearest before, the character `at` of what the date or time input
    /// `node` shows the active one.
    pub fn activate_date_field(&mut self, node: NodeId, at: usize) {
        let Some(mut f) = date_fields(self, node) else {
            return;
        };
        let (mut pos, mut index, mut found) = (0, 0, 0);
        for p in f.pieces() {
            if p.field.is_some() {
                if pos <= at {
                    found = index;
                }
                index += 1;
            }
            pos += p.text.chars().count();
        }
        f.go(found);
        self.form.fields.insert(node, Box::new(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Attribute;

    fn input(attrs: &[(&str, &str)]) -> (Document, NodeId) {
        let mut d = Document::new();
        let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
        let n = d.create_element("input", a);
        d.append_child(d.root(), n).unwrap();
        (d, n)
    }

    fn shown(d: &Document, n: NodeId) -> String {
        crate::forms::control_text(d, n).unwrap().text
    }

    #[test]
    fn the_values_in_us_english() {
        for (ty, value, text) in [
            ("date", "2026-12-24", "12/24/2026"),
            ("date", "", "mm/dd/yyyy"),
            ("date", "2026-13-24", "mm/dd/yyyy"),
            ("DATE", "0044-01-02", "01/02/0044"),
            ("time", "13:05", "01:05 PM"),
            ("time", "00:05", "12:05 AM"),
            ("time", "12:05:09", "12:05:09 PM"),
            ("time", "12:05:09.5", "12:05:09.500 PM"),
            ("time", "", "--:-- --"),
            ("datetime-local", "2026-12-24T09:30", "12/24/2026, 09:30 AM"),
            ("datetime-local", "", "mm/dd/yyyy, --:-- --"),
            ("month", "2026-12", "December 2026"),
            ("month", "", "--------- ----"),
            ("week", "2026-W52", "Week 52, 2026"),
            ("week", "", "Week --, ----"),
        ] {
            let (d, n) = input(&[("type", ty), ("value", value)]);
            assert_eq!(shown(&d, n), text, "{ty} {value}");
        }
    }

    #[test]
    fn steps_go_around_and_letters_pick_a_month() {
        let (mut d, n) = input(&[("type", "month"), ("value", "2026-12")]);
        let step = |up| FieldEdit::Step { up, year: 2000 };
        assert_eq!(d.edit_date_field(n, step(true)), FieldChange::Value);
        assert_eq!(current_text(&d, n), "2026-01");
        d.edit_date_field(n, FieldEdit::Insert("j"));
        assert_eq!(shown(&d, n), "June 2026");
        d.edit_date_field(n, FieldEdit::Insert("j"));
        assert_eq!(shown(&d, n), "July 2026");
        d.edit_date_field(n, FieldEdit::Next);
        d.edit_date_field(n, FieldEdit::Clear);
        assert_eq!(
            (shown(&d, n), current_text(&d, n)),
            ("July ----".into(), "".into())
        );
        d.edit_date_field(n, step(false));
        assert_eq!(current_text(&d, n), "2000-07");
    }

    #[test]
    fn a_new_attribute_shows_until_there_is_input() {
        let (mut d, n) = input(&[("type", "date"), ("value", "2026-12-24")]);
        d.activate_date_field(n, 4);
        assert_eq!(date_fields(&d, n).unwrap().active_range(), (3, 5));
        assert!(d.set_attribute(n, "value", "2025-01-02"));
        assert_eq!(shown(&d, n), "01/02/2025");
        d.edit_date_field(n, FieldEdit::Insert("9"));
        assert_eq!(shown(&d, n), "09/02/2025");
        d.reset_control(n);
        assert_eq!(shown(&d, n), "01/02/2025");
    }
}
