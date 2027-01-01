//! CSS Gaps 1 §4: gap decoration value lists and the `repeat()` notation of the
//! `column-rule-*`, `row-rule-*` and `rule-*` properties.
//!
//! Each of `column-rule-width`, `column-rule-style` and `column-rule-color` (and their `row-`
//! forms) takes a comma-separated list of values where an item is either one value or a
//! `repeat(<integer [1,∞]>, <value>#)` / `repeat(auto, <value>#)` notation (§4.5). At most one
//! `auto` repeater is allowed in a list. The `rule-width`, `rule-style` and `rule-color`
//! shorthands set the column and row longhands to the same list (§4.1–4.3).
//!
//! Computed values keep the repeater structure with the inner values computed and the repeat
//! count resolved (§4.1–4.3: the computed value is "as specified" for style and color, and a
//! list of absolute lengths snapped as a border width for width). Expanding a list into the
//! gaps of a layout and painting the decorations are later steps: multicol painting uses the
//! first value of each list.
//!
//! Limits (see `docs/SECURITY_MODEL.md`): at most [`MAX_GAP_RULE_ITEMS`] top-level items per
//! list, at most [`MAX_GAP_RULE_REPEAT_VALUES`] values inside one `repeat()`, and integer repeat
//! counts clamped to [`MAX_GAP_RULE_REPEAT_COUNT`]. A `repeat()` inside a `repeat()` is invalid
//! in the grammar, so parsing and computed values are linear in the tokens of the declaration
//! and never expand a repeater.

use crate::tokenizer::Token;
use crate::values::{Ctx, SpecNumber};

/// Most top-level items kept in one gap decoration value list.
pub const MAX_GAP_RULE_ITEMS: usize = 32;
/// Most values kept inside one `repeat()`.
pub const MAX_GAP_RULE_REPEAT_VALUES: usize = 32;
/// Largest integer repeat count; larger counts are clamped to it at parse time.
pub const MAX_GAP_RULE_REPEAT_COUNT: u32 = 1000;

/// The first argument of a `repeat()` notation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GapRepeat {
    /// `repeat(auto, ...)`: fills the gaps not covered by the rest of the list.
    Auto,
    /// `repeat(<integer>, ...)`: repeats the values the given number of times (1 or more).
    Count(u32),
}

/// One item of a gap decoration value list.
#[derive(Clone, Debug, PartialEq)]
pub enum GapItem<T> {
    /// One value for one gap.
    Value(T),
    /// A `repeat()` notation with its repeat count and its pattern values.
    Repeat(GapRepeat, Vec<T>),
}

/// A computed gap decoration value list. It is never empty.
#[derive(Clone, Debug, PartialEq)]
pub struct GapList<T>(pub Vec<GapItem<T>>);

impl<T> GapList<T> {
    /// A one-item list with only `value` (the initial value and a single-value shorthand).
    pub fn single(value: T) -> Self {
        GapList(vec![GapItem::Value(value)])
    }

    /// Every value in [list order](GapItem), including the values inside a `repeat()`, in the
    /// order they appear.
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.0.iter().flat_map(|item| match item {
            GapItem::Value(v) => std::slice::from_ref(v),
            GapItem::Repeat(_, values) => values.as_slice(),
        })
    }

    /// Every value in list order, mutably.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().flat_map(|item| match item {
            GapItem::Value(v) => std::slice::from_mut(v),
            GapItem::Repeat(_, values) => values.as_mut_slice(),
        })
    }

    /// The first value of the list: the value of the first item, or the first pattern value of
    /// a leading `repeat()`. `None` only for a list built empty.
    pub fn first_value(&self) -> Option<&T> {
        match self.0.first()? {
            GapItem::Value(v) => Some(v),
            GapItem::Repeat(_, values) => values.first(),
        }
    }

    /// The computed CSS text of the list (CSS Gaps 1 §4): items joined by `, `, with `repeat()`
    /// kept as written and its inner values serialized by `value`.
    pub fn serialize_with(&self, value: impl Fn(&T) -> String) -> String {
        let mut out = String::new();
        for (i, item) in self.0.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            match item {
                GapItem::Value(v) => out.push_str(&value(v)),
                GapItem::Repeat(repeat, values) => {
                    out.push_str("repeat(");
                    match repeat {
                        GapRepeat::Auto => out.push_str("auto"),
                        GapRepeat::Count(n) => out.push_str(&n.to_string()),
                    }
                    out.push_str(", ");
                    for (j, v) in values.iter().enumerate() {
                        if j > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(&value(v));
                    }
                    out.push(')');
                }
            }
        }
        out
    }
}

/// A repeat count as specified: `auto`, a known integer, or a `calc()` resolved at
/// computed-value time.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecGapRepeat {
    Auto,
    Count(SpecNumber),
}

/// One specified item of a gap decoration list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecGapItem<T> {
    Value(T),
    Repeat(SpecGapRepeat, Vec<T>),
}

/// A specified gap decoration list (non-empty, at most [`MAX_GAP_RULE_ITEMS`] items).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecGapList<T>(pub Vec<SpecGapItem<T>>);

