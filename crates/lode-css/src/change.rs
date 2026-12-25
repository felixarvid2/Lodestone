//! What kind of rendering work a style change needs (design I6, "change kinds").
//!
//! [`classify`] compares the old and the new computed style of one element. The classification is
//! conservative: a style is only reported as [`ChangeKind::Paint`] when it is identical to the
//! old one after the paint-only properties are copied over, so a field added to
//! [`ComputedStyle`] later is layout until someone decides otherwise.

use crate::ComputedStyle;

/// The least work that brings the rendering up to date after a style change. Ordered: a larger
/// kind includes the work of the smaller ones.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ChangeKind {
    /// The computed style is identical.
    #[default]
    None,
    /// Only properties that cannot change any box, size, position, text shaping or stacking
    /// differ: the display list must be rebuilt, the layout is still valid (see
    /// [`PAINT_ONLY_PROPERTIES`]).
    Paint,
    /// Something that can change sizes, positions or text differs.
    Layout,
    /// `display`, `position` or `float` differs, or the element has just been styled for the
    /// first time or has gained or lost a generated box: the boxes themselves change. This
    /// engine regenerates all boxes on every layout, so it costs the same as `Layout`.
    BoxTree,
}

/// The properties [`classify`] treats as paint-only, for documentation and tests: those of
/// [`copy_surface`] (with the limits of [`surface_is_paint`]) and colours that are only used as
/// paint: `color`,
/// `text-decoration-color`, `text-emphasis-color`, `-webkit-text-fill-color` and the text
/// stroke properties (`-webkit-text-stroke-*`), which only change painted glyphs, plus
/// `paint-order`, which only changes the order of the fill and stroke paint. `opacity` and
/// `transform` are paint too, as long as the element goes on being transformed (a transform makes
/// it a containing block): stacking contexts are found while painting. Everything else,
/// `visibility` included (it can change what is hit), is layout.
pub const PAINT_ONLY_PROPERTIES: &[&str] = &[
    "color",
    "background-color",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "outline-color",
    "text-decoration-color",
    "text-emphasis-color",
    "-webkit-text-fill-color",
    "-webkit-text-stroke-color",
    "-webkit-text-stroke-width",
    "paint-order",
    "opacity",
];

/// Whether the change from `old` to `new` in the properties of [`copy_surface`] is only painted: no
/// image is another one to load, and the element does not start or stop to contain what is
/// positioned in it.
pub fn surface_is_paint(old: &ComputedStyle, new: &ComputedStyle) -> bool {
    let urls =
        |s: &ComputedStyle| -> Vec<_> { s.background_urls.iter().flatten().cloned().collect() };
    let sets =
        |s: &ComputedStyle| -> Vec<_> { s.background_sets.iter().flatten().cloned().collect() };
    let alike = |a: &crate::MaskLayerStyle, b: &crate::MaskLayerStyle| {
        a.url == b.url && a.source_set == b.source_set
    };
    urls(old) == urls(new)
        && sets(old) == sets(new)
        && old.mask.len() == new.mask.len()
        && old
            .mask
            .iter()
            .zip(new.mask.iter())
            .all(|(a, b)| alike(a, b))
        && old.filter.is_empty() == new.filter.is_empty()
        && old.backdrop_filter.is_empty() == new.backdrop_filter.is_empty()
}

/// Copies what the surface of a box is painted with: its background, border colours, corners,
/// outline, shadows, filters, masks and clip.
pub fn copy_surface(to: &mut ComputedStyle, from: &ComputedStyle) {
    to.background_color = from.background_color;
    to.background_color_clip = from.background_color_clip;
    to.background_image.clone_from(&from.background_image);
    to.background_urls.clone_from(&from.background_urls);
    to.background_sets.clone_from(&from.background_sets);
    to.background_layers.clone_from(&from.background_layers);
    to.border_color = from.border_color;
    to.border_radius = from.border_radius.clone();
    to.outline_color = from.outline_color;
    to.outline_offset = from.outline_offset;
    to.outline_style = from.outline_style;
    to.outline_width = from.outline_width;
    to.box_shadow.clone_from(&from.box_shadow);
    to.filter.clone_from(&from.filter);
    to.backdrop_filter.clone_from(&from.backdrop_filter);
    to.mask.clone_from(&from.mask);
    to.clip_path.clone_from(&from.clip_path);
    to.transform_origin.clone_from(&from.transform_origin);
}

/// Whether `style` has a gradient or an image URL among its background layers.
pub fn paints_background_image(style: &ComputedStyle) -> bool {
    !style.background_image.is_empty() || style.background_urls.iter().any(Option::is_some)
}

/// Classifies the change from `old` to `new`.
pub fn classify(old: &ComputedStyle, new: &ComputedStyle) -> ChangeKind {
    if old == new {
        return ChangeKind::None;
    }
    if old.display != new.display || old.position != new.position || old.float != new.float {
        return ChangeKind::BoxTree;
    }
    let mut same_but_paint = old.clone();
    same_but_paint.color = new.color;
    same_but_paint.text_decoration_color = new.text_decoration_color;
    same_but_paint.text_emphasis_color = new.text_emphasis_color;
    same_but_paint.webkit_text_fill_color = new.webkit_text_fill_color;
    same_but_paint.webkit_text_stroke_color = new.webkit_text_stroke_color;
    same_but_paint.webkit_text_stroke_width = new.webkit_text_stroke_width;
    same_but_paint.paint_order = new.paint_order;
    same_but_paint.opacity = new.opacity;
    same_but_paint.svg.clone_from(&new.svg);
    same_but_paint.svg_own.clone_from(&new.svg_own);
    if old.has_transform() && new.has_transform() {
        same_but_paint.transform.clone_from(&new.transform);
        (same_but_paint.individual_transforms).clone_from(&new.individual_transforms);
    }
    // The `transition-*` properties change nothing that is drawn.
    same_but_paint.transition = new.transition.clone();
    if surface_is_paint(old, new) {
        copy_surface(&mut same_but_paint, new);
    }
    if same_but_paint == *new {
        ChangeKind::Paint
    } else {
        ChangeKind::Layout
    }
}

