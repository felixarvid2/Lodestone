//! List markers (CSS Lists 3, CSS 2.1 §12.5).
//!
//! - Ordinals are the value of the implicit `list-item` counter (see [`crate::counters`]): it is
//!   reset by `ol`, `ul` and `menu` (or by `counter-reset: list-item`), incremented by every
//!   `display: list-item` (or by `counter-increment: list-item`), starts at 1 (`ol start`),
//!   counts down for `ol reversed` (starting at the number of items unless `start` is given)
//!   and is set by `li value`. Numbers are `i32`: attribute values saturate at its range and
//!   the counter saturates instead of overflowing. Counting the items of an `ol reversed` is
//!   O(children).
//!   Not unified: the `list-item` counter ignores `list-style-position` and a
//!   `display: list-item` that is a generated `::before` / `::after` increments it but has no
//!   marker. `::marker` styles its colour and font (see `box_gen::marker_for`).
//! - Bullets (`disc`, `circle`, `square`) are shapes sized from the principal
//!   box's font; every other counter style is text (`"N. "` for numbering styles) in that font
//!   and colour, formatted by `lode_css::CounterStyles` (predefined and `@counter-style`
//!   styles, a string value as is); a value outside a style's range uses its fallback (decimal).
//! - The marker sits left of the content box, aligned to the baseline of the
//!   first line box (also of a descendant block); without any line box it is
//!   placed as if the box had one line at its top.
//! - `list-style-position: inside`: box generation puts the marker text (the ordinal, or the
//!   glyph U+2022 / U+25E6 / U+25AA for bullets, plus a space) at the start of the first line
//!   as generated inline text of the item (see `box_gen::insert_inside_marker`), so it takes part
//!   in line breaking, `text-align` and `text-indent`, and hits the list item.

use lode_css::{
    Color, ComputedStyle, CounterStyles, Direction, Display, ListStyleType, StyledDocument,
};

use crate::counters::ListInfo;
use lode_dom::{Document, NodeData, NodeId};

use crate::text_system::{TextSystem, finite, non_negative, select_font, used_font_size};
use crate::{Point, Rect, TextFragment};

/// The shape of a bullet marker.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BulletShape {
    /// Filled circle.
    Disc,
    /// Hollow circle.
    Circle,
    /// Filled square.
    Square,
}

/// Where the image of a marker goes. Its size is not known before it is painted, and nothing else
/// depends on it (a tall one does not make the line of its item taller, as it should).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MarkerImage {
    /// The place of an image without a size of its own. The others share its bottom edge and the
    /// edge beside the content.
    pub rect: Rect,
    /// The content is on the left (a right-to-left item).
    pub rtl: bool,
    /// Image pixels per layout pixel.
    pub density: f32,
    /// The natural size of the image in CSS px (without the density scaling), when it is known.
    pub natural: Option<(f32, f32)>,
}

/// The outside marker of a list item.
#[derive(Clone, Debug, PartialEq)]
pub enum ListMarker {
    /// A bullet inside `rect` (relative to the content-box origin of the item's box), in `color`.
    Bullet {
        shape: BulletShape,
        rect: Rect,
        color: Color,
        /// Shown in place of the shape once its image is there (`list-style-image`, or a
        /// `::marker` whose `content` is an image).
        image: Option<Box<MarkerImage>>,
    },
    /// A number such as `"3. "`; its end touches the item's content box.
    // Every LayoutBox embeds an optional marker. Keep custom highlight
    // data off recursive layout frames unless there is an actual marker.
    Text(Box<TextFragment>),
}

/// What box generation decided the marker is, before it is positioned.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MarkerSpec {
    Bullet(BulletShape),
    Text(String),
}

/// The marker of a list item with ordinal `n`; `None` for `list-style-type: none`.
pub(crate) fn marker_spec(
    styles: &CounterStyles,
    of: &ComputedStyle,
    n: i32,
) -> Option<MarkerSpec> {
    let ty = &of.list_style_type;
    Some(match ty {
        ListStyleType::None => return None,
        ListStyleType::Disc => MarkerSpec::Bullet(BulletShape::Disc),
        ListStyleType::Circle => MarkerSpec::Bullet(BulletShape::Circle),
        ListStyleType::Square => MarkerSpec::Bullet(BulletShape::Square),
        // Points at where the content will be.
        ty if of.direction == Direction::Rtl
            && ty.counter_style_name() == Some("disclosure-closed") =>
        {
            MarkerSpec::Text("\u{25C2} ".to_owned())
        }
        _ => MarkerSpec::Text(format_ordinal(styles, ty, n)),
    })
}