impl<T> SpecGapList<T> {
    /// A one-item list with `value` (used by single-value shorthands).
    pub(crate) fn single(value: T) -> Self {
        SpecGapList(vec![SpecGapItem::Value(value)])
    }

    /// Resolve the list to a computed one, mapping each value with `value` and resolving repeat
    /// counts against `ctx`. `None` when a deferred repeat count is not a positive integer.
    pub(crate) fn compute<U>(
        &self,
        ctx: &Ctx,
        mut value: impl FnMut(&T) -> U,
    ) -> Option<GapList<U>> {
        let mut out = Vec::with_capacity(self.0.len());
        for item in &self.0 {
            out.push(match item {
                SpecGapItem::Value(v) => GapItem::Value(value(v)),
                SpecGapItem::Repeat(repeat, values) => {
                    let repeat = match repeat {
                        SpecGapRepeat::Auto => GapRepeat::Auto,
                        SpecGapRepeat::Count(n) => {
                            let count = n.resolve_f64(ctx)?;
                            // CSS Values 4 §10.12: a calculation for an integer rounds half up.
                            let count = if count.is_finite() {
                                (count + 0.5).floor()
                            } else {
                                count
                            };
                            if !count.is_finite() || count < 1.0 {
                                return None;
                            }
                            GapRepeat::Count(count.min(f64::from(MAX_GAP_RULE_REPEAT_COUNT)) as u32)
                        }
                    };
                    GapItem::Repeat(repeat, values.iter().map(&mut value).collect())
                }
            });
        }
        Some(GapList(out))
    }
}

/// `repeat(<integer [1,∞]> | auto, <value>#)` (CSS Gaps 1 §4.5).
fn parse_repeat_count(toks: &[Token]) -> Option<SpecGapRepeat> {
    match toks {
        [
            Token::Number {
                value,
                is_int: true,
            },
        ] => {
            if !value.is_finite() || *value < 1.0 {
                return None;
            }
            Some(SpecGapRepeat::Count(SpecNumber::Known(
                value.min(f64::from(MAX_GAP_RULE_REPEAT_COUNT)),
            )))
        }
        [Token::Number { .. }] => None,
        _ => {
            let n = SpecNumber::from_math(toks)?;
            if let SpecNumber::Known(v) = &n
                && (!v.is_finite() || *v < 1.0 || v.fract() != 0.0)
            {
                return None;
            }
            Some(SpecGapRepeat::Count(n))
        }
    }
}

/// Parses a comma-separated gap decoration value list (CSS Gaps 1 §4.1–4.3, §4.5) with
/// `parse_value` for one value of the property. At most one `auto` repeater is accepted, and
/// an item must be one value or one `repeat()` spanning the whole item.
pub(crate) fn parse_list<T>(
    toks: &[Token],
    parse_value: fn(&[Token]) -> Option<T>,
) -> Option<SpecGapList<T>> {
    if toks.is_empty() {
        return None;
    }
    let parts = crate::gradient::split_commas(toks);
    if parts.len() > MAX_GAP_RULE_ITEMS {
        return None;
    }
    let mut items = Vec::with_capacity(parts.len());
    let mut auto_seen = false;
    for part in parts {
        if part.is_empty() {
            return None;
        }
        let repeat = matches!(
            part.first(),
            Some(Token::Function(name)) if name.eq_ignore_ascii_case("repeat")
        );
        if repeat {
            items.push(parse_repeat(part, parse_value, &mut auto_seen)?);
        } else {
            items.push(SpecGapItem::Value(parse_value(part)?));
        }
    }
    Some(SpecGapList(items))
}

fn parse_repeat<T>(
    part: &[Token],
    parse_value: fn(&[Token]) -> Option<T>,
    auto_seen: &mut bool,
) -> Option<SpecGapItem<T>> {
    let (end, closed) = crate::parser::skip_block(part, 0);
    if !closed || end != part.len() || part.last() != Some(&Token::RParen) {
        return None;
    }
    let inner = &part[1..part.len() - 1];
    // `repeat(<count>, <value>#)`: only the first top-level comma separates the count from
    // the value list; the rest are the value list's own separators.
    let mut depth = 0usize;
    let mut comma = None;
    for (i, t) in inner.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
            Token::RParen | Token::RBracket | Token::RBrace => {
                depth = depth.saturating_sub(1);
            }
            Token::Comma if depth == 0 => {
                comma = Some(i);
                break;
            }
            _ => {}
        }
    }
    let comma = comma?;
    let count = &inner[..comma];
    let values = &inner[comma + 1..];
    let repeat = match count {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("auto") => {
            if std::mem::replace(auto_seen, true) {
                return None;
            }
            SpecGapRepeat::Auto
        }
        _ => parse_repeat_count(count)?,
    };
    if values.is_empty() {
        return None;
    }
    let parts = crate::gradient::split_commas(values);
    if parts.len() > MAX_GAP_RULE_REPEAT_VALUES {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        if part.is_empty() {
            return None;
        }
        // The grammar has no repeat() inside a repeat().
        if matches!(
            part.first(),
            Some(Token::Function(name)) if name.eq_ignore_ascii_case("repeat")
        ) {
            return None;
        }
        out.push(parse_value(part)?);
    }
    Some(SpecGapItem::Repeat(repeat, out))
}