/// [`classify`] for a shape in an `<svg>`. Its `width` and `height` are only drawn: it has no box
/// of its own, and the size of the picture does not depend on it.
pub(crate) fn classify_shape(old: &ComputedStyle, new: &ComputedStyle) -> ChangeKind {
    let kind = classify(old, new);
    if kind != ChangeKind::Layout || (old.width == new.width && old.height == new.height) {
        return kind;
    }
    let mut sized = old.clone();
    sized.width = new.width.clone();
    sized.height = new.height.clone();
    classify(&sized, new).max(ChangeKind::Paint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Display, Float, Position};

    fn base() -> ComputedStyle {
        ComputedStyle::default()
    }

    #[test]
    fn the_size_of_a_shape_is_paint() {
        let mut new = base();
        new.width = crate::LengthPercentageAuto::Px(20.0);
        assert_eq!(classify(&base(), &new), ChangeKind::Layout);
        assert_eq!(classify_shape(&base(), &new), ChangeKind::Paint);
        new.color = Color::rgb(1, 2, 3);
        assert_eq!(classify_shape(&base(), &new), ChangeKind::Paint);
        new.font_size += 1.0;
        assert_eq!(classify_shape(&base(), &new), ChangeKind::Layout);
        assert_eq!(classify_shape(&new, &new), ChangeKind::None);
    }

    #[test]
    fn identical_is_none() {
        assert_eq!(classify(&base(), &base()), ChangeKind::None);
    }

    #[test]
    fn colours_are_paint() {
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let mut s = base();
        s.color = red;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let mut s = base();
        s.background_color = red;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let mut s = base();
        s.outline_color = red;
        s.text_decoration_color = red;
        s.text_emphasis_color = Some(red);
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let mut s = base();
        s.border_color.top = red;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
    }

    #[test]
    fn text_stroke_properties_are_paint() {
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let mut s = base();
        s.webkit_text_fill_color = Some(red);
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let mut s = base();
        s.webkit_text_stroke_color = Some(red);
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let mut s = base();
        s.webkit_text_stroke_width = 3.0;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let order = crate::text_stroke::parse_paint_order(&[crate::tokenizer::Token::Ident(
            "stroke".into(),
        )])
        .unwrap();
        let mut s = base();
        s.paint_order = order;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
    }

    #[test]
    fn the_background_shorthand_without_an_image_is_paint() {
        let mut s = base();
        s.background_color = Color {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        s.background_urls = vec![None];
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        // With an image the layers matter (loading, sizing): layout.
        s.background_urls = vec![Some("a.png".into())];
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
        // Another place or gradient beside the same image is paint again.
        let (mut a, mut b) = (s.clone(), s.clone());
        a.border_radius.top_left.horizontal = crate::LengthPercentage::Px(3.0);
        assert_eq!(classify(&a, &b), ChangeKind::Paint);
        b.background_urls = vec![Some("b.png".into())];
        assert_eq!(classify(&a, &b), ChangeKind::Layout);
    }

    #[test]
    fn size_and_text_properties_are_layout() {
        let mut s = base();
        s.font_size = 20.0;
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
        let mut s = base();
        s.letter_spacing = 1.0;
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
        let mut s = base();
        s.border_width.left = 2.0;
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
        let mut s = base();
        s.z_index = Some(3);
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
    }

    #[test]
    fn another_opacity_or_transform_is_paint() {
        let mut s = base();
        s.opacity = 0.5;
        assert_eq!(classify(&base(), &s), ChangeKind::Paint);
        let (mut a, mut b) = (base(), base());
        a.transform = vec![crate::TransformFunction::Rotate(1.0)];
        // Gaining or losing a transform changes what the element contains.
        assert_eq!(classify(&base(), &a), ChangeKind::Layout);
        assert_eq!(classify(&a, &base()), ChangeKind::Layout);
        b.transform = vec![crate::TransformFunction::Rotate(2.0)];
        assert_eq!(classify(&a, &b), ChangeKind::Paint);
    }

    #[test]
    fn visibility_is_not_paint_only() {
        let mut s = base();
        s.visibility = crate::Visibility::Hidden;
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
    }

    #[test]
    fn box_generation_is_box_tree() {
        let mut s = base();
        s.display = Display::None;
        assert_eq!(classify(&base(), &s), ChangeKind::BoxTree);
        let mut s = base();
        s.position = Position::Absolute;
        assert_eq!(classify(&base(), &s), ChangeKind::BoxTree);
        let mut s = base();
        s.float = Float::Left;
        assert_eq!(classify(&base(), &s), ChangeKind::BoxTree);
    }

    #[test]
    fn a_paint_change_with_a_layout_change_is_layout() {
        let mut s = base();
        s.color = Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255,
        };
        s.font_size = 30.0;
        assert_eq!(classify(&base(), &s), ChangeKind::Layout);
    }

    #[test]
    fn kinds_are_ordered() {
        assert!(ChangeKind::None < ChangeKind::Paint);
        assert!(ChangeKind::Paint < ChangeKind::Layout);
        assert!(ChangeKind::Layout < ChangeKind::BoxTree);
    }
}