/// The number of `display: list-item` children of `el` (the start of an `ol reversed`).
pub(crate) fn count_list_items(doc: &Document, styles: &StyledDocument, el: NodeId) -> usize {
    doc.flat_children(el)
        .filter(|&c| styles.get(c).is_some_and(|s| s.display.is_list_item()))
        .filter(|&c| !doc.element(c).is_some_and(crate::box_gen::is_br))
        .count()
}

/// The implicit `list-item` reset of an `ol`: (value, step). `start` is the number of the first
/// item if given; otherwise 1, or for `reversed` the number of items. The first item steps once
/// from the reset value onto it (so `ol reversed start=2147483647` is off by one: the reset
/// value saturates).
pub(crate) fn ol_reset(start: Option<i32>, reversed: bool, items: usize) -> (i32, i32) {
    let step = if reversed { -1 } else { 1 };
    let start = start.unwrap_or(if reversed {
        i32::try_from(items).unwrap_or(i32::MAX)
    } else {
        1
    });
    (start.saturating_sub(step), step)
}

/// What `el` does to the `list-item` counter besides its own counter properties
/// (HTML §15.3.8 and CSS Lists 3 §4.4, see [`crate::counters`]): `ol`, `ul` and `menu` reset it
/// (`ol start`; `ol reversed` counts down from `start`, or from the number of items),
/// `li value` sets it, and every `display: list-item` increments it.
pub(crate) fn list_info(
    doc: &Document,
    styles: &StyledDocument,
    el: NodeId,
    display: Display,
) -> ListInfo {
    let mut info = ListInfo {
        item: display.is_list_item(),
        ..ListInfo::default()
    };
    if let NodeData::Element(e) = doc.data(el) {
        match e.name.as_str() {
            // It makes a line break and no list item, whatever its `display`.
            "br" if crate::box_gen::is_br(e) => info.item = false,
            "li" => info.value = e.attr("value").and_then(parse_html_int),
            "ul" | "menu" => info.reset = Some((0, 1)),
            "ol" => {
                let reversed = e.attr("reversed").is_some();
                let items = if reversed {
                    count_list_items(doc, styles, el)
                } else {
                    0
                };
                info.reset = Some(ol_reset(
                    e.attr("start").and_then(parse_html_int),
                    reversed,
                    items,
                ));
            }
            _ => {}
        }
    }
    info
}

/// Parses an HTML "rules for parsing integers" prefix: optional white space, an
/// optional sign and digits (anything after is ignored). Out-of-range values
/// saturate at the `i32` limits.
pub(crate) fn parse_html_int(s: &str) -> Option<i32> {
    let s = s.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let (neg, rest) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i64 = 0;
    let mut any = false;
    for b in rest.bytes() {
        if !b.is_ascii_digit() {
            break;
        }
        any = true;
        v = (v * 10 + i64::from(b - b'0')).min(i64::from(i32::MAX) + 1);
    }
    if !any {
        return None;
    }
    let v = if neg { -v } else { v };
    Some(i32::try_from(v.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0))
}

/// The marker text of a counter style: its `prefix`, the representation of `n` and its `suffix`
/// (`". "` for most styles, `" "` for the symbolic bullets), see [`CounterStyles::marker_text`].
/// A string value is the text as is.
pub(crate) fn format_ordinal(styles: &CounterStyles, ty: &ListStyleType, n: i32) -> String {
    styles.marker_text(ty, n)
}

/// The space between an outside bullet or marker image and the content, in px.
pub(crate) const BULLET_GAP: f32 = 7.0;

