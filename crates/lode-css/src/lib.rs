//! Lodestone CSS: tokenizer, parser, selector matching, cascade and computed styles.
//!
//! CONTRACT (shared with lode-layout / lode-paint): the public types in this file
//! (`Color`, `Edges`, `Length*`, `Display`, `ComputedStyle`, `StyledDocument`, `Origin`)
//! and the signatures of `parse_stylesheet`, `user_agent_stylesheet`,
//! `author_stylesheets` and `compute_styles` must not change without the architect's
//! agreement. Everything else in this crate is internal and may be organised freely.

mod alias;
mod animation;
mod aspect;
mod background;
pub(crate) use animation::AnimationValue;
pub use animation::{
    AnimationRange, AnimationRangeName, AnimationStyle, AnimationTimeline, MAX_ANIMATION_LIST,
    MAX_ANIMATIONS_PER_ELEMENT, MAX_SCROLL_TIMELINE_NAMES, ScrollAxis, ScrollScroller,
    ScrollTimelineState, ScrollTimelineStyle, TimelineScope, ViewTimelineInset,
    ViewTimelineInsetValue, ViewTimelineState, ViewTimelineStyle, keyframe_selector,
    keyframes_name, serialize_keyframes_name,
};
mod bidi;
mod border_image;
mod calc;
mod canvas_font;
mod cascade;
mod change;
mod clip_path;
mod color4;
pub use color4::GradientInterpolation;
mod computed_value;
mod inline_style;
mod rule_text;
pub use inline_style::{CssomBlock, InlineStyle, ValueToken, cssom_prelude};
pub use known_sheets::{KnownSheets, ParsedSheet, SheetContext};
pub use rule_text::{
    MAX_RULE_LIST_BYTES, MAX_RULES_PER_LIST, NestedPart, RuleNamespaces, RuleText,
    nested_selector_text, page_parts, scope_parts, scope_parts_in_style, split_nested_body,
    split_rule_text, valid_nested_selector,
};
mod attr;
mod container;
mod content;
mod counter_style;
mod custom;
mod emphasis;
mod env;
mod filter;
mod fold;
mod font_face;
mod font_feature_values;
mod font_features;
mod font_palette;
mod gap_rules;
pub use gap_rules::{
    GapItem, GapList, GapRepeat, MAX_GAP_RULE_ITEMS, MAX_GAP_RULE_REPEAT_COUNT,
    MAX_GAP_RULE_REPEAT_VALUES,
};
mod page;
pub use font_palette::{
    BasePalette, FontPalette, FontPaletteValues, MAX_FONT_PALETTE_RULES, ResolvedFontPalette,
};
pub use page::{
    MAX_BOXES as MAX_PAGE_BOXES, MAX_PAGE_RULES, MarginBox, PageBleed, PageDescriptor, PageLength,
    PageMarks, PageOrientation, PagePseudo, PageRotation, PageRule, PageSelector, PageSize,
    PageStyle, margin_box, page_prelude,
};
mod gradient;
mod has;
mod image_set;
mod individual;
mod invalidation;
mod known_sheets;
mod legacy_html;
mod lineage;
mod logical;
mod mask;
mod mask_border;
mod media;
mod object_view_box;
mod parser;
mod properties;
mod query;
mod quirks;
mod registered;
mod restyle;
mod scope;
mod selector;
#[cfg(test)]
mod share_tests;
mod sizes;
mod smil;
mod supports;
mod text_stroke;
mod tokenizer;
mod transform;
/// Evaluate a Web Animations easing using the same grammar as CSS.
pub fn sample_easing(name: &str, t: f32) -> Option<f32> {
    transition::parse_timing(custom::trim_whitespace(&tokenizer::tokenize(name)))
        .map(|e| e.apply(t))
}
mod transition;
mod trees;
pub use transition::{
    AnimValue, LayerMotion, MAX_QUEUED_EVENTS, MAX_RUNNING_PER_DOCUMENT, MAX_RUNNING_PER_ELEMENT,
    MAX_TRANSITION_LIST, Overrides, PropId, StepPosition, TimingFunction, TransitionEvent,
    TransitionEventKind, TransitionStyle, TransitionTarget, Transitions, Unseen, interpolate,
    interpolate_color,
};
mod svg;
mod ua;
mod values;
mod var_change;
#[cfg(test)]
mod var_tests;
mod varmap;
mod zoom;

use crate::properties::Prop;
pub use aspect::{MAX_ASPECT_RATIO, MIN_ASPECT_RATIO};
pub use bidi::{MAX_AUTO_DIR_VISITS, first_strong};
pub use cascade::{MAX_FONT_SIZE, blockified, color_scheme_meta};

/// Largest `zoom` (and effective zoom): larger factors are clamped (a guard against huge
/// lengths and layout coordinates; documented in `docs/SECURITY_MODEL.md`).
pub const MAX_ZOOM: f32 = 1e6;
pub use alias::{prefixed_names, standard_name};
pub use change::{
    ChangeKind, PAINT_ONLY_PROPERTIES, classify, copy_surface, paints_background_image,
    surface_is_paint,
};
pub use clip_path::{MAX_CLIP_PATH_POINTS, MAX_SHAPE_COMMANDS};
pub use computed_value::{
    PROPERTIES as COMPUTED_PROPERTIES, UsedValues, camel_case, color as color_text,
    computed_property_names, computed_property_text, computed_property_value,
    computed_shorthand_names, has_no_box, needs_layout, resolves_with_layout, used_grid_tracks,
};
pub use content::{
    ContentItem, CounterOp, MAX_CONTENT_ITEMS, MAX_COUNTER_ENTRIES, MAX_QUOTE_BYTES,
    MAX_QUOTE_PAIRS, Quotes,
};
pub use counter_style::{
    ComplexStyle as CounterComplexStyle, CounterRuleText, CounterStyleRule, CounterStyles,
    MAX_COUNTER_STYLE_RULES, MAX_COUNTER_STYLES_TOTAL, MAX_COUNTER_SYMBOLS, MAX_EXTENDS_DEPTH,
    MAX_PAD, MAX_RANGES, MAX_REPRESENTATION_SYMBOLS, MAX_SYMBOL_BYTES, SymbolsStyle, SymbolsSystem,
    System as CounterSystem, builtin_names as builtin_counter_style_names,
    builtin_rules as builtin_counter_style_rules,
};
pub use emphasis::{
    EmphasisShape, MAX_EMPHASIS_MARK_CHARS, TextEmphasisPosition, TextEmphasisStyle,
};
pub use env::Environment;
pub use filter::MAX_FILTER_FUNCTIONS;
pub use font_face::{
    AutoDescriptors, FontDisplay, FontFaceRule, FontFaceStyle, FontSource, MAX_FONT_FACE_RULES,
    MAX_FONT_FACE_SOURCES, MAX_FONT_NAME_BYTES, MAX_METRIC_OVERRIDE, MAX_SIZE_ADJUST_DESCRIPTOR,
    MAX_UNICODE_RANGES, script_font_face,
};
pub use font_feature_values::{
    FeatureValueMap, FeatureValueType, FontFeatureValues, FontVariantAlternates,
    MAX_ALTERNATE_FEATURES, MAX_ALTERNATE_REFS, MAX_FEATURE_FAMILIES, MAX_FEATURE_INDEXES,
    MAX_FEATURE_NAME_BYTES, MAX_FEATURE_NAMES, MAX_FONT_FEATURE_VALUES_RULES,
};
pub use font_features::{
    EastAsianVariant, EastAsianWidth, FontAspect, FontFeatureSetting, FontKerning,
    FontOpticalSizing, FontSizeAdjust, FontVariantEastAsian, FontVariantEmoji,
    FontVariantLigatures, FontVariantNumeric, FontVariantPosition, FontVariationSetting,
    MAX_FONT_FEATURES, MAX_FONT_VARIATION_VALUE, MAX_FONT_VARIATIONS, MAX_SIZE_ADJUST,
    MAX_UNICODE_CODE_POINT, NumericFigure, NumericFraction, NumericSpacing,
};
pub use image_set::{ImageSet, ImageSetOption, MAX_IMAGE_SET_OPTIONS, MAX_IMAGE_SET_TYPE_BYTES};
pub use individual::{IndividualTransforms, Rotate, Translate};
pub use properties::{
    Declaration, MAX_BOX_SHADOWS, MAX_CONTAINER_NAMES, MAX_CONTENT_BYTES, MAX_WILL_CHANGE_FEATURES,
};
pub use query::{QUERY_BUDGET_BASE, QUERY_BUDGET_PER_NODE, QueryError, SelectorList};
pub use registered::{
    MAX_INITIAL_BYTES, MAX_INITIAL_TOKENS, MAX_PROPERTY_NAME_BYTES, MAX_PROPERTY_RULES,
    MAX_REGISTERED_SOURCE_BYTES, MAX_REGISTRATIONS, MAX_SYNTAX_BYTES, PropertyRegistrations,
    RegisteredProperty, RegistrationError, canonical_property_name, property_registrations,
    register_property,
};
pub use restyle::{
    DirtyKind, DirtyRoot, MAX_RESTYLE_ROOTS, RestyleOutcome, changes_form_state,
    form_controls_torn_out, restyle, restyle_animated, restyle_animated_with_environment,
    restyle_for_container_sizes, restyle_with_fonts, roots_from_mutations,
};
pub use sizes::{
    MAX_SIZES_ENTRIES, SizesValue, sizes_value_with_environment, source_size,
    source_size_with_environment,
};
pub use smil::{
    MAX_ANIMATIONS, MAX_PATH_COMMANDS, MAX_SCAN_NODES, MAX_VALUES, SmilHrefIndex,
    animated_attribute, animated_attributes, animated_attributes_in,
};
pub use supports::css_supports;
pub use svg::{SvgColor, SvgGeometry, SvgOwnStyle, SvgPaint, SvgStyle, has_geometry_rules};
pub use text_stroke::{MAX_TEXT_STROKE_WIDTH, PaintOrder, PaintOrderComponent};
pub use transform::{MAX_TRANSFORM_FUNCTIONS, geometry_transforms};

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use lode_dom::{Document, NodeId};

/// An sRGB colour with straight (non-premultiplied) alpha.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Color = Color {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub fn is_transparent(self) -> bool {
        self.a == 0
    }
}

/// The width in CSS px of the focus ring that `outline-style: auto` paints (CSS UI 4 §4.5
/// leaves the `auto` style to the user agent; here it is a focus ring). Also the width of the
/// UA `:focus-visible` ring.
pub const FOCUS_RING_WIDTH: f32 = 2.0;

/// The colour of the focus ring that `outline-style: auto` paints: the user-agent focus
/// colour, also used by the UA `:focus-visible` ring.
pub const FOCUS_RING_COLOR: Color = Color::rgb(0x1A, 0x73, 0xE8);

/// Four box sides.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Edges<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl<T: Clone> Edges<T> {
    pub fn all(v: T) -> Self {
        Edges {
            top: v.clone(),
            right: v.clone(),
            bottom: v.clone(),
            left: v,
        }
    }
}

/// A computed length that may still be a percentage (resolved against the
/// containing block during layout). `em`, `rem`, `vw` etc. are already resolved to px.
///
/// 16 bytes: the rare `calc()` is stored out of line, so the many length slots of a
/// [`ComputedStyle`] stay small (`docs/design/STYLE_SIZE.md`). Equality compares by value.
#[derive(Clone, Debug, PartialEq)]
pub enum LengthPercentage {
    Px(f32),
    Percent(f32),
    /// A `calc()` / `min()` / `max()` / `clamp()` mixing px and percentages. Shared, so a
    /// clone of a style does not copy it.
    Calc(Arc<Calc>),
}

impl LengthPercentage {
    /// A `calc()` value.
    pub fn calc(c: Calc) -> Self {
        LengthPercentage::Calc(Arc::new(c))
    }
}

/// The computed radii of one corner (CSS Backgrounds 3 §5.1). Percentages are of the border
/// box width (`horizontal`) and height (`vertical`); both are non-negative.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerRadius {
    pub horizontal: LengthPercentage,
    pub vertical: LengthPercentage,
}

impl CornerRadius {
    pub const ZERO: CornerRadius = CornerRadius {
        horizontal: LengthPercentage::Px(0.0),
        vertical: LengthPercentage::Px(0.0),
    };
}

/// The four computed corner radii (`border-radius`), before overlap scaling (§5.5).
#[derive(Clone, Debug, PartialEq)]
pub struct BorderRadius {
    pub top_left: CornerRadius,
    pub top_right: CornerRadius,
    pub bottom_right: CornerRadius,
    pub bottom_left: CornerRadius,
}

impl BorderRadius {
    pub const ZERO: BorderRadius = BorderRadius {
        top_left: CornerRadius::ZERO,
        top_right: CornerRadius::ZERO,
        bottom_right: CornerRadius::ZERO,
        bottom_left: CornerRadius::ZERO,
    };
}

/// A computed corner shape (CSS Borders 4 §3.7): the superellipse parameter `K`.
/// The keywords compute to `superellipse(K)`: `round` is 1, `bevel` 0, `squircle` 2,
/// `scoop` -1, `square` +infinity and `notch` -infinity. Each corner shape is symmetric,
/// so no writing mode applies to the value.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum CornerShape {
    /// A finite superellipse parameter.
    Superellipse(f32),
    /// `superellipse(infinity)`, the `square` keyword.
    Square,
    /// `superellipse(-infinity)`, the `notch` keyword.
    Notch,
}

impl CornerShape {
    /// The initial value, `round` / `superellipse(1)`.
    pub const ROUND: CornerShape = CornerShape::Superellipse(1.0);

    /// The parameter `K` as an `f32`, with the infinities for [`CornerShape::Square`] and
    /// [`CornerShape::Notch`].
    pub fn parameter(self) -> f32 {
        match self {
            CornerShape::Superellipse(k) => k,
            CornerShape::Square => f32::INFINITY,
            CornerShape::Notch => f32::NEG_INFINITY,
        }
    }

    /// A corner shape from a parameter; NaN and non-finite parameters map to the nearest
    /// defined value (`NaN` to `bevel`, matching CSS Values 4's computed-value NaN rule).
    pub fn from_parameter(k: f32) -> CornerShape {
        if k.is_nan() {
            CornerShape::Superellipse(0.0)
        } else if k == f32::INFINITY {
            CornerShape::Square
        } else if k == f32::NEG_INFINITY {
            CornerShape::Notch
        } else {
            CornerShape::Superellipse(k)
        }
    }

    /// The normalized superellipse half corner in `0..=1` (CSS Borders 4 §3.9.6).
    fn normalized(self) -> f64 {
        let k = f64::from(match self {
            CornerShape::Square => return 1.0,
            CornerShape::Notch => return 0.0,
            CornerShape::Superellipse(k) => k,
        });
        if k == 0.0 {
            return 0.5;
        }
        let n = (2.0f64).powf(k.abs());
        let half = 0.5f64.powf(1.0 / n);
        if k < 0.0 { 1.0 - half } else { half }
    }

    /// The shape for a normalized half corner `v` (CSS Borders 4 §3.9.6). Values outside
    /// `0..=1` clamp to `notch` / `square`.
    fn from_normalized(v: f64) -> CornerShape {
        if v <= 0.0 || v.is_nan() {
            return CornerShape::Notch;
        }
        if v >= 1.0 {
            return CornerShape::Square;
        }
        if v == 0.5 {
            return CornerShape::Superellipse(0.0);
        }
        let half = if v < 0.5 { 1.0 - v } else { v };
        let n = 0.5f64.ln() / half.ln();
        let k = n.log2();
        CornerShape::Superellipse((if v < 0.5 { -k } else { k }) as f32)
    }

    /// Interpolates between two corner shapes through the normalized superellipse parameter
    /// (§3.9.6). `p` outside `0..=1` extrapolates, clamped at `notch` and `square`.
    pub fn mix(from: CornerShape, to: CornerShape, p: f32) -> CornerShape {
        if p == 0.0 {
            return from;
        }
        if p == 1.0 || from == to {
            return to;
        }
        let a = from.normalized();
        let b = to.normalized();
        CornerShape::from_normalized(a + (b - a) * f64::from(p))
    }
}

/// The four computed corner shapes (`corner-shape`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CornerShapes {
    pub top_left: CornerShape,
    pub top_right: CornerShape,
    pub bottom_right: CornerShape,
    pub bottom_left: CornerShape,
}

impl CornerShapes {
    /// All four corners `round`, the initial value.
    pub const ROUND: CornerShapes = CornerShapes {
        top_left: CornerShape::ROUND,
        top_right: CornerShape::ROUND,
        bottom_right: CornerShape::ROUND,
        bottom_left: CornerShape::ROUND,
    };
}

/// Like [`LengthPercentage`], 16 bytes with the `calc()`, `anchor()` and `anchor-size()`
/// values out of line. [`LengthPercentageAuto::Anchor`] only occurs in the inset properties
/// (`top`, `right`, `bottom` and `left`; CSS Anchor Positioning 1 §3.1), and
/// [`LengthPercentageAuto::AnchorSize`] in the sizing, margin and inset properties (CSS Anchor
/// Positioning 1 §5.1).
#[derive(Clone, Debug, PartialEq)]
pub enum LengthPercentageAuto {
    Px(f32),
    Percent(f32),
    /// See [`LengthPercentage::Calc`].
    Calc(Arc<Calc>),
    Auto,
    /// An `anchor()` function (CSS Anchor Positioning 1 §3.1), resolved by layout against
    /// the anchor box and the positioned box's containing block.
    Anchor(Arc<AnchorFunction>),
    /// An `anchor-size()` function (CSS Anchor Positioning 1 §5.1), resolved by layout to
    /// the anchor box's size in the property's axis (also allowed in the inset properties).
    AnchorSize(Arc<AnchorSizeFunction>),
}

impl LengthPercentageAuto {
    /// A `calc()` value.
    pub fn calc(c: Calc) -> Self {
        LengthPercentageAuto::Calc(Arc::new(c))
    }

    /// An `anchor()` value.
    pub fn anchor(a: AnchorFunction) -> Self {
        LengthPercentageAuto::Anchor(Arc::new(a))
    }

    /// An `anchor-size()` value.
    pub fn anchor_size(a: AnchorSizeFunction) -> Self {
        LengthPercentageAuto::AnchorSize(Arc::new(a))
    }

    /// Whether this value contains an `anchor-size()` function, directly or inside a `calc()`.
    pub fn has_anchor_size(&self) -> bool {
        match self {
            LengthPercentageAuto::AnchorSize(_) => true,
            LengthPercentageAuto::Calc(c) => c
                .anchors
                .iter()
                .any(|t| matches!(t, AnchorTerm::AnchorSize(_))),
            _ => false,
        }
    }
}

/// Most `anchor-size()` functions accepted in one math function in a sizing, margin or inset
/// property (CSS Anchor Positioning 1 §5.1). A value with more is invalid.
pub const MAX_CALC_ANCHORS: usize = 8;

/// Most nested anchor functions (`anchor()` or `anchor-size()` used as another anchor
/// function's fallback, directly or in a math function) along one value; a deeper value is
/// invalid. Bounds parsing and layout recursion on hostile input.
pub const MAX_ANCHOR_DEPTH: usize = 8;

/// The side of an anchor box that `anchor()` measures (CSS Anchor Positioning 1 §3.1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
    /// `center`: 50% between the start and end sides.
    Center,
    /// A `<percentage>` between the start and end sides: 0% is the top/left edge and 100%
    /// the bottom/right edge. Layout does not resolve it against the writing mode yet
    /// (CSS Anchor Positioning 1 §3.1).
    Percent(f32),
    /// `inside`: the same side as the inset property the function is used in.
    Inside,
    /// `outside`: the opposite of the inset property's side.
    Outside,
    /// `start` / `end`: resolved in the writing mode of the positioned box's containing
    /// block (CSS Anchor Positioning 1 §3.2).
    Start,
    End,
    /// `self-start` / `self-end`: resolved in the writing mode of the positioned box.
    SelfStart,
    SelfEnd,
}

/// A computed `anchor()` function (CSS Anchor Positioning 1 §3.1, §3.2): the anchor name
/// (`None` when omitted: the positioned box's default anchor element from `position-anchor`),
/// the side of the anchor box to align with, and the fallback value (a `<length-percentage>`,
/// resolved against the containing block when the anchor is not acceptable).
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorFunction {
    pub name: Option<Arc<str>>,
    pub side: AnchorSide,
    pub fallback: Option<LengthPercentageAuto>,
}

/// The size of an anchor box that `anchor-size()` measures (CSS Anchor Positioning 1 §5.1).
/// `width` and `height` are the anchor's physical axes; `block`/`inline` resolve in the
/// writing mode of the positioned box's containing block and `self-block`/`self-inline` in
/// the positioned box's own.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum AnchorSize {
    Width,
    Height,
    Block,
    Inline,
    SelfBlock,
    SelfInline,
}

/// A computed `anchor-size()` function (CSS Anchor Positioning 1 §5.1): the anchor name
/// (`None` when omitted: the positioned box's default anchor element from `position-anchor`),
/// the size keyword (`None` when omitted: the physical axis of the property it is used in),
/// and the fallback value (a `<length-percentage>`, resolved against the containing block
/// when the anchor is not acceptable). A fallback may itself be or contain nested anchor
/// functions.
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorSizeFunction {
    pub name: Option<Arc<str>>,
    pub size: Option<AnchorSize>,
    pub fallback: Option<LengthPercentageAuto>,
}

impl AnchorSizeFunction {
    /// The fallback as `(px, percent)` against `base` (a percentage stays a percentage when
    /// `base` is unknown; a non-linear `calc()` fallback is evaluated when `base` is known).
    pub fn fallback_term(fallback: Option<&LengthPercentageAuto>, base: Option<f32>) -> (f32, f32) {
        fallback_term(fallback, base)
    }
}

/// One anchor function in a computed math expression's anchor table (CSS Anchor Positioning 1
/// §3.1, §5.1): `anchor()` or `anchor-size()`. Layout replaces each term's coefficient with
/// the resolved length of the function or its fallback.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorTerm {
    Anchor(AnchorFunction),
    AnchorSize(AnchorSizeFunction),
}

impl AnchorTerm {
    /// The function's fallback value, if given.
    pub fn fallback(&self) -> Option<&LengthPercentageAuto> {
        match self {
            AnchorTerm::Anchor(a) => a.fallback.as_ref(),
            AnchorTerm::AnchorSize(a) => a.fallback.as_ref(),
        }
    }
}

/// An intrinsic sizing keyword on `width`, `min-width` or `max-width` (CSS Box Sizing 3 §2.1,
/// Box Sizing 4 for `fit-content()` and `stretch()`). The matching `width` / `min-width` /
/// `max-width` field of [`ComputedStyle`] is `Auto` while one is set. On `height`, `min-height`
/// and `max-height` (the block axis) every keyword is stored too, and the layout that decides a
/// block's size applies it (see [`SizeKeyword::is_intrinsic`]).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum SizeKeyword {
    /// No keyword: the length-percentage field applies.
    #[default]
    None,
    MinContent,
    MaxContent,
    /// `min(max-content, max(min-content, available))`.
    FitContent,
    /// `fit-content(<length-percentage>)`: `min(max-content, max(min-content, L))`.
    FitContentLp(LengthPercentage),
    /// `stretch`: the stretch-fit size (CSS Box Sizing 3 §3.2, Box Sizing 4 §4.2): the containing
    /// block's size in the axis, minus the box's margins, border and padding.
    Stretch,
    /// `stretch(<length-percentage>)`: the stretch-fit size of that argument.
    StretchLp(LengthPercentage),
    /// A `calc-size(<basis>, <calc>)` value whose basis is a size keyword (CSS Values 5
    /// §10.5), resolved by layout against the basis and the calculation with `size` standing
    /// for the basis. A `calc-size()` that simplified to a plain length-percentage or keyword
    /// is not stored here.
    CalcSize(Arc<CalcSize>),
}

impl SizeKeyword {
    /// Whether this is one of the `min-content`, `max-content`, `fit-content` and
    /// `fit-content(<length-percentage>)` keywords, or a `calc-size()` whose basis may be
    /// one of them.
    pub fn is_intrinsic(&self) -> bool {
        matches!(
            self,
            SizeKeyword::MinContent
                | SizeKeyword::MaxContent
                | SizeKeyword::FitContent
                | SizeKeyword::FitContentLp(_)
                | SizeKeyword::CalcSize(_)
        )
    }
}

/// The basis of a `calc-size()` function (CSS Values 5 §10.5): an intrinsic size keyword,
/// `auto`, `stretch`, `any`, a `<length-percentage>`, or a nested `calc-size()`.
#[derive(Clone, Debug, PartialEq)]
pub enum CalcSizeBasis {
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
    /// `any`: a definite size that does not depend on a basis; the calculation cannot use
    /// `size`. Produced by transitions between `<length-percentage>` values (their prepared
    /// form) and accepted in syntax.
    Any,
    /// A computed `<length-percentage>`; `auto` is not a length.
    Length(LengthPercentage),
    /// A nested `calc-size()` whose result is the basis.
    CalcSize(Arc<CalcSize>),
}

/// A computed `calc-size(<basis>, <calc>)` function (CSS Values 5 §10.5): the basis size in
/// px (computed by layout) with the calculation applied where `size` stands for the basis.
/// Percentages in the calculation resolve against the property's percentage basis. The
/// calculation was reduced at computed-value time; units are already px. A length basis that
/// substituted into the calculation without bounds, a calculation that does not use `size`,
/// and a calculation that is just `size` have already simplified to a keyword or
/// length-percentage and are not stored.
#[derive(Clone, Debug, PartialEq)]
pub struct CalcSize {
    pub basis: CalcSizeBasis,
    pub(crate) calc: crate::calc::SCalc,
}

impl CalcSize {
    /// The value in px for a percentage basis `base` (`None`: a percentage makes it
    /// unresolved) and a basis size `size` in px, clamped to `±1e7`; NaN becomes 0.
    pub fn resolve(&self, base: Option<f32>, size: f32) -> Option<f32> {
        self.calc.eval(base, size)
    }
}

/// `interpolate-size` (CSS Values 5 §10.4): whether transitions interpolate between sizing
/// keywords and lengths through `calc-size()`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum InterpolateSize {
    /// `numeric-only`: keywords and lengths do not interpolate (the initial value).
    #[default]
    NumericOnly,
    AllowKeywords,
}

/// The width keywords of a box (see [`SizeKeyword`]).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SizeKeywords {
    pub width: SizeKeyword,
    pub min_width: SizeKeyword,
    pub max_width: SizeKeyword,
    /// The block-axis keywords of `height`, `min-height` and `max-height` (any keyword; the
    /// layout that decides the block size applies them).
    pub height: SizeKeyword,
    pub min_height: SizeKeyword,
    pub max_height: SizeKeyword,
}

impl SizeKeywords {
    /// Whether any width property is a keyword.
    pub fn any(&self) -> bool {
        self.width != SizeKeyword::None
            || self.min_width != SizeKeyword::None
            || self.max_width != SizeKeyword::None
    }

    /// Whether any height property is a keyword.
    pub fn any_height(&self) -> bool {
        self.height != SizeKeyword::None
            || self.min_height != SizeKeyword::None
            || self.max_height != SizeKeyword::None
    }
}

/// One anchor-function fallback as `(px, percent)`: a percentage stays a percentage when
/// `base` is unknown, and a non-linear `calc()` fallback is evaluated when `base` is known.
/// A fallback that is or contains another anchor function uses that function's own fallback
/// recursively (layout resolves the inner function against its anchor first when it can).
fn fallback_term(f: Option<&LengthPercentageAuto>, base: Option<f32>) -> (f32, f32) {
    match f {
        Some(LengthPercentageAuto::Px(p)) => (*p, 0.0),
        Some(LengthPercentageAuto::Percent(p)) => match base {
            Some(b) => (p / 100.0 * b, 0.0),
            None => (0.0, *p),
        },
        Some(LengthPercentageAuto::Calc(c)) if c.has_anchors() => {
            let terms: Vec<(f32, f32)> = c
                .anchors
                .iter()
                .map(|t| fallback_term(t.fallback(), base))
                .collect();
            let resolved = c.with_anchor_terms(&terms);
            fallback_term(Some(&resolved), base)
        }
        Some(LengthPercentageAuto::Calc(c)) => match base {
            Some(b) => (c.resolve(b), 0.0),
            None if c.is_linear() => (c.value.px, c.value.percent),
            None => (c.resolve(0.0), 0.0),
        },
        Some(LengthPercentageAuto::Anchor(a)) => fallback_term(a.fallback.as_ref(), base),
        Some(LengthPercentageAuto::AnchorSize(a)) => fallback_term(a.fallback.as_ref(), base),
        Some(LengthPercentageAuto::Auto) | None => (0.0, 0.0),
    }
}

/// `px + percent% of the basis`, the computed form of a `calc()` without a function.
/// `anchor[i]` is the coefficient of `Calc::anchors[i]`, an `anchor-size()` function that
/// layout resolves before the value is used; [`Linear::at`] ignores those terms (they are
/// substituted by [`Calc::with_anchor_terms`] first).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Linear {
    pub px: f32,
    /// In percent: `50.0` is 50%.
    pub percent: f32,
    /// Coefficients of the anchor functions in `Calc::anchors`, by same index.
    pub anchor: [f32; MAX_CALC_ANCHORS],
}

impl Linear {
    fn at(&self, base: f32) -> f32 {
        if self.percent == 0.0 {
            self.px
        } else if self.px == 0.0 {
            self.percent / 100.0 * base
        } else {
            self.px + self.percent / 100.0 * base
        }
    }

    /// This linear combination with each `anchor[i]` replaced by `terms[i] = (px, percent)`.
    fn with_anchor_terms(&self, terms: &[(f32, f32)]) -> Linear {
        let mut out = Linear {
            anchor: [0.0; MAX_CALC_ANCHORS],
            ..*self
        };
        for (i, k) in self.anchor.iter().enumerate() {
            if *k == 0.0 {
                continue;
            }
            let (px, percent) = terms.get(i).copied().unwrap_or((0.0, 0.0));
            out.px = clamp_f32(out.px as f64 + f64::from(*k) * f64::from(px));
            out.percent = clamp_f32(out.percent as f64 + f64::from(*k) * f64::from(percent));
        }
        out
    }
}

/// A coefficient as `f32`, finite and within ±[`cascade::MAX_LENGTH`]: NaN becomes 0 and
/// infinities clamp to the range.
fn clamp_f32(v: f64) -> f32 {
    let m = f64::from(cascade::MAX_LENGTH);
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-m, m) as f32
    }
}

/// A computed `calc()` that depends on the percentage basis, which is only known at layout
/// time: `max(lo..., min(value + nl + hypot + term, hi...))` where `value`, `lo` and `hi` are
/// [`Linear`]. Plain sums have no bounds; `min(a, b)` is `value: a, hi: [b]`; `max(a, b)` is
/// `value: a, lo: [b]`; `clamp(l, v, h)` has one of each. Use [`Calc::resolve`]; style
/// computation only produces this when a percentage is involved (otherwise the result is a
/// plain `Px`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Calc {
    pub value: Linear,
    pub lo: [Option<Linear>; 2],
    pub hi: [Option<Linear>; 2],
    /// An extra term added to `value` before the bounds apply.
    pub nl: Option<Nl>,
    /// A `hypot()` term `k * hypot(args...)` added to `value` before the bounds apply
    /// (CSS Values 4 §10.5). Only present when its arguments depend on a percentage basis.
    pub hypot: Option<Box<Hypot>>,
    /// A term `k * op(args...)` added to `value` before the bounds apply: what the bounds cannot
    /// express, such as `max(1em, min(50%, 420px))`.
    pub term: Option<Box<Term>>,
    /// The anchor functions referenced by the coefficients in each [`Linear`]'s `anchor`
    /// array (CSS Anchor Positioning 1 §3.1, §5.1). Empty for a calc without them.
    pub anchors: Vec<AnchorTerm>,
}

/// The operation of a [`Term`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TermOp {
    Sum,
    Min,
    Max,
    /// Of two arguments; `abs()` has one.
    Nl(NlOp),
    /// The arguments and the result may be numbers and angles, counted in px.
    Math(MathOp),
}

/// The functions whose arguments and result differ in type (CSS Values 4 §10.4-10.6, 10.11).
/// Angles are degrees.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MathOp {
    Mul,
    Div,
    Sign,
    /// Of a value, a start and an end.
    Progress,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pow,
    Sqrt,
    /// With an optional base.
    Log,
    Exp,
}

impl TermOp {
    pub(crate) fn of(self, args: impl IntoIterator<Item = f64>) -> f64 {
        let mut args = args.into_iter();
        match self {
            TermOp::Sum => args.sum(),
            TermOp::Min => args.reduce(calc::nan_min).unwrap_or(0.0),
            TermOp::Max => args.reduce(calc::nan_max).unwrap_or(0.0),
            TermOp::Nl(op) => {
                let (a, b) = (args.next().unwrap_or(0.0), args.next().unwrap_or(0.0));
                calc::sane(calc::eval_nl(op, a, b))
            }
            TermOp::Math(op) => {
                let a = args.next().unwrap_or(0.0);
                calc::sane(calc::eval_math(op, a, args.next(), args.next()))
            }
        }
    }
}

/// `k * op(args...)` over whole expressions (CSS Values 4 §10.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Term {
    pub op: TermOp,
    pub k: f32,
    pub args: Vec<Calc>,
}

impl Term {
    fn at(&self, base: f32) -> f32 {
        let args = self.args.iter().map(|a| a.unclamped(base));
        (self.op.of(args) * f64::from(self.k)) as f32
    }
}

/// `k * hypot(args...)` of length-percentages (CSS Values 4 §10.5): the square root of the
/// sum of the squares of the arguments, scaled by `k`. NaN counts as 0 and infinity as the
/// largest length, as for the rest of a [`Calc`].
#[derive(Clone, Debug, PartialEq)]
pub struct Hypot {
    pub k: f32,
    pub args: Vec<Linear>,
}

impl Hypot {
    fn at(&self, base: f32) -> f32 {
        let args: Vec<f64> = self.args.iter().map(|l| f64::from(l.at(base))).collect();
        let r = calc::hypot_f64(&args) * f64::from(self.k);
        r as f32
    }
}

/// The operation of an [`Nl`] term.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NlOp {
    /// `round(nearest, a, b)`; a tie rounds up.
    RoundNearest,
    RoundUp,
    RoundDown,
    RoundToZero,
    /// `mod(a, b)`: the result has the sign of `b`.
    Mod,
    /// `rem(a, b)`: the result has the sign of `a`.
    Rem,
    /// `abs(a)`; `b` is unused.
    Abs,
}

/// `k * op(a, b)`, a `round()`, `mod()`, `rem()` or `abs()` of length-percentages: the basis
/// is only known at layout time. A NaN result counts as 0 and an infinite one as the largest
/// length, as for the rest of a [`Calc`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Nl {
    pub op: NlOp,
    pub k: f32,
    pub a: Linear,
    pub b: Linear,
}

impl Nl {
    fn at(&self, base: f32) -> f32 {
        let (a, b) = (f64::from(self.a.at(base)), f64::from(self.b.at(base)));
        let r = calc::eval_nl(self.op, a, b) * f64::from(self.k);
        r as f32
    }
}

impl Calc {
    /// Only `value`: no bounds, no other terms and no anchors.
    pub fn is_linear(&self) -> bool {
        self.lo == [None, None]
            && self.hi == [None, None]
            && self.nl.is_none()
            && self.hypot.is_none()
            && self.term.is_none()
            && self.anchors.is_empty()
    }

    /// Whether this value has any anchor-function term left for layout to resolve.
    pub fn has_anchors(&self) -> bool {
        !self.anchors.is_empty()
    }

    /// Replaces each anchor term `i` with `terms[i] = (px, percent)` and returns a value
    /// without anchors. A missing term is `0`.
    pub fn with_anchor_terms(&self, terms: &[(f32, f32)]) -> LengthPercentageAuto {
        let c = self.with_anchor_terms_calc(terms);
        if c.lo == [None, None]
            && c.hi == [None, None]
            && c.nl.is_none()
            && c.hypot.is_none()
            && c.term.is_none()
        {
            if c.value.percent == 0.0 {
                return LengthPercentageAuto::Px(c.value.px);
            }
            if c.value.px == 0.0 {
                return LengthPercentageAuto::Percent(c.value.percent);
            }
        }
        LengthPercentageAuto::calc(c)
    }

    fn with_anchor_terms_calc(&self, terms: &[(f32, f32)]) -> Calc {
        let sub = |l: &Linear| l.with_anchor_terms(terms);
        Calc {
            value: sub(&self.value),
            lo: self.lo.map(|l| l.map(|l| sub(&l))),
            hi: self.hi.map(|l| l.map(|l| sub(&l))),
            nl: self.nl.map(|n| Nl {
                op: n.op,
                k: n.k,
                a: sub(&n.a),
                b: sub(&n.b),
            }),
            hypot: self.hypot.as_ref().map(|h| {
                Box::new(Hypot {
                    k: h.k,
                    args: h.args.iter().map(sub).collect(),
                })
            }),
            term: self.term.as_ref().map(|t| {
                Box::new(Term {
                    op: t.op,
                    k: t.k,
                    args: t
                        .args
                        .iter()
                        .map(|a| a.with_anchor_terms_calc(terms))
                        .collect(),
                })
            }),
            anchors: Vec::new(),
        }
    }

    /// Replaces each anchor term by its own fallback (or `0` without one), against `base`
    /// for a percentage fallback when the basis is known.
    pub fn resolve_with_fallbacks(&self, base: Option<f32>) -> LengthPercentageAuto {
        let terms: Vec<(f32, f32)> = self
            .anchors
            .iter()
            .map(|a| fallback_term(a.fallback(), base))
            .collect();
        self.with_anchor_terms(&terms)
    }

    /// The value in px for a percentage basis of `base` px, clamped to `±1e7`; never NaN.
    pub fn resolve(&self, base: f32) -> f32 {
        let max = f64::from(cascade::MAX_LENGTH);
        self.unclamped(base).clamp(-max, max) as f32
    }

    /// The value for `resolve()`, which a power of a length can take beyond the largest length.
    fn unclamped(&self, base: f32) -> f64 {
        let mut v = f64::from(
            self.value.at(base)
                + self.nl.map_or(0.0, |n| n.at(base))
                + self.hypot.as_deref().map_or(0.0, |h| h.at(base))
                + self.term.as_deref().map_or(0.0, |t| t.at(base)),
        );
        for h in self.hi.iter().flatten() {
            v = calc::nan_min(v, f64::from(h.at(base)));
        }
        for l in self.lo.iter().flatten() {
            v = calc::nan_max(v, f64::from(l.at(base)));
        }
        if v.is_nan() { 0.0 } else { v }
    }
}

/// `zoom` (CSS Viewport 1 §4): a zoom factor. `normal` and `0` compute to `Factor(1.0)`;
/// percentages are converted to a number (`150%` is `1.5`). Not inherited, but the effective
/// zoom of an element multiplies its ancestor's (see [`ComputedStyle::effective_zoom`]).
///
/// Deliberate legacy extension: `reset` is accepted and resets the effective zoom to 1 for the
/// element and its descendants (the keyword is not in the current CSS Viewport spec).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Zoom {
    /// A finite non-negative factor; `1.0` is `normal`. Zero was converted to 1.
    Factor(f32),
    /// Legacy `reset`: the element and its descendants are not scaled by ancestor `zoom`.
    Reset,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom::Factor(1.0)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    /// `flow-root` (CSS Display 3 §2.7): a block-level box that always establishes a new block
    /// formatting context; otherwise it lays out like `block`.
    FlowRoot,
    Inline,
    /// `block math` (MathML Core §4.1): a block-level box laid out by the MathML mrow
    /// algorithm.
    BlockMath,
    /// `inline math` (MathML Core §4.1): an inline-level box laid out by the MathML mrow
    /// algorithm.
    InlineMath,
    /// An atomic inline-level box whose contents form a block formatting
    /// context.
    InlineBlock,
    /// A ruby container (CSS Display 3 §3, CSS Ruby 1): `ruby`.
    Ruby,
    /// A ruby base (`ruby-base`).
    RubyBase,
    /// A ruby annotation (`ruby-text`).
    RubyText,
    /// A container of ruby bases (`ruby-base-container`).
    RubyBaseContainer,
    /// A container of ruby annotations (`ruby-text-container`).
    RubyTextContainer,
    /// A block-level table (CSS 2.1 §17; see `lode-layout`'s `table` module).
    Table,
    /// An atomic inline-level table.
    InlineTable,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    /// `table-column-group` and `table-column` generate no box (their `width` and background
    /// have no effect yet).
    TableColumnGroup,
    TableColumn,
    TableCell,
    TableCaption,
    /// A block-level flex container (CSS Flexbox 1).
    Flex,
    /// An atomic inline-level flex container (laid out like `inline-block`).
    InlineFlex,
    /// A block-level grid container (CSS Grid 1).
    Grid,
    /// An atomic inline-level grid container (laid out like `inline-block`).
    InlineGrid,
    /// A block-level grid lanes container (CSS Grid 3). The container lays out as a block
    /// container for now: the lanes themselves are not implemented (see the roadmap).
    GridLanes,
    /// An atomic inline-level grid lanes container (laid out like `inline-block`).
    InlineGridLanes,
    /// A block box with an outside list marker (see `list-style-type`).
    ListItem,
    /// `flow-root list-item`: a list item that also establishes a new block formatting context.
    FlowRootListItem,
    /// `contents` (CSS Display 3 §2.5): the element generates no box of its own; its children
    /// and pseudo-elements take part in the layout of its parent as if they were its children.
    Contents,
    /// `run-in` (CSS Display 3 §5): a block-level box that runs into the block that immediately
    /// follows it (see `lode-layout`'s box generation); otherwise it lays out as a block.
    RunIn,
    None,
}

impl Display {
    /// A table-internal display: row group, row, column (group), cell or caption.
    pub fn is_table_internal(self) -> bool {
        matches!(
            self,
            Display::TableRowGroup
                | Display::TableHeaderGroup
                | Display::TableFooterGroup
                | Display::TableRow
                | Display::TableColumnGroup
                | Display::TableColumn
                | Display::TableCell
                | Display::TableCaption
        )
    }

    /// A list item (`list-item` or `flow-root list-item`).
    pub fn is_list_item(self) -> bool {
        matches!(self, Display::ListItem | Display::FlowRootListItem)
    }

    /// A ruby-internal display (`ruby-base`, `ruby-text`, their containers).
    pub fn is_ruby_internal(self) -> bool {
        matches!(
            self,
            Display::RubyBase
                | Display::RubyText
                | Display::RubyBaseContainer
                | Display::RubyTextContainer
        )
    }

    /// `table` or `inline-table`.
    pub fn is_table(self) -> bool {
        matches!(self, Display::Table | Display::InlineTable)
    }

    /// `block math` or `inline math` (MathML Core §4.1).
    pub fn is_math(self) -> bool {
        matches!(self, Display::BlockMath | Display::InlineMath)
    }
}

/// `flex-direction` (CSS Flexbox 1 §5.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
    #[default]
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// `flex-wrap` (CSS Flexbox 1 §5.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    /// Like `wrap`, with the cross-start and cross-end sides swapped.
    WrapReverse,
}

/// `align-content` (CSS Box Alignment 3 §5.1): the lines of a multi-line flex container, the
/// tracks of a grid and the content of a block container. `normal` computes to `Stretch`; `left`, `right`, `baseline` and the `safe` / `unsafe` keywords are
/// not supported (invalid). `Start` / `End` are physical sides of the cross axis, while
/// `FlexStart` / `FlexEnd` swap in a `wrap-reverse` container.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AlignContent {
    #[default]
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
    Start,
    End,
    /// `safe center`, `safe end` and `safe flex-end`: the start when there is no room
    /// (CSS Box Alignment 3 §4.4), see [`Self::with_room`].
    SafeCenter,
    SafeEnd,
    SafeFlexEnd,
    /// `[first] baseline`; no baselines are shared, so it falls back to the start (§4.3).
    Baseline,
}

impl AlignContent {
    /// The alignment with `free` px left over (negative: the content overflows).
    pub fn with_room(self, free: f32) -> Self {
        match self {
            Self::SafeCenter | Self::SafeEnd | Self::SafeFlexEnd if free < 0.0 => Self::Start,
            Self::SafeCenter => Self::Center,
            Self::SafeEnd => Self::End,
            Self::SafeFlexEnd => Self::FlexEnd,
            a => a,
        }
    }
}

/// `row-gap` / `column-gap` (CSS Box Alignment 3 §8). `normal` is 0 in a flex container.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Gap {
    #[default]
    Normal,
    /// A non-negative length-percentage; a percentage is of the container's content box (a
    /// row gap against an indefinite height counts 0).
    Size(LengthPercentage),
}

/// One track breadth of a grid track size (CSS Grid 1 §7.2.3).
#[derive(Clone, Debug, PartialEq)]
pub enum TrackBreadth {
    /// An intrinsic maximum capped by the argument of fit-content().
    FitContent(LengthPercentage),
    /// A length or percentage (a percentage of an indefinite size behaves as `auto`).
    Length(LengthPercentage),
    /// A `calc-size()` breadth (CSS Box Sizing 4 §7): a keyword basis stays here and the grid
    /// track sizing algorithm applies its calculation to the basis size.
    CalcSize(std::sync::Arc<CalcSize>),
    /// A flexible `<flex>` factor (`fr`), finite and >= 0; only valid as a maximum.
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
}

/// A computed grid track size: `min` and `max` are the two arguments of `minmax()`. A single
/// length is `minmax(len, len)`, `auto` is `minmax(auto, auto)`, `min-content` and `max-content`
/// repeat, and `<flex>` is `minmax(auto, <flex>)`. `fit-content()` uses an automatic minimum and a capped maximum.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackSize {
    pub min: TrackBreadth,
    pub max: TrackBreadth,
}

impl TrackSize {
    /// The initial `grid-auto-rows` / `grid-auto-columns` value.
    pub const AUTO: TrackSize = TrackSize {
        min: TrackBreadth::Auto,
        max: TrackBreadth::Auto,
    };
}

/// One side of a grid item's placement (`grid-column-start` and friends, CSS Grid 1 §8.3).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum GridLine {
    #[default]
    Auto,
    /// A line number, never 0, clamped to `-MAX_GRID_LINE..=MAX_GRID_LINE`. Negative numbers
    /// count from the end of the explicit grid.
    Line(i32),
    /// `span <n>`: `1..=MAX_GRID_SPAN`.
    Span(u32),
    /// A bare `<custom-ident>`: the `<name>-start` / `<name>-end` line of a named area, else
    /// the first line with that name.
    Ident(Arc<str>),
    /// `<integer> <custom-ident>`: the `n`th line with that name (`n` is never 0, clamped to
    /// `-MAX_GRID_LINE..=MAX_GRID_LINE`; negative counts from the end).
    Named { name: Arc<str>, n: i32 },
    /// `span <custom-ident>` / `span <integer> <custom-ident>`: a span to the `n`th line with
    /// that name (`1..=MAX_GRID_SPAN`).
    SpanNamed { name: Arc<str>, n: u32 },
}

/// `grid-column` / `grid-row`: the start and end side.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GridPlacement {
    pub start: GridLine,
    pub end: GridLine,
}

/// `grid-auto-flow` (CSS Grid 1 §8.5): the placement direction and whether the search for a
/// free slot restarts at the start for every item (`dense`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    #[default]
    Row,
    Column,
    RowDense,
    ColumnDense,
}

impl GridAutoFlow {
    /// Items are placed column by column.
    pub fn is_column(self) -> bool {
        matches!(self, GridAutoFlow::Column | GridAutoFlow::ColumnDense)
    }

    /// The search for a free slot restarts at the start for every item.
    pub fn is_dense(self) -> bool {
        matches!(self, GridAutoFlow::RowDense | GridAutoFlow::ColumnDense)
    }
}

/// The `repeat(auto-fill | auto-fit, <fixed track list>)` of a `grid-template-columns` / `-rows`
/// value (CSS Grid 1 §7.2.3.2; CSS Grid 3 §3.1.1 also allows content-sized tracks in it).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoRepeat {
    /// `auto-fit`: repeated tracks without items collapse.
    pub fit: bool,
    /// The number of tracks of the template that come before the repeat.
    pub at: usize,
    /// The repeated tracks (at least one; a fixed size or a content-sized track).
    pub tracks: Vec<TrackSize>,
    /// Line names inside the repeat: (line `0..=tracks.len()` within one repetition, name).
    pub names: Vec<(usize, Arc<str>)>,
}

/// What a `grid-template-columns` / `-rows` value has besides its plain tracks (those are in
/// [`ComputedStyle::grid_template_columns`]): line names and an auto repeat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TemplateExtra {
    /// Names of the lines between the plain tracks: (line `0..=tracks.len()` in the list
    /// without the repeat, name, written after the auto repeat). The flag only matters for
    /// the line at the repeat's position. For a subgrid, the blocks before a name repeat are
    /// numbered from the first line and the blocks after it from the last line (the third
    /// flag is then "written after the name repeat").
    pub names: Vec<(usize, Arc<str>, bool)>,
    pub repeat: Option<AutoRepeat>,
    /// `grid-template-*: subgrid` (CSS Grid 2 §7.2.5, §9): the tracks are the parent's tracks
    /// across the item's span, so the template itself has no tracks. `names` are the subgrid's
    /// own line names.
    pub subgrid: bool,
    /// Legacy masonry track syntax. The opposite axis supplies the lanes.
    pub masonry: bool,
    /// The line-name pattern of a subgrid's `repeat(auto-fill, <line-names>+)`: names are added
    /// to the lines between the blocks written before and after the repeat, one pattern entry
    /// per line.
    pub auto_names: Vec<Vec<Arc<str>>>,
}

/// One named area of `grid-template-areas`, in 0-based grid lines (`row_start..row_end`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedArea {
    pub name: Arc<str>,
    pub row_start: usize,
    pub row_end: usize,
    pub col_start: usize,
    pub col_end: usize,
}

/// `grid-template-areas`: the size of the string matrix and its named rectangles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridTemplateAreas {
    pub rows: usize,
    pub cols: usize,
    pub areas: Vec<NamedArea>,
}

/// Most named areas a `grid-template-areas` value keeps (more makes it invalid).
pub const MAX_GRID_AREAS: usize = 1000;
/// Most line names one `grid-template-columns` / `-rows` value keeps (further names are dropped)
/// and most names inside one auto repeat.
pub const MAX_GRID_LINE_NAMES: usize = 1000;

/// Most explicit tracks one `grid-template-columns` / `grid-template-rows` value keeps (the
/// tracks of `repeat()` included; further tracks are dropped).
pub const MAX_GRID_TEMPLATE_TRACKS: usize = 1000;
/// Most tracks `grid-auto-columns` / `grid-auto-rows` keep.
pub const MAX_GRID_AUTO_TRACKS: usize = 1000;
/// Grid line numbers are clamped to this magnitude (like browsers do).
pub const MAX_GRID_LINE: i32 = 10_000;
/// `span <n>` is clamped to this.
pub const MAX_GRID_SPAN: u32 = 1000;
/// `column-count` (and `columns`) is clamped to this, and so is the number of columns a
/// multicol container lays out (see `docs/SECURITY_MODEL.md`).
pub const MAX_COLUMN_COUNT: u32 = 1000;
/// `orphans` and `widows` are clamped to this (see `docs/SECURITY_MODEL.md`).
pub const MAX_ORPHANS_WIDOWS: u32 = 10_000;

/// The grid axis of a `grid-lanes` container (CSS Grid 3 §"Orienting Grid Lanes Layout"): the
/// axis whose tracks are the lanes the items are placed into. The stacking axis is the other
/// one; it has no tracks, and the items stack along it in order.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum LanesAxis {
    /// `normal`: the grid axis is taken from the templates (the block axis when
    /// `grid-template-columns` is `none` and `grid-template-rows` is not, the inline axis
    /// otherwise).
    #[default]
    Normal,
    /// `row`: the block axis (the rows are the lanes).
    Row,
    /// `column`: the inline axis (the columns are the lanes).
    Column,
}

/// `grid-lanes-direction`: the grid axis of a `grid-lanes` container, and whether the lanes
/// (`track-reverse`) or the stacking order (`fill-reverse`) run backwards. The value comes
/// from a proposal in CSS Grid 3 (issue 12803) and is not in the specification yet.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct GridLanesDirection {
    pub axis: LanesAxis,
    /// `track-reverse`: the lanes run from the end of the grid axis (the first lane is the
    /// last track).
    pub track_reverse: bool,
    /// `fill-reverse`: the items stack from the end of the stacking axis (the first item in a
    /// lane is at its end edge).
    pub fill_reverse: bool,
}

/// `fit-tolerance` (CSS Grid 3 §4.2): how far apart two lanes may be and still count as "the
/// same height" when an auto-placed item of a `grid-lanes` container chooses its lane. Not
/// inherited. Layout reads it in column lanes only for now (row lanes tie by position only
/// until part 5d-3b).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum FitTolerance {
    /// `normal`: a used value of 1em (the container's own font size).
    #[default]
    Normal,
    /// `infinite`: an infinite tie threshold, so every lane ties and items are placed strictly
    /// in order (each into the first lane at or after the auto-placement cursor, wrapping to the
    /// first lane), without considering the lanes' lengths (CSS Grid 3 §4.2, §4.4). Not a
    /// tolerance of 0, which makes only the shortest lane a candidate.
    Infinite,
    /// A non-negative length-percentage; a percentage is of the grid-axis content size (the
    /// content width in column lanes).
    Size(LengthPercentage),
}

/// `column-fill` (CSS Multicol 1 §7.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ColumnFill {
    /// Balance the content over the columns (initial).
    #[default]
    Balance,
    /// Fill columns sequentially; with an auto height the columns are balanced anyway.
    Auto,
}

/// `column-span` (CSS Multicol 1 §6.1). Not inherited. `all` only has an effect on a block-level
/// in-flow direct child of a multicol container (see `lode-layout`'s multicol module).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ColumnSpan {
    /// The box stays in its column (initial).
    #[default]
    None,
    /// The box spans all the columns and splits the column content around it.
    All,
}

/// `break-before` and `break-after` (CSS Fragmentation 3 §3.1). Not inherited. There is no
/// paged media here, so the page break keywords (`page`, `left`, `right`, `recto`, `verso` and
/// `avoid-page`) have no effect on layout; `lode-layout`'s multicol module honours `column`,
/// `always` and `all` as forced column breaks.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BreakBetween {
    /// Neither force nor forbid a break (initial).
    #[default]
    Auto,
    /// Avoid a break.
    Avoid,
    /// Force a break.
    Always,
    /// Force a break in every fragmentation context.
    All,
    /// Avoid a page break (no effect without paged media).
    AvoidPage,
    /// Force a page break (no effect without paged media).
    Page,
    /// Force page break(s) to a left page (no effect without paged media).
    Left,
    /// Force page break(s) to a right page (no effect without paged media).
    Right,
    /// Force page break(s) to a recto page (no effect without paged media).
    Recto,
    /// Force page break(s) to a verso page (no effect without paged media).
    Verso,
    /// Avoid a column break.
    AvoidColumn,
    /// Force a column break.
    Column,
    /// Avoid a region break (no effect: there are no regions).
    AvoidRegion,
    /// Force a region break (no effect: there are no regions).
    Region,
}

/// `break-inside` (CSS Fragmentation 3 §3.2). Not inherited. The `avoid*` values are parsed
/// and computed but `lode-layout`'s multicol module does not avoid breaks inside the box yet.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BreakInside {
    /// Breaks are allowed (initial).
    #[default]
    Auto,
    /// Avoid a break inside the box.
    Avoid,
    /// Avoid a page break inside the box (no effect without paged media).
    AvoidPage,
    /// Avoid a column break inside the box.
    AvoidColumn,
    /// Avoid a region break inside the box (no effect: there are no regions).
    AvoidRegion,
}

/// `justify-content` (the CSS Box Alignment 3 values that apply to flex and grid containers).
/// The `safe` / `unsafe` keywords are not supported (invalid). `Start` / `End` are the start and end of the main axis in the
/// writing direction (they differ from `FlexStart` / `FlexEnd` in the `-reverse` directions).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum JustifyContent {
    /// `normal` (the initial value): `flex-start` in flex containers, `stretch` in grids.
    #[default]
    Normal,
    /// Like `flex-start` in flex containers; stretches the `auto` tracks of a grid.
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
    Start,
    End,
    Left,
    Right,
    /// `safe center`, `safe end` and `safe flex-end`: the start when there is no room
    /// (CSS Box Alignment 3 §4.4), see [`Self::with_room`].
    SafeCenter,
    SafeEnd,
    SafeFlexEnd,
}

impl JustifyContent {
    /// The alignment with `free` px left over (negative: the content overflows).
    pub fn with_room(self, free: f32) -> Self {
        match self {
            Self::SafeCenter | Self::SafeEnd | Self::SafeFlexEnd if free < 0.0 => Self::Start,
            Self::SafeCenter => Self::Center,
            Self::SafeEnd => Self::End,
            Self::SafeFlexEnd => Self::FlexEnd,
            a => a,
        }
    }
}

impl JustifyContent {
    /// Physical alignment on an inline axis. Both sides fall back to start
    /// on the block axis (CSS Box Alignment §4.1).
    pub fn logical(self, inline: bool, rtl: bool) -> Self {
        match self {
            Self::Left if inline && rtl => Self::End,
            Self::Right if inline && !rtl => Self::End,
            Self::Left | Self::Right => Self::Start,
            other => other,
        }
    }
}

/// `align-items` / `align-self` (CSS Box Alignment 3 §4.2; `normal` computes to `Stretch`).
/// `Baseline` is `baseline` and `first baseline` (which compute to `baseline`);
/// `LastBaseline` is `last baseline`.
/// `FlowStart` / `FlowEnd` (CSS Grid 3, grid-lanes) are the
/// start and end of the placement direction: outside a grid-lanes container they act as
/// `Start` / `End` (`lode-layout` resolves them with the container's direction).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AlignItems {
    #[default]
    Stretch,
    /// Align an absolutely positioned item with its default anchor.
    AnchorCenter,
    FlexStart,
    FlexEnd,
    Center,
    /// `baseline` / `first baseline`: align the first baselines.
    Baseline,
    /// `last baseline`: align the last baselines.
    LastBaseline,
    Start,
    End,
    FlowStart,
    FlowEnd,
    /// `safe center`, `safe end` and `safe flex-end`: the start when there is no room
    /// (CSS Box Alignment 3 §4.4), see [`Self::with_room`].
    SafeCenter,
    SafeEnd,
    SafeFlexEnd,
    /// The start and end of the item's own direction, and (`justify-items` and `justify-self`
    /// only) the left and right side: see [`Self::in_direction`].
    SelfStart,
    SelfEnd,
    Left,
    Right,
}

impl AlignItems {
    /// The alignment in a horizontal axis with the sides that depend on a direction as `start` or
    /// `end`: `item` and `container` say whether those are right to left.
    pub fn in_direction(self, item: bool, container: bool) -> Self {
        let end = match self {
            Self::SelfStart => item != container,
            Self::SelfEnd => item == container,
            Self::Left => container,
            Self::Right => !container,
            a => return a,
        };
        if end { Self::End } else { Self::Start }
    }

    /// The alignment with `free` px left over (negative: the content overflows).
    pub fn with_room(self, free: f32) -> Self {
        match self {
            Self::SafeCenter | Self::SafeEnd | Self::SafeFlexEnd if free < 0.0 => Self::Start,
            Self::SafeCenter => Self::Center,
            Self::SafeEnd => Self::End,
            Self::SafeFlexEnd => Self::FlexEnd,
            a => a,
        }
    }
}

/// `-webkit-box-align`, `-webkit-box-pack`, `-webkit-box-direction: reverse` and
/// `-webkit-box-flex`. The first three take the place of `align-items`, `justify-content` and
/// `flex-direction` in a `-webkit-box`; the last one that of `flex-grow` and `flex-shrink` in its
/// items.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct WebkitFlex {
    pub align: AlignItems,
    pub pack: JustifyContent,
    pub reverse: bool,
    pub flex: f32,
}

/// The computed `flex-basis` (CSS Flexbox 1 §7.2.3). Intrinsic sizes resolve on the main axis.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum FlexBasis {
    /// Use the item's `width` / `height`, else its content size.
    #[default]
    Auto,
    Content,
    Intrinsic(SizeKeyword),
    Size(LengthPercentage),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    /// Like `none`, but in a collapsed table border it also suppresses every other border at
    /// the same grid line (CSS 2.1 §17.6.2.1); elsewhere it paints nothing.
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    /// `groove`, `ridge`, `inset` and `outset` are parsed and kept distinct, but painted solid
    /// (no 3D shading).
    Groove,
    Ridge,
    Inset,
    Outset,
    /// `outline-style: auto` only (CSS UI 4 §4.5): the user-agent focus ring, two pixels in
    /// [`FOCUS_RING_COLOR`], following `border-radius`. `border-style: auto` is invalid.
    Auto,
}

impl BorderStyle {
    /// Whether a border of this style paints (`none` and `hidden` do not).
    pub fn paints(self) -> bool {
        !matches!(self, BorderStyle::None | BorderStyle::Hidden)
    }
}

/// `border-collapse` (CSS 2.1 §17.6).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BorderCollapse {
    #[default]
    Separate,
    Collapse,
}

/// `caption-side` (CSS 2.1 §17.4.1): `top` and `bottom` only.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum CaptionSide {
    #[default]
    Top,
    Bottom,
}

/// `container-type` (CSS Conditional Rules 5 §5.1): `normal | [ [ size | inline-size ] ||
/// scroll-state ]`. `inline-size` and `size` apply size containment to that axis (layout ignores
/// the contents when it sizes the box); `scroll-state` makes the element a query container for
/// scroll-state queries and applies neither size containment nor an independent formatting
/// context.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ContainerType {
    #[default]
    Normal,
    InlineSize,
    Size,
    ScrollState,
    SizeScrollState,
    InlineSizeScrollState,
}

impl ContainerType {
    /// Whether the element is a query container for any container query (not `normal`).
    pub fn is_normal(self) -> bool {
        self == ContainerType::Normal
    }
    /// Whether the element establishes a query container for scroll-state queries.
    pub fn is_scroll_state(self) -> bool {
        matches!(
            self,
            ContainerType::ScrollState
                | ContainerType::SizeScrollState
                | ContainerType::InlineSizeScrollState
        )
    }
    /// Whether the element answers size features on both axes (`size`).
    pub fn has_full_size(self) -> bool {
        matches!(self, ContainerType::Size | ContainerType::SizeScrollState)
    }
    /// Whether the element answers size features on its inline axis (`inline-size`).
    pub fn has_inline_size(self) -> bool {
        matches!(
            self,
            ContainerType::InlineSize | ContainerType::InlineSizeScrollState
        )
    }
    /// Whether the element is a query container for size queries on some axis.
    pub fn has_size_query(self) -> bool {
        self.has_full_size() || self.has_inline_size()
    }
    /// The canonical computed serialization of the keywords (grammar order).
    pub fn as_str(self) -> &'static str {
        match self {
            ContainerType::Normal => "normal",
            ContainerType::InlineSize => "inline-size",
            ContainerType::Size => "size",
            ContainerType::ScrollState => "scroll-state",
            ContainerType::SizeScrollState => "size scroll-state",
            ContainerType::InlineSizeScrollState => "inline-size scroll-state",
        }
    }
}

/// The snapshotted scroll state of a `container-type: scroll-state` query container for
/// `@container scroll-state()` queries (CSS Conditional Rules 5 §6.3). Bits are physical so the
/// cascade can map logical keywords with the container's writing mode.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrollState {
    /// Physical edges the container is stuck to: [`ScrollState::EDGE_TOP`],
    /// `EDGE_RIGHT`, `EDGE_BOTTOM`, `EDGE_LEFT`.
    pub stuck: u8,
    /// Axes it is snapped along: [`ScrollState::SNAPPED_X`], `SNAPPED_Y`, and the logical
    /// `SNAPPED_BLOCK` / `SNAPPED_INLINE` mapped with the scroll snap container's writing mode.
    pub snapped: u8,
    /// Physical directions currently reachable by user scrolling: the same edge bits as `stuck`.
    pub scrollable: u8,
    /// Axes on which the container is a user-scrollable scroll container:
    /// [`ScrollState::AXIS_X`] / `AXIS_Y`.
    pub scroll_axes: u8,
    /// Physical direction of the container's most recent relative scroll: the edge bits
    /// `EDGE_TOP` (upwards), `EDGE_RIGHT`, `EDGE_BOTTOM` (downwards), `EDGE_LEFT`.
    /// [`ScrollState::SCROLLED_NONE`] when it is a scroll container that has not had a relative
    /// scroll yet, and `0` when it is not a scroll container (no `scrolled` value matches).
    pub scrolled: u8,
}

impl ScrollState {
    pub const AXIS_X: u8 = 1;
    pub const AXIS_Y: u8 = 2;
    pub const EDGE_TOP: u8 = 1;
    pub const EDGE_RIGHT: u8 = 2;
    pub const EDGE_BOTTOM: u8 = 4;
    pub const EDGE_LEFT: u8 = 8;
    pub const SNAPPED_X: u8 = 1;
    pub const SNAPPED_Y: u8 = 2;
    pub const SNAPPED_BLOCK: u8 = 4;
    pub const SNAPPED_INLINE: u8 = 8;
    /// Marks a scroll container that has not had a relative scroll yet (`scrolled: none`).
    pub const SCROLLED_NONE: u8 = 16;
}

/// The content-box sizes and scroll states of the query containers, by element, as laid out by a
/// previous pass (see [`compute_styles_with_containers`]). An element that generated no box has
/// no entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContainerSizes {
    sizes: lode_dom::NodeMap<(f32, f32)>,
    pub(crate) scroll: lode_dom::NodeMap<ScrollState>,
}

impl ContainerSizes {
    pub fn new() -> ContainerSizes {
        ContainerSizes::default()
    }
    /// Records the content-box `width` and `height` in px of the container `node`. Non-finite
    /// or negative values count as 0.
    pub fn insert(&mut self, node: NodeId, width: f32, height: f32) {
        let clean = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        self.sizes.insert(node, (clean(width), clean(height)));
    }
    pub fn get(&self, node: NodeId) -> Option<(f32, f32)> {
        self.sizes.get(&node).copied()
    }
    /// Records the scroll state of a scroll-state query container.
    pub fn insert_scroll(&mut self, node: NodeId, state: ScrollState) {
        self.scroll.insert(node, state);
    }
    /// The recorded scroll state of `node`, if it is a scroll-state container that generated a
    /// box.
    pub fn scroll_state(&self, node: NodeId) -> Option<ScrollState> {
        self.scroll.get(&node).copied()
    }
    /// The containers with a recorded scroll state.
    pub fn scroll_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.scroll.keys().copied()
    }
    /// The containers with a size.
    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.sizes.keys().copied()
    }
    pub fn len(&self) -> usize {
        self.sizes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }
}

/// `mix-blend-mode` (Compositing and Blending 1 §3.1): how an element's group is blended with
/// what is behind it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// `plus-lighter` (Compositing 2 §9.2): the sum of both premultiplied colours.
    PlusLighter,
}

impl BlendMode {
    /// The mode named by a lower-case keyword, `None` for anything else.
    pub(crate) fn from_keyword(k: &str) -> Option<BlendMode> {
        Some(match k {
            "normal" => BlendMode::Normal,
            "multiply" => BlendMode::Multiply,
            "screen" => BlendMode::Screen,
            "overlay" => BlendMode::Overlay,
            "darken" => BlendMode::Darken,
            "lighten" => BlendMode::Lighten,
            "color-dodge" => BlendMode::ColorDodge,
            "color-burn" => BlendMode::ColorBurn,
            "hard-light" => BlendMode::HardLight,
            "soft-light" => BlendMode::SoftLight,
            "difference" => BlendMode::Difference,
            "exclusion" => BlendMode::Exclusion,
            "hue" => BlendMode::Hue,
            "saturation" => BlendMode::Saturation,
            "color" => BlendMode::Color,
            "luminosity" => BlendMode::Luminosity,
            _ => return None,
        })
    }
}

/// `contain` (CSS Containment 2 §2): a set of kinds of containment. `size` and `inline-size`
/// are mutually exclusive; `strict` is `size layout style paint` and `content` is
/// `layout style paint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Contain(u8);

impl Contain {
    pub const NONE: Contain = Contain(0);
    pub const SIZE: Contain = Contain(1);
    pub const INLINE_SIZE: Contain = Contain(2);
    pub const LAYOUT: Contain = Contain(4);
    pub const STYLE: Contain = Contain(8);
    pub const PAINT: Contain = Contain(16);
    const CONTENT: Contain = Contain(4 | 8 | 16);
    const STRICT: Contain = Contain(1 | 4 | 8 | 16);
    /// In the order of the serialization.
    const KINDS: [(&'static str, Contain); 5] = [
        ("size", Contain::SIZE),
        ("inline-size", Contain::INLINE_SIZE),
        ("layout", Contain::LAYOUT),
        ("style", Contain::STYLE),
        ("paint", Contain::PAINT),
    ];

    /// Whether the set has every kind of `kind`.
    pub fn has(self, kind: Contain) -> bool {
        self.0 & kind.0 == kind.0
    }

    /// Whether no containment applies.
    pub fn is_none(self) -> bool {
        self.0 == 0
    }

    /// `none | strict | content | [[size | inline-size] || layout || style || paint]`, the
    /// keywords in lower case.
    pub(crate) fn parse<'a>(words: impl Iterator<Item = &'a str>) -> Option<Contain> {
        let (mut set, mut n) = (Contain::NONE, 0);
        let mut alone = false;
        for w in words {
            n += 1;
            let kind = match w {
                "none" => Contain::NONE,
                "strict" => Contain::STRICT,
                "content" => Contain::CONTENT,
                _ => Contain::KINDS.iter().find(|(name, _)| *name == w)?.1,
            };
            alone |= matches!(w, "none" | "strict" | "content");
            if (alone && n > 1) || set.0 & kind.0 != 0 {
                return None;
            }
            set.0 |= kind.0;
        }
        (n > 0 && !set.has(Contain(1 | 2))).then_some(set)
    }

    /// The computed value (CSS Containment 2 §2): `none`, `strict` or `content`, or the
    /// longhand keywords in canonical order.
    pub(crate) fn text(self) -> String {
        match self {
            Contain::NONE => "none".into(),
            Contain::STRICT => "strict".into(),
            Contain::CONTENT => "content".into(),
            _ => {
                let has: Vec<&str> = (Contain::KINDS.iter())
                    .filter(|(_, k)| self.has(*k))
                    .map(|(name, _)| *name)
                    .collect();
                has.join(" ")
            }
        }
    }
}

/// CSS Containment 2. The principal box remains even when its contents are skipped.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ContentVisibility {
    #[default]
    Visible,
    Hidden,
    Auto,
}

/// A computed `contain-intrinsic-width` / `-height` (CSS Sizing 4 §5.1): `auto? [none | <length>]`.
/// `length` is `None` for `none`. The size applies to a box with size containment in place of
/// the size of its (skipped) contents. Not inherited.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ContainIntrinsic {
    /// `auto`: the last remembered size is used when there is one (Lodestone remembers none,
    /// so the length is always used).
    pub auto: bool,
    /// The length in px; `None` is `none` (a size of 0).
    pub length: Option<f32>,
}

/// `table-layout` (CSS 2.1 §17.5.2); not inherited.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TableLayout {
    #[default]
    Auto,
    Fixed,
}

/// `empty-cells` (CSS 2.1 §17.6.1.1).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum EmptyCells {
    #[default]
    Show,
    Hide,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GenericFamily {
    SansSerif,
    Serif,
    Monospace,
}

/// The font metrics behind the `ch` and `ex` units, as parts of the font size.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FontUnitRatios {
    /// Advance of "0" (`ch`).
    pub ch: f32,
    /// x-height (`ex`).
    pub ex: f32,
}

/// `ch` and `ex` of the bundled upright face that `family` and `weight` select (weight >= 600
/// is the bold face; monospace has none, as in `lode-text`).
///
/// This crate must not depend on `lode-text`, so the ratios are constants (font units over the
/// 2048 units per em of Liberation and DejaVu): the test
/// `font_unit_ratios_match_the_bundled_fonts` in the `lodestone` crate asserts that they equal
/// what `lode-text` measures.
pub fn font_unit_ratios(family: GenericFamily, _weight: u16) -> FontUnitRatios {
    let r = |ch: f32, ex: f32| FontUnitRatios {
        ch: ch / 2048.0,
        ex: ex / 2048.0,
    };
    match family {
        GenericFamily::SansSerif => r(1139.0, 1082.0),
        GenericFamily::Serif => r(1024.0, 940.0),
        GenericFamily::Monospace => r(1233.0, 1120.0),
    }
}

/// `font-style`. Where the family has no italic face, `italic` is drawn as `oblique` is: a
/// synthetic oblique (see [`FontStyle::skew`]).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FontStyle {
    Normal,
    /// `italic`, and `oblique` without an angle (which means 14deg).
    Italic,
    /// `oblique <angle>`: the angle in degrees, within -90..=90 (the parser rejects others).
    Oblique(f32),
}

impl FontStyle {
    /// The angle of `oblique` without one (CSS Fonts 4 §2.3), in degrees.
    pub const DEFAULT_OBLIQUE_DEG: f32 = 14.0;
    /// Largest angle (degrees, either direction) a synthesized oblique is skewed by. The
    /// specified angle may be up to 90deg, but browsers clamp synthesis to a smaller range
    /// because a near-horizontal skew only smears glyphs; this is Lodestone's own limit.
    pub const MAX_SYNTHETIC_OBLIQUE_DEG: f32 = 30.0;

    /// The slant in degrees, clockwise: 0 for `normal`.
    pub fn slant(self) -> f32 {
        match self {
            FontStyle::Normal => 0.0,
            FontStyle::Italic => Self::DEFAULT_OBLIQUE_DEG,
            FontStyle::Oblique(a) if a.is_finite() => a,
            FontStyle::Oblique(_) => 0.0,
        }
    }

    /// Horizontal shear for synthesizing this style: how far outlines move right per unit
    /// above the baseline. 0 for `normal`; otherwise `tan` of the angle clamped to
    /// [`Self::MAX_SYNTHETIC_OBLIQUE_DEG`]. Always finite.
    pub fn skew(self) -> f32 {
        let deg = self.slant();
        let max = Self::MAX_SYNTHETIC_OBLIQUE_DEG;
        deg.clamp(-max, max).to_radians().tan()
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum LineHeight {
    /// Use the font's ascent + descent + line gap.
    Normal,
    /// Already resolved to px (numbers multiply font-size at computed time).
    Px(f32),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    /// The inline-start side: left for `direction: ltr`, right for `rtl`. Resolved against the
    /// block's `direction` in layout (CSS Text 3 §6.1).
    Start,
    /// The inline-end side (see [`TextAlign::Start`]).
    End,
    Center,
    /// Stretches the word spaces of every line but the last and those before a forced break.
    Justify,
    /// `-webkit-left`: like `left`, and places the block children too. This and the next two
    /// are what `<center>` and `align` mean (HTML "align descendants").
    WebkitLeft,
    /// `-webkit-right`.
    WebkitRight,
    /// `-webkit-center`.
    WebkitCenter,
}

/// Where a box places its block children that are narrower than it (see
/// [`TextAlign::WebkitCenter`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BlockSide {
    Left,
    Center,
    Right,
}

impl TextAlign {
    /// The side of the block children, for a `-webkit-` value.
    pub fn block_side(self) -> Option<BlockSide> {
        match self {
            TextAlign::WebkitLeft => Some(BlockSide::Left),
            TextAlign::WebkitCenter => Some(BlockSide::Center),
            TextAlign::WebkitRight => Some(BlockSide::Right),
            _ => None,
        }
    }

    /// The value for the text itself.
    pub fn of_text(self) -> TextAlign {
        match self {
            TextAlign::WebkitLeft => TextAlign::Left,
            TextAlign::WebkitCenter => TextAlign::Center,
            TextAlign::WebkitRight => TextAlign::Right,
            other => other,
        }
    }
}

/// `text-justify` (CSS Text 3 §6.4): how `text-align: justify` distributes the free space
/// of a line. Inherited; `distribute` is a legacy alias of `inter-character`. `auto` behaves as
/// `inter-word` (the engine does not pick a value by script).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextJustify {
    /// `auto`: the same as `inter-word` here.
    #[default]
    Auto,
    /// Justification is off: `text-align: justify` leaves the line at the start.
    None,
    /// Adds the free space to word separators (U+0020 and U+00A0).
    InterWord,
    /// Adds the free space between grapheme clusters (not inside a cluster or ligature).
    InterCharacter,
}

/// `text-align-last`: the alignment of the last line of a block and of lines before a forced
/// break. `Auto` follows `text-align` (`justify` then aligns to the start).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextAlignLast {
    Auto,
    Left,
    Right,
    Start,
    End,
    Center,
    Justify,
}

/// `direction` (CSS Writing Modes 3 §2.1; inherited): the inline base direction of a block and
/// the embedding direction of an inline element.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

/// `writing-mode` (CSS Writing Modes 4 §3.1; inherited). The SVG 1.1 values are mapped to these
/// at parse time (`lr`, `lr-tb`, `rl`, `rl-tb` to `horizontal-tb`; `tb`, `tb-rl` to
/// `vertical-rl`). `sideways-rl` and `sideways-lr` are not supported.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum WritingMode {
    #[default]
    HorizontalTb,
    VerticalRl,
    VerticalLr,
}

impl WritingMode {
    /// Whether the block flow direction is horizontal (the inline axis is vertical).
    pub fn is_vertical(self) -> bool {
        self != WritingMode::HorizontalTb
    }
}

/// `text-orientation` (CSS Writing Modes 4 §5.1; inherited). Only affects vertical writing modes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextOrientation {
    #[default]
    Mixed,
    Upright,
    Sideways,
}

/// `text-combine-upright` (CSS Writing Modes 4 §5.1; inherited). Only affects vertical writing modes.
/// Digits defaults to two ASCII digits per vertical cell.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextCombineUpright {
    #[default]
    None,
    All,
    Digits,
    Digits3,
    Digits4,
}

/// `text-autospace` (CSS Text 4 §6.1; inherited).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextAutospace {
    /// Add 1/8 em between ideographs and non-ideographic letters or digits.
    Normal,
    /// Add no automatic spacing: the initial value here and in the other engines (the
    /// specification says `normal`).
    #[default]
    NoAutospace,
    Alpha,
    Numeric,
    AlphaNumeric,
    Auto,
}

/// `text-spacing-trim` (CSS Text 4 §6.2; inherited).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextSpacingTrim {
    /// Trim between adjacent fullwidth punctuation, and trim a closing punctuation at line end
    /// when the line would otherwise not fit (`allow-end`); no opening trim at line start.
    #[default]
    Normal,
    /// Never trim fullwidth punctuation.
    SpaceAll,
    /// Like `Normal`, but do not trim an opening punctuation at the block's first line or on a
    /// line after a forced break.
    SpaceFirst,
    /// Like `Normal`, and trim an opening punctuation at the start of every line.
    TrimStart,
    /// Trim adjacent fullwidth punctuation, opening punctuation at every line start and closing
    /// punctuation at every line end.
    TrimBoth,
    /// Trim every fullwidth opening, closing and middle dot punctuation wherever it appears.
    TrimAll,
    /// Trim adjacent fullwidth punctuation only, with full-width punctuation at line ends.
    /// Deliberate extension: CSS Text 4 defines `punctuation` on `text-autospace` rather than
    /// `text-spacing-trim`.
    Punctuation,
}

/// `ruby-position` (CSS Ruby 1 §3.1; inherited). `InterCharacter` is parsed and computed but
/// laid out as `over` (not supported).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum RubyPosition {
    #[default]
    Over,
    Under,
    Alternate,
    InterCharacter,
}

/// `ruby-align` (CSS Ruby 1 §3.2; inherited).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum RubyAlign {
    Start,
    Center,
    SpaceBetween,
    /// The initial value: annotations are centred when narrower than the base.
    #[default]
    SpaceAround,
}

/// `unicode-bidi` (CSS Writing Modes 3 §2.4; not inherited).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum UnicodeBidi {
    #[default]
    Normal,
    /// An embedding in the element's `direction`.
    Embed,
    /// An isolate in the element's `direction`.
    Isolate,
    /// An override (all characters strong in the element's `direction`).
    BidiOverride,
    /// An isolate and an override.
    IsolateOverride,
    /// An isolate whose direction comes from its first strong character (UAX #9 P2, P3).
    Plaintext,
}

/// `baseline-source` (CSS Inline Layout 3 §4.2.1; not inherited): which baseline of an
/// inline-level box's contents is used when it is aligned in a line box. `auto` uses the last
/// baseline of an `inline-block` and the first baseline of an `inline-flex`, `inline-grid` or
/// `inline-table` box.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BaselineSource {
    /// `auto`: the last baseline for an inline-block, the first otherwise.
    #[default]
    Auto,
    /// `first`: the first baseline of the contents.
    First,
    /// `last`: the last baseline of the contents.
    Last,
}

impl BaselineSource {
    pub fn to_css(self) -> &'static str {
        match self {
            BaselineSource::Auto => "auto",
            BaselineSource::First => "first",
            BaselineSource::Last => "last",
        }
    }
}

/// `dominant-baseline` (CSS Inline Layout 3 §4.1; inherited): the baseline type used to align
/// the box's contents (its text and inline-level child boxes). `auto` is `alphabetic` in
/// horizontal writing modes and in vertical writing modes with `text-orientation: sideways`, and
/// `central` in vertical writing modes otherwise. The legacy SVG 1.1 keywords `text-before-edge`
/// and `text-after-edge` are aliases for `text-top` and `text-bottom` and serialize canonically.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum DominantBaseline {
    #[default]
    Auto,
    TextBottom,
    Alphabetic,
    Ideographic,
    Middle,
    Central,
    Mathematical,
    Hanging,
    TextTop,
}

impl DominantBaseline {
    pub fn to_css(self) -> &'static str {
        match self {
            DominantBaseline::Auto => "auto",
            DominantBaseline::TextBottom => "text-bottom",
            DominantBaseline::Alphabetic => "alphabetic",
            DominantBaseline::Ideographic => "ideographic",
            DominantBaseline::Middle => "middle",
            DominantBaseline::Central => "central",
            DominantBaseline::Mathematical => "mathematical",
            DominantBaseline::Hanging => "hanging",
            DominantBaseline::TextTop => "text-top",
        }
    }
}

/// `alignment-baseline` (CSS Inline Layout 3 §4.2.2; not inherited): the baseline of the box
/// that is aligned with the corresponding baseline of its parent. `baseline` uses the dominant
/// baseline choice of the parent. The legacy SVG 1.1 keywords `text-before-edge` and
/// `text-after-edge` are aliases for `text-top` and `text-bottom` and serialize canonically.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AlignmentBaseline {
    #[default]
    Baseline,
    TextBottom,
    Alphabetic,
    Ideographic,
    Middle,
    Central,
    Mathematical,
    Hanging,
    TextTop,
}

impl AlignmentBaseline {
    pub fn to_css(self) -> &'static str {
        match self {
            AlignmentBaseline::Baseline => "baseline",
            AlignmentBaseline::TextBottom => "text-bottom",
            AlignmentBaseline::Alphabetic => "alphabetic",
            AlignmentBaseline::Ideographic => "ideographic",
            AlignmentBaseline::Middle => "middle",
            AlignmentBaseline::Central => "central",
            AlignmentBaseline::Mathematical => "mathematical",
            AlignmentBaseline::Hanging => "hanging",
            AlignmentBaseline::TextTop => "text-top",
        }
    }
}

/// `math-style` (MathML Core §4.3; inherited): whether math layout uses normal or compact
/// style. The initial value is `normal`; the user-agent sheet sets `compact` on `math`.
/// `math-depth: auto-add` adds one level when the inherited value is `compact`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum MathStyle {
    /// `normal`: normal math layout (display math).
    #[default]
    Normal,
    /// `compact`: compact math layout (inline math, scripts and fraction children).
    Compact,
}

impl MathStyle {
    pub fn to_css(self) -> &'static str {
        match self {
            MathStyle::Normal => "normal",
            MathStyle::Compact => "compact",
        }
    }
}

/// `vertical-align` (CSS 2.1 §10.8.1; not inherited). `Length` is the computed
/// `<length>` / `<percentage>` (a percentage is of the element's own `line-height`), raising the
/// box when positive and lowering it when negative.
#[derive(Clone, Debug, PartialEq)]
pub enum VerticalAlign {
    Baseline,
    Sub,
    Super,
    TextTop,
    TextBottom,
    Middle,
    Top,
    Bottom,
    Length(LengthPercentage),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

/// `field-sizing` (CSS UI 4), not inherited. Applies to `input`, `textarea` and
/// `select`: with `content` the control's default size follows its value (or placeholder),
/// clamped by `min-*` / `max-*`; with `fixed` the UA `size` / `cols` / `rows` sizing stands.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FieldSizing {
    /// The control keeps its default (attribute) size.
    #[default]
    Fixed,
    /// The control is sized to its content.
    Content,
}

/// `box-decoration-break` (CSS Fragmentation 3 §6.1; not inherited). When an inline element's
/// box is split over lines, `slice` renders it as one box (its start edge on the first fragment
/// and its end edge on the last), while `clone` renders each fragment as a box of its own (both
/// edges, with their padding, border and margin, on every fragment).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BoxDecorationBreak {
    #[default]
    Slice,
    Clone,
}

/// `float` (CSS 2.1 §9.5). Not inherited. A floated box is blockified (§9.7) and computes to
/// `none` on an absolutely positioned box (§9.7). `InlineStart` and `InlineEnd` are the logical
/// keywords of CSS Logical Properties 1 §2.2; the mapping uses the writing mode and direction of
/// the containing block: `inline-start` is the line-left side (`left` in `ltr`, `right` in `rtl`),
/// `inline-end` the line-right side. In a vertical writing mode `left`/`inline-start` is the
/// line-left side (the physical top) and `right`/`inline-end` the line-right side (the bottom).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
    InlineStart,
    InlineEnd,
}

/// `clear` (CSS 2.1 §9.5.2). Not inherited. It moves a block-level box down so that its top
/// border edge is below the floats on the given side in the same block formatting context.
/// `inline-start` and `inline-end` are invalid.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
    /// The start and end side of the containing block's inline axis.
    InlineStart,
    InlineEnd,
}

/// `touch-action` (Pointer Events 3 §7): what a touch may do besides sending events.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TouchAction(u8);

impl TouchAction {
    pub const NONE: Self = Self(0);
    pub const MANIPULATION: Self = Self(0x1f);
    pub const AUTO: Self = Self(0x3f);
    const NAMES: [(&'static str, u8); 7] = [
        ("pan-x", 0x03),
        ("pan-left", 0x01),
        ("pan-right", 0x02),
        ("pan-y", 0x0c),
        ("pan-up", 0x04),
        ("pan-down", 0x08),
        ("pinch-zoom", 0x10),
    ];

    /// Whether the touch may scroll along the x and the y axis.
    pub fn pans(self) -> (bool, bool) {
        (self.0 & 0x03 != 0, self.0 & 0x0c != 0)
    }

    /// `auto | none | manipulation | [[pan-x | pan-left | pan-right] || [pan-y | pan-up |
    /// pan-down] || pinch-zoom]` of lower-case keywords.
    pub(crate) fn parse(words: &[String]) -> Option<Self> {
        if let [word] = words {
            match word.as_str() {
                "auto" => return Some(Self::AUTO),
                "none" => return Some(Self::NONE),
                "manipulation" => return Some(Self::MANIPULATION),
                _ => {}
            }
        }
        let mut bits = 0;
        for word in words {
            let (_, bit) = Self::NAMES.into_iter().find(|(name, _)| name == word)?;
            // One word for each group.
            let group = [0x03, 0x0c, 0x10].into_iter().find(|g| bit & g != 0)?;
            if bits & group != 0 {
                return None;
            }
            bits |= bit;
        }
        (bits != 0).then_some(Self(bits))
    }

    pub(crate) fn to_css(self) -> String {
        match self {
            Self::AUTO => return "auto".into(),
            Self::NONE => return "none".into(),
            Self::MANIPULATION => return "manipulation".into(),
            _ => {}
        }
        let mut rest = self.0;
        let mut words = Vec::new();
        for (name, bits) in Self::NAMES {
            if rest & bits == bits {
                rest &= !bits;
                words.push(name);
            }
        }
        words.join(" ")
    }
}

/// `position`. `sticky` boxes are laid out in flow like `relative` without an offset; the offset
/// for the current scroll position is applied by `lode_layout::apply_sticky`. `absolute` and `fixed`
/// are out-of-flow (CSS 2.1 §9.6); their `display` is blockified (§9.7). `fixed` is laid out
/// like `absolute` against the initial containing block and scrolls with the page.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Sticky,
    Absolute,
    Fixed,
}

/// Longest `<string>` of a `text-overflow` value, in bytes; a longer string makes the
/// declaration invalid (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_TEXT_OVERFLOW_BYTES: usize = 256;

/// One edge of a line for `text-overflow` (CSS Overflow 4 §4.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextOverflowSide {
    /// The line is clipped at the content box edge.
    Clip,
    /// The edge of the line is replaced by "\u{2026}" so that it fits.
    Ellipsis,
    /// The edge of the line is replaced by this string (at most
    /// [`MAX_TEXT_OVERFLOW_BYTES`] bytes) so that it fits.
    String(Arc<str>),
}

/// `text-overflow` (CSS Overflow 3 §5.1, CSS Overflow 4 §4.1): what a block with `overflow`
/// other than `visible` shows where a line overflows its content box. Not inherited. A single
/// value applies only to the inline-end edge (the line-right edge in left-to-right text and the
/// line-left edge in right-to-left text); the other edge clips. Two values give the line-left
/// edge first and the line-right edge second (left and right in horizontal writing modes,
/// whatever the direction). The marker is placed next to the remaining inline content, is
/// styled with the block's font, and does not change layout or hit testing.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum TextOverflow {
    /// One value `clip`: the line is clipped at the content box edge (the initial value).
    #[default]
    Clip,
    /// One value `ellipsis`: the inline-end edge is replaced by "\u{2026}" so that it fits.
    Ellipsis,
    /// One value `<string>`: the inline-end edge is replaced by the string so that it fits.
    String(Arc<str>),
    /// Two values: the first at the line-left edge, the second at the line-right edge.
    Pair {
        left: TextOverflowSide,
        right: TextOverflowSide,
    },
}

impl TextOverflow {
    /// Whether both edges clip (no ellipsis or string is painted at any edge).
    pub fn is_clip(&self) -> bool {
        match self {
            TextOverflow::Clip => true,
            TextOverflow::Ellipsis | TextOverflow::String(_) => false,
            TextOverflow::Pair { left, right } => {
                matches!(left, TextOverflowSide::Clip) && matches!(right, TextOverflowSide::Clip)
            }
        }
    }
}

/// `scrollbar-width` (CSS Scrollbars 1 §2.3). Not inherited. Overlay scrollbars take no layout
/// space, so the value only changes the thickness (`auto` 8 px, `thin` 4 px) or hides them.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollbarWidth {
    #[default]
    Auto,
    Thin,
    /// No scrollbar is shown; the box can still be scrolled.
    None,
}

/// `scrollbar-gutter` (CSS Overflow 3 §scrollbar-gutter). Not inherited; the initial value is
/// `auto`. The gutter is reserved on the physical right edge (both edges for `both-edges`), in
/// horizontal writing modes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollbarGutter {
    #[default]
    Auto,
    /// A gutter is reserved whether or not the box overflows; on both edges when `both_edges`.
    Stable { both_edges: bool },
}

/// `overscroll-behavior-x` / `overscroll-behavior-y` (CSS Overscroll 1 §3): whether scrolling past the end of
/// a scroll container chains to its ancestors and the page. Not inherited; the initial value
/// is `auto`. `contain` and `none` both stop scroll chaining; `none` also disables the
/// overscroll affordance (no bounce or glow exists here, so the two behave alike).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum OverscrollBehavior {
    /// Chain to the nearest ancestor scroll container and the page.
    #[default]
    Auto,
    /// Do not chain, but keep any overscroll effect.
    Contain,
    /// Do not chain and suppress the overscroll effect.
    None,
}

/// `scrollbar-color` (CSS Scrollbars 1 §2.2). Inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollbarColor {
    /// The user-agent colours.
    #[default]
    Auto,
    Colors {
        thumb: Color,
        track: Color,
    },
}

/// `appearance` (CSS Basic User Interface 4 §7.2): whether a form control is drawn with the
/// user agent's own appearance. Not inherited; the initial value is `none`, and the UA sheet
/// asks for `auto` on the form controls, so an author `none` removes the marks of checkboxes,
/// radio buttons, `range`, `progress`, `meter` and the `select` arrow (see
/// [`Appearance::draws_native`]). `base` and `base-select` are not supported (invalid).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Appearance {
    /// The control has no user-agent appearance: an author background or border replaces it.
    #[default]
    None,
    /// The control keeps the user agent's own appearance.
    Auto,
    /// A legacy `<compat-auto>` keyword, which behaves like `auto` and stays as written.
    Compat(CompatAppearance),
}

impl Appearance {
    /// Whether the user agent draws the control with its own appearance (`auto` and the legacy
    /// keywords, not `none`). Form controls consult it in `lode-paint::controls`: `none`
    /// removes the marks of checkboxes, radio buttons, `range`, `progress`, `meter` and the
    /// `select` arrow; the swatch of an `input type=color` is its content and stays.
    pub fn draws_native(self) -> bool {
        !matches!(self, Appearance::None)
    }
}

/// The legacy `<compat-auto>` keywords of `appearance` (CSS Basic User Interface 4 §7.2). They
/// all have the same effect as `auto` and are kept in the computed value as written.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CompatAppearance {
    Searchfield,
    Textarea,
    PushButton,
    SquareButton,
    MenulistButton,
    Button,
    Textfield,
    Checkbox,
    Radio,
    Menulist,
    Listbox,
    Meter,
    ProgressBar,
    SliderHorizontal,
}

/// The `<visual-box>` of `overflow-clip-margin` (CSS Overflow 3 §3.2): the box edge the clip
/// starts from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum OverflowClipBox {
    ContentBox,
    #[default]
    PaddingBox,
    BorderBox,
    /// Not a value: a one-line text field, whose text is cut at the content edge in the inline
    /// direction and at the padding edge in the other, whatever `overflow` says.
    TextField,
}

/// One axis of `overflow` (`overflow-x` / `overflow-y`, CSS Overflow 3 §3.1). `scroll` and
/// `auto` are distinct computed values: the user can scroll both (overlay scrollbars are drawn by the engine),
/// `hidden` only script can. A pair is made consistent when computed (see [`Overflow::computed_pair`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Overflow {
    #[default]
    Visible,
    Hidden,
    Clip,
    Scroll,
    Auto,
}

impl Overflow {
    /// Whether this axis clips its descendants (everything but `visible`).
    pub fn clips(self) -> bool {
        self != Overflow::Visible
    }

    /// Whether this axis makes a scroll container (`hidden`, `scroll` or `auto`; not `visible`
    /// and not `clip`, which does not establish one).
    pub fn is_scrollable(self) -> bool {
        matches!(self, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
    }

    /// The computed `(overflow-x, overflow-y)` for specified values (CSS Overflow 3 §3.1): if
    /// one axis is `visible` or `clip` and the other is `hidden`, `scroll` or `auto`, `visible`
    /// computes to `auto` and `clip` to `hidden`. `visible`/`clip` pairs are left alone.
    pub fn computed_pair(x: Overflow, y: Overflow) -> (Overflow, Overflow) {
        let scrollable =
            |o: Overflow| matches!(o, Overflow::Hidden | Overflow::Scroll | Overflow::Auto);
        let fix = |o: Overflow, other: Overflow| match o {
            Overflow::Visible if scrollable(other) => Overflow::Auto,
            Overflow::Clip if scrollable(other) => Overflow::Hidden,
            o => o,
        };
        (fix(x, y), fix(y, x))
    }
}

/// The case part of `text-transform` (`none | capitalize | uppercase | lowercase`); the
/// `full-width` and `full-size-kana` parts are in [`TextTransformExtra`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

/// The `full-width` and `full-size-kana` parts of `text-transform` (CSS Text 3 §2.1), which
/// combine with a [`TextTransform`] case keyword (`uppercase full-width`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct TextTransformExtra {
    pub full_width: bool,
    pub full_size_kana: bool,
}

/// `font-variant-caps` (CSS Fonts 4 §6.5). Native features take precedence.
/// Petite caps fall back to small capitals, then to synthesis if allowed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FontVariantCaps {
    #[default]
    Normal,
    SmallCaps,
    AllSmallCaps,
    PetiteCaps,
    AllPetiteCaps,
    Unicase,
    TitlingCaps,
}

impl FontVariantCaps {
    pub(crate) fn keyword(k: &str) -> Option<Self> {
        Some(match k {
            "small-caps" => Self::SmallCaps,
            "all-small-caps" => Self::AllSmallCaps,
            "petite-caps" => Self::PetiteCaps,
            "all-petite-caps" => Self::AllPetiteCaps,
            "unicase" => Self::Unicase,
            "titling-caps" => Self::TitlingCaps,
            _ => return None,
        })
    }
}

/// `word-break` (CSS Text 3 §5.2). `break-word` is the deprecated value that behaves as `normal`
/// with `overflow-wrap: anywhere`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum WordBreak {
    #[default]
    Normal,
    BreakAll,
    KeepAll,
    BreakWord,
}

/// `line-break` (CSS Text 3 §5.3). Only `anywhere` changes layout; the other keywords are parsed
/// and inherited but break like `auto` (UAX #14 default rules).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum LineBreak {
    #[default]
    Auto,
    Loose,
    Normal,
    Strict,
    Anywhere,
}

/// `overflow-wrap` / `word-wrap` (CSS Text 3 §5.5).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum OverflowWrap {
    #[default]
    Normal,
    BreakWord,
    Anywhere,
}

/// `hyphens` (CSS Text 3 §5.4). Without a language dictionary `auto` uses explicit
/// hyphenation opportunities only.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Hyphens {
    Auto,
    /// U+00AD is a soft wrap opportunity that shows a hyphen when the line breaks there.
    #[default]
    Manual,
    /// U+00AD is invisible and never a break opportunity.
    None,
}

/// `visibility` (CSS 2.1 §11.2). `Collapse` removes table rows, row groups, columns and column
/// groups from the table (CSS 2.1 §17.5.5, CSS Tables 3 §4.4); everywhere else it paints like
/// `Hidden`, so painting code compares with `Visible` only. It is inherited as `collapse`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
    Collapse,
}

/// `object-fit` (CSS Images 3 §5.5): how a replaced element's image fits its content box.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ObjectFit {
    /// Stretched to the box, ignoring the aspect ratio (initial).
    #[default]
    Fill,
    /// Scaled to fit inside, keeping the ratio.
    Contain,
    /// Scaled to cover, keeping the ratio; the overflow is clipped.
    Cover,
    /// Natural size.
    None,
    /// `none` or `contain`, whichever is smaller.
    ScaleDown,
}

/// `image-rendering` (CSS Images 3 §5.3): the resampling of a scaled image. `smooth` and
/// `high-quality` compute to `Auto`. `crisp-edges` is drawn like `pixelated` (nearest neighbour).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ImageRendering {
    #[default]
    Auto,
    Pixelated,
    CrispEdges,
}

/// `image-orientation` (CSS Images 3 §5.2): whether a content image's EXIF orientation is
/// applied. `from-image` (the initial value) shows the image upright, with the intrinsic size of
/// the upright image; `none` ignores the EXIF orientation, so the page gets the pixels and the
/// intrinsic size as stored in the file (a 90° or 270° orientation swaps them). The deprecated
/// `<angle> || flip` forms are invalid: they applied to content images only, so a declaration
/// with one is invalid. Background images are not affected (the spec applies the property to
/// content images only); the engine keeps showing the oriented pixels for them.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ImageOrientation {
    #[default]
    FromImage,
    None,
}

/// `color-scheme` (CSS Color Adjust 1 §2.1): the colour schemes an element supports.
///
/// The computed value is one of the seven possibilities the grammar allows: `normal`, one of
/// `light` and `dark`, both of them in either order, or one of `light` and `dark` with `only`.
/// The order and `only` matter for the used colour scheme (see [`Self::uses_dark`]); the list
/// is canonicalised, so `only light dark` computes to the same value as `only light` (the
/// first scheme is what `only` uses).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    /// `normal`: the used scheme is the environment's (light).
    #[default]
    Normal,
    /// `light` (the used scheme is light unless `only` excludes the environment, which it
    /// does not here as the environment is light too).
    Light,
    /// `dark`.
    Dark,
    /// `light dark`: the environment prefers light, which is in the list.
    LightDark,
    /// `dark light`: the environment prefers light, which is in the list.
    DarkLight,
    /// `only light`, `only light dark` or `light dark only`: the first scheme is light.
    OnlyLight,
    /// `only dark`, `only dark light` or `dark light only`: the first scheme is dark.
    OnlyDark,
}

impl ColorScheme {
    /// Whether the used colour scheme is dark, which is what `light-dark()` picks its second
    /// colour for. The environment is light (there is no platform theme and no embedder
    /// preference): `normal` is light; a list without `only` is light when it has `light`
    /// (the environment's scheme) and dark otherwise; `only` takes the first scheme.
    pub fn uses_dark(self) -> bool {
        matches!(self, ColorScheme::Dark | ColorScheme::OnlyDark)
    }

    /// The system colour `Canvas` in this scheme, which is under a page that paints nothing.
    pub fn canvas(self) -> Color {
        if self.uses_dark() {
            Color {
                r: 0x12,
                g: 0x12,
                b: 0x12,
                a: 255,
            }
        } else {
            Color::WHITE
        }
    }
}

/// `pointer-events` (CSS UI 4 / SVG 2, HTML boxes only): `none` makes the element and its
/// painted fragments transparent to hit testing and pointer input; the pointer reaches whatever
/// is painted below. Inherited, so a descendant can switch back to `auto`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PointerEvents {
    #[default]
    Auto,
    None,
    /// A keyword for the parts of an SVG shape (one of [`PointerEvents::SVG`]). For the boxes of
    /// HTML it is `auto`.
    Svg(&'static str),
}

impl PointerEvents {
    pub(crate) const SVG: [&'static str; 9] = [
        "bounding-box",
        "visiblePainted",
        "visibleFill",
        "visibleStroke",
        "visible",
        "painted",
        "fill",
        "stroke",
        "all",
    ];

    /// Whether the pointer reaches a box.
    pub fn hits(self) -> bool {
        self != PointerEvents::None
    }
}

/// `user-select` (CSS UI 4 §6.2). The used value of `auto` follows a
/// parent's `none` or `all`, otherwise it behaves like `text`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum UserSelect {
    #[default]
    Auto,
    None,
    Text,
    /// Select the entire element as a unit.
    All,
}

/// A CSS cursor image candidate, in source order before the mandatory keyword.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorSource {
    pub url: std::sync::Arc<str>,
    pub hotspot: Option<(f32, f32)>,
}

/// The fallback keyword for `cursor` (CSS UI 4 §6.1.1). Inherited. `Auto` leaves the choice to the engine: the text cursor over text, the
/// default arrow elsewhere.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Auto,
    Default,
    None,
    ContextMenu,
    Help,
    Pointer,
    Progress,
    Wait,
    Cell,
    Crosshair,
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    AllScroll,
    ColResize,
    RowResize,
    EwResize,
    NsResize,
    EResize,
    NResize,
    NeResize,
    NwResize,
    SResize,
    SeResize,
    SwResize,
    WResize,
    NeswResize,
    NwseResize,
    ZoomIn,
    ZoomOut,
}

impl Cursor {
    /// The keyword for `name` (ASCII lower case), if it is one of the supported cursors.
    pub fn from_keyword(name: &str) -> Option<Cursor> {
        Some(match name {
            "auto" => Cursor::Auto,
            "default" => Cursor::Default,
            "none" => Cursor::None,
            "context-menu" => Cursor::ContextMenu,
            "help" => Cursor::Help,
            "pointer" => Cursor::Pointer,
            "progress" => Cursor::Progress,
            "wait" => Cursor::Wait,
            "cell" => Cursor::Cell,
            "crosshair" => Cursor::Crosshair,
            "text" => Cursor::Text,
            "vertical-text" => Cursor::VerticalText,
            "alias" => Cursor::Alias,
            "copy" => Cursor::Copy,
            "move" => Cursor::Move,
            "no-drop" => Cursor::NoDrop,
            "not-allowed" => Cursor::NotAllowed,
            "grab" | "-webkit-grab" => Cursor::Grab,
            "grabbing" | "-webkit-grabbing" => Cursor::Grabbing,
            "all-scroll" => Cursor::AllScroll,
            "col-resize" => Cursor::ColResize,
            "row-resize" => Cursor::RowResize,
            "ew-resize" => Cursor::EwResize,
            "ns-resize" => Cursor::NsResize,
            "e-resize" => Cursor::EResize,
            "n-resize" => Cursor::NResize,
            "ne-resize" => Cursor::NeResize,
            "nw-resize" => Cursor::NwResize,
            "s-resize" => Cursor::SResize,
            "se-resize" => Cursor::SeResize,
            "sw-resize" => Cursor::SwResize,
            "w-resize" => Cursor::WResize,
            "nesw-resize" => Cursor::NeswResize,
            "nwse-resize" => Cursor::NwseResize,
            "zoom-in" | "-webkit-zoom-in" => Cursor::ZoomIn,
            "zoom-out" | "-webkit-zoom-out" => Cursor::ZoomOut,
            _ => return None,
        })
    }
}

/// Computed `tab-size` (CSS Text 3 §4.2): a number of space advances or a length, never negative
/// and at most 1e7 (px or spaces); a calc that is negative computes to 0.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum TabSize {
    /// A multiple of the advance of U+0020 (plus `letter-spacing`).
    Count(f32),
    /// A length in px.
    Length(f32),
}

/// `text-box-trim` (CSS Inline Layout 3 §6.2): whether the block-start edge of the first
/// formatted line and the block-end edge of the last formatted line of a block container are
/// trimmed to the text-box edges. Not inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextBoxTrim {
    #[default]
    None,
    TrimStart,
    TrimEnd,
    TrimBoth,
}

impl TextBoxTrim {
    /// Whether the block-start edge of the first formatted line is trimmed.
    pub fn trims_start(self) -> bool {
        matches!(self, TextBoxTrim::TrimStart | TextBoxTrim::TrimBoth)
    }

    /// Whether the block-end edge of the last formatted line is trimmed.
    pub fn trims_end(self) -> bool {
        matches!(self, TextBoxTrim::TrimEnd | TextBoxTrim::TrimBoth)
    }
}

/// The over-edge metric of `text-box-edge`: `text` is the font's ascent (the top of the text
/// content area), `cap` its cap height, `ex` its x-height, and `ideographic` /
/// `ideographic-ink` the ideographic em-box and ink edges (CSS Inline Layout 3 §3.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextBoxOver {
    #[default]
    Text,
    Cap,
    Ex,
    Ideographic,
    IdeographicInk,
}

/// The under-edge metric of `text-box-edge`: `text` is the font's descent (the bottom of the
/// text content area), `alphabetic` the alphabetic baseline, and `ideographic` /
/// `ideographic-ink` the ideographic em-box and ink edges (CSS Inline Layout 3 §3.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextBoxUnder {
    #[default]
    Text,
    Alphabetic,
    Ideographic,
    IdeographicInk,
}

/// `text-box-edge` (CSS Inline Layout 3 §6.3): the metrics the over and under edges of a
/// trimmed line are placed at. Inherited. `auto` uses the `line-fit-edge` of the affected
/// line box, interpreting `leading` as `text`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextBoxEdge {
    #[default]
    Auto,
    Edges {
        over: TextBoxOver,
        under: TextBoxUnder,
    },
}

/// `line-fit-edge` (CSS Inline Layout 3 §5.2): the metrics used for text-box trimming by
/// default (`text-box-edge: auto`), and the default edge for line box sizing. Inherited;
/// `leading` uses the line-height's leading edge, read as `text` for trimming.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum LineFitEdge {
    #[default]
    Leading,
    Edges {
        over: TextBoxOver,
        under: TextBoxUnder,
    },
}

/// `text-wrap-mode` (CSS Text 4 §5.1): whether lines may be broken at soft wrap opportunities.
/// Inherited. The `white-space` shorthand sets it (`pre` and `nowrap` give `nowrap`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextWrapMode {
    #[default]
    Wrap,
    Nowrap,
}

/// `text-wrap-style` (CSS Text 4 §5.2). Inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextWrapStyle {
    #[default]
    Auto,
    /// Evens out the lines of a block of at most [`MAX_BALANCE_LINES`] lines.
    Balance,
    /// Keeps the last line of a block of at most [`MAX_PRETTY_LINES`] lines from being much
    /// shorter than a quarter of the line width: layout moves words from the line before it.
    Pretty,
    /// Behaves as `auto`: the engine does not re-flow a block that is already on screen (there
    /// is no reflow on edit).
    Stable,
}

/// Longest block (in lines) `text-wrap: balance` is applied to (Chrome uses 6 as well); longer
/// blocks wrap as with `auto`.
pub const MAX_BALANCE_LINES: usize = 6;

/// Longest block (in lines) `text-wrap: pretty` is applied to (a short last line of a longer
/// block stays short); the work is bounded by it, not by the page.
pub const MAX_PRETTY_LINES: usize = 16;

/// Largest `line-clamp` count kept (larger values are clamped to it).
pub const MAX_LINE_CLAMP: u32 = 1_000_000;

/// `white-space-collapse` (CSS Text 4 §4.1): how spaces, tabs and segment breaks are processed.
/// Inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum WhiteSpaceCollapse {
    /// Sequences of white space collapse, segment breaks are spaces.
    #[default]
    Collapse,
    /// Spaces, tabs and segment breaks are all preserved (a segment break forces a line break).
    Preserve,
    /// Spaces and tabs collapse, segment breaks are preserved (forced line breaks).
    PreserveBreaks,
    /// Spaces and tabs are preserved, segment breaks turn into spaces.
    PreserveSpaces,
    /// As `preserve`, and a line may also break after every preserved space.
    BreakSpaces,
}

impl WhiteSpaceCollapse {
    /// Spaces and tabs are collapsed (`collapse`, `preserve-breaks`).
    pub fn collapses_spaces(self) -> bool {
        matches!(
            self,
            WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveBreaks
        )
    }

    /// Segment breaks (line feeds) force a line break (`preserve`, `preserve-breaks`,
    /// `break-spaces`).
    pub fn preserves_newlines(self) -> bool {
        matches!(
            self,
            WhiteSpaceCollapse::Preserve
                | WhiteSpaceCollapse::PreserveBreaks
                | WhiteSpaceCollapse::BreakSpaces
        )
    }
}

/// `white-space-trim` (CSS Text 4 §4.2): whether collapsible white space at the inline
/// boundaries of the element, or all white space at its inner start and end, is discarded.
/// Not inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct WhiteSpaceTrim {
    /// Collapsible white space immediately before the element's start.
    pub discard_before: bool,
    /// Collapsible white space immediately after the element's end.
    pub discard_after: bool,
    /// White space at the beginning and end of the element's contents (for a block container,
    /// up to and including the last segment break before the first content and from the first
    /// segment break after the last content).
    pub discard_inner: bool,
}

impl WhiteSpaceTrim {
    pub const NONE: WhiteSpaceTrim = WhiteSpaceTrim {
        discard_before: false,
        discard_after: false,
        discard_inner: false,
    };

    /// Whether no trimming is asked for (`none`).
    pub fn is_none(self) -> bool {
        self == WhiteSpaceTrim::NONE
    }
}

/// The single keywords of the `white-space` shorthand (CSS Text 4 §4.2) that stand for a pair of
/// `white-space-collapse` and `text-wrap-mode` values. The longhands are what is stored and
/// read; this is a table of the legacy keywords and a convenience for tests.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    Pre,
    Nowrap,
    PreWrap,
    PreLine,
    BreakSpaces,
}

impl WhiteSpace {
    /// The `white-space-collapse` value the keyword sets.
    pub fn collapse(self) -> WhiteSpaceCollapse {
        match self {
            WhiteSpace::Normal | WhiteSpace::Nowrap => WhiteSpaceCollapse::Collapse,
            WhiteSpace::Pre | WhiteSpace::PreWrap => WhiteSpaceCollapse::Preserve,
            WhiteSpace::PreLine => WhiteSpaceCollapse::PreserveBreaks,
            WhiteSpace::BreakSpaces => WhiteSpaceCollapse::BreakSpaces,
        }
    }

    /// The `text-wrap-mode` value the keyword sets (`pre` and `nowrap` do not wrap).
    pub fn wrap_mode(self) -> TextWrapMode {
        if matches!(self, WhiteSpace::Pre | WhiteSpace::Nowrap) {
            TextWrapMode::Nowrap
        } else {
            TextWrapMode::Wrap
        }
    }

    /// Soft wrapping is allowed (CSS Text 3 §3: everything but `pre` and `nowrap`).
    pub fn wraps(self) -> bool {
        self.wrap_mode() == TextWrapMode::Wrap
    }

    /// Spaces and tabs are collapsed (`normal`, `nowrap`, `pre-line`).
    pub fn collapses_spaces(self) -> bool {
        self.collapse().collapses_spaces()
    }

    /// Segment breaks (line feeds) force a line break (`pre`, `pre-wrap`, `pre-line`,
    /// `break-spaces`).
    pub fn preserves_newlines(self) -> bool {
        self.collapse().preserves_newlines()
    }
}

/// `list-style-type` (CSS Lists 3 §3.1): `none`, a counter style by name, a string or an
/// anonymous `symbols()` style (CSS Counter Styles 3 §4). The named variants are the
/// predefined styles the engine knows by name (`lower-latin` is `LowerAlpha`); any other
/// counter style (predefined ones such as `lower-greek` and the author's `@counter-style`
/// rules) is `Named`, resolved when the marker or `counter()` is formatted (see
/// [`CounterStyles`]; an unknown name renders as `decimal`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListStyleType {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    DecimalLeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    /// Any other counter style name (canonical case, see `counter_style::canonical_name`).
    Named(Arc<str>),
    /// A string: the marker text as is.
    Str(Arc<str>),
    /// An anonymous `symbols()` counter style.
    Symbols(Arc<SymbolsStyle>),
}

impl ListStyleType {
    /// The counter style this value names (`None` for `none`, strings and `symbols()`).
    pub fn counter_style_name(&self) -> Option<&str> {
        Some(match self {
            ListStyleType::None | ListStyleType::Str(_) | ListStyleType::Symbols(_) => return None,
            ListStyleType::Disc => "disc",
            ListStyleType::Circle => "circle",
            ListStyleType::Square => "square",
            ListStyleType::Decimal => "decimal",
            ListStyleType::DecimalLeadingZero => "decimal-leading-zero",
            ListStyleType::LowerAlpha => "lower-alpha",
            ListStyleType::UpperAlpha => "upper-alpha",
            ListStyleType::LowerRoman => "lower-roman",
            ListStyleType::UpperRoman => "upper-roman",
            ListStyleType::Named(n) => n,
        })
    }
}

/// `list-style-position`. Both values are parsed and computed, but layout only
/// implements `Outside`; `Inside` is laid out as `Outside`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ListStylePosition {
    Outside,
    Inside,
}

/// The lines of a `text-decoration-line` value (any combination; none set is `none`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct TextDecorationLine {
    pub underline: bool,
    pub overline: bool,
    pub line_through: bool,
}

impl TextDecorationLine {
    pub const NONE: TextDecorationLine = TextDecorationLine {
        underline: false,
        overline: false,
        line_through: false,
    };
    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
    fn union(self, o: TextDecorationLine) -> TextDecorationLine {
        TextDecorationLine {
            underline: self.underline || o.underline,
            overline: self.overline || o.overline,
            line_through: self.line_through || o.line_through,
        }
    }
}

/// `text-decoration-style`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextDecorationStyle {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// `text-decoration-skip-ink` (CSS Text Decoration 4 §4.1): whether underlines and overlines
/// are interrupted where they cross a glyph's ink (its descenders, ascenders and the like).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextDecorationSkipInk {
    /// Interrupt underlines and overlines (not line-throughs).
    #[default]
    Auto,
    /// Never interrupt (the line crosses the glyphs' ink, as before).
    None,
    /// Interrupt every decoration, line-throughs included.
    All,
}

/// Which stops and commas `hanging-punctuation` hangs at the end of a line.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum HangingEnd {
    /// No stop or comma hangs.
    #[default]
    None,
    /// A stop or comma at a line end always hangs (`force-end`).
    Force,
    /// It hangs only if it would not fit otherwise (`allow-end`).
    Allow,
}

/// `hanging-punctuation` (CSS Text 3 §8.2.1), inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct HangingPunctuation {
    /// `first`: an opening bracket or quote at the start of the first line hangs.
    pub first: bool,
    /// `last`: a closing bracket or quote at the end of the last line hangs.
    pub last: bool,
    /// `force-end` / `allow-end`.
    pub end: HangingEnd,
}

/// The largest `initial-letter` size or sink, in lines (see [SECURITY_MODEL.md](docs/SECURITY_MODEL.md)
/// for the cap). Values above it are clamped at parse time.
pub const MAX_INITIAL_LETTER_LINES: u32 = 1_000_000;

/// How the sink of an `initial-letter` value was specified (CSS Inline Layout 3 §7.3). It is
/// kept separately from the resolved number of lines because the computed value serializes the
/// keyword form (`<number> drop` / `<number> raise`) as written.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum InitialLetterSink {
    /// Omitted: `drop` is assumed and serialized by omitting the sink.
    #[default]
    Omitted,
    /// `drop`: the size floored to a whole positive number of lines.
    Drop,
    /// `raise`: one line.
    Raise,
    /// An explicit integer number of lines (at least 1, clamped to
    /// [`MAX_INITIAL_LETTER_LINES`]).
    Lines(u32),
}

/// `initial-letter` (CSS Inline Layout 3 §7.3), not inherited. Grammar:
/// `normal | <number [1,∞]> <integer [1,∞]> | <number [1,∞]> && [drop | raise]?`.
/// An initial letter sizes the first letter of a block to span lines and sinks it, with the
/// following lines wrapping around it like a float. Only `::first-letter` rules are supported
/// (not the first child of a block).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub enum InitialLetter {
    /// No drop cap.
    #[default]
    Normal,
    /// An initial letter: `size` is the number of lines the letter spans (at least 1, clamped
    /// to [`MAX_INITIAL_LETTER_LINES`]) and `sink` how many lines it sinks.
    Drop { size: f32, sink: InitialLetterSink },
}

impl InitialLetter {
    /// The resolved sink in lines (at least 1), or 0 when the value is `normal`. An omitted or
    /// `drop` sink is the size floored to a positive integer; `raise` is one line, and an
    /// explicit integer is itself (both clamped to [`MAX_INITIAL_LETTER_LINES`]).
    pub fn sink_lines(&self) -> u32 {
        match self {
            InitialLetter::Normal => 0,
            InitialLetter::Drop { size, sink } => match *sink {
                InitialLetterSink::Lines(n) => n.min(MAX_INITIAL_LETTER_LINES),
                InitialLetterSink::Raise => 1,
                InitialLetterSink::Omitted | InitialLetterSink::Drop => {
                    if size.is_finite() && *size >= 1.0 {
                        size.min(MAX_INITIAL_LETTER_LINES as f32).floor() as u32
                    } else {
                        1
                    }
                }
            },
        }
    }
}

/// How strictly a scroll container snaps (`scroll-snap-type`, CSS Scroll Snap 1 §2.1).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollSnapStrictness {
    /// `proximity`: snap only when the nearest snap position is within the threshold.
    #[default]
    Proximity,
    /// `mandatory`: always snap to the nearest snap position.
    Mandatory,
}

/// `scroll-snap-type` (CSS Scroll Snap 1 §2.1), not inherited. Writing mode is always
/// `horizontal-tb`, so the `block` keyword is the vertical axis (`y`) and `inline` the
/// horizontal one (`x`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollSnapType {
    /// No snapping.
    #[default]
    None,
    /// Snap on the horizontal axis only.
    X(ScrollSnapStrictness),
    /// Snap on the vertical axis only.
    Y(ScrollSnapStrictness),
    /// Snap on both axes, independently.
    Both(ScrollSnapStrictness),
}

impl ScrollSnapType {
    /// The strictness on the horizontal axis, if it snaps there.
    pub fn horizontal(self) -> Option<ScrollSnapStrictness> {
        match self {
            Self::X(s) | Self::Both(s) => Some(s),
            _ => None,
        }
    }

    /// The strictness on the vertical axis, if it snaps there.
    pub fn vertical(self) -> Option<ScrollSnapStrictness> {
        match self {
            Self::Y(s) | Self::Both(s) => Some(s),
            _ => None,
        }
    }
}

/// One axis alignment of `scroll-snap-align` (CSS Scroll Snap 1 §2.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum SnapAlign {
    /// This axis does not snap.
    #[default]
    None,
    /// Align the start edge of the snap area with the start edge of the snapport.
    Start,
    /// Align the end edge of the snap area with the end edge of the snapport.
    End,
    /// Align the centres.
    Center,
}

/// `scroll-snap-align` (CSS Scroll Snap 1 §2.2), not inherited. The first value aligns the
/// block axis (vertical here), the second the inline axis (horizontal); one value sets both.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct ScrollSnapAlign {
    /// The block (vertical) axis alignment.
    pub block: SnapAlign,
    /// The inline (horizontal) axis alignment.
    pub inline: SnapAlign,
}

/// `scroll-snap-stop` (CSS Scroll Snap 1 §2.2), not inherited.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScrollSnapStop {
    /// `normal`: scrolling may pass over this snap position.
    #[default]
    Normal,
    /// `always`: scrolling stops at the first such snap position it encounters.
    Always,
}

/// A computed `text-decoration-thickness`. Percentages compute to [`Self::Em`] (a fraction of
/// 1em of the font the line is drawn with); lengths compute to px.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub enum TextDecorationThickness {
    /// The UA default (the font's underline thickness).
    #[default]
    Auto,
    /// The font's own thickness metric (the same as `auto` here).
    FromFont,
    Px(f32),
    /// A fraction of 1em (`50%` is `Em(0.5)`).
    Em(f32),
}

/// A computed `text-underline-offset`. Percentages compute to [`Self::Em`] (a fraction of 1em of
/// the font the line is drawn with); lengths and `calc()` compute to px. Negative values are kept.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub enum TextUnderlineOffset {
    /// The UA default (the font's underline position).
    #[default]
    Auto,
    Px(f32),
    /// A fraction of 1em (`50%` is `Em(0.5)`).
    Em(f32),
}

/// A computed `text-underline-position`. The metric and physical side are independent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextUnderlinePosition {
    #[default]
    Auto,
    /// Below the font's descent (the lowest point the text can reach) plus the offset.
    Under,
    /// In vertical writing modes, the underline is aligned on the left side of the text as for
    /// `under`; in horizontal writing modes the value acts as `auto`.
    Left,
    /// In vertical writing modes, the underline is aligned on the right side of the text as for
    /// `under`; in horizontal writing modes the value acts as `auto`.
    Right,
    UnderLeft,
    UnderRight,
    FromFont,
    FromFontLeft,
    FromFontRight,
}

/// One decoration set by an element, with its colour resolved (`currentcolor` is the colour of
/// the element that set it).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextDecoration {
    pub line: TextDecorationLine,
    pub color: Color,
    pub style: TextDecorationStyle,
    pub thickness: TextDecorationThickness,
    /// `text-underline-offset` of the decorating element (only underlines use it).
    pub underline_offset: TextUnderlineOffset,
    /// `text-underline-position` of the decorating element.
    pub underline_position: TextUnderlinePosition,
    /// `text-decoration-skip-ink` of the decorating element.
    pub skip_ink: TextDecorationSkipInk,
}

/// At most this many distinct decorations (distinct colours) are kept in
/// [`ComputedStyle::text_decorations`]; further ones are dropped. Bounds memory on deeply
/// nested decorated markup. Decorations of equal colour, style and thickness are merged and
/// never count twice.
pub const MAX_TEXT_DECORATIONS: usize = 8;

/// One computed 2D transform function (CSS Transforms 1 §10); `translate*()` lengths may still
/// be percentages of the border box, angles are degrees. `translateX()`, `scaleX()`, `skewX()`
/// and the like compute to the two-axis forms with the other axis neutral.
#[derive(Clone, Debug, PartialEq)]
pub enum TransformFunction {
    /// `matrix(a, b, c, d, e, f)`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
    Matrix([f32; 6]),
    Translate(LengthPercentage, LengthPercentage),
    Scale(f32, f32),
    /// Degrees, clockwise.
    Rotate(f32),
    /// Degrees (x, y).
    Skew(f32, f32),
    /// `matrix3d()` (CSS Transforms 2 §13), column-major (its last row may be a perspective
    /// row). The 3D functions (`rotateX()`, `scale3d()`, `translateZ()`, `perspective()`, ...)
    /// compute to this form.
    Matrix3d([f32; 16]),
}

/// The computed `transform-origin` (x, y) relative to the border box's top-left corner. The z
/// component is accepted by the parser and dropped (2D only).
#[derive(Clone, Debug, PartialEq)]
pub struct TransformOrigin {
    pub x: LengthPercentage,
    pub y: LengthPercentage,
}

impl TransformOrigin {
    /// The initial value, `50% 50%`.
    pub const CENTER: TransformOrigin = TransformOrigin {
        x: LengthPercentage::Percent(50.0),
        y: LengthPercentage::Percent(50.0),
    };
}

/// The `<geometry-box>` a `clip-path` shape is resolved against (CSS Masking 1 §5.1). The SVG
/// boxes (`fill-box`, `stroke-box`, `view-box`) are not supported and make the value invalid.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GeometryBox {
    MarginBox,
    BorderBox,
    PaddingBox,
    ContentBox,
}

/// A `<shape-radius>` of `circle()` / `ellipse()` (CSS Shapes 1 §3.1). A percentage is of the
/// reference box (see the paint stage for the basis).
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeRadius {
    Length(LengthPercentage),
    ClosestSide,
    FarthestSide,
}

/// How a `shape()` control point is measured (CSS Shapes 1 `shape()`): from the reference
/// box's top-left corner, or as an offset from the curve's start, the shape's `from` point or
/// the curve's end.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ShapeControlFrom {
    Absolute,
    FromStart,
    FromOrigin,
    FromEnd,
}

/// One Bézier control point of a `shape()` `curve` or `smooth` command.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeControl {
    pub x: LengthPercentage,
    pub y: LengthPercentage,
    pub from: ShapeControlFrom,
}

/// One `<shape-command>` of `shape()`: computed lengths, percentages kept for the reference
/// box. `to` is an absolute point or axis value; otherwise it is a relative offset.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeCommand {
    Move {
        to: bool,
        x: LengthPercentage,
        y: LengthPercentage,
    },
    Line {
        to: bool,
        x: LengthPercentage,
        y: LengthPercentage,
    },
    HLine {
        to: bool,
        x: LengthPercentage,
    },
    VLine {
        to: bool,
        y: LengthPercentage,
    },
    Curve {
        to: bool,
        x: LengthPercentage,
        y: LengthPercentage,
        controls: Vec<ShapeControl>,
    },
    Smooth {
        to: bool,
        x: LengthPercentage,
        y: LengthPercentage,
        control: Option<ShapeControl>,
    },
    Arc {
        to: bool,
        x: LengthPercentage,
        y: LengthPercentage,
        rx: LengthPercentage,
        ry: LengthPercentage,
        clockwise: bool,
        large: bool,
        rotate: f32,
    },
    Close,
}

/// A computed `<basic-shape>` of `clip-path`. Percentages are of the reference box and resolve
/// at paint time; `x` and `y` of `circle()` / `ellipse()` are the centre, from the box's
/// top-left corner.
#[derive(Clone, Debug, PartialEq)]
pub enum BasicShape {
    /// `inset()`: the offsets from the reference box's top, right, bottom and left edges, and the
    /// optional `round` radii (zero without it).
    Inset {
        top: LengthPercentage,
        right: LengthPercentage,
        bottom: LengthPercentage,
        left: LengthPercentage,
        radius: Box<BorderRadius>,
    },
    Circle {
        radius: ShapeRadius,
        x: LengthPercentage,
        y: LengthPercentage,
    },
    Ellipse {
        rx: ShapeRadius,
        ry: ShapeRadius,
        x: LengthPercentage,
        y: LengthPercentage,
    },
    /// `polygon()`: at most [`MAX_CLIP_PATH_POINTS`] vertices; `evenodd` is the fill rule.
    Polygon {
        evenodd: bool,
        points: Vec<(LengthPercentage, LengthPercentage)>,
    },
    /// `shape()`: at most [`MAX_SHAPE_COMMANDS`] commands; `evenodd` is the fill rule.
    Shape {
        evenodd: bool,
        from: (LengthPercentage, LengthPercentage),
        commands: Vec<ShapeCommand>,
    },
}

/// The computed `clip-path` other than `none` (CSS Masking 1 §5): a basic shape, or only a
/// `geometry_box` (`shape` is `None`: clip to the box's rectangle, without its rounded corners).
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPath {
    pub shape: Option<BasicShape>,
    /// The reference box; `border-box` when not given.
    pub geometry_box: GeometryBox,
}

/// The computed `shape-outside` other than `none` (CSS Shapes 1 §3): a basic shape and its
/// reference box, or only a reference box (`shape` is `None`: the float area is that box), or
/// an image (`image` is `Some`: the float area is the image's alpha channel above
/// `shape-image-threshold`).
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeOutside {
    pub shape: Option<BasicShape>,
    /// The reference box; `margin-box` when not given.
    pub reference_box: GeometryBox,
    /// The image shape, when the value is a gradient or a `url()`; `None` for a basic shape.
    pub image: Option<ShapeOutsideImage>,
}

/// The computed `<image>` of a `shape-outside` value (CSS Shapes 1 §4): a gradient or a URL.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeOutsideImage {
    Gradient(Gradient),
    /// The URL as written (resolved against its base URL when the sheet had one).
    Url(std::sync::Arc<str>),
}

/// A computed `<basic-shape-rect>` of `object-view-box` (CSS Images 5 §5.1): the rectangle of
/// the replaced element's content that is shown, in the element's natural coordinate system.
/// Percentages are of the natural width (`x`, `left`, `right`) or height (`y`, `top`,
/// `bottom`) and resolve at layout and paint time; lengths are in px. The optional `round`
/// radius of the shape functions has no effect on the view box and is not stored.
///
/// No view box is represented by `None`: `none`, and also an element without a natural width
/// and height (the value has no effect there).
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectViewBox {
    /// `inset()`: the offsets from the natural box's top, right, bottom and left edges.
    Inset {
        top: LengthPercentage,
        right: LengthPercentage,
        bottom: LengthPercentage,
        left: LengthPercentage,
    },
    /// `rect()`: distances from the top edge (top, bottom) and from the left edge (right,
    /// left). `auto` is `0%` for top and left and `100%` for bottom and right.
    Rect {
        top: LengthPercentage,
        right: LengthPercentage,
        bottom: LengthPercentage,
        left: LengthPercentage,
    },
    /// `xywh()`: the top-left corner and the size.
    Xywh {
        x: LengthPercentage,
        y: LengthPercentage,
        width: LengthPercentage,
        height: LengthPercentage,
    },
}

/// Largest coordinate of a resolved view box, in px; keeps any input finite.
pub const MAX_VIEW_BOX_COORD: f32 = 1e7;

impl ObjectViewBox {
    /// The view rectangle `(x, y, width, height)` in natural px for a natural size of
    /// `(width, height)` (CSS px).
    ///
    /// `inset()` subtracts its offsets from the edges; `rect()` values are edge positions
    /// (its right edge is clamped up to its left edge and its bottom edge up to its top edge);
    /// `xywh()` gives the corner and the size (a negative resolved size is 0). An empty view
    /// box has a zero width or height. Percentages resolve against the natural width or
    /// height. Coordinates and sizes are clamped to [`MAX_VIEW_BOX_COORD`]; a non-finite value
    /// counts as 0.
    pub fn view_rect(&self, natural: (f32, f32)) -> (f32, f32, f32, f32) {
        let basis = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, MAX_VIEW_BOX_COORD)
            } else {
                0.0
            }
        };
        let (nw, nh) = (basis(natural.0), basis(natural.1));
        let coord = |v: f32| {
            if v.is_finite() {
                v.clamp(-MAX_VIEW_BOX_COORD, MAX_VIEW_BOX_COORD)
            } else {
                0.0
            }
        };
        let len = |p: &LengthPercentage, b: f32| -> f32 {
            let raw = match *p {
                LengthPercentage::Px(v) => v,
                LengthPercentage::Percent(v) => v / 100.0 * b,
                LengthPercentage::Calc(ref c) => c.resolve(b),
            };
            coord(raw)
        };
        let size = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, MAX_VIEW_BOX_COORD)
            } else {
                0.0
            }
        };
        let (x, y, w, h) = match self {
            ObjectViewBox::Inset {
                top,
                right,
                bottom,
                left,
            } => {
                let (l, t) = (len(left, nw), len(top, nh));
                let (r, b) = (len(right, nw), len(bottom, nh));
                (l, t, nw - l - r, nh - t - b)
            }
            ObjectViewBox::Rect {
                top,
                right,
                bottom,
                left,
            } => {
                let (l, t) = (len(left, nw), len(top, nh));
                let (r, b) = (len(right, nw), len(bottom, nh));
                (l, t, r - l, b - t)
            }
            ObjectViewBox::Xywh {
                x,
                y,
                width,
                height,
            } => (len(x, nw), len(y, nh), len(width, nw), len(height, nh)),
        };
        (coord(x), coord(y), size(w), size(h))
    }
}

/// One computed `filter` function (Filter Effects 1 §5). Amounts are already validated and
/// clamped by the parser: never negative, and at most 1 for `grayscale`, `sepia`, `invert` and
/// `opacity`. Lengths are in px.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FilterFunction {
    /// Standard deviation of the Gaussian blur; never negative. Not capped here; the painter
    /// caps it.
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    /// Degrees.
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    Sepia(f32),
    /// A blurred, offset, tinted copy of the alpha, painted below the content (no spread).
    DropShadow {
        offset_x: f32,
        offset_y: f32,
        /// Standard deviation; never negative.
        blur: f32,
        /// `None` is `currentcolor`, resolved against the box's own `color` when painting.
        color: Option<Color>,
    },
}

/// One computed `box-shadow` layer (CSS Backgrounds 3 §7.1), lengths in px.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    /// Never negative. Not capped here; the painter caps it.
    pub blur: f32,
    /// May be negative.
    pub spread: f32,
    /// `None` is `currentcolor`, resolved against the box's own `color` when painting.
    pub color: Option<Color>,
    pub inset: bool,
}

/// One computed `text-shadow` layer (CSS Text Decoration 3 §4.1), lengths in px.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TextShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    /// Never negative. Not capped here; the painter caps it.
    pub blur: f32,
    /// `None` is `currentcolor`, resolved against the text's own `color` when painting.
    pub color: Option<Color>,
}

/// At most this many colour stops in one gradient function (a two-position stop counts as
/// two); a gradient with more is invalid.
pub const MAX_GRADIENT_STOPS: usize = 256;

/// At most this many background layers (images) in one `background` / `background-image`;
/// a list with more is invalid.
pub const MAX_BACKGROUND_LAYERS: usize = 16;

/// A colour-stop or hint position of a gradient (CSS Images 3 §3.4): a length in px or a
/// percentage of the gradient line (`50.0` is the middle). Resolved against the gradient line
/// at paint time.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum GradientPosition {
    /// A percentage of the used line length plus a CSS pixel offset.
    Calc(f32, f32),
    Px(f32),
    Percent(f32),
}

/// One entry of a gradient's colour-stop list. A stop with two positions is two `Stop`s.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum GradientItem {
    /// A colour (`currentcolor` resolved) with an optional position.
    Stop {
        color: Color,
        position: Option<GradientPosition>,
    },
    /// A transition hint between the stops on either side of it (always between two stops).
    Hint(GradientPosition),
}

/// The direction of a `linear-gradient()`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum GradientDirection {
    /// Degrees clockwise from "up" (`to top` is 0, `to right` 90, `to bottom` 180); `to <side>`
    /// computes to its angle. Finite.
    Angle(f32),
    /// `to <corner>`: the gradient line is perpendicular to the diagonal through the other two
    /// corners ("magic corners", CSS Images 3 §3.1.1), so the 50% line passes through them.
    Corner { right: bool, bottom: bool },
    /// From one corner straight to the opposite one, as `-webkit-gradient()` draws it.
    Diagonal { right: bool, bottom: bool },
}

/// A point of a gradient (`at <position>`) as `percent * size + px` on each axis, relative to
/// the gradient box's top-left corner: `right 10px` is `x_percent: 100, x_px: -10`. Finite.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GradientPoint {
    pub x_percent: f32,
    pub x_px: f32,
    pub y_percent: f32,
    pub y_px: f32,
}

impl GradientPoint {
    /// `center`, the default position.
    pub const CENTER: GradientPoint = GradientPoint {
        x_percent: 50.0,
        x_px: 0.0,
        y_percent: 50.0,
        y_px: 0.0,
    };
}

/// A `background-attachment` keyword (CSS Backgrounds 3 §3.4): what a background layer is fixed
/// to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BackgroundAttachment {
    /// Fixed to the element's box (initial).
    Scroll,
    /// Fixed to the viewport.
    Fixed,
    /// Fixed to the element's contents: scrolls with them in a scroll container.
    Local,
}

/// A `background-origin` / `background-clip` box (CSS Backgrounds 3 §3.7, §3.8).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BackgroundBox {
    BorderBox,
    PaddingBox,
    ContentBox,
    /// `background-clip: text` (CSS Backgrounds 4 §3.8): the layer paints only where the glyphs
    /// of the element's text, and of its descendants' text, are. Never a `background-origin`
    /// or a mask box.
    Text,
}

/// One `border-image-slice` offset (CSS Backgrounds 3 §6.2): image px (a gradient image is
/// sized in CSS px) or a percentage of the image's height (top, bottom) or width (left, right).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BorderImageSlice {
    Number(f32),
    Percent(f32),
}

/// One `border-image-width` side (CSS Backgrounds 3 §6.3).
#[derive(Clone, Debug, PartialEq)]
pub enum BorderImageWidth {
    /// A multiple of the side's `border-width`.
    Number(f32),
    /// A length or a percentage of the border image area's width (left, right) or height (top,
    /// bottom).
    Length(LengthPercentage),
    /// The size of the image slice; a gradient has no intrinsic size, so the `border-width`.
    Auto,
}

/// One `border-image-outset` side (CSS Backgrounds 3 §6.4), non-negative.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BorderImageOutset {
    /// A multiple of the side's `border-width`.
    Number(f32),
    Px(f32),
}

/// One axis of `border-image-repeat` (CSS Backgrounds 3 §6.5).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BorderImageRepeat {
    Stretch,
    Repeat,
    Round,
    Space,
}

/// The computed `border-image-*` properties (not inherited). Side arrays are in top, right,
/// bottom, left order.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderImage {
    /// `border-image-source`: the gradient, if the source is a gradient. `None` is `none` or a
    /// `url()` (see [`BorderImage::source_url`]).
    pub source: Option<Gradient>,
    /// `border-image-source`: the `url()` when the source is an image reference (the URL as
    /// written, resolved against the sheet's base URL when it had one). Never set together
    /// with [`BorderImage::source`].
    pub source_url: Option<std::sync::Arc<str>>,
    /// The full source list. Only the chosen URL goes to the image loader.
    pub source_set: Option<std::sync::Arc<ImageSet>>,
    pub slice: [BorderImageSlice; 4],
    /// The `fill` keyword of `border-image-slice`.
    pub fill: bool,
    pub width: [BorderImageWidth; 4],
    pub outset: [BorderImageOutset; 4],
    /// Horizontal and vertical `border-image-repeat`.
    pub repeat: [BorderImageRepeat; 2],
}

/// The initial `border-image`: `none 100% / 1 / 0 stretch`.
static INITIAL_BORDER_IMAGE: BorderImage = BorderImage {
    source: None,
    source_url: None,
    source_set: None,
    slice: [BorderImageSlice::Percent(100.0); 4],
    fill: false,
    width: [const { BorderImageWidth::Number(1.0) }; 4],
    outset: [BorderImageOutset::Number(0.0); 4],
    repeat: [BorderImageRepeat::Stretch; 2],
};

impl Default for BorderImage {
    /// The initial values: `none 100% / 1 / 0 stretch`.
    fn default() -> BorderImage {
        INITIAL_BORDER_IMAGE.clone()
    }
}

impl StaticDefault for BorderImage {
    fn static_default() -> &'static BorderImage {
        &INITIAL_BORDER_IMAGE
    }
}

/// One axis of `background-repeat` (CSS Backgrounds 3 §3.4).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BackgroundRepeatStyle {
    Repeat,
    NoRepeat,
    Space,
    Round,
}

/// `background-repeat` of one layer: the horizontal and vertical style.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BackgroundRepeat {
    pub x: BackgroundRepeatStyle,
    pub y: BackgroundRepeatStyle,
}

/// One dimension of a `background-size`. Mixed terms are clamped after resolving the percentage.
#[derive(Clone, Debug, PartialEq)]
pub enum BackgroundSizeDim {
    Auto,
    Px(f32),
    /// Of the background positioning area's size on that axis (`50.0` is half).
    Percent(f32),
    /// Percentage and CSS pixels, resolved against the positioning area.
    Calc(f32, f32),
    /// A `min()`, `max()` or the like that needs the size of the positioning area.
    Math(Arc<Calc>),
}

/// `background-size` of one layer (CSS Backgrounds 3 §3.9).
#[derive(Clone, Debug, PartialEq)]
pub enum BackgroundSize {
    Cover,
    Contain,
    /// Width and height; a single specified value has `Auto` height.
    Dims(BackgroundSizeDim, BackgroundSizeDim),
}

/// The per-layer properties other than the image of one background layer. The position is
/// `percent * (area - image) + px` on each axis (not `percent * size`, unlike a gradient's
/// `at <position>`); `GradientPoint` is reused for its four numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundLayerStyle {
    /// Whether this layer has a gradient image; the gradients of the layers that have one are
    /// the entries of [`ComputedStyle::background_image`], in the same order. A `url()` layer
    /// is `false` here and listed in [`ComputedStyle::background_urls`].
    pub has_image: bool,
    /// Resolution (device pixels per CSS pixel) of the chosen `image-set()` option of a URL
    /// layer, or 1 for a plain `url()`. The intrinsic size is the decoded pixel size divided
    /// by it.
    pub image_density: f32,
    pub size: BackgroundSize,
    pub position: GradientPoint,
    pub repeat: BackgroundRepeat,
    pub origin: BackgroundBox,
    pub clip: BackgroundBox,
    pub attachment: BackgroundAttachment,
    /// `background-blend-mode` of this layer (Compositing and Blending 1 §7.1): how the
    /// layer blends with the background colour and the layers below it (not inherited).
    pub blend_mode: BlendMode,
}

/// `mask-mode` of one layer (CSS Masking 1 §6.2). For a gradient image `match-source` is the
/// same as `alpha`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MaskMode {
    Alpha,
    Luminance,
    MatchSource,
}

/// `mask-composite` of one layer (CSS Masking 1 §6.8): how the layer combines with the layers
/// below it (the last layer's operator is ignored).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MaskComposite {
    Add,
    Subtract,
    Intersect,
    Exclude,
}

/// `mask-border-mode` (CSS Masking 1 §8.6): whether a mask border image is read from its
/// alpha channel or its luminance.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum MaskBorderMode {
    #[default]
    Alpha,
    Luminance,
}

/// The computed `mask-border-*` properties (CSS Masking 1 §8; not inherited). Side arrays are
/// in top, right, bottom, left order. The image is sliced into nine parts like a `border-image`
/// and painted into the box's mask.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskBorder {
    /// `mask-border-source`: the gradient, if the source is a gradient. `None` is `none` or a
    /// `url()` (see [`MaskBorder::source_url`]).
    pub source: Option<Gradient>,
    /// `mask-border-source`: the `url()` when the source is an image reference.
    pub source_url: Option<std::sync::Arc<str>>,
    /// The full source list. Only the chosen URL goes to the image loader.
    pub source_set: Option<std::sync::Arc<ImageSet>>,
    pub slice: [BorderImageSlice; 4],
    /// The `fill` keyword of `mask-border-slice`.
    pub fill: bool,
    pub width: [BorderImageWidth; 4],
    pub outset: [BorderImageOutset; 4],
    /// Horizontal and vertical `mask-border-repeat`.
    pub repeat: [BorderImageRepeat; 2],
    pub mode: MaskBorderMode,
}

/// The initial `mask-border`: `none 0 / auto / 0 stretch alpha`.
static INITIAL_MASK_BORDER: MaskBorder = MaskBorder {
    source: None,
    source_url: None,
    source_set: None,
    slice: [BorderImageSlice::Number(0.0); 4],
    fill: false,
    width: [const { BorderImageWidth::Auto }; 4],
    outset: [BorderImageOutset::Number(0.0); 4],
    repeat: [BorderImageRepeat::Stretch; 2],
    mode: MaskBorderMode::Alpha,
};

impl Default for MaskBorder {
    fn default() -> MaskBorder {
        INITIAL_MASK_BORDER.clone()
    }
}

/// One computed mask layer (CSS Masking 1 §6). The image is a gradient, a `url()` image
/// reference or `none` (a transparent black layer); at most one of `image` and `url` is set,
/// and neither is a `none` layer. The position is `percent * (area - image) + px` as for
/// backgrounds.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayerStyle {
    /// All alternatives for serialization and density-correct natural size.
    pub source_set: Option<std::sync::Arc<ImageSet>>,
    pub image: Option<Gradient>,
    /// The `url()` of a layer whose image is an image reference (the URL as written, resolved
    /// against the sheet's base URL when it had one); `None` for a gradient or `none`.
    pub url: Option<std::sync::Arc<str>>,
    pub mode: MaskMode,
    pub size: BackgroundSize,
    pub position: GradientPoint,
    pub repeat: BackgroundRepeat,
    pub origin: BackgroundBox,
    /// The painting area; `None` is `no-clip` (the mask is not clipped to a box).
    pub clip: Option<BackgroundBox>,
    pub composite: MaskComposite,
}

/// Which side or corner a `radial-gradient()` keyword size ends at (CSS Images 3 §3.2.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RadialExtent {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
}

/// The ending shape and size of a `radial-gradient()`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum RadialSize {
    /// A keyword size, as a circle (`circle: true`) or an ellipse.
    Extent { circle: bool, extent: RadialExtent },
    /// A circle of this radius in px (not negative).
    Circle(f32),
    /// An ellipse of horizontal and vertical radius: px, or a percentage of the box's width
    /// and height (not negative).
    Ellipse(GradientPosition, GradientPosition),
}

/// The geometry of a gradient function.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum GradientKind {
    /// `linear-gradient()` and `repeating-linear-gradient()`.
    Linear(GradientDirection),
    /// `radial-gradient()` and `repeating-radial-gradient()`.
    Radial {
        size: RadialSize,
        center: GradientPoint,
    },
    /// `conic-gradient()` and `repeating-conic-gradient()`: `from` is the start angle in
    /// degrees clockwise from "up" (finite). Stop positions are percentages of a full turn.
    Conic { from: f32, center: GradientPoint },
}

/// A computed gradient image (CSS Images 3 §3, Images 4 §3.3): at least two `Stop`s, at most
/// [`MAX_GRADIENT_STOPS`]; hints never come first, last or next to each other. Conic stops are
/// always `Percent` (angles are converted); linear and radial stops are px or percentages of
/// the gradient line / ray.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub interpolation: Option<GradientInterpolation>,
    pub kind: GradientKind,
    /// `repeating-*-gradient()`: the stop pattern repeats.
    pub repeating: bool,
    pub items: Vec<GradientItem>,
}

/// A computed style shared by reference count. Cloning shares the style; writing through it
/// copies the style first when another holder shares it (copy on write), so a holder never sees
/// another one's writes. Two shared styles are equal when they are the same allocation, were
/// derived the same way from the same allocation (see [`SharedStyle::derived`]), or their styles
/// are equal.
#[derive(Clone, Default)]
pub struct SharedStyle(Arc<Shared>);

#[derive(Default)]
struct Shared {
    style: ComputedStyle,
    /// The style this one was derived from and the key of the derivation. Holding the parent
    /// keeps its allocation alive, so no other style can take its address, and a write through
    /// any other holder of the parent copies it first.
    origin: Option<(SharedStyle, u64)>,
    /// The styles derived from this one that still exist, by key: deriving one again gives the
    /// same allocation. There are as many as there are derivations in the layout, a handful.
    derived: std::sync::Mutex<Vec<(u64, std::sync::Weak<Shared>)>>,
}

/// A copy of the style, to be written to: nothing was derived from it yet.
impl Clone for Shared {
    fn clone(&self) -> Self {
        Self {
            style: self.style.clone(),
            origin: None,
            derived: Default::default(),
        }
    }
}

impl SharedStyle {
    pub fn new(style: ComputedStyle) -> Self {
        Self(Arc::new(Shared {
            style,
            origin: None,
            derived: Default::default(),
        }))
    }
    /// The style `derive` computes from `parent`. `key` names the computation, arguments
    /// included: two styles derived with the same key from the same allocation compare equal
    /// without comparing their fields, so a key must never be used for two computations that
    /// can give different styles. A write through the result forgets where it came from.
    pub fn derived(
        parent: &SharedStyle,
        key: u64,
        derive: impl FnOnce(&ComputedStyle) -> ComputedStyle,
    ) -> Self {
        // A panic while the lock is held leaves a usable list.
        let known = || match parent.0.derived.lock() {
            Ok(list) => list,
            Err(poisoned) => poisoned.into_inner(),
        };
        let found = known()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.upgrade());
        if let Some(Some(style)) = found {
            return Self(style);
        }
        let style = Arc::new(Shared {
            style: derive(parent),
            origin: Some((parent.clone(), key)),
            derived: Default::default(),
        });
        let mut list = known();
        list.retain(|(k, s)| *k != key && s.strong_count() > 0);
        list.push((key, Arc::downgrade(&style)));
        Self(style)
    }
    /// Whether `a` and `b` share one allocation (then they are equal without a comparison).
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
    /// Whether nothing else shares the allocation.
    pub fn is_only_one(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
    /// Where the style is: no other one is there while this one exists.
    pub fn address(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }
    /// The style this one was derived from and the key of the derivation (see
    /// [`SharedStyle::derived`]).
    pub fn derivation(&self) -> Option<(&SharedStyle, u64)> {
        self.0.origin.as_ref().map(|(p, k)| (p, *k))
    }
    /// The style this one was derived from, which it keeps alive.
    pub fn origin(&self) -> Option<&SharedStyle> {
        self.0.origin.as_ref().map(|(p, _)| p)
    }
}

impl From<ComputedStyle> for SharedStyle {
    fn from(style: ComputedStyle) -> Self {
        Self::new(style)
    }
}

impl std::ops::Deref for SharedStyle {
    type Target = ComputedStyle;
    fn deref(&self) -> &ComputedStyle {
        &self.0.style
    }
}

impl std::ops::DerefMut for SharedStyle {
    fn deref_mut(&mut self) -> &mut ComputedStyle {
        let shared = Arc::make_mut(&mut self.0);
        shared.origin = None;
        // What was derived holds this style, so a style that is written to has none left.
        match shared.derived.get_mut() {
            Ok(list) => list.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
        &mut shared.style
    }
}

impl PartialEq for SharedStyle {
    fn eq(&self, other: &Self) -> bool {
        if Self::ptr_eq(self, other) {
            return true;
        }
        if let (Some((a, ka)), Some((b, kb))) = (&self.0.origin, &other.0.origin)
            && ka == kb
            && Self::ptr_eq(a, b)
        {
            return true;
        }
        self.0.style == other.0.style
    }
}

impl std::fmt::Debug for SharedStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.style.fmt(f)
    }
}

/// A value with a `'static` instance of its initial value, for [`StyleGroup`].
pub trait StaticDefault: Clone + PartialEq + 'static {
    /// The initial value; [`StyleGroup`] stores it as `None`.
    fn static_default() -> &'static Self;
}

/// A rarely set group of computed values stored out of line, so it costs [`ComputedStyle`]
/// one pointer: `None` is the initial value (kept in a `static`), and a set value is shared
/// between clones and copied on write (like [`SharedStyle`]). Reads deref to the value; writes
/// through `DerefMut` allocate on the first one. Assigning `value.into()` stores a value equal
/// to the initial one as `None`, so the common case never allocates.
#[derive(Clone)]
pub struct StyleGroup<T: StaticDefault>(Option<Arc<T>>);

impl<T: StaticDefault> StyleGroup<T> {
    /// Whether the value is shared with `other` (both initial, or the same allocation).
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        match (&a.0, &b.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl<T: StaticDefault> Default for StyleGroup<T> {
    fn default() -> Self {
        StyleGroup(None)
    }
}

impl<T: StaticDefault> From<T> for StyleGroup<T> {
    fn from(value: T) -> Self {
        if value == *T::static_default() {
            StyleGroup(None)
        } else {
            StyleGroup(Some(Arc::new(value)))
        }
    }
}

impl<T: Clone + PartialEq + 'static> StaticDefault for Vec<T> {
    fn static_default() -> &'static Self {
        const { &Vec::new() }
    }
}

impl<T: Clone + PartialEq + 'static> StaticDefault for Option<T> {
    fn static_default() -> &'static Self {
        const { &None }
    }
}

impl StaticDefault for TextOverflow {
    fn static_default() -> &'static Self {
        const { &TextOverflow::Clip }
    }
}

impl StaticDefault for SizeKeywords {
    fn static_default() -> &'static Self {
        const {
            &SizeKeywords {
                width: SizeKeyword::None,
                min_width: SizeKeyword::None,
                max_width: SizeKeyword::None,
                height: SizeKeyword::None,
                min_height: SizeKeyword::None,
                max_height: SizeKeyword::None,
            }
        }
    }
}

impl StaticDefault for FontVariantAlternates {
    fn static_default() -> &'static Self {
        const {
            &FontVariantAlternates {
                historical_forms: false,
                stylistic: None,
                styleset: Vec::new(),
                character_variant: Vec::new(),
                swash: None,
                ornaments: None,
                annotation: None,
            }
        }
    }
}

impl StaticDefault for MaskBorder {
    fn static_default() -> &'static Self {
        &INITIAL_MASK_BORDER
    }
}

impl<T: StaticDefault> std::ops::Deref for StyleGroup<T> {
    type Target = T;
    fn deref(&self) -> &T {
        match &self.0 {
            Some(v) => v,
            None => T::static_default(),
        }
    }
}

impl<T: StaticDefault> std::ops::DerefMut for StyleGroup<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(
            self.0
                .get_or_insert_with(|| Arc::new(T::static_default().clone())),
        )
    }
}

impl<T: StaticDefault> PartialEq for StyleGroup<T> {
    fn eq(&self, other: &Self) -> bool {
        Self::ptr_eq(self, other) || **self == **other
    }
}

impl<T: StaticDefault> PartialEq<T> for StyleGroup<T> {
    fn eq(&self, other: &T) -> bool {
        **self == *other
    }
}

impl<T: StaticDefault + std::fmt::Debug> std::fmt::Debug for StyleGroup<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

/// `transform-style` (CSS Transforms 2 §9): whether children of the element are
/// flattened into its plane (`flat`) or kept in its 3D space (`preserve-3d`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TransformStyle {
    #[default]
    Flat,
    Preserve3d,
}

impl TransformStyle {
    pub fn to_css(self) -> &'static str {
        match self {
            TransformStyle::Flat => "flat",
            TransformStyle::Preserve3d => "preserve-3d",
        }
    }
}

/// Computed values of the supported properties for one element.
/// `Default` gives the CSS initial values (with `display: inline`).
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    // Inherited
    pub color: Color,
    /// `color-scheme` (inherited): the schemes the element supports; `light-dark()` resolves
    /// against the scheme it selects (see [`ColorScheme::uses_dark`]).
    pub color_scheme: ColorScheme,
    pub font_family: GenericFamily,
    /// The named families of `font-family` before its first generic keyword, in order. Used
    /// only when the embedder enables system fonts; `font_family` is what bundled fonts use.
    pub font_family_names: Arc<[String]>,
    /// The whole list as it is serialized; `None` for the initial value.
    pub font_family_list: Option<Arc<str>>,
    /// px
    pub font_size: f32,
    /// The requested line-ascent of an `mspace` element's `height` attribute (MathML Core
    /// §3.2.5), in px; 0 when absent, invalid or a percentage. Not a CSS property.
    pub math_space_ascent: f32,
    /// `math-depth` (MathML Core §4.5); inherited, initial `0`. Used by `font-size: math`.
    pub math_depth: i32,
    /// `math-style` (MathML Core §4.3); inherited, initial `normal`. Used by `math-depth:
    /// auto-add`.
    pub math_style: MathStyle,
    /// 100..=900
    pub font_weight: u16,
    pub font_style: FontStyle,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    /// Where the parent's `text-align` places this box, if it is one of the `-webkit-` values.
    pub parent_align: Option<BlockSide>,
    /// A table column alignment character. Other boxes use the keyword alone.
    pub text_align_char: Option<char>,
    /// Inherited.
    pub text_align_last: TextAlignLast,
    /// Inherited: how `text-align: justify` distributes free space.
    pub text_justify: TextJustify,
    /// Inherited.
    pub direction: Direction,
    /// Not inherited.
    pub unicode_bidi: UnicodeBidi,
    /// `writing-mode`; computed and inherited. Resolves logical properties and drives the
    /// vertical layout of a block container (see `lode-layout`).
    pub writing_mode: WritingMode,
    /// `text-orientation`; computed and inherited.
    pub text_orientation: TextOrientation,
    /// `text-combine-upright`; computed and inherited.
    pub text_combine_upright: TextCombineUpright,
    /// `text-autospace`; computed and inherited.
    pub text_autospace: TextAutospace,
    /// `text-spacing-trim`; computed and inherited.
    pub text_spacing_trim: TextSpacingTrim,
    /// `ruby-position`; computed and inherited.
    pub ruby_position: RubyPosition,
    /// `ruby-align`; computed and inherited.
    pub ruby_align: RubyAlign,
    /// `white-space-collapse` (inherited): decides collapsing; the `white-space` shorthand sets
    /// it together with `text-wrap-mode` and `white-space-trim`.
    pub white_space_collapse: WhiteSpaceCollapse,
    /// `white-space-trim` (not inherited).
    pub white_space_trim: WhiteSpaceTrim,
    /// `text-wrap-mode` (inherited): decides soft wrapping.
    pub text_wrap_mode: TextWrapMode,
    /// `text-wrap-style` (inherited).
    pub text_wrap_style: TextWrapStyle,
    /// `text-box-trim` (not inherited).
    pub text_box_trim: TextBoxTrim,
    /// `text-box-edge` (inherited).
    pub text_box_edge: TextBoxEdge,
    /// `line-fit-edge` (inherited).
    pub line_fit_edge: LineFitEdge,
    /// `line-clamp` / `-webkit-line-clamp` (not inherited): `None` is `none`.
    pub line_clamp: Option<u32>,
    /// `line_clamp` was set through `-webkit-line-clamp`, which works only on a `-webkit-box`.
    pub line_clamp_legacy: bool,
    /// `line-clamp: auto` (not inherited): clamp at the last line that fits the definite
    /// `height` or `max-height`.
    pub line_clamp_auto: bool,
    /// End marker of the last retained line, including in an in-flow descendant.
    pub block_ellipsis: TextOverflowSide,
    /// `display: -webkit-box` or `-webkit-inline-box` (not inherited): a flex container, or a
    /// block container when it clamps its lines.
    pub webkit_box: bool,
    /// The other properties of the first flexbox draft (not inherited).
    pub webkit_flex: WebkitFlex,
    /// `-webkit-box-orient: vertical` (not inherited).
    pub webkit_box_vertical: bool,
    /// Inherited. A hidden box keeps its layout but paints nothing of its own.
    pub visibility: Visibility,
    /// Inherited. `none` makes the element transparent to hit testing.
    pub pointer_events: PointerEvents,
    pub touch_action: TouchAction,
    pub smooth_scroll: bool,
    /// Inherited.
    pub cursor: Cursor,
    pub cursor_images: std::sync::Arc<[CursorSource]>,
    /// `user-select` (inherited).
    pub user_select: UserSelect,
    pub text_transform: TextTransform,
    /// Inherited. The `full-width` / `full-size-kana` parts of `text-transform`.
    pub text_transform_extra: TextTransformExtra,
    /// Inherited palette selection (`normal`, `light`, `dark` or a `--name`).
    pub font_palette: FontPalette,
    /// The palette that applies to this element's text: `font_palette` resolved against the
    /// `@font-palette-values` rules that name this element's `font-family` (CSS Fonts 4 §7.4).
    /// The painter draws COLR v0 colour glyph layers with it.
    pub font_palette_resolved: ResolvedFontPalette,
    /// Inherited. Synthesized small capitals (see [`FontVariantCaps`]).
    pub font_variant_caps: FontVariantCaps,
    /// Inherited. `font-variant-alternates` (CSS Fonts 4 §6.8): the names as specified. See
    /// [`ComputedStyle::font_variant_alternates_resolved`] for the features they make.
    pub font_variant_alternates: StyleGroup<FontVariantAlternates>,
    /// The OpenType features `font_variant_alternates` resolves to for this element's
    /// `font-family` through the `@font-feature-values` rules (at most
    /// [`MAX_ALTERNATE_FEATURES`]). Appended to [`ComputedStyle::font_features`] before
    /// `font-feature-settings`.
    pub font_variant_alternates_resolved: Arc<[([u8; 4], u32)]>,
    /// Inherited. `font-variant-ligatures` (see [`ComputedStyle::font_features`]).
    pub font_variant_ligatures: FontVariantLigatures,
    /// Inherited. `font-variant-numeric`.
    pub font_variant_numeric: FontVariantNumeric,
    /// Inherited. `font-variant-east-asian`.
    pub font_variant_east_asian: FontVariantEastAsian,
    /// Inherited. `font-variant-position`.
    pub font_variant_position: FontVariantPosition,
    /// Inherited. `font-variant-emoji`: text shaping adds VS15 / VS16 to emoji code points for
    /// `Text` and `Emoji` before font fallback (see [`FontVariantEmoji`]).
    pub font_variant_emoji: FontVariantEmoji,
    /// Inherited. `font-feature-settings` (`normal` is the empty list); at most
    /// [`MAX_FONT_FEATURES`] entries, each optionally limited to an inclusive Unicode code point
    /// range (`FontFeatureSetting::range`).
    pub font_feature_settings: Vec<FontFeatureSetting>,
    /// Inherited. `font-kerning` (see [`ComputedStyle::font_features`]).
    pub font_kerning: FontKerning,
    /// Inherited. `font-optical-sizing`: with `auto`, an `opsz` axis follows the used size.
    pub font_optical_sizing: FontOpticalSizing,
    /// Preferred face width as a percentage of normal.
    pub font_stretch: f32,
    /// Inherited. `font-variation-settings`: explicit variation axis values, at most
    /// [`MAX_FONT_VARIATIONS`] entries.
    pub font_variation_settings: Vec<FontVariationSetting>,
    /// Inherited. `font-size-adjust`: layout scales the used `font-size` with it.
    pub font_size_adjust: FontSizeAdjust,
    /// Inherited. `font-synthesis-weight: auto` (the initial value) lets the engine embolden
    /// text whose family has no bold face.
    pub font_synthesis_weight: bool,
    /// Inherited. `font-synthesis-style: auto`: a synthetic oblique for `italic` / `oblique`.
    pub font_synthesis_style: bool,
    /// Inherited. `font-synthesis-small-caps: auto`: synthesized small capitals.
    pub font_synthesis_small_caps: bool,
    /// Whether a missing superscript/subscript feature may be synthesized.
    pub font_synthesis_position: bool,
    /// Native feature pair chosen on the selected face (petite may fall back to small).
    pub native_caps: Option<FontVariantCaps>,
    /// Inherited.
    pub word_break: WordBreak,
    /// Inherited.
    pub overflow_wrap: OverflowWrap,
    /// `line-break` (inherited).
    pub line_break: LineBreak,
    /// Inherited.
    pub hyphens: Hyphens,
    /// px; `normal` computes to 0. Added after every typographic character unit. May be negative.
    pub letter_spacing: f32,
    /// `word-spacing` in px, added to every word separator (inherited; `normal` is 0).
    pub word_spacing: f32,
    /// `tab-size`; inherited. Initial 8 (spaces).
    pub tab_size: TabSize,
    /// `border-spacing` (horizontal, vertical) in px; inherited, applies to tables.
    pub border_spacing: (f32, f32),
    /// Inherited; applies to tables.
    pub border_collapse: BorderCollapse,
    /// Inherited; applies to table captions.
    pub caption_side: CaptionSide,
    pub table_layout: TableLayout,
    /// `contain` (CSS Containment 2 §2). Not inherited; see [`Self::has_containment`] for what
    /// applies to the box.
    pub contain: Contain,
    /// The axes whose `overflow: visible` paint containment made `clip`, see
    /// [`Self::specified_overflow`].
    pub overflow_contained: (bool, bool),
    /// Not inherited. Auto keeps geometry available for scrolling and search.
    pub content_visibility: ContentVisibility,
    /// `contain-intrinsic-width` (the width axis; `contain-intrinsic-inline-size` maps to it).
    pub contain_intrinsic_width: ContainIntrinsic,
    /// `contain-intrinsic-height` (`contain-intrinsic-block-size` maps to it).
    pub contain_intrinsic_height: ContainIntrinsic,
    /// Inherited; applies to table cells.
    pub empty_cells: EmptyCells,
    /// First-line indent of a block container; percentages are of its content width. May be
    /// negative. Inherited.
    pub text_indent: LengthPercentage,
    /// `text-indent: hanging`: inverts which lines `text_indent` indents (inherited).
    pub text_indent_hanging: bool,
    /// `text-indent: each-line`: `text_indent` also indents the first line after a forced
    /// break (inherited).
    pub text_indent_each_line: bool,
    /// `vertical-align` (not inherited).
    pub vertical_align: VerticalAlign,
    /// `baseline-source` (CSS Inline Layout 3 §4.2.1, not inherited): the baseline of an
    /// inline-level box's contents used to align the box in its line.
    pub baseline_source: BaselineSource,
    /// `alignment-baseline` (CSS Inline Layout 3 §4.2.2, not inherited): the baseline of an
    /// inline box aligned with the corresponding baseline of its parent (`baseline` uses the
    /// parent's dominant baseline).
    pub alignment_baseline: AlignmentBaseline,
    /// `dominant-baseline` (CSS Inline Layout 3 §4.1, inherited): the baseline used to align
    /// the box's contents.
    pub dominant_baseline: DominantBaseline,
    pub list_style_type: ListStyleType,
    pub list_style_image: Option<Arc<str>>,
    /// The computed `image-set()` of `list-style-image` when it is one, for serialization;
    /// `list_style_image` holds the URL chosen for the device pixel ratio.
    pub list_style_image_set: Option<Arc<ImageSet>>,
    pub list_style_position: ListStylePosition,
    // Not inherited
    pub background_color: Color,
    /// `background-image` gradient layers, top-most first (`none` and `url()` layers are
    /// dropped; see [`ComputedStyle::background_urls`]); at most [`MAX_BACKGROUND_LAYERS`].
    pub background_image: Vec<Gradient>,
    /// The `url()` of each [`ComputedStyle::background_layers`] entry that is an image
    /// reference (same indexing; a layer with a gradient or `none` has `None`, and a layer has
    /// at most one of gradient and URL). Not resolved: the string as written in the style
    /// sheet, escapes decoded.
    pub background_urls: Vec<Option<std::sync::Arc<str>>>,
    /// The computed `image-set()` of each layer that is one, for serialization (same
    /// indexing as [`ComputedStyle::background_layers`]; `background_urls` holds the URL
    /// chosen for the device pixel ratio).
    pub background_sets: Vec<Option<Arc<ImageSet>>>,
    /// One entry per `background-image` layer (`none` layers included), top-most first, with
    /// `background-size`, `-position`, `-repeat`, `-origin` and `-clip` already repeated or
    /// truncated to the layer count (CSS Backgrounds 3 §3). Never empty after the cascade.
    pub background_layers: Vec<BackgroundLayerStyle>,
    /// The `background-clip` of the last layer, which also clips `background-color`.
    pub background_color_clip: BackgroundBox,
    pub margin: Edges<LengthPercentageAuto>,
    pub padding: Edges<LengthPercentage>,
    /// `scroll-margin` (CSS Scroll Snap 1 §3.1): the px the box is grown by when it is
    /// scrolled into view; negative values are allowed (not inherited). Percentages are not
    /// allowed, so these are already px.
    pub scroll_margin: Edges<f32>,
    /// `scroll-padding` (CSS Scroll Snap 1 §3.2): the optimal viewing region of a scroll
    /// container is its padding box inset by this; `auto` acts as 0 (not inherited).
    pub scroll_padding: Edges<LengthPercentageAuto>,
    /// `scroll-snap-type` (CSS Scroll Snap 1 §2.1; not inherited). Applies to a scroll
    /// container, and to the viewport for the root element.
    pub scroll_snap_type: ScrollSnapType,
    /// `scroll-snap-align` (CSS Scroll Snap 1 §2.2; not inherited).
    pub scroll_snap_align: ScrollSnapAlign,
    /// `scroll-snap-stop` (CSS Scroll Snap 1 §2.2; not inherited).
    pub scroll_snap_stop: ScrollSnapStop,
    /// `overscroll-behavior-x` (CSS Overscroll 1 §3; not inherited): whether scrolling
    /// past the end of a scroll container chains horizontally to its ancestors and the page.
    pub overscroll_x: OverscrollBehavior,
    /// `overscroll-behavior-y` (CSS Overscroll 1 §3; not inherited).
    pub overscroll_y: OverscrollBehavior,
    /// px; already 0 where the side's style is `none`.
    pub border_width: Edges<f32>,
    pub border_style: Edges<BorderStyle>,
    pub border_color: Edges<Color>,
    pub border_radius: BorderRadius,
    /// `corner-*-shape` (CSS Borders 4 §3.7): the superellipse parameter of each corner
    /// (not inherited). The initial value is `round` everywhere.
    pub corner_shape: CornerShapes,
    /// `border-image-*` (not inherited): painted instead of the border styles when the source
    /// is a gradient; `border-width` still takes part in layout.
    pub border_image: StyleGroup<BorderImage>,
    /// `outline-width` in px (not inherited, not zeroed by `outline-style: none`: the outline
    /// is only painted when the style is not `none`; it never affects layout).
    pub outline_width: f32,
    /// `outline-style` (`auto` is the focus ring, painted as two pixels in the UA focus colour
    /// whatever the width and colour; `hidden` is invalid).
    pub outline_style: BorderStyle,
    /// `outline-color` with `currentcolor` resolved (the initial value).
    pub outline_color: Color,
    /// `outline-offset` in px; may be negative.
    pub outline_offset: f32,
    /// `box-shadow` layers, first (topmost) to last; empty for `none`; at most
    /// [`MAX_BOX_SHADOWS`] (not inherited).
    pub box_shadow: Vec<BoxShadow>,
    /// `text-shadow` layers, first (topmost) to last; empty for `none`; at most
    /// [`MAX_BOX_SHADOWS`] (inherited).
    pub text_shadow: Vec<TextShadow>,
    pub width: LengthPercentageAuto,
    pub height: LengthPercentageAuto,
    /// `auto` means 0 (no minimum).
    pub min_width: LengthPercentageAuto,
    /// Intrinsic sizing keywords for `width`, `min-width` and `max-width`.
    pub size_keywords: StyleGroup<SizeKeywords>,
    /// `interpolate-size` (inherited; CSS Values 5 §10.4). Transitions to and from sizing
    /// keywords are not implemented, so this only parses, computes and inherits.
    pub interpolate_size: InterpolateSize,
    /// `auto` means `none` (no maximum).
    pub max_width: LengthPercentageAuto,
    /// `auto` means 0 (no minimum).
    pub min_height: LengthPercentageAuto,
    /// `auto` means `none` (no maximum).
    pub max_height: LengthPercentageAuto,
    pub box_sizing: BoxSizing,
    /// `field-sizing` (CSS UI 4): not inherited; applies to `input`, `textarea` and
    /// `select`.
    pub field_sizing: FieldSizing,
    /// `box-decoration-break` (not inherited).
    pub box_decoration_break: BoxDecorationBreak,
    /// `text-decoration-line` of this element itself (not inherited).
    pub text_decoration_line: TextDecorationLine,
    /// `text-decoration-color` with `currentcolor` resolved (not inherited).
    pub text_decoration_color: Color,
    /// `text-decoration-style` of this element itself (not inherited).
    pub text_decoration_style: TextDecorationStyle,
    /// `text-decoration-thickness` of this element itself (not inherited).
    pub text_decoration_thickness: TextDecorationThickness,
    /// `text-underline-offset` (inherited).
    pub text_underline_offset: TextUnderlineOffset,
    /// `text-underline-position` (inherited).
    pub text_underline_position: TextUnderlinePosition,
    /// `text-decoration-skip-ink` (inherited).
    pub text_decoration_skip_ink: TextDecorationSkipInk,
    /// `hanging-punctuation` (inherited).
    pub hanging_punctuation: HangingPunctuation,
    /// The top and bottom margin are those of the user agent for an element whose margins do not
    /// count at the start and end of a table cell in quirks mode (never set outside it).
    pub quirky_margins: (bool, bool),
    /// `initial-letter` (CSS Inline Layout 3 §3.1) on `::first-letter`, not inherited.
    pub initial_letter: InitialLetter,
    /// Inherited. `text-emphasis-style`.
    pub text_emphasis_style: TextEmphasisStyle,
    /// Inherited. `text-emphasis-color`; `None` is `currentcolor` (the element's own `color`).
    pub text_emphasis_color: Option<Color>,
    /// Inherited. `text-emphasis-position`.
    pub text_emphasis_position: TextEmphasisPosition,
    /// Inherited. `-webkit-text-stroke-width` in px (`0` is no stroke), clamped to
    /// `0..=MAX_TEXT_STROKE_WIDTH`.
    pub webkit_text_stroke_width: f32,
    /// Inherited. `-webkit-text-stroke-color`; `None` is `currentcolor` (the element's own
    /// `color`).
    pub webkit_text_stroke_color: Option<Color>,
    /// Inherited. `-webkit-text-fill-color`: the colour of the glyph fill; `None` is
    /// `currentcolor` (the element's own `color`). Decorations, emphasis marks and `text-shadow`
    /// keep using `color`.
    pub webkit_text_fill_color: Option<Color>,
    /// Inherited. `paint-order`: the paint order of fill, stroke and markers. Only the text
    /// stroke order uses it (whether the stroke is painted under or over the fill); `markers`
    /// has no effect on HTML text.
    pub paint_order: PaintOrder,
    /// The decorations in effect for this element's text: those of its ancestors (CSS Text
    /// Decoration 3 §2: they propagate and a descendant cannot remove them) followed by its
    /// own, at most [`MAX_TEXT_DECORATIONS`], merged by colour.
    pub text_decorations: Vec<TextDecoration>,
    /// `0.0..=1.0` (not inherited).
    pub opacity: f32,
    /// `zoom` (CSS Viewport 1 §4, not inherited): the computed value (`normal` is `1`).
    pub zoom: Zoom,
    /// The effective zoom of the element: the product of `zoom` down the tree (1 for `reset`),
    /// clamped to [`MAX_ZOOM`]. Layout scales the used values of lengths by it.
    pub effective_zoom: f32,
    /// `static`, `relative`, `sticky`, `absolute` or `fixed` (not inherited).
    pub position: Position,
    /// `float`: `none`, `left` or `right` (not inherited). Only block-level block boxes float
    /// in layout (see `lode_layout::block`); `inline-start` and `inline-end` are invalid.
    pub float: Float,
    /// The element's `display` as specified was inline-level (`inline`, `inline-block`, ...) but
    /// it was blockified because it is out-of-flow or floated (CSS 2.1 §9.7; not inherited).
    /// The static position of an absolutely positioned box depends on it (CSS Position 3
    /// §3.5.1: inline-level boxes stay on the line, block-level ones start a new one).
    pub inline_origin: bool,
    /// Whether the element generates a replaced box (HTML `img`, form controls, `canvas`,
    /// `video` or `iframe`, or an outermost SVG `svg`). A `display: inline` replaced box is an
    /// atomic inline-level box, not a non-atomic inline (CSS Display 3 §2.2). Set by the
    /// cascade from the element; not inherited and not a CSS property.
    pub replaced: bool,
    /// `clear`: `none`, `left`, `right` or `both` (not inherited). It only matters for
    /// block-level boxes laid out in a block's flow (see `lode_layout::block`).
    pub clear: Clear,
    /// `z-index`: `None` is `auto`, `Some(n)` an integer (clamped to the `i32` range; not
    /// inherited). It only matters on boxes whose `position` is not `Static`.
    pub z_index: Option<i32>,
    /// `top`/`right`/`bottom`/`left`, used when `position` is not `Static` (not inherited).
    pub inset: Edges<LengthPercentageAuto>,
    /// Boxes with a non-`Visible` value clip their descendants to the padding box.
    /// `flex-direction` (not inherited; only used by flex containers).
    pub flex_direction: FlexDirection,
    /// `flex-wrap` (flex containers).
    pub flex_wrap: FlexWrap,
    /// `align-content` (multi-line flex containers).
    pub align_content: AlignContent,
    /// `row-gap` and `column-gap` (flex and grid containers; `normal` is 0).
    pub row_gap: Gap,
    pub column_gap: Gap,
    /// `column-count`: `None` is `auto`; otherwise 1..=[`MAX_COLUMN_COUNT`] (not inherited).
    pub column_count: Option<u32>,
    /// `column-width` in px: `None` is `auto`; otherwise > 0 (not inherited).
    pub column_width: Option<f32>,
    /// `column-rule-width` (CSS Gaps 1 §4.3): a list of absolute lengths in px, snapped as a
    /// border width. Multicol painting uses the first value of the list.
    pub column_rule_width: GapList<f32>,
    /// `column-rule-style` (CSS Gaps 1 §4.2): a list of border styles.
    pub column_rule_style: GapList<BorderStyle>,
    /// `column-rule-color` (CSS Gaps 1 §4.1) with `currentcolor` resolved.
    pub column_rule_color: GapList<Color>,
    /// `row-rule-width` (CSS Gaps 1 §4.3): the row-axis counterpart of `column-rule-width`.
    pub row_rule_width: GapList<f32>,
    /// `row-rule-style` (CSS Gaps 1 §4.2): the row-axis counterpart of `column-rule-style`.
    pub row_rule_style: GapList<BorderStyle>,
    /// `row-rule-color` (CSS Gaps 1 §4.1): the row-axis counterpart of `column-rule-color`.
    pub row_rule_color: GapList<Color>,
    pub column_fill: ColumnFill,
    /// `column-span` (not inherited).
    pub column_span: ColumnSpan,
    /// `break-before` (not inherited).
    pub break_before: BreakBetween,
    /// `break-after` (not inherited).
    pub break_after: BreakBetween,
    /// `break-inside` (not inherited).
    pub break_inside: BreakInside,
    /// `orphans` (inherited, initial 2): minimum lines left at the bottom of a column before a
    /// break inside a block; clamped to 1..=[`MAX_ORPHANS_WIDOWS`].
    pub orphans: u32,
    /// `widows` (inherited, initial 2): minimum lines left at the top of the next column after
    /// a break inside a block; clamped to 1..=[`MAX_ORPHANS_WIDOWS`].
    pub widows: u32,
    /// `order` of a flex item (not inherited, initial 0).
    pub order: i32,
    /// `flex-grow`, a finite number >= 0 (not inherited; only used by flex items).
    pub flex_grow: f32,
    /// `flex-shrink`, a finite number >= 0 (initial 1).
    pub flex_shrink: f32,
    pub flex_basis: FlexBasis,
    /// `grid-template-columns` / `grid-template-rows` (grid containers): the explicit tracks
    /// with `repeat()` expanded; empty for `none`; at most [`MAX_GRID_TEMPLATE_TRACKS`].
    pub grid_template_columns: Vec<TrackSize>,
    pub grid_template_rows: Vec<TrackSize>,
    /// Line names and the auto repeat of the two templates (`None` when there are none).
    pub grid_columns_extra: Option<Arc<TemplateExtra>>,
    pub grid_rows_extra: Option<Arc<TemplateExtra>>,
    /// `grid-template-areas` (`None` is `none`).
    pub grid_template_areas: Option<Arc<GridTemplateAreas>>,
    /// `grid-auto-columns` / `grid-auto-rows`: the sizes the implicit tracks cycle through;
    /// empty is the initial `auto`; at most [`MAX_GRID_AUTO_TRACKS`].
    pub grid_auto_columns: Vec<TrackSize>,
    pub grid_auto_rows: Vec<TrackSize>,
    pub grid_auto_flow: GridAutoFlow,
    /// `grid-lanes-direction` (not inherited): the grid axis of a `grid-lanes` container and
    /// whether its lanes or its fill run backwards.
    pub grid_lanes_direction: GridLanesDirection,
    /// `fit-tolerance` (not inherited; `grid-lanes` containers only).
    pub fit_tolerance: FitTolerance,
    /// `grid-column` / `grid-row` of a grid item (not inherited).
    pub grid_column: GridPlacement,
    pub grid_row: GridPlacement,
    /// `justify-items` (grid containers) and `justify-self` (grid items; `None` is `auto`).
    /// `Baseline` is not valid for either.
    pub justify_items: AlignItems,
    pub justify_self: Option<AlignItems>,
    /// `justify-content` (flex containers).
    pub justify_content: JustifyContent,
    /// `align-items` (flex containers).
    pub align_items: AlignItems,
    /// `align-self`; `None` is `auto` (use the container's `align-items`).
    pub align_self: Option<AlignItems>,
    /// `overflow-x` and `overflow-y`, computed (see [`Overflow::computed_pair`]).
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    /// `overflow-anchor` (non-inherited). False excludes the subtree from anchor selection.
    pub overflow_anchor: bool,
    /// `overflow-clip-margin` (not inherited): the box edge and the outward growth in px (>= 0).
    /// Only used for an axis whose `overflow` is `clip`.
    pub overflow_clip_box: OverflowClipBox,
    pub overflow_clip_margin: f32,
    /// `transform` as a list of functions applied left to right in the box's local coordinate
    /// system; empty for `none`; at most [`MAX_TRANSFORM_FUNCTIONS`] (not inherited).
    pub transform: Vec<TransformFunction>,
    /// `translate`, `rotate` and `scale` (not inherited); `None` when all are `none`. See
    /// [`ComputedStyle::has_transform`] and [`ComputedStyle::transform_list`].
    pub individual_transforms: Option<Arc<IndividualTransforms>>,
    /// The `transition-*` longhands (not inherited); `None` when all have their initial values.
    pub transition: Option<Arc<TransitionStyle>>,
    /// The `animation-*` longhands (not inherited); `None` when all have their initial values.
    pub animation: Option<Arc<AnimationStyle>>,
    /// The `scroll-timeline-*` longhands of a scroll container (not inherited); `None` when all
    /// have their initial values.
    pub scroll_timeline: Option<Arc<ScrollTimelineStyle>>,
    /// The `view-timeline-*` longhands of a view-timeline subject (not inherited); `None` when
    /// all have their initial values.
    pub view_timeline: Option<Arc<ViewTimelineStyle>>,
    /// `transform-origin` (not inherited).
    pub transform_origin: TransformOrigin,
    /// `perspective` (CSS Transforms 2 §10): `None` for `none`, else the distance in px
    /// (clamped to at least 1px, not inherited). Applies to the children of the element.
    pub perspective: Option<f32>,
    /// `perspective-origin` (CSS Transforms 2 §10): the origin of `perspective` relative
    /// to the border box (not inherited). Initial `50% 50%`.
    pub perspective_origin: TransformOrigin,
    /// `filter` (Filter Effects 1) as a list of functions applied in order; empty for `none`
    /// (not inherited). At most [`MAX_FILTER_FUNCTIONS`] entries.
    pub filter: StyleGroup<Vec<FilterFunction>>,
    /// `backdrop-filter` (Filter Effects 2) as a list of filter functions applied in order
    /// (the same functions as `filter`); empty for `none` (not inherited). At most
    /// [`MAX_FILTER_FUNCTIONS`] entries. Spatial functions sample the backdrop with the
    /// mirror edge mode at the border box.
    pub backdrop_filter: StyleGroup<Vec<FilterFunction>>,
    /// `clip-path` (CSS Masking 1 §5); `None` for `none` (not inherited).
    pub clip_path: Option<Arc<ClipPath>>,
    /// `clip: rect(top, right, bottom, left)` in px from the top left corner of the border box; a
    /// side is `None` for `auto`. Only absolutely positioned boxes are clipped.
    pub clip: Option<[Option<f32>; 4]>,
    /// `shape-outside` (CSS Shapes 1 §3) on floats; `None` for `none` (not inherited).
    pub shape_outside: Option<Arc<ShapeOutside>>,
    /// `shape-image-threshold` (CSS Shapes 1 §4, not inherited): the alpha threshold above
    /// which an image shape's pixels are inside the float area, clamped to `0..=1`.
    pub shape_image_threshold: f32,
    /// `shape-margin` (CSS Shapes 1 §4): non-negative; percentages resolve against the
    /// containing block's width in layout (not inherited). Initial `0px`.
    pub shape_margin: LengthPercentage,
    /// The mask layers, top-most first (CSS Masking 1 §6); empty when no layer has an image
    /// (`mask-image: none`, the initial value). Not inherited.
    pub mask: StyleGroup<Vec<MaskLayerStyle>>,
    /// `mask-border-*` (CSS Masking 1 §8): a nine-slice image mask in the box's border area. Not
    /// inherited.
    pub mask_border: StyleGroup<MaskBorder>,
    /// `mix-blend-mode` (not inherited).
    pub mix_blend_mode: BlendMode,
    /// `isolation: isolate` (not inherited).
    pub isolate: bool,
    /// `backface-visibility: hidden` (not inherited).
    pub backface_hidden: bool,
    /// `transform-style` (CSS Transforms 2 §9, not inherited).
    pub transform_style: TransformStyle,
    /// `will-change` (CSS Will Change 1 §2, not inherited): the properties the element
    /// expects to animate or change soon; empty for `auto`, else the named features
    /// (`scroll-position`, `contents` or a property name) in declared order.
    pub will_change: StyleGroup<Vec<Arc<str>>>,
    /// `container-type` (not inherited).
    pub container_type: ContainerType,
    /// `container-name`: the names of the container; empty for `none` (not inherited).
    pub container_name: StyleGroup<Vec<Arc<str>>>,
    /// `object-fit` (not inherited).
    pub object_fit: ObjectFit,
    /// `object-position` (not inherited): where the image sits in the content box, as
    /// `percent * (box - image) + px` per axis. Initial `50% 50%`.
    pub object_position: GradientPoint,
    /// `object-view-box` (not inherited): the view box of an image (CSS Images 5 §5.1),
    /// which replaces its natural size and ratio; `None` is `none`.
    pub object_view_box: StyleGroup<Option<ObjectViewBox>>,
    /// `image-rendering` (inherited).
    pub image_rendering: ImageRendering,
    /// `image-orientation` (inherited): whether a content image's EXIF orientation is applied;
    /// `from-image` is the initial value.
    pub image_orientation: ImageOrientation,
    /// `aspect-ratio` (CSS Box Sizing 4 §7) as width / height, `None` for `auto` and for the
    /// degenerate `0 / 0` (not inherited). `auto && <ratio>` is stored as `<ratio>` and
    /// [`Self::aspect_ratio_auto`].
    /// Clamped to [`MIN_ASPECT_RATIO`]..=[`MAX_ASPECT_RATIO`].
    pub aspect_ratio: Option<f32>,
    /// `aspect-ratio: auto && <ratio>`: the ratio applies to the content box, whatever
    /// `box-sizing` is (it stands in for the natural ratio that a box without one lacks).
    pub aspect_ratio_auto: bool,
    /// Ratio components retained for CSSOM. Layout uses the clamped scalar above.
    pub aspect_ratio_terms: [f32; 2],
    /// `content` (not inherited): the items of the generated content of a `::before` /
    /// `::after` / `::marker`, `None` for `normal` and `Some` of an empty list for `none` (which
    /// generates no box). Only the pseudo-element styles of [`StyledDocument::pseudo`] use it;
    /// on elements it is computed but has no effect.
    pub content: Option<Arc<[ContentItem]>>,
    /// `counter-reset`, `counter-increment` and `counter-set` (not inherited): applied in that
    /// order by box generation, which evaluates counters in document order.
    pub counter_reset: StyleGroup<Vec<CounterOp>>,
    pub counter_increment: StyleGroup<Vec<CounterOp>>,
    pub counter_set: StyleGroup<Vec<CounterOp>>,
    /// `quotes` (inherited).
    pub quotes: Quotes,
    /// `text-overflow` (not inherited).
    pub text_overflow: StyleGroup<TextOverflow>,
    /// `scrollbar-width` (not inherited).
    pub scrollbar_width: ScrollbarWidth,
    /// `scrollbar-gutter` (not inherited): the gutter reserved on a scroll container (and, on
    /// the root element, the viewport) even when it does not overflow.
    pub scrollbar_gutter: ScrollbarGutter,
    /// `scrollbar-color` (inherited).
    pub scrollbar_color: ScrollbarColor,
    /// `accent-color` (inherited): the colour of the accent parts of form controls. `None` is
    /// `auto`, the user agent's colour: nothing reads the property yet, so the controls keep
    /// painting the fixed blue.
    pub accent_color: Option<Color>,
    /// `caret-color` (inherited): the colour of the text caret in a form field. `None` is
    /// `auto`, the element's own `color`: nothing reads the property yet, so a field paints its
    /// caret in the text colour.
    pub caret_color: Option<Color>,
    /// What paints SVG: `fill`, `stroke` and the like (inherited). `None` is all initial.
    pub svg: Option<Arc<SvgStyle>>,
    /// `stop-color`, `stop-opacity` and `vector-effect`. `None` is all initial.
    pub svg_own: Option<Arc<SvgOwnStyle>>,
    /// `appearance` (not inherited): whether a form control keeps the user agent's own
    /// appearance (see [`Appearance::draws_native`]).
    pub appearance: Appearance,
    /// `anchor-name` (CSS Anchor Positioning 1 §3.1, not inherited): the names this box
    /// offers as an anchor position; empty for `none`. Layout looks up named anchors for
    /// `anchor()` on absolutely positioned boxes; at most [`MAX_ANCHOR_NAMES`] names.
    pub anchor_name: StyleGroup<Vec<Arc<str>>>,
    /// `position-anchor` (CSS Anchor Positioning 1 §3.2, not inherited): the anchor name a
    /// positioned box queries by default; `None` for `auto` (no default anchor element:
    /// the engine has no implicit anchor elements). `anchor()` without a name uses it.
    pub position_anchor: Option<Arc<str>>,
    /// `anchor-scope` (CSS Anchor Positioning 1 §3.3, not inherited): the names scoped to
    /// this element's subtree, and limiting its descendants to anchors in the subtree.
    pub anchor_scope: AnchorScope,
    /// `position-area` (CSS Anchor Positioning 1 §3.1, not inherited): the region of the
    /// position-area grid a positioned box is laid out in. `None` for `none`.
    pub position_area: PositionArea,
    /// `position-try-fallbacks` (CSS Anchor Positioning 1 §4.1, not inherited): the position
    /// try fallback options, in source order. Empty for `none`.
    pub position_try_fallbacks: StyleGroup<Vec<PositionTryFallback>>,
    /// `position-try-order` (CSS Anchor Positioning 1 §4.4, not inherited).
    pub position_try_order: PositionTryOrder,
}

/// Most items of one `position-try-fallbacks` value or names of a `@position-try` rule; a
/// longer list makes the declaration invalid.
pub const MAX_POSITION_TRY_FALLBACKS: usize = 16;

/// Longest `<dashed-ident>` of `anchor-name`, `position-anchor` and `anchor-scope`, in bytes.
pub const MAX_ANCHOR_NAME_BYTES: usize = 256;

/// Most names of one `anchor-name` or `anchor-scope` value; a longer list makes the
/// declaration invalid (CSS Anchor Positioning 1 §3).
pub const MAX_ANCHOR_NAMES: usize = 16;

/// `anchor-scope` (CSS Anchor Positioning 1 §3.3): which anchor names the box and its
/// descendants may match. Not inherited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AnchorScope {
    /// `none`: no anchor name is scoped.
    #[default]
    None,
    /// `all`: every anchor name is scoped.
    All,
    /// A comma-separated list of `<dashed-ident>` names, in source order.
    Names(Vec<Arc<str>>),
}

/// One axis keyword of a computed `position-area` value (CSS Anchor Positioning 1 §3.1).
/// Logical keywords are normalized to their short edge names (`Start`, `End`, `SpanStart`,
/// `SpanEnd`), with `Center` and `SpanAll` shared by all axes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PositionAreaAxis {
    Start,
    End,
    SpanStart,
    SpanEnd,
    Center,
    SpanAll,
    Left,
    Right,
    SpanLeft,
    SpanRight,
    XStart,
    XEnd,
    SpanXStart,
    SpanXEnd,
    SelfXStart,
    SelfXEnd,
    SpanSelfXStart,
    SpanSelfXEnd,
    Top,
    Bottom,
    SpanTop,
    SpanBottom,
    YStart,
    YEnd,
    SpanYStart,
    SpanYEnd,
    SelfYStart,
    SelfYEnd,
    SpanSelfYStart,
    SpanSelfYEnd,
}

/// `position-area` (CSS Anchor Positioning 1 §3.1): the region of the position-area grid
/// (the 3×3 grid of the containing block and the default anchor box) that a positioned box
/// is laid out in. Not inherited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PositionArea {
    /// `none`: the property has no effect.
    #[default]
    None,
    /// Physical-axis keywords (including the `x-*`, `y-*` and `self-x-*`/`self-y-*` forms).
    Physical {
        horizontal: PositionAreaAxis,
        vertical: PositionAreaAxis,
    },
    /// Logical block/inline keywords, resolved in the containing block's writing mode.
    Logical {
        block: PositionAreaAxis,
        inline: PositionAreaAxis,
    },
    /// `self-block-*` / `self-inline-*` keywords, resolved in the positioned box's own
    /// writing mode.
    SelfLogical {
        block: PositionAreaAxis,
        inline: PositionAreaAxis,
    },
}

/// `position-try-order` (CSS Anchor Positioning 1 §4.4): the order in which position try
/// fallback options are tried. Not inherited.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PositionTryOrder {
    /// `normal`: the list order of `position-try-fallbacks`.
    #[default]
    Normal,
    /// `most-width`: the largest inset-modified containing block width first.
    MostWidth,
    /// `most-height`: the largest inset-modified containing block height first.
    MostHeight,
    /// `most-block-size`: the largest inset-modified containing block block size first.
    MostBlockSize,
    /// `most-inline-size`: the largest inset-modified containing block inline size first.
    MostInlineSize,
}

/// The try tactics of one `position-try-fallbacks` item (CSS Anchor Positioning 1 §4.1):
/// `flip-block || flip-inline || flip-start`. `flip-start` is not an axis mirror: it swaps the
/// start sides diagonally (block-start with inline-start, block-end with inline-end).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PositionTryTactic {
    pub flip_block: bool,
    pub flip_inline: bool,
    pub flip_start: bool,
}

impl PositionTryTactic {
    /// Whether the block axis is mirrored (`flip-block`).
    pub fn flips_block(&self) -> bool {
        self.flip_block
    }
    /// Whether the inline axis is mirrored (`flip-inline`).
    pub fn flips_inline(&self) -> bool {
        self.flip_inline
    }
    /// Whether any tactic is set.
    pub fn is_none(&self) -> bool {
        !self.flip_block && !self.flip_inline && !self.flip_start
    }
}

/// One item of `position-try-fallbacks` (CSS Anchor Positioning 1 §4.1): a `@position-try`
/// rule name, a try tactic, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionTryFallback {
    /// The `@position-try` rule name, if any.
    pub name: Option<Arc<str>>,
    pub tactic: PositionTryTactic,
}

/// `parent`'s decorations plus `own`, merged by colour and capped.
pub(crate) fn accumulate_decorations(
    parent: &[TextDecoration],
    own: TextDecoration,
) -> Vec<TextDecoration> {
    let mut v = parent.to_vec();
    if own.line.is_none() {
        return v;
    }
    if let Some(d) = v.iter_mut().find(|d| {
        d.color == own.color
            && d.style == own.style
            && d.thickness == own.thickness
            && d.underline_offset == own.underline_offset
            && d.underline_position == own.underline_position
            && d.skip_ink == own.skip_ink
    }) {
        d.line = d.line.union(own.line);
    } else if v.len() < MAX_TEXT_DECORATIONS {
        v.push(own);
    }
    v
}

impl Default for ComputedStyle {
    fn default() -> Self {
        ComputedStyle {
            display: Display::Inline,
            color: Color::BLACK,
            color_scheme: ColorScheme::Normal,
            font_family: GenericFamily::Serif,
            font_family_names: Arc::from([]),
            font_family_list: None,
            font_size: 16.0,
            math_space_ascent: 0.0,
            math_depth: 0,
            math_style: MathStyle::Normal,
            font_weight: 400,
            font_style: FontStyle::Normal,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            parent_align: None,
            text_align_char: None,
            text_align_last: TextAlignLast::Auto,
            text_justify: TextJustify::Auto,
            direction: Direction::Ltr,
            unicode_bidi: UnicodeBidi::Normal,
            writing_mode: WritingMode::HorizontalTb,
            text_orientation: TextOrientation::Mixed,
            text_combine_upright: TextCombineUpright::None,
            text_autospace: TextAutospace::NoAutospace,
            text_spacing_trim: TextSpacingTrim::Normal,
            ruby_position: RubyPosition::Over,
            ruby_align: RubyAlign::SpaceAround,
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            white_space_trim: WhiteSpaceTrim::NONE,
            text_wrap_mode: TextWrapMode::Wrap,
            text_wrap_style: TextWrapStyle::Auto,
            text_box_trim: TextBoxTrim::None,
            text_box_edge: TextBoxEdge::Auto,
            line_fit_edge: LineFitEdge::Leading,
            line_clamp: None,
            line_clamp_legacy: false,
            line_clamp_auto: false,
            block_ellipsis: TextOverflowSide::Ellipsis,
            webkit_box: false,
            webkit_flex: WebkitFlex::default(),
            webkit_box_vertical: false,
            visibility: Visibility::Visible,
            pointer_events: PointerEvents::Auto,
            touch_action: TouchAction::AUTO,
            smooth_scroll: false,
            cursor: Cursor::Auto,
            cursor_images: Default::default(),
            user_select: UserSelect::Auto,
            text_transform: TextTransform::None,
            text_transform_extra: TextTransformExtra::default(),
            font_palette: FontPalette::Normal,
            font_palette_resolved: ResolvedFontPalette::default(),
            font_variant_caps: FontVariantCaps::Normal,
            font_variant_alternates: StyleGroup::default(),
            font_variant_alternates_resolved: Arc::from([]),
            font_variant_ligatures: FontVariantLigatures::default(),
            font_variant_numeric: FontVariantNumeric::default(),
            font_variant_east_asian: FontVariantEastAsian::default(),
            font_variant_position: FontVariantPosition::Normal,
            font_variant_emoji: FontVariantEmoji::Normal,
            font_feature_settings: Vec::new(),
            font_kerning: FontKerning::Auto,
            font_stretch: 100.,
            font_optical_sizing: FontOpticalSizing::Auto,
            font_variation_settings: Vec::new(),
            font_size_adjust: FontSizeAdjust::None,
            font_synthesis_weight: true,
            font_synthesis_style: true,
            font_synthesis_small_caps: true,
            font_synthesis_position: true,
            native_caps: None,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            line_break: LineBreak::Auto,
            hyphens: Hyphens::Manual,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            tab_size: TabSize::Count(8.0),
            border_spacing: (0.0, 0.0),
            border_collapse: BorderCollapse::Separate,
            caption_side: CaptionSide::Top,
            table_layout: TableLayout::Auto,
            contain: Contain::NONE,
            overflow_contained: (false, false),
            content_visibility: ContentVisibility::Visible,
            contain_intrinsic_width: ContainIntrinsic::default(),
            contain_intrinsic_height: ContainIntrinsic::default(),
            empty_cells: EmptyCells::Show,
            text_indent: LengthPercentage::Px(0.0),
            text_indent_hanging: false,
            text_indent_each_line: false,
            vertical_align: VerticalAlign::Baseline,
            baseline_source: BaselineSource::Auto,
            alignment_baseline: AlignmentBaseline::Baseline,
            dominant_baseline: DominantBaseline::Auto,
            list_style_type: ListStyleType::Disc,
            list_style_image: None,
            list_style_image_set: None,
            list_style_position: ListStylePosition::Outside,
            background_color: Color::TRANSPARENT,
            background_image: Vec::new(),
            background_urls: Vec::new(),
            background_sets: Vec::new(),
            background_layers: Vec::new(),
            background_color_clip: BackgroundBox::BorderBox,
            margin: Edges::all(LengthPercentageAuto::Px(0.0)),
            padding: Edges::all(LengthPercentage::Px(0.0)),
            scroll_margin: Edges::all(0.0),
            scroll_padding: Edges::all(LengthPercentageAuto::Auto),
            scroll_snap_type: ScrollSnapType::None,
            scroll_snap_align: ScrollSnapAlign::default(),
            scroll_snap_stop: ScrollSnapStop::Normal,
            overscroll_x: OverscrollBehavior::Auto,
            overscroll_y: OverscrollBehavior::Auto,
            border_width: Edges::all(0.0),
            border_style: Edges::all(BorderStyle::None),
            border_color: Edges::all(Color::BLACK),
            border_radius: BorderRadius::ZERO,
            corner_shape: CornerShapes::ROUND,
            border_image: StyleGroup::default(),
            outline_width: 3.0,
            outline_style: BorderStyle::None,
            outline_color: Color::BLACK,
            outline_offset: 0.0,
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            width: LengthPercentageAuto::Auto,
            height: LengthPercentageAuto::Auto,
            min_width: LengthPercentageAuto::Auto,
            size_keywords: StyleGroup::default(),
            interpolate_size: InterpolateSize::NumericOnly,
            max_width: LengthPercentageAuto::Auto,
            min_height: LengthPercentageAuto::Auto,
            max_height: LengthPercentageAuto::Auto,
            box_sizing: BoxSizing::ContentBox,
            field_sizing: FieldSizing::Fixed,
            box_decoration_break: BoxDecorationBreak::Slice,
            text_decoration_line: TextDecorationLine::NONE,
            text_decoration_color: Color::BLACK,
            text_decoration_style: TextDecorationStyle::Solid,
            text_decoration_thickness: TextDecorationThickness::Auto,
            text_underline_offset: TextUnderlineOffset::Auto,
            text_underline_position: TextUnderlinePosition::Auto,
            text_decoration_skip_ink: TextDecorationSkipInk::Auto,
            hanging_punctuation: HangingPunctuation::default(),
            quirky_margins: (false, false),
            initial_letter: InitialLetter::Normal,
            text_emphasis_style: TextEmphasisStyle::None,
            text_emphasis_color: None,
            text_emphasis_position: TextEmphasisPosition::default(),
            webkit_text_stroke_width: 0.0,
            webkit_text_stroke_color: None,
            webkit_text_fill_color: None,
            paint_order: PaintOrder::NORMAL,
            text_decorations: Vec::new(),
            opacity: 1.0,
            zoom: Zoom::Factor(1.0),
            effective_zoom: 1.0,
            position: Position::Static,
            float: Float::None,
            inline_origin: false,
            replaced: false,
            clear: Clear::None,
            z_index: None,
            inset: Edges::all(LengthPercentageAuto::Auto),
            flex_direction: FlexDirection::Row,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: FlexBasis::Auto,
            flex_wrap: FlexWrap::NoWrap,
            align_content: AlignContent::Stretch,
            row_gap: Gap::Normal,
            column_gap: Gap::Normal,
            column_count: None,
            column_width: None,
            column_rule_width: GapList::single(3.0),
            column_rule_style: GapList::single(BorderStyle::None),
            column_rule_color: GapList::single(Color::BLACK),
            row_rule_width: GapList::single(3.0),
            row_rule_style: GapList::single(BorderStyle::None),
            row_rule_color: GapList::single(Color::BLACK),
            column_fill: ColumnFill::Balance,
            column_span: ColumnSpan::None,
            break_before: BreakBetween::Auto,
            break_after: BreakBetween::Auto,
            break_inside: BreakInside::Auto,
            orphans: 2,
            widows: 2,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_columns_extra: None,
            grid_rows_extra: None,
            grid_template_areas: None,
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_lanes_direction: GridLanesDirection::default(),
            fit_tolerance: FitTolerance::Normal,
            grid_column: GridPlacement::default(),
            grid_row: GridPlacement::default(),
            justify_items: AlignItems::Stretch,
            justify_self: None,
            order: 0,
            justify_content: JustifyContent::Normal,
            align_items: AlignItems::Stretch,
            align_self: None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            overflow_clip_box: OverflowClipBox::PaddingBox,
            overflow_anchor: true,
            overflow_clip_margin: 0.0,
            transform: Vec::new(),
            individual_transforms: None,
            transition: None,
            animation: None,
            scroll_timeline: None,
            view_timeline: None,
            transform_origin: TransformOrigin::CENTER,
            perspective: None,
            perspective_origin: TransformOrigin::CENTER,
            filter: StyleGroup::default(),
            backdrop_filter: StyleGroup::default(),
            clip_path: None,
            clip: None,
            shape_outside: None,
            shape_image_threshold: 0.0,
            shape_margin: LengthPercentage::Px(0.0),
            mix_blend_mode: BlendMode::Normal,
            isolate: false,
            backface_hidden: false,
            transform_style: TransformStyle::Flat,
            will_change: StyleGroup::default(),
            container_type: ContainerType::Normal,
            container_name: StyleGroup::default(),
            mask: StyleGroup::default(),
            mask_border: StyleGroup::default(),
            aspect_ratio: None,
            aspect_ratio_auto: false,
            aspect_ratio_terms: [0.0, 1.0],
            object_fit: ObjectFit::Fill,
            object_position: GradientPoint::CENTER,
            object_view_box: StyleGroup::default(),
            image_rendering: ImageRendering::Auto,
            image_orientation: ImageOrientation::FromImage,
            content: None,
            counter_reset: StyleGroup::default(),
            counter_increment: StyleGroup::default(),
            counter_set: StyleGroup::default(),
            quotes: Quotes::Auto,
            text_overflow: StyleGroup::default(),
            scrollbar_width: ScrollbarWidth::Auto,
            scrollbar_gutter: ScrollbarGutter::Auto,
            scrollbar_color: ScrollbarColor::Auto,
            accent_color: None,
            caret_color: None,
            svg: None,
            svg_own: None,
            appearance: Appearance::None,
            anchor_name: StyleGroup::default(),
            position_anchor: None,
            anchor_scope: AnchorScope::None,
            position_area: PositionArea::None,
            position_try_fallbacks: StyleGroup::default(),
            position_try_order: PositionTryOrder::Normal,
        }
    }
}

impl ComputedStyle {
    pub(crate) fn has_motion(&self) -> bool {
        self.transition.is_some()
            || self
                .animation
                .as_ref()
                .is_some_and(|a| !a.effects.is_empty())
    }
    /// The colour glyphs are filled with: `-webkit-text-fill-color` when it is not
    /// `currentcolor`, else `color`.
    pub fn text_fill_color(&self) -> Color {
        self.webkit_text_fill_color.unwrap_or(self.color)
    }

    /// `-webkit-text-stroke` as painted: the used width in px (clamped to
    /// `0..=MAX_TEXT_STROKE_WIDTH`; a non-finite width is `0`) and the resolved colour (`color`
    /// for `currentcolor`). A width of `0` draws no stroke.
    pub fn used_text_stroke(&self) -> (f32, Color) {
        let w = if self.webkit_text_stroke_width.is_finite() {
            self.webkit_text_stroke_width
                .clamp(0.0, MAX_TEXT_STROKE_WIDTH)
        } else {
            0.0
        };
        (w, self.webkit_text_stroke_color.unwrap_or(self.color))
    }

    /// The outline ring as painted: its used width in px, style and colour, or `None` when it
    /// paints nothing. `outline-style: auto` is the focus ring: [`FOCUS_RING_WIDTH`] px in
    /// [`FOCUS_RING_COLOR`] drawn as a solid ring (so it follows `border-radius`), whatever
    /// `outline-width` and `outline-color` compute to (CSS UI 4 §4.5 leaves the `auto` style
    /// to the user agent).
    pub fn used_outline(&self) -> Option<(f32, BorderStyle, Color)> {
        let (width, style, color) = if self.outline_style == BorderStyle::Auto {
            (FOCUS_RING_WIDTH, BorderStyle::Solid, FOCUS_RING_COLOR)
        } else {
            (self.outline_width, self.outline_style, self.outline_color)
        };
        (style.paints()
            && width.is_finite()
            && width > 0.0
            && self.outline_offset.is_finite()
            && !color.is_transparent())
        .then_some((width, style, color))
    }

    /// A single generated image. URL resolution is shared with background images.
    pub fn content_image(&self) -> Option<&Arc<str>> {
        match self.content.as_deref()? {
            [ContentItem::Image(url)] => Some(url),
            [ContentItem::ImageSet(set)] => set.chosen().map(|o| &o.url),
            _ => None,
        }
    }
    /// A single generated gradient image (CSS Generated Content 3 §2, CSS Images 3 §3) in
    /// `content`, if the list is one gradient item.
    pub fn content_gradient(&self) -> Option<&Arc<Gradient>> {
        match self.content.as_deref()? {
            [ContentItem::Gradient(g)] => Some(g),
            _ => None,
        }
    }
    /// The resolution of the generated image chosen from an `image-set()` (1 otherwise), which
    /// divides its intrinsic size.
    pub fn content_image_density(&self) -> f32 {
        match self.content.as_deref() {
            Some([ContentItem::ImageSet(set)]) => set.chosen().map_or(1.0, |o| o.resolution),
            _ => 1.0,
        }
    }
    // A single masonry axis is the stacking axis. With two masonry
    // declarations there is no definite lane axis, so use ordinary grid.
    fn masonry_lanes(&self) -> Option<LanesAxis> {
        if !matches!(self.display, Display::Grid | Display::InlineGrid) {
            return None;
        }
        match (
            self.grid_columns_extra.as_ref().is_some_and(|e| e.masonry),
            self.grid_rows_extra.as_ref().is_some_and(|e| e.masonry),
        ) {
            (false, true) => Some(LanesAxis::Column),
            (true, false) => Some(LanesAxis::Row),
            _ => None,
        }
    }

    /// Whether this is a `grid-lanes` container whose grid axis is the inline axis (column
    /// lanes): `grid-lanes-direction: column`, or `normal` unless only `grid-template-rows` has
    /// tracks (`subgrid` counts as tracks).
    pub fn is_column_lanes(&self) -> bool {
        if self.masonry_lanes() == Some(LanesAxis::Column) {
            return true;
        }
        if !matches!(self.display, Display::GridLanes | Display::InlineGridLanes) {
            return false;
        }
        match self.grid_lanes_direction.axis {
            LanesAxis::Column => true,
            LanesAxis::Row => false,
            LanesAxis::Normal => {
                let has = |t: &[TrackSize], e: &Option<Arc<TemplateExtra>>| {
                    !t.is_empty() || e.as_ref().is_some_and(|e| e.subgrid || e.repeat.is_some())
                };
                let cols = has(&self.grid_template_columns, &self.grid_columns_extra);
                let rows = has(&self.grid_template_rows, &self.grid_rows_extra);
                cols || !rows
            }
        }
    }

    /// Whether this is a `grid-lanes` container whose grid axis is the block axis (row
    /// lanes): the other way round from [`Self::is_column_lanes`]. A `grid-template-rows:
    /// subgrid` row lanes container takes its parent's rows as its lanes (CSS Grid 3 §7.2.5);
    /// without a parent grid it is laid out in one implicit lane.
    pub fn is_row_lanes(&self) -> bool {
        if self.masonry_lanes() == Some(LanesAxis::Row) {
            return true;
        }
        matches!(self.display, Display::GridLanes | Display::InlineGridLanes)
            && !self.is_column_lanes()
    }

    /// Whether the box lays its children out with the grid algorithm: `grid`, `inline-grid`, or
    /// a `grid-lanes` container in either lanes direction.
    pub fn is_grid_layout(&self) -> bool {
        matches!(self.display, Display::Grid | Display::InlineGrid)
            || self.is_column_lanes()
            || self.is_row_lanes()
    }

    /// Soft wrapping is allowed (`text-wrap-mode: wrap`).
    pub fn wraps(&self) -> bool {
        self.text_wrap_mode == TextWrapMode::Wrap
    }

    /// Whether `will-change` names `property` (CSS property names are ASCII
    /// case-insensitive).
    pub fn will_changes(&self, property: &str) -> bool {
        self.will_change
            .iter()
            .any(|f| f.eq_ignore_ascii_case(property))
    }

    /// `overflow` as the style sheets have it: paint containment clips, but does not show in
    /// the computed value.
    pub fn specified_overflow(&self) -> (Overflow, Overflow) {
        let of = |o, contained| if contained { Overflow::Visible } else { o };
        (
            of(self.overflow_x, self.overflow_contained.0),
            of(self.overflow_y, self.overflow_contained.1),
        )
    }

    /// Layout or paint containment: the box is an independent formatting context, a stacking
    /// context and the containing block of its absolute and fixed descendants.
    pub fn has_layout_containment(&self) -> bool {
        self.has_containment(Contain::LAYOUT) || self.has_containment(Contain::PAINT)
    }

    /// Whether `kind` containment applies to this box's principal box (CSS Containment 2 §3):
    /// no box is generated for `display: none` or `contents`; non-atomic inlines, internal
    /// ruby boxes and internal table boxes other than cells are excluded, and size containment
    /// excludes tables and cells as well. An atomic inline replaced box is not a non-atomic
    /// inline and keeps containment.
    fn containment_applies(&self, kind: Contain) -> bool {
        let size = kind == Contain::SIZE || kind == Contain::INLINE_SIZE;
        match self.display {
            Display::None | Display::Contents => false,
            Display::Inline => self.replaced,
            Display::Ruby
            | Display::RubyBase
            | Display::RubyBaseContainer
            | Display::RubyText
            | Display::RubyTextContainer => false,
            d if size && (d.is_table() || d == Display::TableCell) => false,
            d if d.is_table_internal() => d == Display::TableCell,
            _ => true,
        }
    }

    /// Whether `contain` has `kind` and applies to the box (CSS Containment 2 §3).
    pub fn has_containment(&self, kind: Contain) -> bool {
        self.contain.has(kind) && self.containment_applies(kind)
    }

    /// Paint containment (CSS Containment 2 §3.5): clips the contents to the overflow clip
    /// edge, and like layout containment makes the box a formatting context, a containing
    /// block and a stacking context.
    pub fn has_paint_containment(&self) -> bool {
        self.has_containment(Contain::PAINT)
    }

    /// Style containment (CSS Containment 2 §3.4): counters and quotes are scoped to the
    /// subtree. It has no effect on an element that does not generate a principal box
    /// (`display: none` or `contents`); inline boxes do generate one.
    pub fn has_style_containment(&self) -> bool {
        self.contain.has(Contain::STYLE)
            && !matches!(self.display, Display::None | Display::Contents)
    }

    /// Width and height of a box have size containment (CSS Containment 2 §3.1), as
    /// `(inline, block)`. Both `contain: size | inline-size` and `container-type: size |
    /// inline-size` contribute; neither applies to a non-atomic inline box, an internal table
    /// or ruby box, a table or a table cell (CSS Containment 2 §3).
    pub fn has_size_containment(&self) -> (bool, bool) {
        let applies = self.containment_applies(Contain::SIZE);
        let block =
            applies && (self.contain.has(Contain::SIZE) || self.container_type.has_full_size());
        let inline = block
            || (applies
                && (self.contain.has(Contain::INLINE_SIZE)
                    || self.container_type.has_inline_size()));
        (inline, block)
    }

    /// Whether `will-change` makes the box a stacking context (CSS Will Change 1 §2.1):
    /// it names a property whose non-initial value would create one. `z-index` is listed
    /// because an integer creates a context on a positioned box or an item, and `position`
    /// because `fixed` and `sticky` do.
    pub fn will_change_stacking_context(&self) -> bool {
        const CREATES: &[&str] = &[
            "opacity",
            "transform",
            "translate",
            "rotate",
            "scale",
            "perspective",
            "filter",
            "backdrop-filter",
            "clip-path",
            "mask",
            "mask-image",
            "mix-blend-mode",
            "isolation",
            "z-index",
            "position",
            "contain",
        ];
        self.will_change
            .iter()
            .any(|f| CREATES.iter().any(|n| f.eq_ignore_ascii_case(n)))
    }

    /// Whether `will-change` makes the box the containing block of `absolute` and `fixed`
    /// descendants (CSS Will Change 1 §2.1): it names a property whose non-initial value
    /// would. `contain` is listed although the `contain` property itself is not supported
    /// yet: `will-change: contain` still makes the containing block.
    pub fn will_change_containing_block(&self) -> bool {
        const CREATES: &[&str] = &[
            "transform",
            "translate",
            "rotate",
            "scale",
            "perspective",
            "filter",
            "backdrop-filter",
            "contain",
        ];
        self.will_change
            .iter()
            .any(|f| CREATES.iter().any(|n| f.eq_ignore_ascii_case(n)))
    }

    /// Whether `will-change` names a grouping property, which flattens a
    /// `transform-style: preserve-3d` box's children (CSS Transforms 2 §9.1).
    pub fn will_change_flattens_3d(&self) -> bool {
        const FLATTENS: &[&str] = &[
            "opacity",
            "filter",
            "backdrop-filter",
            "clip-path",
            "mask",
            "mask-image",
            "mix-blend-mode",
            "isolation",
            "overflow",
            "overflow-x",
            "overflow-y",
            "contain",
        ];
        self.will_change
            .iter()
            .any(|f| FLATTENS.iter().any(|n| f.eq_ignore_ascii_case(n)))
    }

    /// The number of lines this box clamps its content to, if it is a clamping block container:
    /// `line-clamp: N` on any block container, `-webkit-line-clamp: N` only with `display:
    /// -webkit-box` and `-webkit-box-orient: vertical` (the one case browsers support).
    pub fn effective_line_clamp(&self) -> Option<u32> {
        let n = self.line_clamp?;
        let block = matches!(
            self.display,
            Display::Block
                | Display::FlowRoot
                | Display::InlineBlock
                | Display::ListItem
                | Display::FlowRootListItem
        );
        let allowed = !self.line_clamp_legacy || (self.webkit_box && self.webkit_box_vertical);
        (block && allowed).then_some(n)
    }

    /// Whether the box clamps with `line-clamp: auto` (CSS Overflow 4 §5.2): on any block
    /// container (the same displays as [`ComputedStyle::effective_line_clamp`]), the content
    /// ends after the last line that fits the box's definite `height` or `max-height`. The
    /// prefixed `-webkit-line-clamp` has no `auto` value.
    pub fn effective_line_clamp_auto(&self) -> bool {
        self.line_clamp_auto
            && matches!(
                self.display,
                Display::Block
                    | Display::FlowRoot
                    | Display::InlineBlock
                    | Display::ListItem
                    | Display::FlowRootListItem
            )
    }

    /// The shear of the synthetic oblique for this style: [`FontStyle::skew`], or 0 when
    /// `font-synthesis-style` is `none`.
    pub fn synthetic_skew(&self) -> f32 {
        if self.font_synthesis_style {
            self.font_style.skew()
        } else {
            0.0
        }
    }

    /// Whether this is a multi-column container (CSS Multicol 1 §2): `column-count` or
    /// `column-width` is not `auto`.
    pub fn is_multicol(&self) -> bool {
        self.column_count.is_some() || self.column_width.is_some()
    }

    /// The style of an anonymous box / text run inside `parent`: inherited
    /// properties copied, the rest initial.
    pub fn inherit_from(parent: &ComputedStyle) -> ComputedStyle {
        ComputedStyle {
            color: parent.color,
            color_scheme: parent.color_scheme,
            zoom: parent.zoom,
            effective_zoom: parent.effective_zoom,
            font_family: parent.font_family,
            font_family_names: parent.font_family_names.clone(),
            font_family_list: parent.font_family_list.clone(),
            font_size: parent.font_size,
            math_depth: parent.math_depth,
            math_style: parent.math_style,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_align_char: parent.text_align_char,
            text_align_last: parent.text_align_last,
            text_justify: parent.text_justify,
            direction: parent.direction,
            writing_mode: parent.writing_mode,
            text_orientation: parent.text_orientation,
            text_combine_upright: parent.text_combine_upright,
            text_autospace: parent.text_autospace,
            text_spacing_trim: parent.text_spacing_trim,
            ruby_position: parent.ruby_position,
            ruby_align: parent.ruby_align,
            white_space_collapse: parent.white_space_collapse,
            text_wrap_mode: parent.text_wrap_mode,
            text_wrap_style: parent.text_wrap_style,
            text_box_edge: parent.text_box_edge,
            line_fit_edge: parent.line_fit_edge,
            visibility: parent.visibility,
            image_rendering: parent.image_rendering,
            image_orientation: parent.image_orientation,
            pointer_events: parent.pointer_events,
            cursor: parent.cursor,
            cursor_images: parent.cursor_images.clone(),
            user_select: parent.user_select,
            text_transform: parent.text_transform,
            text_transform_extra: parent.text_transform_extra,
            font_palette: parent.font_palette.clone(),
            font_palette_resolved: parent.font_palette_resolved.clone(),
            font_variant_caps: parent.font_variant_caps,
            font_variant_alternates: parent.font_variant_alternates.clone(),
            font_variant_alternates_resolved: parent.font_variant_alternates_resolved.clone(),
            font_variant_ligatures: parent.font_variant_ligatures,
            font_variant_numeric: parent.font_variant_numeric,
            font_variant_east_asian: parent.font_variant_east_asian,
            font_variant_position: parent.font_variant_position,
            font_variant_emoji: parent.font_variant_emoji,
            font_feature_settings: parent.font_feature_settings.clone(),
            font_kerning: parent.font_kerning,
            font_stretch: parent.font_stretch,
            font_optical_sizing: parent.font_optical_sizing,
            font_variation_settings: parent.font_variation_settings.clone(),
            font_size_adjust: parent.font_size_adjust,
            font_synthesis_weight: parent.font_synthesis_weight,
            font_synthesis_style: parent.font_synthesis_style,
            font_synthesis_small_caps: parent.font_synthesis_small_caps,
            font_synthesis_position: parent.font_synthesis_position,
            native_caps: parent.native_caps,
            word_break: parent.word_break,
            overflow_wrap: parent.overflow_wrap,
            line_break: parent.line_break,
            hyphens: parent.hyphens,
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            tab_size: parent.tab_size,
            scrollbar_color: parent.scrollbar_color,
            accent_color: parent.accent_color,
            caret_color: parent.caret_color,
            svg: parent.svg.clone(),
            border_spacing: parent.border_spacing,
            border_collapse: parent.border_collapse,
            caption_side: parent.caption_side,
            empty_cells: parent.empty_cells,
            text_indent: parent.text_indent.clone(),
            text_indent_hanging: parent.text_indent_hanging,
            text_indent_each_line: parent.text_indent_each_line,
            list_style_type: parent.list_style_type.clone(),
            list_style_image: parent.list_style_image.clone(),
            list_style_image_set: parent.list_style_image_set.clone(),
            list_style_position: parent.list_style_position,
            quotes: parent.quotes.clone(),
            text_decorations: parent.text_decorations.clone(),
            text_decoration_skip_ink: parent.text_decoration_skip_ink,
            hanging_punctuation: parent.hanging_punctuation,
            text_shadow: parent.text_shadow.clone(),
            text_emphasis_style: parent.text_emphasis_style.clone(),
            text_emphasis_color: parent.text_emphasis_color,
            text_emphasis_position: parent.text_emphasis_position,
            webkit_text_stroke_width: parent.webkit_text_stroke_width,
            webkit_text_stroke_color: parent.webkit_text_stroke_color,
            webkit_text_fill_color: parent.webkit_text_fill_color,
            paint_order: parent.paint_order,
            ..ComputedStyle::default()
        }
    }
}

/// The computed style of a `::marker` pseudo-element with no author rule matching it
/// (CSS Lists 3 §3.1.1): supported inherited properties come from `own`, the originating
/// element, everything else takes its initial value, and the user-agent defaults
/// (`unicode-bidi: isolate; font-variant-numeric: tabular-nums; white-space: pre;
/// text-transform: none`) apply.
pub fn marker_default_style(own: &ComputedStyle) -> ComputedStyle {
    use crate::font_features::{FontVariantNumeric, NumericSpacing};
    let mut m = ComputedStyle::inherit_from(own);
    let d = ComputedStyle::default();
    m.color_scheme = d.color_scheme;
    m.zoom = d.zoom;
    m.math_depth = d.math_depth;
    m.math_style = d.math_style;
    m.text_align = d.text_align;
    m.text_align_char = d.text_align_char;
    m.text_align_last = d.text_align_last;
    m.text_justify = d.text_justify;
    m.text_wrap_style = d.text_wrap_style;
    m.writing_mode = d.writing_mode;
    m.text_orientation = d.text_orientation;
    m.text_autospace = d.text_autospace;
    m.text_spacing_trim = d.text_spacing_trim;
    m.ruby_position = d.ruby_position;
    m.ruby_align = d.ruby_align;
    m.text_box_edge = d.text_box_edge;
    m.line_fit_edge = d.line_fit_edge;
    m.image_rendering = d.image_rendering;
    m.image_orientation = d.image_orientation;
    m.user_select = d.user_select;
    m.scrollbar_color = d.scrollbar_color;
    m.accent_color = d.accent_color;
    m.caret_color = d.caret_color;
    m.svg = d.svg;
    m.border_spacing = d.border_spacing;
    m.border_collapse = d.border_collapse;
    m.caption_side = d.caption_side;
    m.empty_cells = d.empty_cells;
    m.text_indent = d.text_indent;
    m.text_indent_hanging = d.text_indent_hanging;
    m.text_indent_each_line = d.text_indent_each_line;
    m.list_style_type = d.list_style_type;
    m.list_style_image = d.list_style_image;
    m.list_style_image_set = d.list_style_image_set;
    m.list_style_position = d.list_style_position;
    m.text_decorations = d.text_decorations;
    m.hanging_punctuation = d.hanging_punctuation;
    // `currentcolor` resolves against the marker's own colour.
    let c = own.color;
    m.border_color = Edges {
        top: c,
        right: c,
        bottom: c,
        left: c,
    };
    m.outline_color = c;
    m.text_decoration_color = c;
    m.column_rule_color = GapList::single(c);
    m.row_rule_color = GapList::single(c);
    m.background_layers = vec![BackgroundLayerStyle {
        has_image: false,
        image_density: 1.0,
        size: BackgroundSize::Dims(BackgroundSizeDim::Auto, BackgroundSizeDim::Auto),
        position: GradientPoint {
            x_percent: 0.0,
            x_px: 0.0,
            y_percent: 0.0,
            y_px: 0.0,
        },
        repeat: BackgroundRepeat {
            x: BackgroundRepeatStyle::Repeat,
            y: BackgroundRepeatStyle::Repeat,
        },
        origin: BackgroundBox::PaddingBox,
        clip: BackgroundBox::BorderBox,
        attachment: BackgroundAttachment::Scroll,
        blend_mode: BlendMode::Normal,
    }];
    // The user-agent defaults of CSS Lists 3 §3.1.1.
    m.unicode_bidi = UnicodeBidi::Isolate;
    m.font_variant_numeric = FontVariantNumeric {
        spacing: Some(NumericSpacing::Tabular),
        ..FontVariantNumeric::default()
    };
    m.white_space_collapse = WhiteSpaceCollapse::Preserve;
    m.text_wrap_mode = TextWrapMode::Nowrap;
    m.text_transform = TextTransform::None;
    m.text_transform_extra = TextTransformExtra::default();
    m
}

/// Where a stylesheet comes from (cascade origin).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    UserAgent,
    Author,
}

/// Most recomputed elements with a transition style noted between two
/// `Transitions::after_style` calls; more make the next one examine the whole document.
const MAX_NOTED_RESTYLES: usize = 1 << 16;

/// Computed styles for every element of a document, indexed by `NodeId::index()`.
/// Non-element nodes and elements outside the tree have no entry.
#[derive(Clone, Debug, Default)]
pub struct StyledDocument {
    /// Per element (by arena slot), tagged with the generation of the node it was computed for:
    /// a reused slot never shows the old owner's style.
    styles: Vec<Option<(u32, SharedStyle)>>,
    /// Styles of generated boxes by `(element, which)`; only pseudo-elements that
    /// generate a box (`content` is a string and `display` is not `none`) are present. Also
    /// holds the `::placeholder` style of a text control when a rule matches it.
    pseudo: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// `::first-letter` styles by element: the style computed against the element, and the
    /// longhands the `::first-letter` rules declared (see [`StyledDocument::first_letter_style`]).
    /// Boxed: an entry holds two styles, and is moved whenever an element is restyled.
    first_letter: lode_dom::NodeMap<Box<FirstLetterEntry>>,
    /// `::first-line` styles by element (see [`StyledDocument::first_line`]).
    first_line: lode_dom::NodeMap<ComputedStyle>,
    /// Elements with a matching `::first-line` rule that got a first-line style.
    first_line_roots: lode_dom::NodeSet,
    /// `::selection` colours by element (see [`StyledDocument::selection_style`]).
    selection: lode_dom::NodeMap<SelectionStyle>,
    /// `::target-text` highlight styles by element
    /// (see [`StyledDocument::target_text_style`]).
    target_text: lode_dom::NodeMap<std::sync::Arc<HighlightStyle>>,
    highlights: lode_dom::NodeMap<HighlightStyles>,
    /// The first-line styles of `::before` / `::after` boxes (see
    /// [`StyledDocument::first_line_pseudo`]).
    first_line_pseudo: HashMap<(NodeId, PseudoElement), ComputedStyle, lode_dom::NodeHashing>,
    /// The counter styles of the document (`@counter-style` rules over the predefined ones).
    counter_styles: Arc<CounterStyles>,
    /// Per element (by arena index): what its children inherit besides the computed style, and
    /// its custom properties. Kept for [`restyle`], which compares them with the new ones.
    extras: Vec<Option<(u32, cascade::Extra)>>,
    /// The properties of `cascade::LONERS` that some element takes from its parent by `inherit`.
    pub(crate) inherits: u32,
    /// The same of `::before`, `::after` and `::backdrop`, which take them from their element.
    pub(crate) pseudo_inherits: u32,
    /// The elements with an animated custom property, on themselves or a generated box, when
    /// they were styled.
    sampled: lode_dom::NodeSet,
    /// See [`StyledDocument::font_unit_elements`].
    font_units: lode_dom::NodeSet,
    vars: Vec<Option<(u32, varmap::VarMap)>>,
    /// The `class` attribute each element had when it was styled (`None`: it had none).
    classes: Vec<Option<(u32, Option<Box<str>>)>>,
    /// What the style of each element was computed from.
    inputs: Vec<Option<(u32, cascade::Inputs)>>,
    last_input: u64,
    /// The computed styles of the position try fallback options of each element (in the order
    /// of its `position-try-fallbacks`), tagged with the node generation.
    try_styles: Vec<Option<(u32, Vec<SharedStyle>)>>,
    /// What the walk that made this document knew, for [`restyle`].
    inc: Option<cascade::IncState>,
    /// The after-change values that animated values replaced, per element with running
    /// transitions (see `transition.rs`).
    anim_base: lode_dom::NodeMap<Vec<(properties::Prop, AnimValue)>>,
    /// The same for the generated boxes (`::before`, `::after`, `::marker`) with running
    /// transitions.
    pseudo_anim_base:
        HashMap<(NodeId, PseudoElement), Vec<(properties::Prop, AnimValue)>, lode_dom::NodeHashing>,
    /// Some element or generated box got a non-initial `transition-*` style.
    has_transitions: bool,
    /// The styles elements with a `transition-*` style had before they were restyled, until
    /// `Transitions::after_style` takes them.
    before_change: lode_dom::NodeMap<SharedStyle>,
    /// The before-change values of the custom properties the new transition styles snapshot
    /// (see `TransitionStyle::before_values`), until `Transitions::after_style` takes them.
    before_vars: lode_dom::NodeMap<transition::BeforeValues>,
    /// The same for generated boxes with a `transition-*` style.
    pseudo_before_change: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// In a document with query containers, what the elements that an update restyled had before
    /// it: they can be restyled again in the same update, for the sizes of its layout.
    first_styles: lode_dom::NodeMap<(
        Option<SharedStyle>,
        PseudoSet,
        Option<transition::BeforeValues>,
    )>,
    /// The styles of the document this one replaced (a full restyle, see
    /// [`StyledDocument::keep_before_change`]), until `Transitions::after_style` takes them: the
    /// before-change styles of the elements the cascade did not note in `before_change`.
    prior: Vec<Option<(u32, SharedStyle)>>,
    /// The generated-box styles of the document a full restyle replaced, as `prior`.
    prior_pseudo: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// The starting styles (CSS Transitions 2 §3.3: the after-change style with the
    /// `@starting-style` rules applied in addition) of the elements the cascade computed with a
    /// transition style that an `@starting-style` rule matches, until
    /// `Transitions::after_style` takes them (it uses one when the element has no
    /// before-change style).
    starting: lode_dom::NodeMap<SharedStyle>,
    /// The same for generated boxes.
    pseudo_starting: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// The styles of the `::before` / `::after` boxes the cascade computed with
    /// `display: none` and a `display` transition with `allow-discrete` (no box is generated,
    /// `pseudo` has none), until `Transitions::after_style` takes them: a box that was
    /// generated starts hiding with them, and stays generated while its `display` transition
    /// runs (the cascade applies the animated `display`).
    pseudo_hidden: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// The styles of the `::before` / `::after` boxes that rules apply to and that are not
    /// generated (`content: none` or `display: none`), for `getComputedStyle`.
    boxless: HashMap<(NodeId, PseudoElement), SharedStyle, lode_dom::NodeHashing>,
    /// Elements the cascade recomputed with a `transition-*` style before or after (on the
    /// element or one of its generated boxes), until
    /// `Transitions::after_style` takes them; `restyled_all` when every element must be
    /// examined (a new document, or the list overflowed).
    restyled: Vec<NodeId>,
    restyled_all: bool,
    /// Elements an incremental restyle showed from `display: none` (their stored style had
    /// `display: none`, their after-change style does not), until `Transitions::after_style`
    /// takes them: neither they nor their descendants have a before-change style. At most
    /// `MAX_NOTED_RESTYLES`; past that, the descendants of the others use their stored styles.
    shown: lode_dom::NodeSet,
    /// Whether the styles were computed with scripting enabled (the environment's
    /// `scripting` media feature). Layout uses it for `<canvas>` fallback content
    /// (HTML §4.12.5).
    scripting: bool,
    lineage: lineage::Lineage,
}

impl PseudoSet {
    /// What a change from `old` to `new` needs: the boxes change if a generated box appeared or
    /// vanished, a `::selection`-only change is painted, a change of the style of `::before` or
    /// `::after` is what the same change of an element is, anything else relays out (the boxes
    /// of a layout carry copies of their styles).
    pub(crate) fn change_kind(old: &PseudoSet, new: &PseudoSet) -> ChangeKind {
        if old.before.is_some() != new.before.is_some()
            || old.after.is_some() != new.after.is_some()
            || old.marker.is_some() != new.marker.is_some()
            || old.details_content.is_some() != new.details_content.is_some()
            || old.file_selector_button.is_some() != new.file_selector_button.is_some()
            || old.first_letter.is_some() != new.first_letter.is_some()
        {
            return ChangeKind::BoxTree;
        }
        // The placeholder text item holds a copy of its style: a change is laid out again.
        if old.placeholder != new.placeholder
            || old.file_selector_button != new.file_selector_button
        {
            return ChangeKind::Layout;
        }
        let mut same_selection = old.clone();
        same_selection.selection = new.selection.clone();
        same_selection.target_text = new.target_text.clone();
        same_selection.highlights.clone_from(&new.highlights);
        let mut kind = ChangeKind::Paint;
        for (a, b) in [(&old.before, &new.before), (&old.after, &new.after)] {
            if let (Some(a), Some(b)) = (a, b) {
                kind = kind.max(classify(a, b));
            }
        }
        same_selection.before.clone_from(&new.before);
        same_selection.after.clone_from(&new.after);
        same_selection
            .details_content
            .clone_from(&new.details_content);
        if same_selection == *new {
            kind
        } else {
            kind.max(ChangeKind::Layout)
        }
    }
}

/// The generated-box styles of one element (see [`StyledDocument::pseudos`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PseudoSet {
    before: Option<SharedStyle>,
    after: Option<SharedStyle>,
    marker: Option<SharedStyle>,
    details_content: Option<SharedStyle>,
    file_selector_button: Option<SharedStyle>,
    backdrop: Option<SharedStyle>,
    first_letter: Option<Box<FirstLetterEntry>>,
    selection: Option<SelectionStyle>,
    target_text: Option<std::sync::Arc<HighlightStyle>>,
    highlights: Option<HighlightStyles>,
    placeholder: Option<SharedStyle>,
}

impl PseudoSet {
    pub(crate) fn is_empty(&self) -> bool {
        self.before.is_none()
            && self.after.is_none()
            && self.backdrop.is_none()
            && self.marker.is_none()
            && self.details_content.is_none()
            && self.file_selector_button.is_none()
            && self.only_boxes()
    }
    /// Whether both generate the same boxes with the same styles.
    pub(crate) fn same_boxes(&self, other: &PseudoSet) -> bool {
        let same = |a: &Option<SharedStyle>, b: &Option<SharedStyle>| match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => SharedStyle::ptr_eq(a, b),
            _ => false,
        };
        same(&self.before, &other.before)
            && same(&self.after, &other.after)
            && same(&self.marker, &other.marker)
            && same(&self.details_content, &other.details_content)
            && same(&self.file_selector_button, &other.file_selector_button)
            && same(&self.backdrop, &other.backdrop)
            && same(&self.placeholder, &other.placeholder)
            && self.first_letter == other.first_letter
    }
    /// Whether there are styles of boxes only, none of a part of the text.
    pub(crate) fn only_boxes(&self) -> bool {
        self.first_letter.is_none()
            && self.selection.is_none()
            && self.target_text.is_none()
            && self.highlights.is_none()
            && self.placeholder.is_none()
    }
    /// The style of the generated box `which` (`::before`, `::after` or `::marker`).
    pub(crate) fn get(&self, which: PseudoElement) -> Option<&SharedStyle> {
        match which {
            PseudoElement::Before => self.before.as_ref(),
            PseudoElement::After => self.after.as_ref(),
            PseudoElement::Marker => self.marker.as_ref(),
            PseudoElement::DetailsContent => self.details_content.as_ref(),
            PseudoElement::FileSelectorButton => self.file_selector_button.as_ref(),
            PseudoElement::Backdrop => self.backdrop.as_ref(),
            PseudoElement::Placeholder => self.placeholder.as_ref(),
            _ => None,
        }
    }
}

type HighlightStyles = Vec<(std::sync::Arc<str>, std::sync::Arc<HighlightStyle>)>;
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightStyle {
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub decoration: Option<(
        TextDecorationLine,
        Color,
        TextDecorationStyle,
        TextDecorationThickness,
    )>,
    pub shadows: Option<Vec<TextShadow>>,
}

impl StyledDocument {
    /// Whether any computed style (of an element or a generated box) has a
    /// `counter-reset: reversed(<name>)` entry without a starting value, whose value is
    /// calculated at layout time (CSS Lists 3 §4.4.2).
    pub fn has_dynamic_reversed_reset(&self) -> bool {
        let dynamic = |s: &SharedStyle| {
            s.counter_reset
                .iter()
                .any(|op| op.reversed && op.value.is_none())
        };
        self.styles.iter().flatten().any(|(_, s)| dynamic(s)) || self.pseudo.values().any(dynamic)
    }

    pub fn highlight_style(&self, id: NodeId, name: &str) -> Option<&HighlightStyle> {
        self.highlights
            .get(&id)?
            .iter()
            .find(|(k, _)| &**k == name)
            .map(|(_, v)| v.as_ref())
    }
}

/// What a `::selection` rule declares (CSS Pseudo-Elements 4 §3.2). A `None` field was not declared and falls back to the parent's highlight, then to the
/// default highlight colours.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectionStyle {
    /// An explicitly empty list suppresses inherited shadows.
    pub shadows: Option<Arc<[TextShadow]>>,
    pub color: Option<Color>,
    pub background_color: Option<Color>,
}

/// The `::first-letter` style of one element: computed against the element, computed against
/// its first-line style (when it has one), and the longhands the rules declared.
#[derive(Clone, Debug, PartialEq)]
struct FirstLetterEntry {
    style: ComputedStyle,
    in_first_line: Option<ComputedStyle>,
    declared: Vec<Prop>,
}

/// The supported pseudo-elements: generated content before or after an element's children
/// (CSS Pseudo-Elements 4 §3.1) and the marker box of a list item (CSS Lists 3 §3.1).
///
/// The style of a `Marker` supports the properties that apply to `::marker` (CSS Pseudo-Elements
/// 4 §4.4: `color`, the font properties, `white-space`, `text-transform`, `letter-spacing`,
/// `content`, the transition properties and custom properties, inherited from the list item).
/// Lodestone also accepts `display: none` for marker hides and discrete transitions.
/// Other display values cannot change the marker's box type.
/// Unlike `Before` / `After` it is present whenever a `::marker` rule matches a `list-item`
/// element, and `content` is `None` for `normal` (the marker of `list-style-type`) and
/// `Some` of an empty list for `none` (no marker).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
    Marker,
    /// The content wrapper of a `<details>` element: the non-summary children as a block
    /// container box (CSS Pseudo-Elements 4 §3.3; HTML §15.5.4). Present for every HTML
    /// `details` element; `<details>`'s `::before` / `::after` remain its first and last boxes.
    DetailsContent,
    /// The first letter of the first formatted line of a block container (CSS Pseudo-Elements 4
    /// §2.2). Its style only has the properties that apply to it (see
    /// [`StyledDocument::first_letter_style`], which is how layout reads it).
    FirstLetter,
    /// The first formatted line of a block container (CSS Pseudo-Elements 4 §2.1). Only the
    /// properties in `cascade::FIRST_LINE_PROPS` apply; layout reads the resulting styles with
    /// [`StyledDocument::first_line`] and [`StyledDocument::first_line_pseudo`].
    FirstLine,
    /// The selected part of an element's text (CSS Pseudo-Elements 4 §3.2); only `color` and
    /// `background-color` apply (see [`StyledDocument::selection_style`]).
    Selection,
    /// The passage a `#:~:text=` fragment names (CSS Pseudo-Elements 4 `::target-text`). The
    /// highlight properties apply and are inherited down the tree (see
    /// [`StyledDocument::target_text_style`]).
    TargetText,
    /// The placeholder text of a text field or `textarea` (CSS Pseudo-Elements 4 §3.4). Only
    /// `color`, the font properties and `opacity` apply; it inherits from the control. Present
    /// whenever a rule matches a text field or `textarea` (see
    /// [`StyledDocument::placeholder_style`]).
    Placeholder,
    /// The button of an `<input type=file>` (CSS Pseudo-Elements 4 §3.5). It inherits from the
    /// input and all supported properties apply; the UA sheet gives it the default button look
    /// and layout draws it as an atomic box inside the input. Present for every HTML file input.
    FileSelectorButton,
    /// A named custom highlight. Index assigned by the stylesheet matcher.
    Highlight(u8),
    Backdrop,
}

impl StyledDocument {
    pub fn new(node_count: usize) -> Self {
        StyledDocument {
            styles: vec![None; node_count],
            pseudo: Default::default(),
            first_letter: Default::default(),
            first_line: Default::default(),
            first_line_roots: Default::default(),
            selection: Default::default(),
            target_text: Default::default(),
            highlights: Default::default(),
            first_line_pseudo: Default::default(),
            counter_styles: Arc::new(CounterStyles::default()),
            extras: vec![None; node_count],
            classes: vec![None; node_count],
            inputs: vec![None; node_count],
            last_input: 0,
            inherits: 0,
            pseudo_inherits: 0,
            sampled: Default::default(),
            font_units: Default::default(),
            vars: vec![None; node_count],
            try_styles: Vec::new(),
            inc: None,
            anim_base: Default::default(),
            pseudo_anim_base: Default::default(),
            has_transitions: false,
            before_change: Default::default(),
            before_vars: Default::default(),
            first_styles: Default::default(),
            pseudo_before_change: Default::default(),
            prior: Vec::new(),
            prior_pseudo: Default::default(),
            starting: Default::default(),
            pseudo_starting: Default::default(),
            lineage: Default::default(),
            pseudo_hidden: Default::default(),
            boxless: Default::default(),
            restyled: Vec::new(),
            restyled_all: true,
            shown: Default::default(),
            scripting: false,
        }
    }

    /// Whether the document's styles were computed with scripting enabled (HTML's
    /// `scripting` media feature); layout lays out a `<canvas>`'s fallback children when it
    /// is off (HTML §4.12.5).
    pub fn scripting(&self) -> bool {
        self.scripting
    }

    /// Marks the document as computed with scripting enabled or disabled. The cascade sets
    /// this from [`Environment::scripting`]; callers that build styles by hand use it.
    pub fn set_scripting(&mut self, scripting: bool) {
        self.scripting = scripting;
    }
    /// Whether some element was computed with a non-initial `transition-*` style (a document
    /// without any skips all transition bookkeeping).
    pub fn has_transitions(&self) -> bool {
        self.has_transitions
    }
    pub(crate) fn note_transitions(&mut self) {
        self.has_transitions = true;
    }
    pub(crate) fn set_before_change(&mut self, el: NodeId, style: SharedStyle) {
        self.before_change.insert(el, style);
    }
    /// Notes the before-change custom property values of `el`'s new transition style.
    pub(crate) fn set_before_vars(&mut self, el: NodeId, vars: transition::BeforeValues) {
        if vars.is_empty() {
            self.before_vars.remove(&el);
        } else {
            self.before_vars.insert(el, vars);
        }
    }
    pub(crate) fn set_pseudo_before_change(
        &mut self,
        el: NodeId,
        which: PseudoElement,
        style: SharedStyle,
    ) {
        self.pseudo_before_change.insert((el, which), style);
    }
    /// Notes the before-change style of a generated box that stays as it is; returns whether it
    /// has a transition style.
    pub(crate) fn keeps_moving_pseudo(&mut self, el: NodeId, which: PseudoElement) -> bool {
        let style = self.pseudo.get(&(el, which)).filter(|s| s.has_motion());
        let Some(style) = style.cloned() else {
            return false;
        };
        self.set_pseudo_before_change(el, which, style);
        true
    }
    /// Forgets what the elements restyled so far had before the update: another one starts.
    pub(crate) fn clear_first_styles(&mut self) {
        self.first_styles.clear();
    }
    /// Notes what `el` had before it was restyled, the first time in an update.
    pub(crate) fn note_first_style(
        &mut self,
        el: NodeId,
        old: Option<SharedStyle>,
        pseudos: PseudoSet,
    ) {
        let vars = self.before_vars.get(&el).cloned();
        self.first_styles.entry(el).or_insert((old, pseudos, vars));
    }
    /// After another restyle in the same update: the before-change styles are those from before
    /// the first.
    pub(crate) fn before_first_change(&mut self) {
        for (&el, (old, pseudos, vars)) in &self.first_styles {
            if let Some(before) = self.before_change.get_mut(&el) {
                match old {
                    Some(old) => before.clone_from(old),
                    None => drop(self.before_change.remove(&el)),
                }
            }
            if let Some(before) = self.before_vars.get_mut(&el) {
                match vars {
                    Some(vars) => before.clone_from(vars),
                    None => drop(self.before_vars.remove(&el)),
                }
            } else if let Some(vars) = vars {
                self.before_vars.insert(el, vars.clone());
            }
            for which in transition::TRANSITION_PSEUDOS {
                if let Some(before) = self.pseudo_before_change.get_mut(&(el, which)) {
                    match pseudos.get(which) {
                        Some(old) => before.clone_from(old),
                        None => drop(self.pseudo_before_change.remove(&(el, which))),
                    }
                }
            }
        }
    }
    /// Notes that an incremental restyle showed `el` from `display: none` (see
    /// [`StyledDocument::shown`]).
    pub(crate) fn note_shown(&mut self, el: NodeId) {
        if self.shown.len() < MAX_NOTED_RESTYLES {
            self.shown.insert(el);
        }
    }
    /// Whether elements shown from `display: none` wait for `Transitions::after_style`.
    pub(crate) fn has_shown(&self) -> bool {
        !self.shown.is_empty()
    }
    /// Sets (or, with `None`, forgets) the starting style of `el` (see
    /// [`StyledDocument::starting`]).
    pub(crate) fn set_starting(&mut self, el: NodeId, style: Option<SharedStyle>) {
        match style {
            Some(s) => {
                self.starting.insert(el, s);
            }
            None if !self.starting.is_empty() => {
                self.starting.remove(&el);
            }
            None => {}
        }
    }
    /// [`StyledDocument::set_starting`] for a generated box.
    pub(crate) fn set_pseudo_starting(
        &mut self,
        el: NodeId,
        which: PseudoElement,
        style: Option<SharedStyle>,
    ) {
        match style {
            Some(s) => {
                self.pseudo_starting.insert((el, which), s);
            }
            None if !self.pseudo_starting.is_empty() => {
                self.pseudo_starting.remove(&(el, which));
            }
            None => {}
        }
    }
    /// Notes the style of a generated box computed with `display: none` that can hide with a
    /// `display` transition (see [`StyledDocument::pseudo_hidden`]).
    pub(crate) fn set_pseudo_hidden(&mut self, el: NodeId, which: PseudoElement, s: SharedStyle) {
        self.pseudo_hidden.insert((el, which), s);
    }
    /// Forgets what [`StyledDocument::set_pseudo_hidden`] noted for the boxes of `el` (the
    /// cascade computes them again).
    pub(crate) fn clear_pseudo_hidden(&mut self, el: NodeId) {
        if !self.pseudo_hidden.is_empty() {
            for w in [PseudoElement::Before, PseudoElement::After] {
                self.pseudo_hidden.remove(&(el, w));
            }
        }
    }
    pub(crate) fn set_boxless(&mut self, el: NodeId, which: PseudoElement, s: ComputedStyle) {
        self.boxless.insert((el, which), SharedStyle::new(s));
    }
    pub(crate) fn clear_boxless(&mut self, el: NodeId) {
        if !self.boxless.is_empty() {
            for w in [PseudoElement::Before, PseudoElement::After] {
                self.boxless.remove(&(el, w));
            }
        }
    }
    /// The style that the `::before` or `::after` of `id` has or would have.
    pub fn pseudo_or_boxless(&self, id: NodeId, which: PseudoElement) -> Option<&ComputedStyle> {
        self.pseudo(id, which)
            .or_else(|| self.boxless.get(&(id, which)).map(|s| &**s))
    }
    /// Records that the cascade recomputed `el`, which has or had a transition style.
    pub(crate) fn note_restyled(&mut self, el: NodeId) {
        if self.restyled_all {
            return;
        }
        if self.restyled.len() >= MAX_NOTED_RESTYLES {
            self.restyled = Vec::new();
            self.restyled_all = true;
            return;
        }
        self.restyled.push(el);
    }
    pub(crate) fn take_restyled(&mut self) -> (Vec<NodeId>, bool) {
        let all = std::mem::replace(&mut self.restyled_all, false);
        (std::mem::take(&mut self.restyled), all)
    }
    /// Makes these the document's first styles for CSS transitions: no element has a before-change
    /// style, and all of them are looked at (see [`crate::Transitions::after_style`]).
    pub fn count_as_first(&mut self) {
        self.before_change.clear();
        self.before_vars.clear();
        self.pseudo_before_change.clear();
        self.prior.clear();
        self.prior_pseudo.clear();
        self.pseudo_hidden.clear();
        self.shown.clear();
        self.restyled.clear();
        self.restyled_all = true;
    }

    /// Makes every element with a motion style, a record or an animation be looked at by the
    /// next [`crate::Transitions::after_style`], keeping the before-change and shown styles
    /// noted so far (the styles of a page built from the partial document's styles).
    pub fn note_all_restyled(&mut self) {
        self.restyled.clear();
        self.restyled_all = true;
    }

    /// Forgets what an incremental restyle noted of the styles before it, which nobody has seen: a
    /// restyle for the container sizes of the first layout of these. They then are what a full
    /// restyle with those sizes gives.
    pub fn forget_changes(&mut self) {
        self.before_change.clear();
        self.before_vars.clear();
        self.pseudo_before_change.clear();
        self.first_styles.clear();
        self.shown.clear();
    }

    pub(crate) fn take_before_change(&mut self) -> transition::BeforeChange {
        self.first_styles.clear();
        transition::BeforeChange::new(
            (
                std::mem::take(&mut self.before_change),
                std::mem::take(&mut self.pseudo_before_change),
            ),
            std::mem::take(&mut self.before_vars),
            (
                std::mem::take(&mut self.prior),
                std::mem::take(&mut self.prior_pseudo),
            ),
            (
                std::mem::take(&mut self.starting),
                std::mem::take(&mut self.pseudo_starting),
            ),
            std::mem::take(&mut self.pseudo_hidden),
            std::mem::take(&mut self.shown),
        )
    }

    /// Takes the styles of `old`, the document's styles before a full restyle, that equal the
    /// new ones instead of them, as [`restyle`] does: what a layout kept for a style (see
    /// [`SharedStyle::address`]) then still counts where the restyle changed nothing. `old` keeps
    /// its styles. Does nothing when a rule the layout reads beside the styles may have changed.
    ///
    /// Tells `doc` which elements have another style than in `old`.
    pub fn share_equal(&mut self, old: &StyledDocument, doc: &Document) {
        let more = |d: &StyledDocument| {
            !d.first_line.is_empty()
                || !d.first_line_roots.is_empty()
                || !d.first_line_pseudo.is_empty()
                || d.try_styles.iter().any(Option::is_some)
        };
        if more(self) || more(old) || self.counter_styles != old.counter_styles {
            return;
        }
        // Those that came from `old` before have told the difference.
        let follows =
            !self.lineage.same_chain(&old.lineage) && self.lineage.follow(&old.lineage, doc);
        let mut other = Vec::new();
        let len = self.styles.len().max(old.styles.len());
        self.styles.resize(len, None);
        let older = old.styles.iter().map(Option::as_ref);
        let older = older.chain(std::iter::repeat(None));
        for (i, (new, old)) in self.styles.iter_mut().zip(older).enumerate() {
            match (new, old) {
                (Some((g, new)), Some((h, old))) if g == h && **new == **old => new.clone_from(old),
                (None, None) => {}
                _ => other.extend(doc.id_at(i)),
            }
        }
        for (key, new) in &mut self.pseudo {
            match old.pseudo.get(key) {
                Some(old) if **new == **old => new.clone_from(old),
                _ => other.push(key.0),
            }
        }
        if follows {
            let gone = old.pseudo.keys().filter(|k| !self.pseudo.contains_key(k));
            other.extend(gone.map(|k| k.0));
            other.extend(self.first_letter.keys().chain(old.first_letter.keys()));
            for el in other {
                self.lineage.note(el);
            }
        }
    }

    /// What these styles are a state of: while it is the same, an element whose style changed is
    /// stamped in `doc` (see [`Document::changed_since`]). `None` when nothing is known.
    pub fn lineage(&self, doc: &Document) -> Option<u64> {
        self.lineage.tell(doc);
        self.lineage.chain()
    }

    /// Notes that `el` generates other boxes.
    pub(crate) fn note_other_style(&mut self, el: NodeId) {
        self.lineage.note(el);
    }

    /// Stamps the elements in `doc` that have another style since the last call.
    pub(crate) fn tell_changes(&self, doc: &Document) {
        self.lineage.tell(doc);
    }

    /// Keeps the styles of `old`, the document a full restyle replaces with this one, as the
    /// before-change styles of CSS transitions: a property whose value the full restyle (a
    /// sheet change, container queries, a resize) changes then transitions from its old value,
    /// as after an incremental restyle. Before-change styles `old` still held come first. Does
    /// nothing (and costs nothing) when this document has no transition style.
    pub fn keep_before_change(&mut self, old: &mut StyledDocument) {
        // Shown elements noted before the full restyle stay noted (the replaced styles say the
        // same of the others).
        if !old.shown.is_empty() {
            let shown = std::mem::take(&mut old.shown);
            self.shown.extend(shown);
        }
        if !self.has_transitions {
            return;
        }
        let mut kept = std::mem::take(&mut old.before_change);
        for (el, style) in self.before_change.drain() {
            kept.entry(el).or_insert(style);
        }
        self.before_change = kept;
        let mut kept_vars = std::mem::take(&mut old.before_vars);
        for (el, vars) in self.before_vars.drain() {
            kept_vars.entry(el).or_insert(vars);
        }
        self.before_vars = kept_vars;
        let mut kept = std::mem::take(&mut old.pseudo_before_change);
        for (key, style) in self.pseudo_before_change.drain() {
            kept.entry(key).or_insert(style);
        }
        self.pseudo_before_change = kept;
        (self.prior, self.prior_pseudo) = if old.prior.is_empty() {
            (
                std::mem::take(&mut old.styles),
                std::mem::take(&mut old.pseudo),
            )
        } else {
            (
                std::mem::take(&mut old.prior),
                std::mem::take(&mut old.prior_pseudo),
            )
        };
    }
    /// The after-change value of `p` on `el` when an animated value replaced it.
    pub(crate) fn anim_base(&self, el: NodeId, p: properties::Prop) -> Option<&AnimValue> {
        self.anim_base
            .get(&el)?
            .iter()
            .find(|(q, _)| *q == p)
            .map(|(_, v)| v)
    }
    pub(crate) fn set_anim_base(&mut self, el: NodeId, base: Vec<(properties::Prop, AnimValue)>) {
        self.anim_base.insert(el, base);
    }
    /// Whether `values` are of the properties that were animated on `el` when it was styled, and
    /// of no others.
    pub(crate) fn animates_only(
        &self,
        el: NodeId,
        values: &[(properties::Prop, AnimValue)],
    ) -> bool {
        self.anim_base.get(&el).is_some_and(|base| {
            base.len() == values.len()
                && values.iter().all(|(p, _)| base.iter().any(|(q, _)| p == q))
        })
    }
    pub(crate) fn has_pseudo_anim_base(&self, el: NodeId, which: PseudoElement) -> bool {
        self.pseudo_anim_base.contains_key(&(el, which))
    }
    pub(crate) fn note_sampled_variables(&mut self, el: NodeId, sampled: bool) {
        if sampled {
            self.sampled.insert(el);
        } else if !self.sampled.is_empty() {
            self.sampled.remove(&el);
        }
    }
    pub(crate) fn has_sampled_variables(&self, el: NodeId) -> bool {
        self.sampled.contains(&el)
    }
    pub(crate) fn clear_anim_base(&mut self, el: NodeId) {
        if !self.anim_base.is_empty() {
            self.anim_base.remove(&el);
        }
    }
    /// The after-change value of `p` on the generated box `which` of `el` when an animated
    /// value replaced it.
    pub(crate) fn pseudo_anim_base(
        &self,
        el: NodeId,
        which: PseudoElement,
        p: properties::Prop,
    ) -> Option<&AnimValue> {
        if self.pseudo_anim_base.is_empty() {
            return None;
        }
        self.pseudo_anim_base
            .get(&(el, which))?
            .iter()
            .find(|(q, _)| *q == p)
            .map(|(_, v)| v)
    }
    pub(crate) fn set_pseudo_anim_base(
        &mut self,
        el: NodeId,
        which: PseudoElement,
        base: Vec<(properties::Prop, AnimValue)>,
    ) {
        self.pseudo_anim_base.insert((el, which), base);
    }
    /// Forgets the after-change values of the generated boxes of `el` (before the cascade
    /// computes them again).
    pub(crate) fn clear_pseudo_anim_bases(&mut self, el: NodeId) {
        if !self.pseudo_anim_base.is_empty() {
            for which in transition::TRANSITION_PSEUDOS {
                self.pseudo_anim_base.remove(&(el, which));
            }
        }
    }
    /// Whether a generated box of `el` that can transition (`::before`, `::after`, `::marker`)
    /// has a non-initial `transition-*` style.
    pub(crate) fn pseudo_has_transition(&self, el: NodeId) -> bool {
        !self.pseudo.is_empty()
            && transition::TRANSITION_PSEUDOS.into_iter().any(|which| {
                self.pseudo
                    .get(&(el, which))
                    .is_some_and(|s| s.has_motion())
            })
    }
    /// The counter styles in effect: the document's `@counter-style` rules, then the predefined
    /// styles.
    pub fn counter_styles(&self) -> &Arc<CounterStyles> {
        &self.counter_styles
    }
    pub(crate) fn set_selection(&mut self, id: NodeId, style: SelectionStyle) {
        self.selection.insert(id, style);
    }
    pub(crate) fn set_target_text(&mut self, id: NodeId, style: std::sync::Arc<HighlightStyle>) {
        self.target_text.insert(id, style);
    }
    /// The style of the `::target-text` rules that match the element `id` itself (not
    /// inherited: the highlight pseudo-element inherits from its parent's). `None` when no rule
    /// matched.
    pub fn target_text_style(&self, id: NodeId) -> Option<&HighlightStyle> {
        self.target_text.get(&id).map(|s| s.as_ref())
    }
    /// The colours the `::selection` rules that match the element `id` itself declare (not
    /// inherited: the caller walks up the ancestors, as the highlight pseudo-element inherits
    /// from its parent's). `None` when no rule matched.
    pub fn selection_style(&self, id: NodeId) -> Option<SelectionStyle> {
        self.selection.get(&id).cloned()
    }
    /// The style of the `::placeholder` of the text control `id` ([`PseudoElement::Placeholder`]),
    /// `None` when no rule matched it (layout then draws the default grey). Only the properties
    /// that apply to `::placeholder` are cascaded; the rest are inherited or initial.
    pub fn placeholder_style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.pseudo(id, PseudoElement::Placeholder)
    }
    /// The style of the `::file-selector-button` button of the file input `id`
    /// ([`PseudoElement::FileSelectorButton`]); `None` for any other element.
    pub fn file_selector_button_style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.pseudo(id, PseudoElement::FileSelectorButton)
    }
    pub(crate) fn set_counter_styles(&mut self, styles: CounterStyles) {
        self.counter_styles = Arc::new(styles);
        self.lineage.restart();
    }
    pub(crate) fn set_first_letter(
        &mut self,
        id: NodeId,
        style: ComputedStyle,
        in_first_line: Option<ComputedStyle>,
        declared: Vec<Prop>,
    ) {
        self.lineage.note(id);
        self.first_letter.insert(
            id,
            Box::new(FirstLetterEntry {
                style,
                in_first_line,
                declared,
            }),
        );
    }
    pub(crate) fn set_first_line(&mut self, id: NodeId, style: ComputedStyle, root: bool) {
        if root {
            self.first_line_roots.insert(id);
        }
        self.lineage.note(id);
        self.first_line.insert(id, style);
    }
    pub(crate) fn set_first_line_pseudo(
        &mut self,
        id: NodeId,
        which: PseudoElement,
        style: ComputedStyle,
    ) {
        self.lineage.note(id);
        self.first_line_pseudo.insert((id, which), style);
    }
    /// Whether a `::first-line` rule matched the block container `id` and its first-line style
    /// exists (the cascade caps the number of first-line styles; see `docs/SECURITY_MODEL.md`).
    #[inline]
    pub fn has_first_line(&self, id: NodeId) -> bool {
        self.first_line_roots.contains(&id)
    }
    /// The style of the first-line wrapper for text directly inside the element `id`: for an
    /// element with `::first-line` rules (or the block that inherits them as the first in-flow
    /// block of one that has), the block's style with the declared properties of the rules on top;
    /// for an inline element in such a block, the style it has when it is on the first line (its
    /// own declarations win; everything else inherits from the first-line style). Only the
    /// inherited properties (and `background-color` of the block's own entry) matter to layout.
    /// `None` outside those subtrees.
    #[inline]
    pub fn first_line(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.first_line.get(&id)
    }
    /// The first-line style of the `::before` / `::after` box of `id`, if it generates one and
    /// `id` has a first-line style.
    pub fn first_line_pseudo(&self, id: NodeId, which: PseudoElement) -> Option<&ComputedStyle> {
        self.first_line_pseudo.get(&(id, which))
    }
    /// Whether any first-line style exists (a cheap test for documents that use none).
    pub fn any_first_line(&self) -> bool {
        !self.first_line.is_empty()
    }
    /// Whether a `::first-letter` rule matched the block container `id`.
    #[inline]
    pub fn has_first_letter(&self, id: NodeId) -> bool {
        self.first_letter.contains_key(&id)
    }
    /// The style of the `::first-letter` box of the block container `id` for a letter whose
    /// innermost inline ancestor has the inherited style `base` (the style of the text item;
    /// its `opacity` is not used). The box inherits from that ancestor: `base` with the declared
    /// properties of the `::first-letter` rules on top. `None` when no rule matched. `display` is
    /// `inline`, or `block` when a `float` was declared (the letter becomes a block-level float);
    /// text decorations of `base` stay, the declared ones are added.
    pub fn first_letter_style(&self, id: NodeId, base: &ComputedStyle) -> Option<ComputedStyle> {
        self.letter_style(id, base, false)
    }
    /// [`StyledDocument::first_letter_style`] for a letter on the first line, where `base` is the
    /// first-line style of its innermost inline ancestor: the `::first-letter` box inherits from
    /// the first-line style, so relative values (`font-size: 200%`) resolve against it.
    pub fn first_letter_style_in_first_line(
        &self,
        id: NodeId,
        base: &ComputedStyle,
    ) -> Option<ComputedStyle> {
        self.letter_style(id, base, true)
    }
    fn letter_style(
        &self,
        id: NodeId,
        base: &ComputedStyle,
        in_line: bool,
    ) -> Option<ComputedStyle> {
        let entry = self.first_letter.get(&id)?;
        let declared = &entry.declared;
        let raw = match (&entry.in_first_line, in_line) {
            (Some(f), true) => f,
            _ => &entry.style,
        };
        // The declared properties were computed unscaled; layout's `base` is already scaled,
        // so scale the declared computed values by the pseudo-element's effective zoom too.
        let scaled = if raw.effective_zoom == 1.0 || !raw.effective_zoom.is_finite() {
            None
        } else {
            Some(raw.scaled_for_zoom(raw.effective_zoom))
        };
        let fl = scaled.as_ref().unwrap_or(raw);
        let reference = match (&entry.in_first_line, in_line) {
            (Some(_), true) => self.first_line(id),
            _ => self.get(id),
        };
        let mut s = ComputedStyle::inherit_from(base);
        let mut decoration = false;
        let mut background = false;
        let mut border_image = false;
        for p in declared {
            match p {
                Prop::Color => s.color = fl.color,
                Prop::FontSize => s.font_size = fl.font_size,
                Prop::FontWeight => s.font_weight = fl.font_weight,
                Prop::FontStyle => s.font_style = fl.font_style,
                Prop::FontFamily => {
                    s.font_family = fl.font_family;
                    s.font_family_names = fl.font_family_names.clone();
                    s.font_family_list = fl.font_family_list.clone();
                    s.font_palette_resolved = fl.font_palette_resolved.clone();
                    s.font_variant_alternates_resolved =
                        fl.font_variant_alternates_resolved.clone();
                }
                Prop::LineHeight => s.line_height = fl.line_height,
                Prop::TextTransform => {
                    s.text_transform = fl.text_transform;
                    s.text_transform_extra = fl.text_transform_extra;
                }
                Prop::FontPalette => {
                    s.font_palette = fl.font_palette.clone();
                    s.font_palette_resolved = fl.font_palette_resolved.clone();
                }
                Prop::FontVariantCaps => {
                    s.font_variant_caps = fl.font_variant_caps;
                    s.native_caps = fl.native_caps;
                }
                Prop::FontVariantAlternates => {
                    s.font_variant_alternates = fl.font_variant_alternates.clone();
                    s.font_variant_alternates_resolved =
                        fl.font_variant_alternates_resolved.clone();
                }
                Prop::FontVariantLigatures => s.font_variant_ligatures = fl.font_variant_ligatures,
                Prop::FontVariantNumeric => s.font_variant_numeric = fl.font_variant_numeric,
                Prop::FontVariantEastAsian => {
                    s.font_variant_east_asian = fl.font_variant_east_asian
                }
                Prop::FontVariantPosition => {
                    s.font_variant_position = fl.font_variant_position;
                }
                Prop::FontVariantEmoji => s.font_variant_emoji = fl.font_variant_emoji,
                Prop::FontFeatureSettings => {
                    s.font_feature_settings = fl.font_feature_settings.clone()
                }
                Prop::FontKerning => s.font_kerning = fl.font_kerning,
                Prop::FontStretch => s.font_stretch = fl.font_stretch,
                Prop::FontOpticalSizing => s.font_optical_sizing = fl.font_optical_sizing,
                Prop::FontVariationSettings => {
                    s.font_variation_settings = fl.font_variation_settings.clone()
                }
                Prop::FontSizeAdjust => s.font_size_adjust = fl.font_size_adjust,
                Prop::FontSynthesisWeight => s.font_synthesis_weight = fl.font_synthesis_weight,
                Prop::FontSynthesisStyle => s.font_synthesis_style = fl.font_synthesis_style,
                Prop::FontSynthesisPosition => {
                    s.font_synthesis_position = fl.font_synthesis_position;
                }
                Prop::FontSynthesisSmallCaps => {
                    s.font_synthesis_small_caps = fl.font_synthesis_small_caps
                }
                Prop::LetterSpacing => s.letter_spacing = fl.letter_spacing,
                Prop::WordSpacing => s.word_spacing = fl.word_spacing,
                Prop::TextUnderlineOffset => s.text_underline_offset = fl.text_underline_offset,
                Prop::TextUnderlinePosition => {
                    s.text_underline_position = fl.text_underline_position
                }
                Prop::TextDecorationSkipInk => {
                    s.text_decoration_skip_ink = fl.text_decoration_skip_ink
                }
                Prop::TextShadow => s.text_shadow = fl.text_shadow.clone(),
                Prop::VerticalAlign => s.vertical_align = fl.vertical_align.clone(),
                Prop::TextDecorationLine
                | Prop::TextDecorationColor
                | Prop::TextDecorationStyle
                | Prop::TextDecorationThickness => decoration = true,
                Prop::InitialLetter => s.initial_letter = fl.initial_letter,
                Prop::Float => {
                    s.float = fl.float;
                    s.display = fl.display;
                    s.inline_origin = fl.inline_origin;
                }
                Prop::BackgroundColor
                | Prop::BackgroundImage
                | Prop::BackgroundSize
                | Prop::BackgroundRepeat
                | Prop::BackgroundOrigin
                | Prop::BackgroundClip
                | Prop::BackgroundAttachment
                | Prop::BackgroundBlendMode
                | Prop::BackgroundPositionX
                | Prop::BackgroundPositionY => background = true,
                Prop::MarginTop => s.margin.top = fl.margin.top.clone(),
                Prop::MarginRight => s.margin.right = fl.margin.right.clone(),
                Prop::MarginBottom => s.margin.bottom = fl.margin.bottom.clone(),
                Prop::MarginLeft => s.margin.left = fl.margin.left.clone(),
                Prop::PaddingTop => s.padding.top = fl.padding.top.clone(),
                Prop::PaddingRight => s.padding.right = fl.padding.right.clone(),
                Prop::PaddingBottom => s.padding.bottom = fl.padding.bottom.clone(),
                Prop::PaddingLeft => s.padding.left = fl.padding.left.clone(),
                Prop::BorderTopWidth => s.border_width.top = fl.border_width.top,
                Prop::BorderRightWidth => s.border_width.right = fl.border_width.right,
                Prop::BorderBottomWidth => s.border_width.bottom = fl.border_width.bottom,
                Prop::BorderLeftWidth => s.border_width.left = fl.border_width.left,
                Prop::BorderTopStyle => s.border_style.top = fl.border_style.top,
                Prop::BorderRightStyle => s.border_style.right = fl.border_style.right,
                Prop::BorderBottomStyle => s.border_style.bottom = fl.border_style.bottom,
                Prop::BorderLeftStyle => s.border_style.left = fl.border_style.left,
                Prop::BorderTopColor => s.border_color.top = fl.border_color.top,
                Prop::BorderRightColor => s.border_color.right = fl.border_color.right,
                Prop::BorderBottomColor => s.border_color.bottom = fl.border_color.bottom,
                Prop::BorderLeftColor => s.border_color.left = fl.border_color.left,
                Prop::BorderTopLeftRadius => {
                    s.border_radius.top_left = fl.border_radius.top_left.clone()
                }
                Prop::BorderTopRightRadius => {
                    s.border_radius.top_right = fl.border_radius.top_right.clone()
                }
                Prop::BorderBottomRightRadius => {
                    s.border_radius.bottom_right = fl.border_radius.bottom_right.clone()
                }
                Prop::BorderBottomLeftRadius => {
                    s.border_radius.bottom_left = fl.border_radius.bottom_left.clone()
                }
                Prop::BorderImageSource
                | Prop::BorderImageSlice
                | Prop::BorderImageWidth
                | Prop::BorderImageOutset
                | Prop::BorderImageRepeat => border_image = true,
                _ => {}
            }
        }
        if background {
            s.background_color = fl.background_color;
            s.background_image = fl.background_image.clone();
            s.background_urls = fl.background_urls.clone();
            s.background_sets = fl.background_sets.clone();
            s.background_layers = fl.background_layers.clone();
            s.background_color_clip = fl.background_color_clip;
        }
        if border_image {
            s.border_image = fl.border_image.clone();
        }
        if decoration {
            s.text_decoration_line = fl.text_decoration_line;
            s.text_decoration_color = fl.text_decoration_color;
            s.text_decoration_style = fl.text_decoration_style;
            s.text_decoration_thickness = fl.text_decoration_thickness;
            s.text_underline_offset = fl.text_underline_offset;
            s.text_underline_position = fl.text_underline_position;
            // The decorations of the block come first in `fl`: keep the letter's own.
            let inherited = reference.map_or(0, |b| b.text_decorations.len());
            s.text_decorations
                .extend(fl.text_decorations.iter().skip(inherited).cloned());
        }
        Some(s)
    }
    /// The computed value of the custom property `name` (including the `--`, exact case) of the
    /// element `id`, as CSS text (CSSOM: what `getPropertyValue("--x")` returns), or `None`
    /// when the element has no such property (or the guaranteed-invalid value).
    pub fn custom_property(&self, id: NodeId, name: &str) -> Option<String> {
        let inc = self.inc.as_ref()?;
        self.get(id)?;
        let slot = self
            .vars
            .get(id.index())?
            .as_ref()
            .filter(|(g, _)| *g == id.generation())
            .and_then(|(_, map)| map.get(std::hash::BuildHasher::hash_one(&inc.hasher, name), name))
            .or_else(|| inc.registry.get(name).map(|r| &r.initial))?;
        slot.as_ref()
            .map(|v| computed_value::tokens_text(&v.tokens))
    }
    /// The style of the generated box of `which` on element `id`, if it generates one.
    pub fn pseudo(&self, id: NodeId, which: PseudoElement) -> Option<&ComputedStyle> {
        self.pseudo_shared(id, which).map(|s| &**s)
    }
    /// The style of the generated box of `which` on element `id`, shared (see
    /// [`shared`](Self::shared)).
    #[inline]
    pub fn pseudo_shared(&self, id: NodeId, which: PseudoElement) -> Option<&SharedStyle> {
        self.pseudo.get(&(id, which))
    }
    /// Whether the `content` of a generated box of `id` (`::before`, `::after` or `::marker`)
    /// reads the attribute `name` with `attr()`. Box generation resolves `attr()` against the
    /// element, while the computed style keeps only the reference: a change of that attribute
    /// restyles to the same styles but changes the generated text, so it needs a layout.
    pub fn generated_content_reads_attr(&self, id: NodeId, name: &str) -> bool {
        if self.pseudo.is_empty() {
            return false;
        }
        [
            PseudoElement::Before,
            PseudoElement::After,
            PseudoElement::Marker,
        ]
        .into_iter()
        .filter_map(|which| self.pseudo.get(&(id, which))?.content.as_ref())
        .flat_map(|items| items.iter())
        .any(|item| matches!(item, ContentItem::Attr(n) if n.eq_ignore_ascii_case(name)))
    }
    pub fn set_pseudo(&mut self, id: NodeId, which: PseudoElement, style: ComputedStyle) {
        self.lineage.note(id);
        self.pseudo.insert((id, which), SharedStyle::new(style));
    }
    /// Stores `style` for `which` on `id`, keeping the allocation of `prev` (the style it had
    /// before the restyle) when the two are equal.
    pub(crate) fn keep_pseudo(
        &mut self,
        id: NodeId,
        which: PseudoElement,
        style: ComputedStyle,
        prev: Option<&SharedStyle>,
    ) {
        let style = match prev {
            Some(p) if **p == style => p.clone(),
            _ => {
                self.lineage.note(id);
                SharedStyle::new(style)
            }
        };
        self.pseudo.insert((id, which), style);
    }
    /// The computed style of the element `id`. `None` for a node without a style and for a stale
    /// id: the entry of a reused slot belongs to another generation.
    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.shared(id).map(|s| &**s)
    }
    /// The computed style of the element `id` as [`get`](Self::get) gives it, shared: a clone
    /// shares the allocation, and a restyle that computes an equal style keeps it.
    pub fn shared(&self, id: NodeId) -> Option<&SharedStyle> {
        match self.styles.get(id.index()) {
            Some(Some((g, s))) if *g == id.generation() => Some(s),
            _ => None,
        }
    }
    pub fn set(&mut self, id: NodeId, style: ComputedStyle) {
        self.replace(id, SharedStyle::new(style));
    }

    /// Stores `style` and returns the one it replaces.
    pub(crate) fn replace(&mut self, id: NodeId, style: SharedStyle) -> Option<SharedStyle> {
        if id.index() >= self.styles.len() {
            self.styles.resize(id.index() + 1, None);
        }
        self.lineage.note(id);
        match self.styles[id.index()].replace((id.generation(), style)) {
            Some((g, old)) if g == id.generation() => Some(old),
            _ => None,
        }
    }

    /// The elements whose style (or a generated box's) was computed from a `ch` or `ex`, so from
    /// the metrics of a font: with another font it can change.
    pub fn font_unit_elements(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.font_units.iter().copied()
    }

    /// The elements with an `animation-name`, or with a generated box that has one.
    pub(crate) fn animated_elements(&self, doc: &Document) -> Vec<NodeId> {
        self.elements_with(doc, |s| s.animation.is_some())
    }

    /// The elements that have a transition of one of the custom properties `names`, should they be
    /// registered, or with a generated box that has one.
    pub(crate) fn elements_that_transition(&self, doc: &Document, names: &[&str]) -> Vec<NodeId> {
        self.elements_with(doc, |s| {
            s.transition
                .as_ref()
                .is_some_and(|t| names.iter().any(|n| t.names_variable(n)))
        })
    }

    /// The elements with such a style, their own or that of a generated box.
    fn elements_with(
        &self,
        doc: &Document,
        has_one: impl Fn(&ComputedStyle) -> bool,
    ) -> Vec<NodeId> {
        let boxes = self.pseudo.iter().filter(|(_, s)| has_one(s));
        let boxes = boxes.map(|((node, _), _)| *node);
        doc.descendants(doc.root())
            .filter(|&n| self.get(n).is_some_and(&has_one))
            .chain(boxes.filter(|&n| doc.contains(n)))
            .collect()
    }

    /// Records whether the style of `id` was computed from a `ch` or `ex`.
    pub(crate) fn note_font_units(&mut self, id: NodeId, uses: bool) {
        if uses {
            self.font_units.insert(id);
        } else if !self.font_units.is_empty() {
            self.font_units.remove(&id);
        }
    }

    /// The extra data stored for `id`.
    pub(crate) fn extra_of(&self, id: NodeId) -> Option<&cascade::Extra> {
        let (g, extra) = self.extras.get(id.index())?.as_ref()?;
        (*g == id.generation()).then_some(extra)
    }

    /// The custom properties stored for `id`.
    pub(crate) fn vars_of(&self, id: NodeId) -> Option<&varmap::VarMap> {
        let (g, vars) = self.vars.get(id.index())?.as_ref()?;
        (*g == id.generation()).then_some(vars)
    }

    /// Stores the extra data and custom properties of `id`; returns the old ones.
    pub(crate) fn set_state(
        &mut self,
        id: NodeId,
        extra: cascade::Extra,
        vars: varmap::VarMap,
        class: Option<&str>,
    ) -> (Option<cascade::Extra>, Option<varmap::VarMap>) {
        let i = id.index();
        if i >= self.extras.len() {
            self.extras.resize(i + 1, None);
            self.vars.resize(i + 1, None);
            self.classes.resize(i + 1, None);
        }
        let g = id.generation();
        if !matches!(&self.classes[i], Some((h, c)) if *h == g && c.as_deref() == class) {
            self.classes[i] = Some((g, class.map(Box::from)));
        }
        let old_extra = self.extras[i].replace((g, extra));
        let old_vars = self.vars[i].replace((g, vars));
        (
            old_extra.filter(|(og, _)| *og == g).map(|(_, e)| e),
            old_vars.filter(|(og, _)| *og == g).map(|(_, v)| v),
        )
    }

    /// Keeps the class attribute that `id` has now, when nothing else of it is stored again.
    pub(crate) fn set_class(&mut self, id: NodeId, class: Option<&str>) {
        if let Some(Some((g, c))) = self.classes.get_mut(id.index())
            && *g == id.generation()
            && c.as_deref() != class
        {
            *c = class.map(Box::from);
        }
    }

    /// What the style of `id` was computed from, as the last visit stored it.
    pub(crate) fn inputs(&self, id: NodeId) -> Option<cascade::Inputs> {
        let (g, inputs) = self.inputs.get(id.index())?.as_ref()?;
        (*g == id.generation()).then_some(*inputs)
    }

    /// The style of `id` is computed again at the next visit, also if it has the same rules then.
    pub(crate) fn forget_inputs(&mut self, id: NodeId) {
        if let Some(Some((_, inputs))) = self.inputs.get_mut(id.index()) {
            inputs.keys = None;
        }
    }

    /// Stores what the style of `id` was computed from: `keys` is `None` when it cannot be told.
    /// `influence`: what the elements below it take from it is not what it was. Returns the
    /// number that stands for that.
    pub(crate) fn set_inputs(
        &mut self,
        id: NodeId,
        keys: Option<cascade::Keys>,
        influence: bool,
    ) -> u64 {
        let result = match self.inputs(id) {
            Some(old) if !influence => old.result,
            _ => {
                self.last_input += 1;
                self.last_input
            }
        };
        let i = id.index();
        if i >= self.inputs.len() {
            self.inputs.resize(i + 1, None);
        }
        self.inputs[i] = Some((id.generation(), cascade::Inputs { result, keys }));
        result
    }

    /// Gives `id`, whose style stays, the custom properties `vars`, and its parent the result
    /// `parent` in what its style was computed from.
    pub(crate) fn set_vars(&mut self, id: NodeId, vars: varmap::VarMap, parent: Option<u64>) {
        if let Some(Some((g, v))) = self.vars.get_mut(id.index())
            && *g == id.generation()
        {
            *v = vars;
        }
        let keys = self.inputs(id).and_then(|i| i.keys);
        let keys = keys
            .zip(parent)
            .map(|(k, parent)| cascade::Keys { parent, ..k });
        self.set_inputs(id, keys, true);
    }

    /// The classes that `id` gained and lost since it was styled, in lower case; `None` when it
    /// has no style.
    pub(crate) fn changed_classes(&self, doc: &Document, id: NodeId) -> Option<Vec<String>> {
        let (g, old) = self.classes.get(id.index())?.as_ref()?;
        if *g != id.generation() {
            return None;
        }
        fn set(class: Option<&str>) -> std::collections::HashSet<&str> {
            class.unwrap_or("").split_ascii_whitespace().collect()
        }
        let (old, new) = (set(old.as_deref()), set(doc.element(id)?.attr("class")));
        let changed = old.symmetric_difference(&new);
        Some(changed.map(|c| c.to_ascii_lowercase()).collect())
    }

    /// Stores the position try fallback styles of `id` (`None` clears them).
    pub(crate) fn set_try_styles(&mut self, id: NodeId, styles: Option<Vec<SharedStyle>>) {
        let i = id.index();
        if i >= self.try_styles.len() {
            if styles.is_none() {
                return;
            }
            self.try_styles.resize(i + 1, None);
        }
        self.lineage.note(id);
        match styles {
            Some(s) => {
                self.try_styles[i] = Some((id.generation(), s));
            }
            None => self.try_styles[i] = None,
        }
    }

    /// The computed position try fallback styles of `id`, in the order of its
    /// `position-try-fallbacks` (`None` when it has none).
    pub fn position_try_styles(&self, id: NodeId) -> Option<&[SharedStyle]> {
        let (g, s) = self.try_styles.get(id.index())?.as_ref()?;
        (*g == id.generation()).then_some(s.as_slice())
    }

    /// Drops the styles of `id`, which is not rendered any more.
    pub(crate) fn forget(&mut self, id: NodeId) {
        let i = id.index();
        fn clear<T>(list: &mut [Option<T>], i: usize) {
            if let Some(e) = list.get_mut(i) {
                *e = None;
            }
        }
        clear(&mut self.styles, i);
        clear(&mut self.extras, i);
        clear(&mut self.vars, i);
        clear(&mut self.classes, i);
        clear(&mut self.inputs, i);
        clear(&mut self.try_styles, i);
        self.font_units.remove(&id);
        self.sampled.remove(&id);
        self.take_pseudos(id);
    }

    /// Drops the styles of everything at and below `top`, which is not in the flat tree of `doc`
    /// any more: its descendants, and what the slots among them show.
    pub(crate) fn forget_tree(&mut self, doc: &Document, top: NodeId) {
        let mut seen = std::collections::HashSet::from([top]);
        let mut stack = vec![top];
        while let Some(n) = stack.pop() {
            self.forget(n);
            let below = doc.children(n).chain(doc.assigned_nodes(n).iter().copied());
            stack.extend(below.filter(|&c| seen.insert(c)));
        }
    }

    /// Drops everything stored for nodes that no longer exist in `doc` (freed by
    /// `Document::collect`). Lookups never return such entries anyway (they are keyed by or
    /// tagged with the generation); this releases their memory.
    pub fn forget_dead(&mut self, doc: &Document) {
        let live = |id: &NodeId| doc.contains(*id);
        self.anim_base.retain(|id, _| live(id));
        self.pseudo_anim_base.retain(|(id, _), _| live(id));
        self.before_change.retain(|id, _| live(id));
        self.before_vars.retain(|id, _| live(id));
        self.first_styles.clear();
        self.pseudo_before_change.retain(|(id, _), _| live(id));
        self.prior_pseudo.retain(|(id, _), _| live(id));
        self.starting.retain(|id, _| live(id));
        self.pseudo_starting.retain(|(id, _), _| live(id));
        self.pseudo_hidden.retain(|(id, _), _| live(id));
        self.boxless.retain(|(id, _), _| live(id));
        self.pseudo.retain(|(id, _), _| live(id));
        self.first_letter.retain(|id, _| live(id));
        self.first_line.retain(|id, _| live(id));
        self.first_line_roots.retain(live);
        self.font_units.retain(live);
        self.sampled.retain(live);
        self.selection.retain(|id, _| live(id));
        self.target_text.retain(|id, _| live(id));
        self.highlights.retain(|id, _| live(id));
        self.first_line_pseudo.retain(|(id, _), _| live(id));
        let stale = |i: usize, g: u32| doc.id_at(i).is_none_or(|id| id.generation() != g);
        for (i, e) in self.styles.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
        for (i, e) in self.extras.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
        for (i, e) in self.try_styles.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
        for (i, e) in self.classes.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
        for (i, e) in self.inputs.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
        for (i, e) in self.vars.iter_mut().enumerate() {
            if e.as_ref().is_some_and(|(g, _)| stale(i, *g)) {
                *e = None;
            }
        }
    }

    /// The query container sizes these styles were computed with; `None` when no style can
    /// depend on them. They are final when a layout of these styles gives the same sizes.
    pub fn container_sizes(&self) -> Option<&ContainerSizes> {
        self.inc.as_ref()?.sizes.as_deref()
    }

    pub(crate) fn set_inc(&mut self, inc: cascade::IncState) {
        self.inc = Some(inc);
        // The first styles of the document, for which every element was noted.
        self.lineage.restart();
    }

    pub(crate) fn inc(&self) -> Option<&cascade::IncState> {
        self.inc.as_ref()
    }

    pub(crate) fn inc_mut(&mut self) -> Option<&mut cascade::IncState> {
        self.inc.as_mut()
    }

    /// Removes and returns the generated-box styles of `id`.
    pub(crate) fn take_pseudos(&mut self, id: NodeId) -> PseudoSet {
        /// `map.remove(key)`, without hashing the key when the map is empty (most documents
        /// have no generated boxes, and the cascade takes them for every element).
        fn take<K, V, S>(map: &mut HashMap<K, V, S>, key: &K) -> Option<V>
        where
            K: std::hash::Hash + Eq,
            S: std::hash::BuildHasher,
        {
            if map.is_empty() {
                None
            } else {
                map.remove(key)
            }
        }
        let i = id;
        PseudoSet {
            before: take(&mut self.pseudo, &(i, PseudoElement::Before)),
            after: take(&mut self.pseudo, &(i, PseudoElement::After)),
            marker: take(&mut self.pseudo, &(i, PseudoElement::Marker)),
            details_content: take(&mut self.pseudo, &(i, PseudoElement::DetailsContent)),
            file_selector_button: take(&mut self.pseudo, &(i, PseudoElement::FileSelectorButton)),
            backdrop: take(&mut self.pseudo, &(i, PseudoElement::Backdrop)),
            first_letter: take(&mut self.first_letter, &i),
            selection: take(&mut self.selection, &i),
            target_text: take(&mut self.target_text, &i),
            highlights: take(&mut self.highlights, &i),
            placeholder: take(&mut self.pseudo, &(i, PseudoElement::Placeholder)),
        }
    }

    /// The generated-box styles of `id`.
    pub(crate) fn pseudos(&self, id: NodeId) -> PseudoSet {
        let i = id;
        PseudoSet {
            before: self.pseudo.get(&(i, PseudoElement::Before)).cloned(),
            after: self.pseudo.get(&(i, PseudoElement::After)).cloned(),
            marker: self.pseudo.get(&(i, PseudoElement::Marker)).cloned(),
            details_content: self
                .pseudo
                .get(&(i, PseudoElement::DetailsContent))
                .cloned(),
            file_selector_button: self
                .pseudo
                .get(&(i, PseudoElement::FileSelectorButton))
                .cloned(),
            backdrop: self.pseudo.get(&(i, PseudoElement::Backdrop)).cloned(),
            first_letter: self.first_letter.get(&i).cloned(),
            selection: self.selection.get(&i).cloned(),
            target_text: self.target_text.get(&i).cloned(),
            highlights: self.highlights.get(&i).cloned(),
            placeholder: self.pseudo.get(&(i, PseudoElement::Placeholder)).cloned(),
        }
    }

    /// Whether `self` and `other` hold the same styles (element, pseudo-element, `::first-letter`
    /// and `::selection`) for every element in the tree of `doc`. For tests: the reference
    /// is a full [`compute_styles`].
    pub fn same_styles(&self, other: &StyledDocument, doc: &Document) -> bool {
        self.first_difference(other, doc).is_none()
    }

    /// The first element of `doc`, in tree order, whose styles differ between `self` and
    /// `other`, and what differs.
    pub fn first_difference(
        &self,
        other: &StyledDocument,
        doc: &Document,
    ) -> Option<(NodeId, &'static str, [String; 2])> {
        for el in doc.descendants(doc.root()) {
            if doc.element(el).is_none() {
                continue;
            }
            if self.get(el) != other.get(el) {
                let shown = [self, other].map(|s| format!("{:#?}", s.get(el)));
                return Some((el, "style", shown));
            }
            if self.pseudos(el) != other.pseudos(el) {
                let shown = [self, other].map(|s| format!("{:#?}", s.pseudos(el)));
                return Some((el, "pseudo-element styles", shown));
            }
            let first_line = |s: &StyledDocument| {
                [
                    None,
                    Some(PseudoElement::Before),
                    Some(PseudoElement::After),
                ]
                .map(|w| match w {
                    None => s.first_line.get(&el).cloned(),
                    Some(w) => s.first_line_pseudo.get(&(el, w)).cloned(),
                })
            };
            let [a, b] = [self, other].map(first_line);
            if a != b || self.has_first_line(el) != other.has_first_line(el) {
                return Some((el, "first-line styles", [a, b].map(|s| format!("{s:#?}"))));
            }
        }
        None
    }
}

/// A parsed stylesheet: rules in source order plus diagnostics for everything dropped. Cloning
/// one does not copy the rules.
#[derive(Clone, Debug)]
pub struct Stylesheet {
    content: std::sync::Arc<SheetContent>,
    /// The scoping root of a prelude-less `@scope`: the parent element of the `<style>` element
    /// the sheet came from. `None` (a sheet without an owner node) means the document element.
    pub(crate) scope_owner: Option<lode_dom::NodeId>,
    /// The shadow roots the sheet belongs to, with its place among the sheets of each (see
    /// [`Stylesheet::add_to_tree`]); empty for a sheet of the document.
    pub(crate) trees: Vec<(lode_dom::NodeId, u32)>,
}

impl Stylesheet {
    /// Whether the two are the same sheet, with the same (shared) content in the same place.
    #[must_use]
    pub fn is(&self, other: &Stylesheet) -> bool {
        std::sync::Arc::ptr_eq(&self.content, &other.content)
            && self.scope_owner == other.scope_owner
            && self.trees == other.trees
    }
    /// Whether the two have the same (shared) content, wherever they are.
    pub(crate) fn same_content(&self, other: &Stylesheet) -> bool {
        std::sync::Arc::ptr_eq(&self.content, &other.content)
    }
    /// The names of the valid `@property` rules in this sheet, in source order (including rules
    /// in `@media` blocks): what `CSS.registerProperty()` treats as already registered.
    pub fn property_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.properties.iter().map(|p| &*p.name)
    }
}

impl std::ops::Deref for Stylesheet {
    type Target = SheetContent;
    fn deref(&self) -> &SheetContent {
        &self.content
    }
}

/// What the text of a stylesheet parses to. It never changes, so that sheets can share it.
#[doc(hidden)]
#[derive(Debug)]
pub struct SheetContent {
    svg_presentation: Option<(std::sync::Arc<str>, Vec<MediaCondition>)>,
    pub(crate) origin: Origin,
    pub(crate) rules: Vec<parser::Rule>,
    /// The `@media` blocks of the sheet; rules refer to them by index.
    pub(crate) media: Vec<parser::MediaBlock>,
    /// The `@layer`s of the sheet in order of first appearance; rules refer to them by index.
    pub(crate) layers: Vec<parser::LayerNode>,
    /// Layer occurrences in source order (they establish the layer order).
    pub(crate) layer_events: Vec<parser::LayerEvent>,
    /// The `@scope` blocks of the sheet; style rules refer to them by index.
    pub(crate) scopes: Vec<parser::ScopeBlock>,
    /// The `@counter-style` rules in source order.
    pub(crate) counter_styles: Vec<counter_style::SheetCounterStyle>,
    /// The valid `@font-face` rules in source order.
    pub(crate) font_faces: Vec<font_face::SheetFontFace>,
    /// The valid `@position-try` rules in source order.
    pub(crate) position_tries: Vec<parser::SheetPositionTry>,
    /// The valid `@keyframes` rules in source order.
    pub(crate) keyframes: Vec<animation::Keyframes>,
    pages: Vec<PageRule>,
    palettes: Vec<FontPaletteValues>,
    /// The valid `@font-feature-values` rules in source order.
    feature_values: Vec<FontFeatureValues>,
    /// The valid `@property` rules in source order.
    pub(crate) properties: Vec<registered::SheetProperty>,
    /// Whether the source may use a container query length unit (see [`mentions_cq_units`]).
    pub(crate) cq_units: bool,
    /// The `@import` rules at the top, in order (see [`Stylesheet::imports`]).
    pub(crate) imports: Vec<ImportRule>,
    pub(crate) diagnostics: Vec<String>,
    /// [`Stylesheet::uses_pointer_state`], [`Stylesheet::uses_target_state`] and
    /// [`Stylesheet::has_starting_styles`], once asked.
    uses_state: OnceLock<(bool, bool, bool)>,
    /// See [`var_change`], once asked.
    mentions: OnceLock<var_change::Mentions>,
}

impl Stylesheet {
    /// Whether any rule can match differently when the pointer moves (`:hover` or `:active`
    /// somewhere in a selector). `@scope` blocks count as using it (their start selectors are
    /// not inspected). A page without such rules needs no restyle when the pointer moves.
    pub fn uses_pointer_state(&self) -> bool {
        self.uses_state().0
    }

    /// Whether any rule can match differently when the document's fragment target changes
    /// (`:target` or `:target-within` somewhere in a selector). `@scope` blocks count as using
    /// it (their start selectors are not inspected). A page without such rules needs no restyle
    /// when the fragment changes.
    pub fn uses_target_state(&self) -> bool {
        self.uses_state().1
    }

    /// Whether any rule is in an `@starting-style` block.
    pub fn has_starting_styles(&self) -> bool {
        self.uses_state().2
    }

    /// The custom properties that its rules mention.
    pub(crate) fn mentions(&self) -> &var_change::Mentions {
        self.mentions
            .get_or_init(|| var_change::Mentions::of(&self.content))
    }

    fn uses_state(&self) -> (bool, bool, bool) {
        *self.uses_state.get_or_init(|| {
            let selectors = || self.rules.iter().flat_map(|r| r.selectors.iter());
            let scoped = !self.scopes.is_empty();
            (
                scoped || selectors().any(|s| s.uses_pointer_state()),
                scoped || selectors().any(|s| s.uses_target_state()),
                self.rules.iter().any(|r| r.starting),
            )
        })
    }
}

impl Stylesheet {
    /// Makes the sheet one of the shadow root `root`: it then applies in that shadow tree (and
    /// others it is added to), not in the document. The sheets of a root apply in the order of
    /// `place`, those of one place in the order they are given to the cascade.
    pub fn add_to_tree(&mut self, root: lode_dom::NodeId, place: u32) {
        self.trees.push((root, place));
    }

    /// Whether the sheet belongs to the document, not to shadow trees.
    pub fn is_of_document(&self) -> bool {
        self.trees.is_empty()
    }

    /// Flat presentation rules made available only to the SVG rasterizer.
    pub fn svg_presentation(&self, viewport: Viewport) -> Option<&str> {
        let (source, gates) = self.svg_presentation.as_ref()?;
        gates
            .iter()
            .all(|gate| gate.matches(viewport))
            .then_some(source.as_ref())
    }
}

impl Default for Stylesheet {
    fn default() -> Self {
        Stylesheet::of(SheetContent {
            origin: Origin::Author,
            svg_presentation: None,
            rules: Vec::new(),
            media: Vec::new(),
            layers: Vec::new(),
            layer_events: Vec::new(),
            scopes: Vec::new(),
            counter_styles: Vec::new(),
            font_faces: Vec::new(),
            position_tries: Vec::new(),
            keyframes: Vec::new(),
            pages: Vec::new(),
            palettes: Vec::new(),
            feature_values: Vec::new(),
            properties: Vec::new(),
            cq_units: false,
            imports: Vec::new(),
            diagnostics: Vec::new(),
            uses_state: OnceLock::new(),
            mentions: OnceLock::new(),
        })
    }
}

impl Stylesheet {
    fn of(content: SheetContent) -> Self {
        Stylesheet::shared(std::sync::Arc::new(content))
    }

    fn shared(content: std::sync::Arc<SheetContent>) -> Self {
        Stylesheet {
            content,
            scope_owner: None,
            trees: Vec::new(),
        }
    }

    /// Human-readable notes about dropped rules, declarations and skipped at-rules.
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }
    pub fn origin(&self) -> Origin {
        self.origin
    }
    /// The `@import` rules found at the top of the sheet (before any other rule), in source
    /// order. The sheet itself does not load them: a loader parses each target with
    /// [`parse_stylesheet_gated`] and orders the sheets before this one in the cascade.
    pub fn imports(&self) -> &[ImportRule] {
        &self.imports
    }
    /// Place leading named layer statements before the imported sheets in
    /// cascade order. They have no rules, loads or new anonymous layer identities.
    pub fn import_layer_order(&self) -> Option<Self> {
        let (layers, events, media) = self.imports.first()?.prefix?;
        let mut marker = Self::default();
        let data = std::sync::Arc::get_mut(&mut marker.content)?;
        data.origin = self.origin;
        data.layers = self.layers[..layers].to_vec();
        data.layer_events = self.layer_events[..events].to_vec();
        data.media = self.media[..media].to_vec();
        Some(marker)
    }

    /// Whether each `@media` block applies at `viewport` (a block applies when its own query
    /// list and those of all enclosing blocks match). Parents precede their children, so one
    /// pass suffices. An `@container` block counts as applying when its enclosing blocks do:
    /// its own condition depends on the element and is checked by the cascade.
    pub(crate) fn active_media_with_env(&self, viewport: Viewport, env: &Environment) -> Vec<bool> {
        let mut active: Vec<bool> = Vec::with_capacity(self.media.len());
        for b in &self.media {
            let parent_ok = b
                .parent
                .is_none_or(|p| active.get(p).copied().unwrap_or(false));
            active.push(
                parent_ok
                    && match &b.cond {
                        parser::BlockCond::Media(l) => l.matches_with_env(viewport, env),
                        parser::BlockCond::Container(_) => true,
                    },
            );
        }
        active
    }
    /// Whether the sheet has any `@container` rule (documents without one never need a second
    /// style pass).
    pub fn has_container_queries(&self) -> bool {
        self.media
            .iter()
            .any(|b| matches!(b.cond, parser::BlockCond::Container(_)))
    }
    /// Whether an `@container` rule of the sheet has a `style()` query.
    pub(crate) fn has_style_queries(&self) -> bool {
        self.media
            .iter()
            .any(|b| matches!(&b.cond, parser::BlockCond::Container(q) if q.has_style))
    }
    /// Whether an `@container` rule of the sheet has a `scroll-state()` query.
    pub fn has_scroll_state_queries(&self) -> bool {
        self.media
            .iter()
            .any(|b| matches!(&b.cond, parser::BlockCond::Container(q) if q.has_scroll))
    }
    /// Whether a style can depend on the size of a container because of the sheet.
    pub(crate) fn asks_containers(&self) -> bool {
        self.cq_units || self.has_container_queries()
    }
    /// Whether all that the sheet does to the styles is that its rules match elements, that its
    /// keyframes have a name, and that its layers have an order (see [`restyle`]). `of_tree`: the
    /// sheet is of a shadow tree, of which everything is restyled.
    pub(crate) fn only_adds_rules(&self, of_tree: bool) -> bool {
        let SheetContent {
            // Read by the caller, for the SVG images of the page.
            svg_presentation: _,
            origin,
            rules,
            media: _,
            // Compared by the caller.
            layers: _,
            layer_events: _,
            scopes,
            counter_styles,
            // Loaded and laid out with by the caller.
            font_faces: _,
            position_tries,
            keyframes: _,
            // For printing.
            pages: _,
            palettes,
            feature_values,
            // Compared by the caller.
            properties: _,
            // Compared by the caller (see `Stylesheet::asks_containers`).
            cq_units: _,
            // Sheets of their own.
            imports: _,
            diagnostics: _,
            // Of the rules.
            uses_state: _,
            mentions: _,
        } = &*self.content;
        let plain = |s: &selector::Selector| {
            s.highlight_name.is_none() && (of_tree || s.crosses().is_none())
        };
        // Only those of the document count, but for `@position-try`, which its tree uses.
        let names_nothing = counter_styles.is_empty()
            && position_tries.is_empty()
            && palettes.is_empty()
            && feature_values.is_empty();
        *origin == Origin::Author
            && scopes.is_empty()
            && (of_tree || names_nothing)
            // The first styles of what comes later are all that `@starting-style` is for.
            && rules.iter().all(|r| r.selectors.iter().all(plain))
    }

    /// Whether the sheet's source may use a container query length unit (`cqw` ...).
    pub fn uses_cq_units(&self) -> bool {
        self.cq_units
    }
    /// Number of `@counter-style` rules that were kept.
    pub fn counter_style_count(&self) -> usize {
        self.counter_styles.len()
    }
    /// All parsed page rules in source order, including print-only rules.
    pub fn page_rules(&self) -> &[PageRule] {
        &self.pages
    }
    /// Page rules whose enclosing media conditions match the screen viewport.
    /// The screen renderer never applies them.
    pub fn matching_page_rules(&self, viewport: Viewport) -> Vec<&PageRule> {
        self.matching_page_rules_with_environment(viewport, &Environment::default())
    }
    /// Page rules whose enclosing media conditions match the supplied safe area.
    pub fn matching_page_rules_with_environment(
        &self,
        viewport: Viewport,
        env: &Environment,
    ) -> Vec<&PageRule> {
        let active = self.active_media_with_env(viewport, env);
        self.pages
            .iter()
            .filter(|r| {
                r.media
                    .is_none_or(|i| active.get(i).copied().unwrap_or(false))
            })
            .collect()
    }
    /// Palette rules whose enclosing conditions match the viewport.
    pub fn font_palette_values(&self, viewport: Viewport) -> Vec<&FontPaletteValues> {
        self.font_palette_values_with_environment(viewport, &Environment::default())
    }
    /// [`Stylesheet::font_palette_values`] with the environment variables `env` that `env()` in
    /// the media queries resolves against.
    pub fn font_palette_values_with_environment(
        &self,
        viewport: Viewport,
        env: &Environment,
    ) -> Vec<&FontPaletteValues> {
        if self.palettes.is_empty() {
            return Vec::new();
        }
        let active = self.active_media_with_env(viewport, env);
        self.palettes
            .iter()
            .filter(|r| {
                r.media
                    .is_none_or(|i| active.get(i).copied().unwrap_or(false))
            })
            .collect()
    }
    /// Number of valid `@font-face` rules that were kept (whether or not their `@media`
    /// condition currently matches).
    pub fn font_face_count(&self) -> usize {
        self.font_faces.len()
    }
    /// The `@font-face` rules that apply at `viewport` (those inside an `@media` block that does
    /// not match are left out), in source order.
    pub fn font_faces(&self, viewport: Viewport) -> Vec<&FontFaceRule> {
        self.font_faces_with_environment(viewport, &Environment::default())
    }
    /// [`Stylesheet::font_faces`] with the environment variables `env` that `env()` in the
    /// media queries resolves against.
    pub fn font_faces_with_environment(
        &self,
        viewport: Viewport,
        env: &Environment,
    ) -> Vec<&FontFaceRule> {
        if self.font_faces.is_empty() {
            return Vec::new();
        }
        let active = self.active_media_with_env(viewport, env);
        self.font_faces
            .iter()
            .filter(|f| {
                f.media
                    .is_none_or(|m| active.get(m).copied().unwrap_or(false))
            })
            .map(|f| &f.rule)
            .collect()
    }
    /// Number of valid `@font-feature-values` rules that were kept (whether or not their
    /// `@media` condition currently matches).
    pub fn font_feature_values_count(&self) -> usize {
        self.feature_values.len()
    }
    /// `@font-feature-values` rules whose enclosing conditions match the viewport, in source
    /// order.
    pub fn font_feature_values(&self, viewport: Viewport) -> Vec<&FontFeatureValues> {
        self.font_feature_values_with_environment(viewport, &Environment::default())
    }
    /// [`Stylesheet::font_feature_values`] with the environment variables `env` that `env()` in
    /// the media queries resolves against.
    pub fn font_feature_values_with_environment(
        &self,
        viewport: Viewport,
        env: &Environment,
    ) -> Vec<&FontFeatureValues> {
        if self.feature_values.is_empty() {
            return Vec::new();
        }
        let active = self.active_media_with_env(viewport, env);
        self.feature_values
            .iter()
            .filter(|r| {
                r.media
                    .is_none_or(|i| active.get(i).copied().unwrap_or(false))
            })
            .collect()
    }
    /// Number of valid `@property` rules that were kept.
    pub fn property_rule_count(&self) -> usize {
        self.properties.len()
    }
    /// Number of style rules that were kept (including those inside `@media`, whether or not
    /// their query currently matches).
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }
    /// Number of valid `@position-try` rules that were kept.
    pub fn position_try_rule_count(&self) -> usize {
        self.position_tries.len()
    }
}

/// Declarations parsed from a declaration list (e.g. a `style` attribute value).
#[derive(Clone, Debug, Default)]
pub struct DeclarationBlock {
    /// Declarations in source order: longhands (shorthands already expanded; a shorthand
    /// containing `var()` gives one pending declaration per longhand) and custom properties.
    pub declarations: Vec<Declaration>,
    pub diagnostics: Vec<String>,
}

/// Parses a declaration list such as the value of a `style` attribute.
pub fn parse_declaration_list(source: &str) -> DeclarationBlock {
    let mut diagnostics = Vec::new();
    let mut declarations =
        parser::parse_declarations(&tokenizer::tokenize(source), &mut diagnostics);
    declarations.retain(|d| !d.quirk);
    DeclarationBlock {
        declarations,
        diagnostics,
    }
}

/// A media query list that gates a whole stylesheet (`<link media>`, `@import ... <media>`),
/// evaluated like an `@media` prelude against the viewport at every style computation.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaCondition(pub(crate) media::MediaQueryList);

impl MediaCondition {
    /// Serialize a MediaList in input order. Invalid items become "not all".
    /// None signals the same list or token cap as the style parser.
    pub fn cssom_queries(text: &str) -> Option<Vec<String>> {
        media::cssom_queries(text)
    }

    /// Parses a media query list such as `screen and (min-width: 600px)`. Malformed queries
    /// never match (`not all`), as in `@media`; a list over the query caps never matches. The
    /// empty text matches everything.
    pub fn parse(text: &str) -> MediaCondition {
        MediaCondition(
            media::parse_media_query_list(&tokenizer::tokenize(text))
                .unwrap_or_else(|_| media::MediaQueryList::never()),
        )
    }

    /// Evaluate media types for the script print lifecycle without affecting screen styles.
    pub fn parse_print(text: &str) -> Self {
        Self(
            media::parse_list_for(&tokenizer::tokenize(text), "print")
                .unwrap_or_else(|_| media::MediaQueryList::never()),
        )
    }

    /// Whether the list matches `viewport` (the empty list matches). Evaluated like an `@media`
    /// prelude; used for `<source media>` of `<picture>`. `env()` in the values resolves
    /// against the default environment; use [`MediaCondition::matches_with_environment`] for
    /// the embedder's insets.
    pub fn matches(&self, viewport: Viewport) -> bool {
        self.0.matches(viewport)
    }

    /// [`MediaCondition::matches`] with the environment variables `env` that `env()` in the
    /// query values resolves against.
    pub fn matches_with_environment(&self, viewport: Viewport, env: &Environment) -> bool {
        self.0.matches_with_env(viewport, env)
    }
}

pub use parser::{ImportLayer, ImportRule, ImportText, MAX_IMPORTS_PER_SHEET, import_fields};

/// Parses CSS source. Never fails: invalid rules/declarations are dropped
/// per CSS error recovery and recorded as diagnostics.
///
/// `@media` rules (see the `media` module for the supported subset) are kept and evaluated
/// by [`compute_styles_with_viewport`]. `@import` rules before all other rules are recorded
/// ([`Stylesheet::imports`]) but not loaded; `@font-face` rules are kept ([`Stylesheet::font_faces`]); other
/// at-rules are consumed correctly but skipped.
pub fn parse_stylesheet(source: &str, origin: Origin) -> Stylesheet {
    parse_stylesheet_gated(source, origin, &[])
}

/// [`parse_stylesheet`] for a sheet that applies only while every condition of `gates` matches
/// (the sheet behaves as if wrapped in one `@media` block per gate).
pub fn parse_stylesheet_gated(
    source: &str,
    origin: Origin,
    gates: &[MediaCondition],
) -> Stylesheet {
    parse_stylesheet_with_base(source, origin, gates, None)
}

/// [`parse_stylesheet_gated`] that resolves every `url()` of the sheet against `base` while
/// parsing, so [`ComputedStyle::background_urls`] holds absolute URLs for it. `base` is the
/// sheet's own URL for an external sheet and the document base URL for a `<style>` element. The
/// `@import` hrefs written as strings are left as written (the loader resolves them against
/// the sheet's URL). With `None` URLs stay as written. A `url()` that only appears after
/// `var()` substitution is not resolved here.
pub fn parse_stylesheet_with_base(
    source: &str,
    origin: Origin,
    gates: &[MediaCondition],
    base: Option<&url::Url>,
) -> Stylesheet {
    parse_stylesheet_with_base_and_layer(source, origin, gates, base, None)
}

/// [`parse_stylesheet_with_base`] for an `@import` sheet that its import rule places in a
/// cascade layer (CSS Cascade 5 §2.3): `layer` is the `layer` or `layer(<name>)` of the import
/// (`ImportRule::layer`). All the sheet's top-level rules and its own `@layer` blocks then sit
/// inside that layer; `ImportLayer::Anonymous` creates a new anonymous layer for this call and
/// `ImportLayer::Named` joins the named chain (created if it does not exist yet). `None` parses
/// the sheet unlayered.
pub fn parse_stylesheet_with_base_and_layer(
    source: &str,
    origin: Origin,
    gates: &[MediaCondition],
    base: Option<&url::Url>,
    layer: Option<&ImportLayer>,
) -> Stylesheet {
    let mut diagnostics = Vec::new();
    let parsed = parser::parse_rules(source, &mut diagnostics, gates, base, layer);
    Stylesheet::of(SheetContent {
        origin,
        svg_presentation: (origin == Origin::Author
            && source.len() <= 65536
            && !source.contains('@')
            && ["svg", "fill", "stroke", "transform"]
                .iter()
                .any(|k| source.contains(k)))
        .then(|| (std::sync::Arc::from(source), gates.to_vec())),
        rules: parsed.rules,
        media: parsed.media,
        layers: parsed.layers,
        layer_events: parsed.layer_events,
        scopes: parsed.scopes,
        counter_styles: parsed.counter_styles,
        font_faces: parsed.font_faces,
        position_tries: parsed.position_tries,
        keyframes: parsed.keyframes,
        pages: parsed.pages,
        palettes: parsed.palettes,
        feature_values: parsed.feature_values,
        properties: parsed.properties,
        cq_units: mentions_cq_units(source),
        imports: parsed.imports,
        diagnostics,
        uses_state: OnceLock::new(),
        mentions: OnceLock::new(),
    })
}

/// Whether `text` contains `cq` (ASCII case-insensitive): a cheap, conservative test for the
/// container query length units (`cqw`, `cqh`, `cqi`, `cqb`, `cqmin`, `cqmax`). A false
/// positive only costs a restyle pass when the document also has query containers.
pub(crate) fn mentions_cq_units(text: &str) -> bool {
    text.as_bytes()
        .windows(2)
        .any(|w| w[0].eq_ignore_ascii_case(&b'c') && w[1].eq_ignore_ascii_case(&b'q'))
}

/// Whether styling `doc` with `sheets` depends on the sizes of query containers, so that a
/// first style and layout pass has to be followed by one that knows them: an `@container` rule
/// or a container query length unit in a sheet or in a `style` attribute. A document for which
/// this is false is styled exactly once.
pub fn needs_container_pass(doc: &Document, sheets: &[&Stylesheet]) -> bool {
    sheets
        .iter()
        .any(|s| s.has_container_queries() || s.uses_cq_units())
        || style_attrs_use_cq_units(doc)
}

fn style_attrs_use_cq_units(doc: &Document) -> bool {
    doc.styles_may_use_cq_units()
        && doc.descendants(doc.root()).any(|n| {
            doc.element(n)
                .and_then(|e| e.attr("style"))
                .is_some_and(mentions_cq_units)
        })
}

/// The built-in user-agent stylesheet (display of HTML elements, default margins, headings, ...).
pub fn user_agent_stylesheet() -> &'static Stylesheet {
    static UA: OnceLock<Stylesheet> = OnceLock::new();
    UA.get_or_init(|| parse_stylesheet(ua::UA_CSS, Origin::UserAgent))
}

/// Author stylesheets from the document's `<style>` elements, in tree order.
/// `<style>` elements inside template contents are inert and are skipped; those inside a shadow
/// tree belong to it (see [`Stylesheet::add_to_tree`]).
///
/// `<link>` elements contribute nothing here; see [`author_stylesheets_with`].
pub fn author_stylesheets(doc: &Document) -> Vec<Stylesheet> {
    author_stylesheets_with(doc, |_| Vec::new())
}

/// [`author_stylesheets`] that also visits the `<link>` elements (outside template contents) in
/// tree order, interleaved with the `<style>` elements: `link` gets each `<link>` node and
/// returns the sheets it contributes at that position (none for a link that is not a usable
/// stylesheet). It is the loader's job to check `rel`, `media` and the rest.
pub fn author_stylesheets_with(
    doc: &Document,
    link: impl FnMut(NodeId) -> Vec<Stylesheet>,
) -> Vec<Stylesheet> {
    author_stylesheets_with_base(doc, None, link, |_| Vec::new())
}

/// [`author_stylesheets_with`] where the `url()`s of `<style>` elements resolve against `base`
/// (the document base URL, see [`parse_stylesheet_with_base`]) and `style_imports` gets each
/// parsed `<style>` sheet and returns the sheets its `@import` rules load; they are placed
/// before the `<style>` sheet itself, as for a linked sheet.
pub fn author_stylesheets_with_base(
    doc: &Document,
    base: Option<&url::Url>,
    link: impl FnMut(NodeId) -> Vec<Stylesheet>,
    style_imports: impl FnMut(&Stylesheet) -> Vec<Stylesheet>,
) -> Vec<Stylesheet> {
    let known = KnownSheets::default();
    author_stylesheets_gated(doc, base, link, style_imports, |_| true, &known)
}

/// [`author_stylesheets_with_base`] where `style_allowed` decides for each `<style>` element
/// whether its sheet (and its `@import`s) is used at all (a Content Security Policy that forbids
/// inline styles, see `lode_net::csp`). `known` are the sheets parsed before.
pub fn author_stylesheets_gated(
    doc: &Document,
    base: Option<&url::Url>,
    mut link: impl FnMut(NodeId) -> Vec<Stylesheet>,
    mut style_imports: impl FnMut(&Stylesheet) -> Vec<Stylesheet>,
    mut style_allowed: impl FnMut(NodeId) -> bool,
    known: &KnownSheets,
) -> Vec<Stylesheet> {
    let mut out: Vec<Stylesheet> = Vec::new();
    // The components of a page repeat the same `<style>` in every shadow tree: it is parsed and
    // indexed once. `place` keeps the order within each tree.
    let mut repeated: HashMap<(String, Option<String>), usize> = HashMap::new();
    let mut place = 0;
    for n in doc.descendants(doc.root()) {
        if !(doc.is_element(n, "style") || doc.is_element(n, "link")) || doc.in_template_contents(n)
        {
            continue;
        }
        let from = out.len();
        let tree = doc.containing_shadow_root(n);
        if doc.is_element(n, "style") {
            let element = doc.element(n);
            if !style_allowed(n) || element.is_some_and(|e| e.attr("disabled").is_some()) {
                continue;
            }
            let media = element
                .and_then(|e| e.attr("media"))
                .filter(|m| !m.trim().is_empty());
            let text = doc.style_sheet_text(n);
            let key = tree.map(|root| (root, (text.clone(), media.map(String::from))));
            if let Some((root, key)) = &key
                && let Some(&same) = repeated.get(key)
            {
                place += 1;
                out[same].add_to_tree(*root, place);
                continue;
            }
            let mut sheet = known.parse(
                &text,
                media.map(MediaCondition::parse).as_slice(),
                base,
                None,
            );
            out.extend(style_imports(&sheet));
            // A prelude-less `@scope` is rooted at the parent element of its `<style>`.
            sheet.scope_owner = doc.node(n).parent().filter(|&p| doc.element(p).is_some());
            if let Some((_, key)) = key
                && sheet.imports.is_empty()
                && sheet.scopes.is_empty()
            {
                repeated.insert(key, out.len());
            }
            out.push(sheet);
        } else if doc.is_element(n, "link") {
            out.extend(link(n));
        }
        if let Some(root) = tree {
            place += 1;
            for sheet in &mut out[from..] {
                sheet.add_to_tree(root, place);
            }
        }
    }
    out
}

/// Runs selector matching, the cascade (including `style` attributes) and
/// inheritance for every element in the tree. `sheets` normally is
/// `[user_agent_stylesheet(), author sheets...]`.
///
/// Viewport units (`vw`, `vh`, `vmin`, `vmax`) and `@media` queries are evaluated against
/// [`Viewport::default`]; use [`compute_styles_with_viewport`] to pass the real size (and
/// recompute when it changes).
pub fn compute_styles(doc: &Document, sheets: &[&Stylesheet]) -> StyledDocument {
    cascade::run(
        doc,
        sheets,
        Viewport::default(),
        &ContainerSizes::default(),
        &NoFontMetrics,
        Environment::default(),
    )
}

/// [`compute_styles`] with the viewport that `vw`, `vh`, `vmin`, `vmax` and `@media` queries
/// evaluate against.
pub fn compute_styles_with_viewport(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
) -> StyledDocument {
    cascade::run(
        doc,
        sheets,
        viewport,
        &ContainerSizes::default(),
        &NoFontMetrics,
        Environment::default(),
    )
}

/// [`compute_styles_with_viewport`] that also evaluates `@container` rules against `containers`,
/// the content-box sizes of the query containers from a previous layout. An element whose
/// nearest matching container has no recorded size (including every element in the first pass,
/// with empty `containers`) matches no `@container` rule. The caller lays out, records the
/// container sizes and calls this again until they stop changing (see `lodestone`).
pub fn compute_styles_with_containers(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
) -> StyledDocument {
    cascade::run(
        doc,
        sheets,
        viewport,
        containers,
        &NoFontMetrics,
        Environment::default(),
    )
}

/// [`compute_styles_with_containers`] resolving the `ch` and `ex` units of every element
/// against the first available face of its `font-family` as `fonts` reports it (CSS Values 4
/// §6.1.1), so a web font's own x-height and `0` advance apply. Media queries and container
/// queries keep the initial font. `fonts` answering `None` keeps the bundled-face constants of
/// [`font_unit_ratios`].
pub fn compute_styles_with_fonts(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
    fonts: &dyn FontMetricsSource,
) -> StyledDocument {
    cascade::run(
        doc,
        sheets,
        viewport,
        containers,
        fonts,
        Environment::default(),
    )
}

/// [`compute_styles_with_fonts`] with the animated values of running transitions applied on top
/// of the cascade (see [`Transitions`]). `env()` in values and media queries resolves against
/// the default environment; use [`compute_styles_with_environment`] for the embedder's insets.
pub fn compute_styles_animated(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
    fonts: &dyn FontMetricsSource,
    anim: &Overrides,
) -> StyledDocument {
    cascade::run_animated(
        doc,
        sheets,
        viewport,
        containers,
        fonts,
        anim,
        Environment::default(),
        None,
    )
}

/// [`compute_styles_animated`] with the environment variables `environment` that `env()` in
/// values and media queries resolves against (CSS Environment Variables: the embedder's
/// `safe-area-inset-*` and `safe-area-max-inset-*`).
pub fn compute_styles_with_environment(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
    fonts: &dyn FontMetricsSource,
    anim: &Overrides,
    environment: &Environment,
) -> StyledDocument {
    let env = *environment;
    cascade::run_animated(doc, sheets, viewport, containers, fonts, anim, env, None)
}

/// [`compute_styles_with_environment`] for a document that has styles from `before`. The result
/// does not depend on them, but what they were computed with is there already.
#[allow(clippy::too_many_arguments)]
pub fn compute_styles_again(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
    fonts: &dyn FontMetricsSource,
    anim: &Overrides,
    environment: &Environment,
    before: &StyledDocument,
) -> StyledDocument {
    let (env, before) = (*environment, Some(before));
    cascade::run_animated(doc, sheets, viewport, containers, fonts, anim, env, before)
}

/// [`compute_styles_with_fonts`] without style sharing (an element taking a copy of an earlier
/// element's computed style when every input of its cascade is the same). The results are the
/// same; this exists for the tests that check that.
#[doc(hidden)]
pub fn compute_styles_unshared(
    doc: &Document,
    sheets: &[&Stylesheet],
    viewport: Viewport,
    containers: &ContainerSizes,
    fonts: &dyn FontMetricsSource,
) -> StyledDocument {
    cascade::run_unshared(
        doc,
        sheets,
        viewport,
        containers,
        fonts,
        Environment::default(),
    )
}

/// How far below a whole number of device pixels a line width may fall, from float error, and
/// still count as that number (see [`snap_line_width`]).
const LINE_WIDTH_SNAP_SLACK: f32 = 1e-3;

/// `width`, a line width in CSS px, snapped as a line width (CSS Values 4 §"snap a length as a
/// line width"): a width above zero but under one device pixel becomes one device pixel, so a
/// border that paints never disappears, and a wider width rounds down to whole device pixels.
/// CSS Backgrounds 3 §3.3 makes this the computed value of `border-width`, so layout and paint
/// allocate and draw the same widths. `scale` is the device pixel ratio (device pixels per CSS
/// px); a non-finite or non-positive one counts as 1, as the `resolution` media feature
/// measures it. A width that is a whole number of device pixels up to float error (0.7px at ten
/// device pixels per px is 6.9999995) stays that number, so snapping again changes nothing.
///
/// A non-finite or non-positive width is left alone; the cascade only passes finite widths.
pub fn snap_line_width(width: f32, scale: f32) -> f32 {
    if width.is_nan() || width <= 0.0 {
        return width;
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let device = width * scale;
    if device.is_finite() {
        (device + LINE_WIDTH_SNAP_SLACK).floor().max(1.0) / scale
    } else {
        width
    }
}

/// Where the cascade gets the metrics behind `ch` and `ex` (this crate has no font code; the
/// embedder implements this on its text system).
pub trait FontMetricsSource {
    /// Absolute percentages, relative to the unscripted size, at depths 1 and 2.
    fn math_script_percentages(&self, _parent: &ComputedStyle) -> Option<(u8, u8)> {
        None
    }
    /// Whether the selected face advertises a substitution in its OpenType feature list.
    fn has_substitution(&self, _style: &ComputedStyle, _tag: [u8; 4]) -> bool {
        false
    }

    /// The height in px of a line of the style's first available face with `line-height: normal`.
    fn normal_line_height(&self, style: &ComputedStyle) -> f32 {
        style.font_size * 1.149
    }

    /// Reference fraction for `font-size-adjust: from-font`. Embedders with
    /// outlines override the cap height and ideographic fallback estimates.
    fn aspect_ratio(&self, style: &ComputedStyle, metric: FontAspect) -> f32 {
        match metric {
            FontAspect::CapHeight => 0.7,
            FontAspect::IcWidth | FontAspect::IcHeight => 1.,
            _ => {
                let ratios = self
                    .unit_ratios(style)
                    .unwrap_or_else(|| font_unit_ratios(style.font_family, style.font_weight));
                if metric == FontAspect::ExHeight {
                    ratios.ex
                } else {
                    ratios.ch
                }
            }
        }
    }
    /// `ch` (advance of "0") and `ex` (x-height) as parts of the font size, for the face the
    /// text system picks for these named families (before the first generic keyword), the
    /// generic family, weight, style and optical size of `style`. `None` when it has no better answer than the bundled
    /// constants of [`font_unit_ratios`]. Called for every element: implementations cache.
    fn unit_ratios(&self, style: &ComputedStyle) -> Option<FontUnitRatios>;
}

/// The [`FontMetricsSource`] that knows nothing: the bundled-face constants apply.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoFontMetrics;

impl FontMetricsSource for NoFontMetrics {
    fn unit_ratios(&self, _: &ComputedStyle) -> Option<FontUnitRatios> {
        None
    }
}

/// The size in CSS px that viewport units resolve against. Non-finite or negative components
/// count as 0. `device_pixel_ratio` (device pixels per CSS px, 1 by default) is what the
/// `resolution` media feature measures; a non-finite or non-positive value counts as 1.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub device_pixel_ratio: f32,
}

impl Default for Viewport {
    /// 800 x 600, the default size of a Lodestone view.
    fn default() -> Self {
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        }
    }
}

pub use canvas_font::{CanvasFont, canvas_font};

/// Canvas uses the same colour grammar as CSS declarations.
pub fn canvas_color(text: &str) -> Option<Color> {
    if text.len() > 1024 {
        return None;
    }
    // As for a declaration, whose value comes without its white space.
    let toks = sizes::without_ws(&tokenizer::tokenize(text));
    values::parse_single_color(&toks).map(|c| c.resolve(Color::BLACK, false))
}

/// Parse the Canvas 2D filter state with the same bounded grammar as CSS.
/// No URL filters or external resources.
pub fn canvas_filter(text: &str, font_size: f32) -> Option<Vec<FilterFunction>> {
    use crate::cascade::{Resolved, resolve_calc};
    use crate::filter::SpecFilter;
    use crate::values::{Ctx, Lp};
    if text.len() > 1024 {
        return None;
    }
    let ctx = Ctx::new(font_size.clamp(1., 4096.), 16., Viewport::default());
    let px = |v: &Lp| match v {
        Lp::Len(l) => l.resolve(&ctx),
        Lp::Percent(_) => 0.,
        Lp::Calc(c) => match resolve_calc(c, &ctx) {
            Resolved::Px(x) => x,
            Resolved::Percent(_) => 0.,
            Resolved::Calc(c) => c.resolve(0.),
        },
    };
    Some(
        filter::parse_filter(&sizes::without_ws(&tokenizer::tokenize(text)))?
            .iter()
            .map(|f| match f {
                SpecFilter::Plain(f) => *f,
                SpecFilter::Amount { kind, max, value } => {
                    kind.make(value.resolve(&ctx).clamp(0.0, *max))
                }
                SpecFilter::Blur(b) => FilterFunction::Blur(px(b).max(0.)),
                SpecFilter::DropShadow { color, x, y, blur } => FilterFunction::DropShadow {
                    offset_x: px(x),
                    offset_y: px(y),
                    blur: px(blur).max(0.),
                    color: Some(color.resolve(Color::BLACK, false)),
                },
            })
            .collect(),
    )
}

/// Validated @property descriptors for CSSOM. Validation is the stylesheet parser's,
/// including initial-value independence and the supported syntax grammar.
pub fn property_descriptors(
    name: &str,
    body: &str,
) -> Option<(String, String, bool, Option<String>)> {
    use tokenizer::Token;
    let tokens = tokenizer::tokenize(body);
    let (name, reg) =
        registered::parse_property_rule(&tokenizer::tokenize(name), &tokens, &mut Vec::new())?;
    let mut syntax = None;
    let mut initial = None;
    let mut i = 0;
    while i < tokens.len() {
        let end = parser::find_semicolon(&tokens, i);
        let decl = custom::trim_whitespace(&tokens[i..end]);
        i = end + 1;
        if let Some((Token::Ident(key), rest)) = decl.split_first()
            && let Some((Token::Colon, value)) = custom::trim_whitespace(rest).split_first()
        {
            let v = custom::trim_whitespace(value);
            if key.eq_ignore_ascii_case("syntax")
                && let [Token::String(s)] = v
            {
                syntax = Some(s.clone())
            }
            if key.eq_ignore_ascii_case("initial-value") {
                initial = Some(computed_value::tokens_text(v))
            }
        }
    }
    Some((name.to_string(), syntax?, reg.inherits, initial))
}