/// Positions the marker of a list item whose principal box has `style`, with
/// its content box starting at `content_x` and the first line on `baseline`. With `rtl` the
/// marker is on the right: `content_x` is then the right edge of the content box and the marker
/// is placed outside it (a number is shaped left to right).
/// Out of line to keep the frames of the recursive block layout small.
#[inline(never)]
pub(crate) fn place_marker<T: TextSystem>(
    text: &T,
    node: Option<NodeId>,
    style: &ComputedStyle,
    spec: &MarkerSpec,
    (content_x, rtl): (f32, bool),
    baseline: f32,
    images: &crate::ImageMap,
) -> Option<ListMarker> {
    let font = select_font(text, style);
    let size = used_font_size(text, font, style);
    match spec {
        MarkerSpec::Bullet(shape) => {
            // The geometry other engines draw bullets with, in whole pixels: from the ascent of
            // the font, with 7 px between the space of the bullet and the content.
            let ascent = non_negative(text.metrics(font, size).ascent).round();
            let square = |d: f32, gap: f32, top: f32| Rect {
                x: finite(if rtl {
                    content_x + gap
                } else {
                    content_x - gap - d
                }),
                y: finite(top),
                width: d,
                height: d,
            };
            let space = (ascent * 2.0 / 3.0).floor();
            let d = ((space + 1.0) / 2.0).floor();
            let top = (3.0 * (ascent - space) / 2.0).floor();
            Some(ListMarker::Bullet {
                shape: *shape,
                rect: square(d, BULLET_GAP + space - d, baseline - ascent + top),
                color: style.color,
                image: style.list_style_image.is_some().then(|| {
                    let d = (ascent / 2.0).floor();
                    let density = match style.list_style_image_set.as_deref() {
                        _ if style.content_image().is_some() => style.content_image_density(),
                        Some(set) => set.chosen().map_or(1.0, |o| o.resolution),
                        None => 1.0,
                    };
                    let zoom = style.effective_zoom;
                    let zoom = if zoom > 0.0 { zoom } else { 1.0 };
                    let natural = style
                        .list_style_image
                        .as_ref()
                        .and_then(|u| images.urls.get(u))
                        .map(|img| {
                            let (w, h) = img
                                .natural_size()
                                .scaled(1.0 / crate::replaced::sane_density(density))
                                .concrete(None, None, (0.0, 0.0));
                            (finite(w), finite(h))
                        })
                        .filter(|&(w, h)| w > 0.0 && h > 0.0);
                    Box::new(MarkerImage {
                        rect: square(d, BULLET_GAP, baseline - d),
                        rtl,
                        density: crate::replaced::sane_density(density / zoom),
                        natural,
                    })
                }),
            })
        }
        MarkerSpec::Text(s) => {
            let shaped = text.shape(font, size, s);
            let width = non_negative(shaped.width);
            let (stroke_width, stroke_color) = style.used_text_stroke();
            Some(ListMarker::Text(Box::new(TextFragment {
                node: node?,
                text: s.as_str().into(),
                font,
                font_size: size,
                color: style.text_fill_color(),
                stroke_width,
                stroke_color,
                paint_order: style.paint_order,
                font_palette: style.font_palette_resolved.clone(),
                origin: Point {
                    x: finite(if rtl { content_x } else { content_x - width }),
                    y: finite(baseline),
                },
                glyphs: shaped.glyphs.into(),
                width,
                decorations: Vec::new(),
                shadows: crate::fragment_shadows(style),
                opacity: 1.0,
                visible: style.visibility == lode_css::Visibility::Visible,
                hittable: style.pointer_events.hits(),
                skew: style.synthetic_skew(),
                emphasis: None,
                selection: None,
                find: Vec::new(),
                custom: None,
                option_selected: false,
                option_hovered: false,
                vertical: None,
            })))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counters::Counters;

    // The predefined counter styles only (no author rules).
    fn format_ordinal(ty: ListStyleType, n: i32) -> String {
        super::format_ordinal(&CounterStyles::default(), &ty, n)
    }

    fn marker_spec(ty: ListStyleType, n: i32) -> Option<MarkerSpec> {
        let style = ComputedStyle {
            list_style_type: ty,
            ..ComputedStyle::default()
        };
        super::marker_spec(&CounterStyles::default(), &style, n)
    }

    /// The `list-item` counter of one `ol` as a sequence of its items' ordinals.
    struct ListCounter(Counters);

    impl ListCounter {
        fn new(start: Option<i32>, reversed: bool, items: usize) -> Self {
            let mut c = Counters::new();
            let info = ListInfo {
                reset: Some(ol_reset(start, reversed, items)),
                ..ListInfo::default()
            };
            c.apply(&[], &[], &[], &info);
            c.enter_frame();
            ListCounter(c)
        }

        fn next_value(&mut self, value: Option<i32>) -> i32 {
            let info = ListInfo {
                item: true,
                value,
                ..ListInfo::default()
            };
            self.0.apply(&[], &[], &[], &info)
        }
    }

    #[test]
    fn counter_defaults_and_start() {
        let mut c = ListCounter::new(None, false, 5);
        assert_eq!([c.next_value(None), c.next_value(None)], [1, 2]);
        let mut c = ListCounter::new(Some(10), false, 5);
        assert_eq!([c.next_value(None), c.next_value(None)], [10, 11]);
        let mut c = ListCounter::new(Some(-1), false, 0);
        assert_eq!(
            [c.next_value(None), c.next_value(None), c.next_value(None)],
            [-1, 0, 1]
        );
    }

    #[test]
    fn counter_value_resets() {
        let mut c = ListCounter::new(None, false, 3);
        assert_eq!(c.next_value(None), 1);
        assert_eq!(c.next_value(Some(7)), 7);
        assert_eq!(c.next_value(None), 8);
        assert_eq!(c.next_value(Some(-3)), -3);
        assert_eq!(c.next_value(None), -2);
    }

    #[test]
    fn counter_reversed_counts_down_from_item_count() {
        let mut c = ListCounter::new(None, true, 3);
        assert_eq!(
            [c.next_value(None), c.next_value(None), c.next_value(None)],
            [3, 2, 1]
        );
        assert_eq!(c.next_value(None), 0);
        let mut c = ListCounter::new(Some(10), true, 3);
        assert_eq!([c.next_value(None), c.next_value(None)], [10, 9]);
        let mut c = ListCounter::new(None, true, 5);
        assert_eq!(c.next_value(Some(2)), 2);
        assert_eq!(c.next_value(None), 1);
    }

    #[test]
    fn counter_saturates_instead_of_overflowing() {
        let mut c = ListCounter::new(Some(i32::MAX), false, 0);
        assert_eq!(
            [c.next_value(None), c.next_value(None)],
            [i32::MAX, i32::MAX]
        );
        let mut c = ListCounter::new(Some(i32::MIN), true, 0);
        assert_eq!(
            [c.next_value(None), c.next_value(None)],
            [i32::MIN, i32::MIN]
        );
        assert_eq!(ol_reset(None, true, usize::MAX), (i32::MAX, -1));
    }

    #[test]
    fn html_integers_parse_and_clamp() {
        assert_eq!(parse_html_int("5"), Some(5));
        assert_eq!(parse_html_int("  +7x"), Some(7));
        assert_eq!(parse_html_int("-12"), Some(-12));
        assert_eq!(parse_html_int("99999999999999999999999999"), Some(i32::MAX));
        assert_eq!(
            parse_html_int("-99999999999999999999999999"),
            Some(i32::MIN)
        );
        assert_eq!(parse_html_int("2147483648"), Some(i32::MAX));
        assert_eq!(parse_html_int("-2147483648"), Some(i32::MIN));
        for bad in ["", " ", "-", "+", "x1", "."] {
            assert_eq!(parse_html_int(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn decimal_formats() {
        use ListStyleType::*;
        assert_eq!(format_ordinal(Decimal, 3), "3. ");
        assert_eq!(format_ordinal(Decimal, -3), "-3. ");
        assert_eq!(format_ordinal(Decimal, 0), "0. ");
        assert_eq!(format_ordinal(DecimalLeadingZero, 3), "03. ");
        assert_eq!(format_ordinal(DecimalLeadingZero, 12), "12. ");
        assert_eq!(format_ordinal(DecimalLeadingZero, 123), "123. ");
        assert_eq!(format_ordinal(DecimalLeadingZero, -3), "-03. ");
        assert_eq!(format_ordinal(Decimal, i32::MIN), "-2147483648. ");
        assert_eq!(
            format_ordinal(DecimalLeadingZero, i32::MIN),
            "-2147483648. "
        );
    }

    #[test]
    fn alpha_formats() {
        use ListStyleType::*;
        let l = |n| format_ordinal(LowerAlpha, n);
        assert_eq!(l(1), "a. ");
        assert_eq!(l(26), "z. ");
        assert_eq!(l(27), "aa. ");
        assert_eq!(l(52), "az. ");
        assert_eq!(l(53), "ba. ");
        assert_eq!(l(702), "zz. ");
        assert_eq!(l(703), "aaa. ");
        assert_eq!(format_ordinal(UpperAlpha, 28), "AB. ");
        // Outside the range: decimal.
        assert_eq!(l(0), "0. ");
        assert_eq!(l(-4), "-4. ");
        assert_eq!(format_ordinal(UpperAlpha, 0), "0. ");
        assert_eq!(l(i32::MAX), "fxshrxw. ");
    }

    #[test]
    fn roman_formats() {
        use ListStyleType::*;
        let u = |n| format_ordinal(UpperRoman, n);
        assert_eq!(u(1), "I. ");
        assert_eq!(u(4), "IV. ");
        assert_eq!(u(9), "IX. ");
        assert_eq!(u(14), "XIV. ");
        assert_eq!(u(40), "XL. ");
        assert_eq!(u(90), "XC. ");
        assert_eq!(u(400), "CD. ");
        assert_eq!(u(1994), "MCMXCIV. ");
        assert_eq!(u(3999), "MMMCMXCIX. ");
        assert_eq!(format_ordinal(LowerRoman, 2024), "mmxxiv. ");
        // Outside 1..=3999: decimal.
        assert_eq!(u(0), "0. ");
        assert_eq!(u(4000), "4000. ");
        assert_eq!(u(-5), "-5. ");
        assert_eq!(
            format_ordinal(LowerRoman, i32::MAX),
            format!("{}. ", i32::MAX)
        );
    }

    #[test]
    fn specs() {
        assert_eq!(marker_spec(ListStyleType::None, 1), None);
        assert_eq!(
            marker_spec(ListStyleType::Circle, 1),
            Some(MarkerSpec::Bullet(BulletShape::Circle))
        );
        assert_eq!(
            marker_spec(ListStyleType::Decimal, 2),
            Some(MarkerSpec::Text("2. ".into()))
        );
    }
}
