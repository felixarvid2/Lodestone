//! Supported properties, their specified values, and declaration value parsing
//! (including shorthand expansion).

use std::collections::HashMap;
use std::sync::Arc;

use crate::background::{self, SpecBgSize};
use crate::border_image::{self, SpecOutset, SpecSlice, SpecWidth};
use crate::calc::SCalc;
use crate::clip_path::{SpecClipPath, SpecShapeOutside, parse_clip_path, parse_shape_outside};
use crate::counter_style::{parse_list_style_type, parse_list_style_type_token};
use crate::custom::{CustomValue, PendingValue};
use crate::filter::{SpecFilter, parse_backdrop_filter, parse_filter};
use crate::gradient::{SpecAxis, SpecPoint, split_commas};
use crate::individual::{self, SpecTranslate};
use crate::mask;
use crate::mask_border;
use crate::object_view_box::{SpecViewBox, parse_view_box};
use crate::parser::skip_block;
use crate::tokenizer::Token;
use crate::transform::{SpecFn, parse_perspective_origin, parse_transform, parse_transform_origin};
use crate::values::{
    ColorValue, Length, Lp, Lpa, SpecNumber, components, finite, parse_calc_lp, parse_color,
    parse_length, parse_length_only, parse_lp, parse_lpa, parse_number_percent_spec,
    parse_single_color,
};
use crate::{
    AlignContent, AlignItems, BackgroundAttachment, BackgroundBox, BackgroundRepeat, BlendMode,
    BorderCollapse, BorderStyle, BoxSizing, BreakBetween, BreakInside, CaptionSide, Clear, Cursor,
    Direction, Display, EmptyCells, FieldSizing, FlexDirection, FlexWrap, Float,
    FontFeatureSetting, FontKerning, FontOpticalSizing, FontStyle, FontVariantAlternates,
    FontVariantCaps, FontVariantEastAsian, FontVariantEmoji, FontVariantLigatures,
    FontVariantNumeric, FontVariantPosition, FontVariationSetting, GenericFamily, GridAutoFlow,
    GridLine, GridTemplateAreas, Hyphens, JustifyContent, LineBreak, ListStylePosition,
    ListStyleType, MAX_GRID_AREAS, MAX_GRID_AUTO_TRACKS, MAX_GRID_LINE, MAX_GRID_LINE_NAMES,
    MAX_GRID_SPAN, MAX_GRID_TEMPLATE_TRACKS, MAX_TEXT_OVERFLOW_BYTES, NamedArea, Overflow,
    OverflowClipBox, OverflowWrap, PointerEvents, Position, ScrollbarGutter, ScrollbarWidth,
    TableLayout, TextAlign, TextAlignLast, TextAutospace, TextCombineUpright, TextDecorationLine,
    TextDecorationStyle, TextJustify, TextOrientation, TextOverflow, TextOverflowSide,
    TextSpacingTrim, TextTransform, TextTransformExtra, TextWrapMode, TextWrapStyle, UnicodeBidi,
    UserSelect, VerticalAlign, Visibility, WhiteSpace, WhiteSpaceCollapse, WhiteSpaceTrim,
    WordBreak, WritingMode,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

pub(crate) const SIDES: [Side; 4] = [Side::Top, Side::Right, Side::Bottom, Side::Left];

/// Longhand properties, one per cascade slot.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Prop {
    Display,
    Color,
    BackgroundColor,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    OutlineWidth,
    OutlineStyle,
    OutlineColor,
    OutlineOffset,
    ColumnCount,
    ColumnWidth,
    ColumnRuleWidth,
    ColumnRuleStyle,
    ColumnRuleColor,
    RowRuleWidth,
    RowRuleStyle,
    RowRuleColor,
    ColumnFill,
    ColumnSpan,
    BreakBefore,
    BreakAfter,
    BreakInside,
    Width,
    Height,
    MinWidth,
    MaxWidth,
    MinHeight,
    MaxHeight,
    BoxSizing,
    FieldSizing,
    BoxDecorationBreak,
    FontSize,
    FontWeight,
    FontStyle,
    FontFamily,
    LineHeight,
    TextAlign,
    TextAlignLast,
    TextJustify,
    TextCombineUpright,
    TextAutospace,
    TextSpacingTrim,
    WhiteSpaceCollapse,
    WhiteSpaceTrim,
    TextWrapMode,
    TextWrapStyle,
    TextBoxTrim,
    TextBoxEdge,
    LineFitEdge,
    LineClamp,
    WebkitBox,
    WebkitBoxOrient,
    WebkitBoxAlign,
    WebkitBoxPack,
    WebkitBoxDirection,
    WebkitBoxFlex,
    ListStyleType,
    ListStyleImage,
    ListStylePosition,
    TextDecorationLine,
    TextDecorationColor,
    TextDecorationStyle,
    TextDecorationThickness,
    TextDecorationSkipInk,
    HangingPunctuation,
    InitialLetter,
    Opacity,
    BorderTopLeftRadius,
    BorderTopRightRadius,
    BorderBottomRightRadius,
    BorderBottomLeftRadius,
    Position,
    Float,
    Clear,
    ZIndex,
    Top,
    Right,
    Bottom,
    Left,
    OverflowX,
    OverflowAnchor,
    OverflowClipMargin,
    OverflowY,
    TextTransform,
    FontPalette,
    FontVariantCaps,
    FontVariantAlternates,
    FontVariantLigatures,
    FontVariantNumeric,
    FontVariantEastAsian,
    FontVariantPosition,
    FontVariantEmoji,
    FontFeatureSettings,
    FontKerning,
    FontStretch,
    FontOpticalSizing,
    FontVariationSettings,
    FontSizeAdjust,
    FontSynthesisWeight,
    FontSynthesisStyle,
    FontSynthesisSmallCaps,
    FontSynthesisPosition,
    LetterSpacing,
    WordSpacing,
    TabSize,
    TextIndent,
    Visibility,
    TouchAction,
    ScrollBehavior,
    PointerEvents,
    Cursor,
    UserSelect,
    BoxShadow,
    WordBreak,
    OverflowWrap,
    LineBreak,
    Hyphens,
    BackgroundImage,
    VerticalAlign,
    Content,
    FlexDirection,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    FlexWrap,
    AlignContent,
    RowGap,
    ColumnGap,
    Order,
    JustifyContent,
    AlignItems,
    AlignSelf,
    GridTemplateColumns,
    GridTemplateRows,
    GridTemplateAreas,
    GridAutoColumns,
    GridAutoRows,
    GridAutoFlow,
    GridLanesDirection,
    FitTolerance,
    GridColumnStart,
    GridColumnEnd,
    GridRowStart,
    GridRowEnd,
    JustifyItems,
    JustifySelf,
    Transform,
    Translate,
    Rotate,
    Scale,
    TransformOrigin,
    TextOverflow,
    ScrollbarWidth,
    ScrollbarGutter,
    ScrollbarColor,
    TextShadow,
    BorderSpacing,
    BorderCollapse,
    CaptionSide,
    Contain,
    ContentVisibility,
    ContainIntrinsicWidth,
    ContainIntrinsicHeight,
    TableLayout,
    EmptyCells,
    CounterReset,
    CounterIncrement,
    CounterSet,
    Quotes,
    BackgroundSize,
    BackgroundRepeat,
    BackgroundOrigin,
    BackgroundClip,
    BackgroundAttachment,
    BackgroundBlendMode,
    BackgroundPositionX,
    BackgroundPositionY,
    Filter,
    BackdropFilter,
    MixBlendMode,
    Isolation,
    BackfaceVisibility,
    TransformStyle,
    AspectRatio,
    ClipPath,
    Clip,
    ShapeOutside,
    ShapeImageThreshold,
    ShapeMargin,
    TextUnderlineOffset,
    TextUnderlinePosition,
    TextEmphasisStyle,
    TextEmphasisColor,
    TextEmphasisPosition,
    MaskImage,
    MaskMode,
    MaskRepeat,
    MaskPosition,
    MaskSize,
    MaskOrigin,
    MaskClip,
    MaskComposite,
    MaskBorderSource,
    MaskBorderSlice,
    MaskBorderWidth,
    MaskBorderOutset,
    MaskBorderRepeat,
    MaskBorderMode,
    BorderImageSource,
    BorderImageSlice,
    BorderImageWidth,
    BorderImageOutset,
    BorderImageRepeat,
    ContainerType,
    ContainerName,
    Direction,
    UnicodeBidi,
    WritingMode,
    TextOrientation,
    ObjectFit,
    ObjectPosition,
    ObjectViewBox,
    ImageRendering,
    ImageOrientation,
    ScrollMarginTop,
    ScrollMarginRight,
    ScrollMarginBottom,
    ScrollMarginLeft,
    ScrollPaddingTop,
    ScrollPaddingRight,
    ScrollPaddingBottom,
    ScrollPaddingLeft,
    AccentColor,
    CaretColor,
    Appearance,
    AnimationName,
    AnimationDuration,
    AnimationTimingFunction,
    AnimationDelay,
    AnimationIterationCount,
    AnimationDirection,
    AnimationFillMode,
    AnimationPlayState,
    TransitionProperty,
    TransitionDuration,
    TransitionTimingFunction,
    TransitionDelay,
    TransitionBehavior,
    ColorScheme,
    ScrollSnapType,
    ScrollSnapAlign,
    ScrollSnapStop,
    OverscrollBehaviorX,
    OverscrollBehaviorY,
    AnchorName,
    PositionAnchor,
    AnchorScope,
    PositionArea,
    PositionTryFallbacks,
    PositionTryOrder,
    InterpolateSize,
    WebkitTextStrokeWidth,
    WebkitTextStrokeColor,
    WebkitTextFillColor,
    PaintOrder,
    Perspective,
    PerspectiveOrigin,
    Zoom,
    WillChange,
    /// `baseline-source` (CSS Inline Layout 3 §4.2.1).
    BaselineSource,
    /// `alignment-baseline` (CSS Inline Layout 3 §4.2.2).
    AlignmentBaseline,
    /// `dominant-baseline` (CSS Inline Layout 3 §4.1).
    DominantBaseline,
    RubyPosition,
    RubyAlign,
    Orphans,
    Widows,
    AnimationComposition,
    AnimationTimeline,
    AnimationRangeStart,
    AnimationRangeEnd,
    ScrollTimelineName,
    ScrollTimelineAxis,
    TimelineScope,
    ViewTimelineName,
    ViewTimelineAxis,
    ViewTimelineInset,
    /// `math-depth` (MathML Core §4.5).
    MathDepth,
    /// `math-style` (MathML Core §4.3).
    MathStyle,
    // SVG, see `svg.rs`.
    Fill,
    Stroke,
    FillOpacity,
    StrokeOpacity,
    FillRule,
    ClipRule,
    StrokeWidth,
    StrokeLinecap,
    StrokeLinejoin,
    StrokeMiterlimit,
    StrokeDasharray,
    StrokeDashoffset,
    TextAnchor,
    StopColor,
    StopOpacity,
    VectorEffect,
    Cx,
    Cy,
    R,
    Rx,
    Ry,
    X,
    Y,
    CornerTopLeftShape,
    CornerTopRightShape,
    CornerBottomRightShape,
    CornerBottomLeftShape,
    D,
}

pub(crate) const PROP_COUNT: usize = Prop::D as usize + 1;

/// Every longhand, in declaration order (`ALL_PROPS[p as usize] == p`, checked by a test).
pub(crate) const ALL_PROPS: [Prop; PROP_COUNT] = [
    Prop::Display,
    Prop::Color,
    Prop::BackgroundColor,
    Prop::MarginTop,
    Prop::MarginRight,
    Prop::MarginBottom,
    Prop::MarginLeft,
    Prop::PaddingTop,
    Prop::PaddingRight,
    Prop::PaddingBottom,
    Prop::PaddingLeft,
    Prop::BorderTopWidth,
    Prop::BorderRightWidth,
    Prop::BorderBottomWidth,
    Prop::BorderLeftWidth,
    Prop::BorderTopStyle,
    Prop::BorderRightStyle,
    Prop::BorderBottomStyle,
    Prop::BorderLeftStyle,
    Prop::BorderTopColor,
    Prop::BorderRightColor,
    Prop::BorderBottomColor,
    Prop::BorderLeftColor,
    Prop::OutlineWidth,
    Prop::OutlineStyle,
    Prop::OutlineColor,
    Prop::OutlineOffset,
    Prop::ColumnCount,
    Prop::ColumnWidth,
    Prop::ColumnRuleWidth,
    Prop::ColumnRuleStyle,
    Prop::ColumnRuleColor,
    Prop::RowRuleWidth,
    Prop::RowRuleStyle,
    Prop::RowRuleColor,
    Prop::ColumnFill,
    Prop::ColumnSpan,
    Prop::BreakBefore,
    Prop::BreakAfter,
    Prop::BreakInside,
    Prop::Width,
    Prop::Height,
    Prop::MinWidth,
    Prop::MaxWidth,
    Prop::MinHeight,
    Prop::MaxHeight,
    Prop::BoxSizing,
    Prop::FieldSizing,
    Prop::BoxDecorationBreak,
    Prop::FontSize,
    Prop::FontWeight,
    Prop::FontStyle,
    Prop::FontFamily,
    Prop::LineHeight,
    Prop::TextAlign,
    Prop::TextAlignLast,
    Prop::TextJustify,
    Prop::TextCombineUpright,
    Prop::TextAutospace,
    Prop::TextSpacingTrim,
    Prop::WhiteSpaceCollapse,
    Prop::WhiteSpaceTrim,
    Prop::TextWrapMode,
    Prop::TextWrapStyle,
    Prop::TextBoxTrim,
    Prop::TextBoxEdge,
    Prop::LineFitEdge,
    Prop::LineClamp,
    Prop::WebkitBox,
    Prop::WebkitBoxOrient,
    Prop::WebkitBoxAlign,
    Prop::WebkitBoxPack,
    Prop::WebkitBoxDirection,
    Prop::WebkitBoxFlex,
    Prop::ListStyleType,
    Prop::ListStyleImage,
    Prop::ListStylePosition,
    Prop::TextDecorationLine,
    Prop::TextDecorationColor,
    Prop::TextDecorationStyle,
    Prop::TextDecorationThickness,
    Prop::TextDecorationSkipInk,
    Prop::HangingPunctuation,
    Prop::InitialLetter,
    Prop::Opacity,
    Prop::BorderTopLeftRadius,
    Prop::BorderTopRightRadius,
    Prop::BorderBottomRightRadius,
    Prop::BorderBottomLeftRadius,
    Prop::Position,
    Prop::Float,
    Prop::Clear,
    Prop::ZIndex,
    Prop::Top,
    Prop::Right,
    Prop::Bottom,
    Prop::Left,
    Prop::OverflowX,
    Prop::OverflowAnchor,
    Prop::OverflowClipMargin,
    Prop::OverflowY,
    Prop::TextTransform,
    Prop::FontPalette,
    Prop::FontVariantCaps,
    Prop::FontVariantAlternates,
    Prop::FontVariantLigatures,
    Prop::FontVariantNumeric,
    Prop::FontVariantEastAsian,
    Prop::FontVariantPosition,
    Prop::FontVariantEmoji,
    Prop::FontFeatureSettings,
    Prop::FontKerning,
    Prop::FontStretch,
    Prop::FontOpticalSizing,
    Prop::FontVariationSettings,
    Prop::FontSizeAdjust,
    Prop::FontSynthesisWeight,
    Prop::FontSynthesisStyle,
    Prop::FontSynthesisSmallCaps,
    Prop::FontSynthesisPosition,
    Prop::LetterSpacing,
    Prop::WordSpacing,
    Prop::TabSize,
    Prop::TextIndent,
    Prop::Visibility,
    Prop::TouchAction,
    Prop::ScrollBehavior,
    Prop::PointerEvents,
    Prop::Cursor,
    Prop::UserSelect,
    Prop::BoxShadow,
    Prop::WordBreak,
    Prop::OverflowWrap,
    Prop::LineBreak,
    Prop::Hyphens,
    Prop::BackgroundImage,
    Prop::VerticalAlign,
    Prop::Content,
    Prop::FlexDirection,
    Prop::FlexGrow,
    Prop::FlexShrink,
    Prop::FlexBasis,
    Prop::FlexWrap,
    Prop::AlignContent,
    Prop::RowGap,
    Prop::ColumnGap,
    Prop::Order,
    Prop::JustifyContent,
    Prop::AlignItems,
    Prop::AlignSelf,
    Prop::GridTemplateColumns,
    Prop::GridTemplateRows,
    Prop::GridTemplateAreas,
    Prop::GridAutoColumns,
    Prop::GridAutoRows,
    Prop::GridAutoFlow,
    Prop::GridLanesDirection,
    Prop::FitTolerance,
    Prop::GridColumnStart,
    Prop::GridColumnEnd,
    Prop::GridRowStart,
    Prop::GridRowEnd,
    Prop::JustifyItems,
    Prop::JustifySelf,
    Prop::Transform,
    Prop::Translate,
    Prop::Rotate,
    Prop::Scale,
    Prop::TransformOrigin,
    Prop::TextOverflow,
    Prop::ScrollbarWidth,
    Prop::ScrollbarGutter,
    Prop::ScrollbarColor,
    Prop::TextShadow,
    Prop::BorderSpacing,
    Prop::BorderCollapse,
    Prop::CaptionSide,
    Prop::Contain,
    Prop::ContentVisibility,
    Prop::ContainIntrinsicWidth,
    Prop::ContainIntrinsicHeight,
    Prop::TableLayout,
    Prop::EmptyCells,
    Prop::CounterReset,
    Prop::CounterIncrement,
    Prop::CounterSet,
    Prop::Quotes,
    Prop::BackgroundSize,
    Prop::BackgroundRepeat,
    Prop::BackgroundOrigin,
    Prop::BackgroundClip,
    Prop::BackgroundAttachment,
    Prop::BackgroundBlendMode,
    Prop::BackgroundPositionX,
    Prop::BackgroundPositionY,
    Prop::Filter,
    Prop::BackdropFilter,
    Prop::MixBlendMode,
    Prop::Isolation,
    Prop::BackfaceVisibility,
    Prop::TransformStyle,
    Prop::AspectRatio,
    Prop::ClipPath,
    Prop::Clip,
    Prop::ShapeOutside,
    Prop::ShapeImageThreshold,
    Prop::ShapeMargin,
    Prop::TextUnderlineOffset,
    Prop::TextUnderlinePosition,
    Prop::TextEmphasisStyle,
    Prop::TextEmphasisColor,
    Prop::TextEmphasisPosition,
    Prop::MaskImage,
    Prop::MaskMode,
    Prop::MaskRepeat,
    Prop::MaskPosition,
    Prop::MaskSize,
    Prop::MaskOrigin,
    Prop::MaskClip,
    Prop::MaskComposite,
    Prop::MaskBorderSource,
    Prop::MaskBorderSlice,
    Prop::MaskBorderWidth,
    Prop::MaskBorderOutset,
    Prop::MaskBorderRepeat,
    Prop::MaskBorderMode,
    Prop::BorderImageSource,
    Prop::BorderImageSlice,
    Prop::BorderImageWidth,
    Prop::BorderImageOutset,
    Prop::BorderImageRepeat,
    Prop::ContainerType,
    Prop::ContainerName,
    Prop::Direction,
    Prop::UnicodeBidi,
    Prop::WritingMode,
    Prop::TextOrientation,
    Prop::ObjectFit,
    Prop::ObjectPosition,
    Prop::ObjectViewBox,
    Prop::ImageRendering,
    Prop::ImageOrientation,
    Prop::ScrollMarginTop,
    Prop::ScrollMarginRight,
    Prop::ScrollMarginBottom,
    Prop::ScrollMarginLeft,
    Prop::ScrollPaddingTop,
    Prop::ScrollPaddingRight,
    Prop::ScrollPaddingBottom,
    Prop::ScrollPaddingLeft,
    Prop::AccentColor,
    Prop::CaretColor,
    Prop::Appearance,
    Prop::AnimationName,
    Prop::AnimationDuration,
    Prop::AnimationTimingFunction,
    Prop::AnimationDelay,
    Prop::AnimationIterationCount,
    Prop::AnimationDirection,
    Prop::AnimationFillMode,
    Prop::AnimationPlayState,
    Prop::TransitionProperty,
    Prop::TransitionDuration,
    Prop::TransitionTimingFunction,
    Prop::TransitionDelay,
    Prop::TransitionBehavior,
    Prop::ColorScheme,
    Prop::ScrollSnapType,
    Prop::ScrollSnapAlign,
    Prop::ScrollSnapStop,
    Prop::OverscrollBehaviorX,
    Prop::OverscrollBehaviorY,
    Prop::AnchorName,
    Prop::PositionAnchor,
    Prop::AnchorScope,
    Prop::PositionArea,
    Prop::PositionTryFallbacks,
    Prop::PositionTryOrder,
    Prop::InterpolateSize,
    Prop::WebkitTextStrokeWidth,
    Prop::WebkitTextStrokeColor,
    Prop::WebkitTextFillColor,
    Prop::PaintOrder,
    Prop::Perspective,
    Prop::PerspectiveOrigin,
    Prop::Zoom,
    Prop::WillChange,
    Prop::BaselineSource,
    Prop::AlignmentBaseline,
    Prop::DominantBaseline,
    Prop::RubyPosition,
    Prop::RubyAlign,
    Prop::Orphans,
    Prop::Widows,
    Prop::AnimationComposition,
    Prop::AnimationTimeline,
    Prop::AnimationRangeStart,
    Prop::AnimationRangeEnd,
    Prop::ScrollTimelineName,
    Prop::ScrollTimelineAxis,
    Prop::TimelineScope,
    Prop::ViewTimelineName,
    Prop::ViewTimelineAxis,
    Prop::ViewTimelineInset,
    Prop::MathDepth,
    Prop::MathStyle,
    Prop::Fill,
    Prop::Stroke,
    Prop::FillOpacity,
    Prop::StrokeOpacity,
    Prop::FillRule,
    Prop::ClipRule,
    Prop::StrokeWidth,
    Prop::StrokeLinecap,
    Prop::StrokeLinejoin,
    Prop::StrokeMiterlimit,
    Prop::StrokeDasharray,
    Prop::StrokeDashoffset,
    Prop::TextAnchor,
    Prop::StopColor,
    Prop::StopOpacity,
    Prop::VectorEffect,
    Prop::Cx,
    Prop::Cy,
    Prop::R,
    Prop::Rx,
    Prop::Ry,
    Prop::X,
    Prop::Y,
    Prop::CornerTopLeftShape,
    Prop::CornerTopRightShape,
    Prop::CornerBottomRightShape,
    Prop::CornerBottomLeftShape,
    Prop::D,
];

/// The `mask-border` longhands.
pub(crate) const MASK_BORDER_PROPS: [Prop; 6] = [
    Prop::MaskBorderSource,
    Prop::MaskBorderSlice,
    Prop::MaskBorderWidth,
    Prop::MaskBorderOutset,
    Prop::MaskBorderRepeat,
    Prop::MaskBorderMode,
];

/// The `border-image` longhands.
pub(crate) const BORDER_IMAGE_PROPS: [Prop; 5] = [
    Prop::BorderImageSource,
    Prop::BorderImageSlice,
    Prop::BorderImageWidth,
    Prop::BorderImageOutset,
    Prop::BorderImageRepeat,
];

/// Corners in `border-radius` shorthand order.
pub(crate) const CORNER_PROPS: [Prop; 4] = [
    Prop::BorderTopLeftRadius,
    Prop::BorderTopRightRadius,
    Prop::BorderBottomRightRadius,
    Prop::BorderBottomLeftRadius,
];

/// Corner shapes in `corner-shape` shorthand order (top-left, top-right, bottom-right,
/// bottom-left).
pub(crate) const CORNER_SHAPE_PROPS: [Prop; 4] = [
    Prop::CornerTopLeftShape,
    Prop::CornerTopRightShape,
    Prop::CornerBottomRightShape,
    Prop::CornerBottomLeftShape,
];

impl Prop {
    pub(crate) fn margin(s: Side) -> Prop {
        [
            Prop::MarginTop,
            Prop::MarginRight,
            Prop::MarginBottom,
            Prop::MarginLeft,
        ][s as usize]
    }
    pub(crate) fn padding(s: Side) -> Prop {
        [
            Prop::PaddingTop,
            Prop::PaddingRight,
            Prop::PaddingBottom,
            Prop::PaddingLeft,
        ][s as usize]
    }
    pub(crate) fn scroll_margin(s: Side) -> Prop {
        [
            Prop::ScrollMarginTop,
            Prop::ScrollMarginRight,
            Prop::ScrollMarginBottom,
            Prop::ScrollMarginLeft,
        ][s as usize]
    }
    pub(crate) fn scroll_padding(s: Side) -> Prop {
        [
            Prop::ScrollPaddingTop,
            Prop::ScrollPaddingRight,
            Prop::ScrollPaddingBottom,
            Prop::ScrollPaddingLeft,
        ][s as usize]
    }
    pub(crate) fn border_width(s: Side) -> Prop {
        [
            Prop::BorderTopWidth,
            Prop::BorderRightWidth,
            Prop::BorderBottomWidth,
            Prop::BorderLeftWidth,
        ][s as usize]
    }
    pub(crate) fn border_style(s: Side) -> Prop {
        [
            Prop::BorderTopStyle,
            Prop::BorderRightStyle,
            Prop::BorderBottomStyle,
            Prop::BorderLeftStyle,
        ][s as usize]
    }
    pub(crate) fn border_color(s: Side) -> Prop {
        [
            Prop::BorderTopColor,
            Prop::BorderRightColor,
            Prop::BorderBottomColor,
            Prop::BorderLeftColor,
        ][s as usize]
    }

    pub(crate) fn is_inherited(self) -> bool {
        matches!(
            self,
            Prop::Color
                | Prop::FontSize
                | Prop::FontWeight
                | Prop::FontStyle
                | Prop::FontFamily
                | Prop::LineHeight
                | Prop::TextAlign
                | Prop::TextAlignLast
                | Prop::TextJustify
                | Prop::TextCombineUpright
                | Prop::TextAutospace
                | Prop::TextSpacingTrim
                | Prop::Direction
                | Prop::WritingMode
                | Prop::TextOrientation
                | Prop::WhiteSpaceCollapse
                | Prop::TextWrapMode
                | Prop::TextWrapStyle
                | Prop::TextBoxEdge
                | Prop::LineFitEdge
                | Prop::TextTransform
                | Prop::FontPalette
                | Prop::FontVariantCaps
                | Prop::FontVariantAlternates
                | Prop::FontVariantLigatures
                | Prop::FontVariantNumeric
                | Prop::FontVariantEastAsian
                | Prop::FontVariantPosition
                | Prop::FontVariantEmoji
                | Prop::FontFeatureSettings
                | Prop::FontKerning
                | Prop::FontStretch
                | Prop::FontOpticalSizing
                | Prop::FontVariationSettings
                | Prop::FontSizeAdjust
                | Prop::RubyPosition
                | Prop::RubyAlign
                | Prop::Orphans
                | Prop::Widows
                | Prop::FontSynthesisWeight
                | Prop::FontSynthesisStyle
                | Prop::FontSynthesisSmallCaps
                | Prop::FontSynthesisPosition
                | Prop::LetterSpacing
                | Prop::WordSpacing
                | Prop::TabSize
                | Prop::TextIndent
                | Prop::ListStyleType
                | Prop::ListStyleImage
                | Prop::ListStylePosition
                | Prop::Visibility
                | Prop::ImageRendering
                | Prop::ImageOrientation
                | Prop::PointerEvents
                | Prop::Cursor
                | Prop::ScrollbarColor
                | Prop::UserSelect
                | Prop::WordBreak
                | Prop::OverflowWrap
                | Prop::LineBreak
                | Prop::Hyphens
                | Prop::TextShadow
                | Prop::BorderSpacing
                | Prop::BorderCollapse
                | Prop::CaptionSide
                | Prop::EmptyCells
                | Prop::Quotes
                | Prop::TextUnderlineOffset
                | Prop::TextUnderlinePosition
                | Prop::TextDecorationSkipInk
                | Prop::HangingPunctuation
                | Prop::TextEmphasisStyle
                | Prop::TextEmphasisColor
                | Prop::TextEmphasisPosition
                | Prop::AccentColor
                | Prop::CaretColor
                | Prop::ColorScheme
                | Prop::InterpolateSize
                | Prop::WebkitTextStrokeWidth
                | Prop::WebkitTextStrokeColor
                | Prop::WebkitTextFillColor
                | Prop::PaintOrder
                | Prop::DominantBaseline
                | Prop::MathDepth
                | Prop::MathStyle
                | Prop::Fill
                | Prop::Stroke
                | Prop::FillOpacity
                | Prop::StrokeOpacity
                | Prop::FillRule
                | Prop::ClipRule
                | Prop::StrokeWidth
                | Prop::StrokeLinecap
                | Prop::StrokeLinejoin
                | Prop::StrokeMiterlimit
                | Prop::StrokeDasharray
                | Prop::StrokeDashoffset
                | Prop::TextAnchor
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FontSizeValue {
    Length(Length),
    Percent(f32),
    Calc(Arc<SCalc>),
    /// Absolute size keyword, already in px.
    Absolute(f32),
    Smaller,
    Larger,
    /// `math`.
    Math,
}

/// A specified `math-depth` (MathML Core §4.5): `auto-add`, `add(<integer>)` or an
/// integer. The computed value is an integer.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum MathDepthValue {
    AutoAdd,
    Add(i32),
    Absolute(i32),
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum FontWeightValue {
    Absolute(u16),
    Bolder,
    Lighter,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LineHeightValue {
    Normal,
    Number(SpecNumber),
    Length(Length),
    Percent(f32),
    Calc(Arc<SCalc>),
}

/// A specified intrinsic size keyword (CSS Box Sizing 3 §2.1, Box Sizing 4 §3.2).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecSize {
    MinContent,
    MaxContent,
    FitContent,
    FitContentLp(Lp),
    Stretch,
    StretchLp(Lp),
}

/// The basis of a specified `calc-size()` (CSS Values 5 §10.5).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecCalcSizeBasis {
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
    Any,
    Length(Lp),
    CalcSize(Box<SpecCalcSize>),
}

/// A specified `calc-size(<basis>, <calc>)` value (CSS Values 5 §10.5).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecCalcSize {
    pub basis: SpecCalcSizeBasis,
    pub calc: SCalc,
}

/// Deepest nested `calc-size()` basis accepted in one value.
const MAX_CALC_SIZE_DEPTH: usize = 8;

/// `calc-size(<calc-size-basis>, <calc-sum>)`: the basis is an intrinsic size keyword, a
/// nested `calc-size()` or a `<length-percentage>`; the calculation is a `<calc-sum>` in
/// which `size` stands for the basis.
fn parse_calc_size(toks: &[Token], depth: usize) -> Option<SpecCalcSize> {
    if depth > MAX_CALC_SIZE_DEPTH {
        return None;
    }
    let [Token::Function(name), ..] = toks else {
        return None;
    };
    if !name.eq_ignore_ascii_case("calc-size") {
        return None;
    }
    let (end, closed) = skip_block(toks, 0);
    if !closed || end != toks.len() || toks.last() != Some(&Token::RParen) {
        return None;
    }
    let parts = crate::gradient::split_commas(&toks[1..toks.len() - 1]);
    let [basis_toks, calc_toks] = parts.as_slice() else {
        return None;
    };
    let basis_toks = crate::custom::trim_whitespace(basis_toks);
    let calc_toks = crate::custom::trim_whitespace(calc_toks);
    let basis = if matches!(basis_toks.first(), Some(Token::Function(n)) if n.eq_ignore_ascii_case("calc-size"))
    {
        SpecCalcSizeBasis::CalcSize(Box::new(parse_calc_size(basis_toks, depth + 1)?))
    } else if let [Token::Ident(i)] = basis_toks {
        match i.to_ascii_lowercase().as_str() {
            "auto" => SpecCalcSizeBasis::Auto,
            "min-content" => SpecCalcSizeBasis::MinContent,
            "max-content" => SpecCalcSizeBasis::MaxContent,
            "fit-content" => SpecCalcSizeBasis::FitContent,
            "stretch" => SpecCalcSizeBasis::Stretch,
            "any" => SpecCalcSizeBasis::Any,
            _ => SpecCalcSizeBasis::Length(parse_lp(basis_toks, false)?),
        }
    } else {
        SpecCalcSizeBasis::Length(parse_lp(basis_toks, false)?)
    };
    let calc = crate::calc::parse_calc_size_sum(calc_toks)?;
    // `any` cannot use the `size` keyword in its calculation.
    if matches!(basis, SpecCalcSizeBasis::Any) && calc.has_size() {
        return None;
    }
    Some(SpecCalcSize { basis, calc })
}

/// `width`-like value: a length-percentage, `auto`, or an intrinsic size keyword.
/// `max` makes `none` the keyword instead of `auto`. The keywords can have the
/// `-webkit-` prefix, where `stretch` is `-webkit-fill-available`.
fn parse_size(toks: &[Token], max: bool) -> Option<Value> {
    if let [Token::Function(name), ..] = toks
        && name.eq_ignore_ascii_case("anchor-size")
    {
        return Some(Value::AnchorSize(parse_anchor_size_direct(
            toks, false, false,
        )?));
    }
    if let [Token::Function(name), ..] = toks
        && name.eq_ignore_ascii_case("calc-size")
    {
        return Some(Value::CalcSize(Box::new(parse_calc_size(toks, 0)?)));
    }
    if let [Token::Ident(i)] = toks {
        let k = i.to_ascii_lowercase();
        let known = ["min-content", "max-content", "fit-content"];
        return Some(Value::Size(match crate::alias::keyword(&k, &known) {
            "stretch" | "-webkit-fill-available" => SpecSize::Stretch,
            "min-content" => SpecSize::MinContent,
            "max-content" => SpecSize::MaxContent,
            "fit-content" => SpecSize::FitContent,
            _ => return parse_size_lpa(toks, max),
        }));
    }
    if let Some(Token::Function(name)) = toks.first()
        && (name.eq_ignore_ascii_case("fit-content") || name.eq_ignore_ascii_case("stretch"))
    {
        if toks.last() != Some(&Token::RParen) {
            return None;
        }
        let stretch = name.eq_ignore_ascii_case("stretch");
        let inner = crate::custom::trim_whitespace(&toks[1..toks.len() - 1]);
        // `auto`, keywords and an empty argument are not a `<length-percentage>`.
        let lp = parse_lp(inner, false)?;
        return Some(Value::Size(if stretch {
            SpecSize::StretchLp(lp)
        } else {
            SpecSize::FitContentLp(lp)
        }));
    }
    parse_size_lpa(toks, max)
}

fn parse_size_lpa(toks: &[Token], max: bool) -> Option<Value> {
    Some(Value::Lpa(if max {
        parse_max(toks)?
    } else {
        crate::values::parse_lpa_anchored(toks, false, false)?
    }))
}

/// The parsing context of an anchor function and its fallback: which anchor functions the
/// property allows, whether fallbacks may be negative, and how many anchor functions already
/// enclose it.
#[derive(Copy, Clone)]
pub(crate) struct AnchorCtx {
    /// `anchor()` is valid (inset properties).
    pub allow_anchor: bool,
    /// `anchor-size()` is valid (sizing, margin and inset properties).
    pub allow_anchor_size: bool,
    /// Fallbacks may be negative (margins and insets).
    pub negative: bool,
    /// Number of enclosing anchor functions (checked against
    /// [`MAX_ANCHOR_DEPTH`](crate::MAX_ANCHOR_DEPTH)).
    pub depth: usize,
}

/// A specified anchor-function fallback: a `<length-percentage>` (whose `calc()` may contain
/// anchor terms) or another anchor function.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AnchorValue {
    Lp(Lp),
    Anchor(Box<AnchorSpec>),
    AnchorSize(Box<AnchorSizeSpec>),
}

/// One anchor-function term in a specified math expression.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AnchorTermSpec {
    Anchor(AnchorSpec),
    AnchorSize(AnchorSizeSpec),
}

/// A specified `anchor()` function in an inset property (CSS Anchor Positioning 1 §3.1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AnchorSpec {
    /// `None` when omitted: the default anchor element (`position-anchor`).
    pub name: Option<Arc<str>>,
    pub side: crate::AnchorSide,
    /// The fallback `<length-percentage>` (or nested anchor function) if given.
    pub fallback: Option<AnchorValue>,
}

/// A specified `anchor-size()` function in a sizing, margin or inset property (CSS Anchor
/// Positioning 1 §5.1).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AnchorSizeSpec {
    /// `None` when omitted: the default anchor element (`position-anchor`).
    pub name: Option<Arc<str>>,
    /// `None` when omitted: the axis of the property the function is used in.
    pub size: Option<crate::AnchorSize>,
    /// The fallback `<length-percentage>` (or nested anchor function) if given.
    pub fallback: Option<AnchorValue>,
}

/// A specified value for one longhand.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// One of the eight core `animation-*` longhands or the `animation` shorthand (see
    /// `animation.rs`, CSS Animations 1).
    Animation(std::sync::Arc<[crate::animation::Part]>),
    Transition(crate::transition::TransitionValue),
    /// `animation-composition`, `animation-timeline`, `animation-range-*` and `scroll-timeline-*` / `view-timeline-*`
    /// longhands and shorthands (see `animation.rs`, CSS Scroll-driven Animations 1).
    ScrollAnimation(crate::animation::AnimationValue),
    Display(Display),
    Color(ColorValue),
    /// `accent-color` / `caret-color`: `None` is `auto`.
    ColorAuto(Option<ColorValue>),
    Lpa(Lpa),
    /// An `anchor()` function in an inset property (CSS Anchor Positioning 1 §3.1).
    Anchor(AnchorSpec),
    /// An `anchor-size()` function in a sizing, margin or inset property (CSS Anchor
    /// Positioning 1 §5.1).
    AnchorSize(AnchorSizeSpec),
    /// `min-content`, `max-content`, `fit-content` or `fit-content(<length-percentage>)`.
    Size(SpecSize),
    /// A `calc-size(<basis>, <calc>)` value (CSS Values 5 §10.5).
    CalcSize(Box<SpecCalcSize>),
    /// A property that paints SVG (see `svg.rs`).
    Svg(crate::svg::SvgValue),
    /// `interpolate-size`.
    InterpolateSize(crate::InterpolateSize),
    /// `zoom` (CSS Viewport 1 §4).
    Zoom(crate::Zoom),
    Lp(Lp),
    /// `text-indent`: the length-percentage and the `hanging` and `each-line` keywords.
    TextIndent(Lp, bool, bool),
    /// Horizontal and vertical radius of one corner.
    Radius(Lp, Lp),
    /// One corner shape (`corner-*-shape`, CSS Borders 4 §3.7).
    CornerShape(crate::CornerShape),
    /// Horizontal and vertical `border-spacing`; lengths only, never negative.
    Spacing(Lp, Lp),
    /// A length; percentages are not allowed.
    BorderWidth(Lp),
    /// `-webkit-text-stroke-width`: a non-negative length (no percentages).
    TextStrokeWidth(Lp),
    /// `paint-order`: the order of fill, stroke and markers.
    PaintOrder(crate::PaintOrder),
    BorderStyle(BorderStyle),
    FontSize(FontSizeValue),
    FontWeight(FontWeightValue),
    FontStyle(FontStyle),
    /// The generic family the list resolves to, and the named (non-generic) families to try
    /// first when the embedder has system fonts on, in order.
    /// The generic family, the names before the first generic keyword and the list as text.
    FontFamily(GenericFamily, Arc<[String]>, Arc<str>),
    LineHeight(LineHeightValue),
    TextAlign(TextAlign),
    TextAlignChar(char, TextAlign),
    /// `text-align: match-parent` (CSS Text 3 §6.1): computes to the parent's computed value.
    TextAlignMatchParent,
    TextAlignLast(TextAlignLast),
    TextJustify(TextJustify),
    TextCombineUpright(TextCombineUpright),
    TextAutospace(TextAutospace),
    TextSpacingTrim(TextSpacingTrim),
    Direction(Direction),
    UnicodeBidi(UnicodeBidi),
    WritingMode(WritingMode),
    TextOrientation(TextOrientation),
    WhiteSpaceCollapse(WhiteSpaceCollapse),
    WhiteSpaceTrim(WhiteSpaceTrim),
    TextWrapMode(TextWrapMode),
    TextWrapStyle(TextWrapStyle),
    TextBoxTrim(crate::TextBoxTrim),
    TextBoxEdge(crate::TextBoxEdge),
    LineFitEdge(crate::LineFitEdge),
    /// `line-clamp` / `-webkit-line-clamp`: `None` is `none`; the flag is set by the prefixed name.
    LineClamp(Option<u32>, bool, TextOverflowSide),
    /// `line-clamp: auto` (the standard name only).
    LineClampAuto(Option<u32>, TextOverflowSide),
    /// `display: -webkit-box` (true) or any other `display` (false); `-webkit-box-orient: vertical`.
    Flag(bool),
    Visibility(Visibility),
    TouchAction(crate::TouchAction),
    SmoothScroll(bool),
    ScrollSnapType(crate::ScrollSnapType),
    ScrollSnapAlign(crate::ScrollSnapAlign),
    ScrollSnapStop(crate::ScrollSnapStop),
    Overscroll(crate::OverscrollBehavior),
    /// `anchor-name`: empty for `none` (CSS Anchor Positioning 1 §3.1).
    AnchorName(Vec<Arc<str>>),
    /// `position-anchor`: `None` for `auto` (CSS Anchor Positioning 1 §3.2).
    PositionAnchor(Option<Arc<str>>),
    /// `anchor-scope` (CSS Anchor Positioning 1 §3.3).
    AnchorScope(crate::AnchorScope),
    /// `position-area` (CSS Anchor Positioning 1 §3.1).
    PositionArea(crate::PositionArea),
    /// `position-try-fallbacks` (CSS Anchor Positioning 1 §4.1).
    PositionTryFallbacks(Vec<crate::PositionTryFallback>),
    /// `position-try-order` (CSS Anchor Positioning 1 §4.4).
    PositionTryOrder(crate::PositionTryOrder),
    PointerEvents(PointerEvents),
    Cursor(Cursor, Arc<[crate::CursorSource]>),
    UserSelect(UserSelect),
    ListStyleType(ListStyleType),
    ListStyleImage(Option<background::SpecImg>),
    ListStylePosition(ListStylePosition),
    BoxSizing(BoxSizing),
    FieldSizing(FieldSizing),
    BoxDecorationBreak(crate::BoxDecorationBreak),
    TextOverflow(TextOverflow),
    ScrollbarWidth(ScrollbarWidth),
    ScrollbarGutter(ScrollbarGutter),
    /// `None` is `auto`.
    ScrollbarColor(Option<(ColorValue, ColorValue)>),
    TextDecorationLine(TextDecorationLine),
    TextDecorationStyle(TextDecorationStyle),
    TextDecorationThickness(ThicknessValue),
    TextDecorationSkipInk(crate::TextDecorationSkipInk),
    HangingPunctuation(crate::HangingPunctuation),
    InitialLetter(crate::InitialLetter),
    /// `None` is `auto`.
    TextUnderlineOffset(Option<Lp>),
    TextUnderlinePosition(crate::TextUnderlinePosition),
    TextEmphasisStyle(crate::TextEmphasisStyle),
    TextEmphasisPosition(crate::TextEmphasisPosition),
    /// `border-image-source`: `None` is `none`.
    BorderImageSource(Option<border_image::SpecSource>),
    BorderImageSlice(SpecSlice),
    BorderImageWidth([SpecWidth; 4]),
    BorderImageOutset([SpecOutset; 4]),
    /// Horizontal and vertical `border-image-repeat`.
    BorderImageRepeat([crate::BorderImageRepeat; 2]),
    /// `opacity`: resolved and clamped to `0..=1` at computed-value time.
    Opacity(SpecNumber),
    Position(Position),
    Float(Float),
    Clear(Clear),
    /// `None` is `auto`.
    ZIndex(Option<SpecNumber>),
    Overflow(Overflow),
    /// `overflow-clip-margin`: the visual box and a non-negative length.
    OverflowAnchor(bool),
    OverflowClipMargin(OverflowClipBox, Lp),
    TextTransform(TextTransform, TextTransformExtra),
    /// `box-shadow`: empty for `none`, at most [`MAX_BOX_SHADOWS`] entries.
    BoxShadow(Vec<ShadowSpec>),
    /// `text-shadow`: empty for `none`, at most [`MAX_BOX_SHADOWS`] entries (spread and inset
    /// are always unset).
    TextShadow(Vec<ShadowSpec>),
    WordBreak(WordBreak),
    BorderCollapse(BorderCollapse),
    CaptionSide(CaptionSide),
    /// `contain` (CSS Containment 2 §2); canonical longhand values.
    Contain(crate::Contain),
    ContentVisibility(crate::ContentVisibility),
    TableLayout(TableLayout),
    EmptyCells(EmptyCells),
    OverflowWrap(OverflowWrap),
    LineBreak(LineBreak),
    Hyphens(Hyphens),
    FontPalette(crate::FontPalette),
    FontVariantCaps(FontVariantCaps),
    FontVariantAlternates(FontVariantAlternates),
    FontVariantLigatures(FontVariantLigatures),
    FontVariantNumeric(FontVariantNumeric),
    FontVariantEastAsian(FontVariantEastAsian),
    FontVariantPosition(FontVariantPosition),
    FontVariantEmoji(FontVariantEmoji),
    FontFeatureSettings(Vec<FontFeatureSetting>),
    FontKerning(FontKerning),
    FontOpticalSizing(FontOpticalSizing),
    FontVariationSettings(Vec<FontVariationSetting>),
    RubyPosition(crate::RubyPosition),
    RubyAlign(crate::RubyAlign),
    /// `orphans` / `widows`: a positive integer, clamped to `MAX_ORPHANS_WIDOWS`.
    FragmentLines(u32),
    FontSizeAdjust(crate::font_features::SpecSizeAdjust),
    /// A `font-synthesis-*` longhand: `true` is `auto`, `false` is `none`.
    FontSynthesis(bool),
    FlexDirection(FlexDirection),
    /// `flex-grow` / `flex-shrink`, `font-stretch`, `tab-size` numbers and similar: resolved at
    /// computed-value time.
    Number(SpecNumber),
    /// `flex-basis`: `None` is `content`.
    FlexBasis(Option<Lpa>),
    FlexWrap(FlexWrap),
    AlignContent(AlignContent),
    /// `row-gap` / `column-gap`: `None` is `normal`.
    Gap(Option<Lp>),
    /// `column-count`: `None` is `auto`; clamped to `MAX_COLUMN_COUNT`.
    ColumnCount(Option<u32>),
    /// `column-width`: `None` is `auto`; otherwise a positive length.
    ColumnWidth(Option<Lp>),
    /// `column-rule-width`, `row-rule-width` and `rule-width` (CSS Gaps 1 §4.3): a value list
    /// with `repeat()`.
    GapRuleWidth(crate::gap_rules::SpecGapList<Lp>),
    /// `column-rule-style`, `row-rule-style` and `rule-style` (CSS Gaps 1 §4.2).
    GapRuleStyle(crate::gap_rules::SpecGapList<BorderStyle>),
    /// `column-rule-color`, `row-rule-color` and `rule-color` (CSS Gaps 1 §4.1).
    GapRuleColor(crate::gap_rules::SpecGapList<ColorValue>),
    /// `contain-intrinsic-width` / `-height`: `auto?` and a length (`None` is `none`).
    ContainIntrinsic(bool, Option<Lp>),
    ColumnFill(crate::ColumnFill),
    ColumnSpan(crate::ColumnSpan),
    BreakBetween(crate::BreakBetween),
    BreakInside(crate::BreakInside),
    Order(SpecNumber),
    JustifyContent(JustifyContent),
    AlignItems(AlignItems),
    /// `align-self`: `None` is `auto`.
    AlignSelf(Option<AlignItems>),
    /// `justify-self`: `None` is `auto`.
    JustifySelf(Option<AlignItems>),
    /// `grid-auto-columns` / `grid-auto-rows`: the tracks.
    GridTracks(Vec<SpecTrack>),
    /// `grid-template-columns` / `-rows`.
    GridTemplate(SpecTemplate),
    /// `grid-template-areas`: `None` is `none`.
    GridAreas(Option<GridTemplateAreas>),
    GridAutoFlow(GridAutoFlow),
    GridLanesDirection(crate::GridLanesDirection),
    FitTolerance(SpecFitTolerance),
    GridLine(GridLine),
    /// `mask-image` layers, top-most first; `None` is a `none` layer.
    MaskImage(Vec<Option<border_image::SpecSource>>),
    /// `background-image` layers, top-most first; `None` is a `none` layer.
    BgImage(Vec<Option<background::SpecImg>>),
    /// `background-size` layers.
    BgSize(Vec<SpecBgSize>),
    /// `background-repeat` layers.
    BgRepeat(Vec<BackgroundRepeat>),
    /// `background-origin` / `background-clip` layers.
    BgBox(Vec<BackgroundBox>),
    /// `background-attachment` layers.
    BgAttachment(Vec<BackgroundAttachment>),
    /// `background-blend-mode` layers.
    BgBlend(Vec<BlendMode>),
    /// One axis of `background-position`, per layer.
    BgPosAxis(Vec<SpecAxis>),
    /// A `vertical-align` keyword; a length or percentage is a [`Value::Lp`].
    VerticalAlign(VerticalAlign),
    /// `content`: `None` for `normal` and `none`, else the parsed item list (strings at most
    /// [`MAX_CONTENT_BYTES`]); gradients and `image-set()` are resolved by the cascade.
    Content(Option<Arc<[crate::content::SpecContentItem]>>),
    /// `counter-reset` / `counter-increment` / `counter-set`: empty for `none`.
    CounterOps(Vec<crate::content::SpecCounterOp>),
    Quotes(crate::Quotes),
    /// `transform`: empty for `none`.
    Transform(Vec<SpecFn>),
    /// `transform-origin` (x, y).
    TransformOrigin(Lp, Lp),
    /// `translate`, `rotate` and `scale`: `None` for `none`.
    Translate(Option<SpecTranslate>),
    Rotate(Option<crate::Rotate>),
    Scale(Option<[SpecNumber; 3]>),
    /// `perspective`: `None` for `none`, else the distance (non-negative length).
    Perspective(Option<Length>),
    /// `perspective-origin` (x, y).
    PerspectiveOrigin(Lp, Lp),
    /// `filter` / `backdrop-filter`: empty for `none`.
    Filter(Vec<SpecFilter>),
    /// `mask-mode` layers.
    MaskMode(Vec<crate::MaskMode>),
    /// `mask-composite` layers.
    MaskComposite(Vec<crate::MaskComposite>),
    /// `mask-clip` layers; `None` is `no-clip`.
    MaskClip(Vec<Option<BackgroundBox>>),
    /// `mask-border-mode`.
    MaskBorderMode(crate::MaskBorderMode),
    /// `mask-position` layers.
    MaskPos(Vec<SpecPoint>),
    /// `clip-path`: `None` for `none`.
    ClipPath(Option<SpecClipPath>),
    /// `clip`: the sides of `rect()`.
    Clip(Option<Box<[Option<Lp>; 4]>>),
    /// `shape-outside`: `None` for `none`.
    ShapeOutside(Option<Box<SpecShapeOutside>>),
    /// `mix-blend-mode`.
    MixBlendMode(BlendMode),
    /// `isolation`: whether the box is `isolate`.
    Isolation(bool),
    /// `backface-visibility`: whether the box is `hidden` when it faces away.
    BackfaceVisibility(bool),
    /// `transform-style`.
    TransformStyle(crate::TransformStyle),
    /// `object-fit`.
    ObjectFit(crate::ObjectFit),
    /// `object-position`.
    ObjectPosition(SpecPoint),
    /// `object-view-box`: `None` for `none`.
    ObjectViewBox(Option<SpecViewBox>),
    /// `image-rendering`.
    ImageRendering(crate::ImageRendering),
    /// `image-orientation`.
    ImageOrientation(crate::ImageOrientation),
    /// `aspect-ratio`: `None` for `auto` (and the degenerate `0 / 0`), else width / height.
    AspectRatio(Option<crate::aspect::SpecRatio>, bool),
    /// `container-type`.
    ContainerType(crate::ContainerType),
    /// `container-name`: empty for `none`.
    ContainerName(Vec<Arc<str>>),
    /// `appearance`.
    Appearance(crate::Appearance),
    /// `color-scheme`.
    ColorScheme(crate::ColorScheme),
    /// `will-change`: empty for `auto`.
    WillChange(Vec<Arc<str>>),
    /// `baseline-source`.
    BaselineSource(crate::BaselineSource),
    /// `alignment-baseline`.
    AlignmentBaseline(crate::AlignmentBaseline),
    /// `dominant-baseline`.
    DominantBaseline(crate::DominantBaseline),
    /// `math-depth`.
    MathDepth(MathDepthValue),
    /// `math-style`.
    MathStyle(crate::MathStyle),
}

/// `will-change`: `auto | <animateable-feature>#` (CSS Will Change 1 §2), where
/// `<animateable-feature>` is `scroll-position`, `contents` or a `<custom-ident>`. The
/// custom ident excludes the CSS-wide keywords, `default`, `none`, `will-change`, `auto`,
/// `scroll-position` and `contents`; here those words are rejected except that
/// `scroll-position` and `contents` are accepted as the dedicated features they spell.
/// An empty vector is `auto`.
fn parse_will_change(toks: &[Token]) -> Option<Vec<Arc<str>>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("auto")
    {
        return Some(Vec::new());
    }
    let parts = split_commas(toks);
    if parts.is_empty() || parts.len() > MAX_WILL_CHANGE_FEATURES {
        return None;
    }
    let mut features = Vec::with_capacity(parts.len());
    for part in parts {
        let [t] = part else {
            return None;
        };
        let name = ident(t)?;
        let lower = name.to_ascii_lowercase();
        let special = matches!(lower.as_str(), "scroll-position" | "contents");
        let reserved = matches!(
            lower.as_str(),
            "initial"
                | "inherit"
                | "unset"
                | "revert"
                | "revert-layer"
                | "default"
                | "none"
                | "will-change"
                | "auto"
        );
        if reserved || (!special && name.len() > MAX_WILL_CHANGE_NAME_BYTES) {
            return None;
        }
        features.push(Arc::from(name));
    }
    Some(features)
}

/// Container names kept per element (`container-name: a b c ...`); a longer list is invalid.
pub const MAX_CONTAINER_NAMES: usize = 16;

/// `container-name`: `none | <custom-ident>+` (CSS Containment 3 §3.2).
fn parse_container_names(toks: &[Token]) -> Option<Vec<Arc<str>>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(Vec::new());
    }
    if toks.is_empty() || toks.len() > MAX_CONTAINER_NAMES {
        return None;
    }
    let mut names = Vec::with_capacity(toks.len());
    for t in toks {
        let n = ident(t)?;
        if crate::media::is_reserved_container_name(n)
            || n.len() > crate::media::MAX_CONTAINER_NAME_BYTES
        {
            return None;
        }
        names.push(Arc::from(n));
    }
    Some(names)
}

/// A `<dashed-ident>` of `anchor-name`, `position-anchor` or `anchor-scope` (CSS Values 4
/// §3.2): case-sensitive, starts with `--` and has at least one more character, at most
/// [`MAX_ANCHOR_NAME_BYTES`](crate::MAX_ANCHOR_NAME_BYTES) bytes.
fn dashed_ident(tok: &Token) -> Option<&str> {
    let n = ident(tok)?;
    (n.starts_with("--") && n.len() > 2 && n.len() <= crate::MAX_ANCHOR_NAME_BYTES).then_some(n)
}

/// The `<dashed-ident>#` list of `anchor-name` and `anchor-scope` (CSS Anchor Positioning 1
/// §3.1, §3.3): at most 16 comma-separated names of at most 256 bytes each. The token count
/// is checked before the list is split at commas (a valid list of 16 names has 31 tokens).
fn parse_dashed_ident_list(toks: &[Token]) -> Option<Vec<Arc<str>>> {
    if toks.is_empty() || toks.len() > 2 * crate::MAX_ANCHOR_NAMES - 1 {
        return None;
    }
    let parts = split_commas(toks);
    if parts.len() > crate::MAX_ANCHOR_NAMES {
        return None;
    }
    let mut names = Vec::with_capacity(parts.len());
    for part in parts {
        let [t] = part else {
            return None;
        };
        names.push(Arc::from(dashed_ident(t)?));
    }
    Some(names)
}

/// `anchor-name`: `none | <dashed-ident>#` (CSS Anchor Positioning 1 §3.1).
fn parse_anchor_names(toks: &[Token]) -> Option<Vec<Arc<str>>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(Vec::new());
    }
    parse_dashed_ident_list(toks)
}

/// `position-anchor`: `auto | <dashed-ident>` (CSS Anchor Positioning 1 §3.2).
fn parse_position_anchor(toks: &[Token]) -> Option<Option<Arc<str>>> {
    let [t] = toks else {
        return None;
    };
    if kw(t).as_deref() == Some("auto") {
        return Some(None);
    }
    Some(Some(Arc::from(dashed_ident(t)?)))
}

/// One component of an `anchor()` function's first argument: a `<dashed-ident>` anchor
/// name, or an `<anchor-side>` (`top`, `right`, `bottom`, `left`, `center`, `inside`,
/// `outside`, `start`, `end`, `self-start`, `self-end` or a `<percentage>`).
fn parse_anchor_component(toks: &[Token]) -> Option<Result<Arc<str>, crate::AnchorSide>> {
    let [tok] = toks else {
        return None;
    };
    if let Token::Percentage(p) = tok {
        return Some(Err(crate::AnchorSide::Percent(finite(*p as f32))));
    }
    let kw = kw(tok)?;
    Some(match kw.as_str() {
        "top" => Err(crate::AnchorSide::Top),
        "right" => Err(crate::AnchorSide::Right),
        "bottom" => Err(crate::AnchorSide::Bottom),
        "left" => Err(crate::AnchorSide::Left),
        "center" => Err(crate::AnchorSide::Center),
        "inside" => Err(crate::AnchorSide::Inside),
        "outside" => Err(crate::AnchorSide::Outside),
        "start" => Err(crate::AnchorSide::Start),
        "end" => Err(crate::AnchorSide::End),
        "self-start" => Err(crate::AnchorSide::SelfStart),
        "self-end" => Err(crate::AnchorSide::SelfEnd),
        _ => {
            let n = dashed_ident(tok)?;
            Ok(Arc::from(n))
        }
    })
}

/// An `anchor()` function in an inset property: `anchor( <anchor-name>? && <anchor-side>,
/// <length-percentage>? )` (CSS Anchor Positioning 1 §3.1, §3.2). Supports an explicit
/// `<dashed-ident>` name or an omitted one (the default anchor from `position-anchor`),
/// the physical and logical sides, `center`, a `<percentage>` side and a fallback that is a
/// `<length-percentage>` or nested `anchor()` / `anchor-size()` function (possibly inside a
/// math function); nesting is bounded by [`MAX_ANCHOR_DEPTH`](crate::MAX_ANCHOR_DEPTH).
pub(crate) fn parse_anchor_spec_with(toks: &[Token], ctx: AnchorCtx) -> Option<AnchorSpec> {
    if ctx.depth >= crate::MAX_ANCHOR_DEPTH {
        return None;
    }
    let [Token::Function(name), ..] = toks else {
        return None;
    };
    if !name.eq_ignore_ascii_case("anchor") || toks.last() != Some(&Token::RParen) {
        return None;
    }
    let (end, closed) = skip_block(toks, 0);
    if !closed || end != toks.len() {
        return None;
    }
    let inner = &toks[1..toks.len() - 1];
    let args = split_commas(inner);
    let (first, fallback) = match args.as_slice() {
        [first] => (*first, None),
        [first, fallback] => (*first, Some(*fallback)),
        _ => return None,
    };
    let parts = components(first)?;
    let (name, side) = match parts.as_slice() {
        [a, b] => match (parse_anchor_component(a)?, parse_anchor_component(b)?) {
            (Ok(name), Err(side)) | (Err(side), Ok(name)) => (Some(name), side),
            _ => return None,
        },
        // An omitted `<anchor-name>`: only an `<anchor-side>` remains.
        [a] => match parse_anchor_component(a)? {
            Err(side) => (None, side),
            Ok(_) => return None,
        },
        _ => return None,
    };
    let fallback = match fallback {
        Some(t) => Some(parse_anchor_value(
            t,
            AnchorCtx {
                depth: ctx.depth + 1,
                ..ctx
            },
        )?),
        None => None,
    };
    Some(AnchorSpec {
        name,
        side,
        fallback,
    })
}

/// An anchor fallback at context `ctx`: an `anchor()` or `anchor-size()` function the
/// property allows, or a `<length-percentage>` (whose math functions may contain anchor
/// terms).
fn parse_anchor_value(toks: &[Token], ctx: AnchorCtx) -> Option<AnchorValue> {
    if let [Token::Function(name), ..] = toks {
        if name.eq_ignore_ascii_case("anchor") {
            if !ctx.allow_anchor {
                return None;
            }
            return parse_anchor_spec_with(toks, ctx).map(|a| AnchorValue::Anchor(Box::new(a)));
        }
        if name.eq_ignore_ascii_case("anchor-size") {
            if !ctx.allow_anchor_size {
                return None;
            }
            return parse_anchor_size_with(toks, ctx).map(|a| AnchorValue::AnchorSize(Box::new(a)));
        }
    }
    crate::values::parse_lp_anchored_ctx(toks, ctx.allow_anchor, ctx.negative, ctx.depth)
        .map(AnchorValue::Lp)
}

/// An inset property value: `auto`, a `<length-percentage>`, an `anchor()` function
/// (CSS Anchor Positioning 1 §3.1) or an `anchor-size()` function (§5.1). `anchor()` is valid
/// only in `top`, `right`, `bottom`, `left` and `inset`; `anchor-size()` is valid in those and
/// in the sizing and margin properties.
fn parse_inset(toks: &[Token], allow_negative: bool) -> Option<Value> {
    let ctx = AnchorCtx {
        allow_anchor: true,
        allow_anchor_size: true,
        negative: allow_negative,
        depth: 0,
    };
    if let [Token::Function(name), ..] = toks {
        if name.eq_ignore_ascii_case("anchor") {
            return parse_anchor_spec_with(toks, ctx).map(Value::Anchor);
        }
        if name.eq_ignore_ascii_case("anchor-size") {
            return parse_anchor_size_with(toks, ctx).map(Value::AnchorSize);
        }
    }
    crate::values::parse_lpa_anchored(toks, true, allow_negative).map(Value::Lpa)
}

/// A margin property value: `auto`, a `<length-percentage>` or an `anchor-size()` function
/// (CSS Anchor Positioning 1 §5.1). `anchor-size()` is valid only in the sizing, margin and
/// inset properties.
fn parse_margin(toks: &[Token]) -> Option<Value> {
    if let [Token::Function(name), ..] = toks
        && name.eq_ignore_ascii_case("anchor-size")
    {
        return Some(Value::AnchorSize(parse_anchor_size_direct(
            toks, false, true,
        )?));
    }
    crate::values::parse_lpa_anchored(toks, false, true).map(Value::Lpa)
}

/// One component of an `anchor-size()` function's first argument: a `<dashed-ident>`
/// anchor name or an `<anchor-size>` keyword (`width`, `height`, `block`, `inline`,
/// `self-block`, `self-inline`).
fn parse_anchor_size_component(toks: &[Token]) -> Option<Result<Arc<str>, crate::AnchorSize>> {
    let [tok] = toks else {
        return None;
    };
    let kw = kw(tok)?;
    Some(match kw.as_str() {
        "width" => Err(crate::AnchorSize::Width),
        "height" => Err(crate::AnchorSize::Height),
        "block" => Err(crate::AnchorSize::Block),
        "inline" => Err(crate::AnchorSize::Inline),
        "self-block" => Err(crate::AnchorSize::SelfBlock),
        "self-inline" => Err(crate::AnchorSize::SelfInline),
        _ => Ok(Arc::from(dashed_ident(tok)?)),
    })
}

/// The first argument of `anchor-size()`: an optional `<dashed-ident>` name and an optional
/// `<anchor-size>` keyword, in either order. `None` when it is not such a pair.
fn parse_anchor_size_first(
    toks: &[Token],
) -> Option<(Option<Arc<str>>, Option<crate::AnchorSize>)> {
    let parts = components(toks)?;
    match parts.as_slice() {
        [a] => match parse_anchor_size_component(a)? {
            Ok(name) => Some((Some(name), None)),
            Err(size) => Some((None, Some(size))),
        },
        [a, b] => match (
            parse_anchor_size_component(a)?,
            parse_anchor_size_component(b)?,
        ) {
            (Ok(name), Err(size)) | (Err(size), Ok(name)) => Some((Some(name), Some(size))),
            _ => None,
        },
        _ => None,
    }
}

/// A direct `anchor-size()` call in a sizing, margin or inset property, at depth 0.
fn parse_anchor_size_direct(
    toks: &[Token],
    allow_anchor: bool,
    allow_negative: bool,
) -> Option<AnchorSizeSpec> {
    parse_anchor_size_with(
        toks,
        AnchorCtx {
            allow_anchor,
            allow_anchor_size: true,
            negative: allow_negative,
            depth: 0,
        },
    )
}

/// An `anchor-size()` function in a sizing, margin or inset property: `anchor-size(
/// [ <anchor-name> || <anchor-size> ]?, <length-percentage>? )` (CSS Anchor Positioning
/// 1 §5.1). A lone `<length-percentage>` is the fallback (`anchor-size(10px)`); a lone
/// `<dashed-ident>` is the anchor name with the size keyword omitted. The fallback may be a
/// `<length-percentage>` or nested anchor function (possibly inside a math function);
/// `anchor()` is allowed inside it only when the property is an inset property
/// (`ctx.allow_anchor`), and nesting is bounded by
/// [`MAX_ANCHOR_DEPTH`](crate::MAX_ANCHOR_DEPTH).
pub(crate) fn parse_anchor_size_with(toks: &[Token], ctx: AnchorCtx) -> Option<AnchorSizeSpec> {
    if ctx.depth >= crate::MAX_ANCHOR_DEPTH {
        return None;
    }
    let [Token::Function(name), ..] = toks else {
        return None;
    };
    if !name.eq_ignore_ascii_case("anchor-size") || toks.last() != Some(&Token::RParen) {
        return None;
    }
    let (end, closed) = skip_block(toks, 0);
    if !closed || end != toks.len() {
        return None;
    }
    let inner = &toks[1..toks.len() - 1];
    if inner.is_empty() {
        return Some(AnchorSizeSpec {
            name: None,
            size: None,
            fallback: None,
        });
    }
    let args = split_commas(inner);
    if args.len() > 2 {
        return None;
    }
    let first = args[0];
    let child = AnchorCtx {
        depth: ctx.depth + 1,
        ..ctx
    };
    let fallback = match args.get(1) {
        Some(f) => Some(parse_anchor_value(f, child)?),
        None => None,
    };
    let (name, size) = match parse_anchor_size_first(first) {
        Some(v) => v,
        None if args.len() == 1 => {
            let f = parse_anchor_value(first, child)?;
            return Some(AnchorSizeSpec {
                name: None,
                size: None,
                fallback: Some(f),
            });
        }
        None => return None,
    };
    Some(AnchorSizeSpec {
        name,
        size,
        fallback,
    })
}

/// `anchor-scope`: `none | all | <dashed-ident>#` (CSS Anchor Positioning 1 §3.3).
fn parse_anchor_scope(toks: &[Token]) -> Option<crate::AnchorScope> {
    if let [t] = toks {
        match kw(t)?.as_str() {
            "none" => return Some(crate::AnchorScope::None),
            "all" => return Some(crate::AnchorScope::All),
            _ => {}
        }
    }
    parse_dashed_ident_list(toks).map(crate::AnchorScope::Names)
}

/// The coordinate family of one `<position-area>` keyword. `None` for `center` and
/// `span-all`, which every family accepts.
#[derive(Copy, Clone, PartialEq, Eq)]
enum AreaFamily {
    /// Physical/x/y keywords (`left`, `x-start`, `self-y-end`, ...).
    Xy,
    /// `block-*` / `inline-*` keywords (relative to the containing block).
    Logical,
    /// `self-block-*` / `self-inline-*` keywords (relative to the positioned box).
    SelfLogical,
    /// Short logical keywords (`start`, `span-end`, ...).
    ShortLogical,
    /// Short self-logical keywords (`self-start`, `span-self-end`, ...).
    ShortSelf,
}

/// One `<position-area>` keyword, classified for grammar validation.
#[derive(Copy, Clone)]
struct AreaToken {
    family: Option<AreaFamily>,
    /// The physical or logical axis of an unambiguous keyword; `None` for `center`,
    /// `span-all` and the short logical keywords (whose axis is resolved by position).
    axis: Option<AreaAxis>,
    /// The canonical keyword stored in [`crate::PositionAreaAxis`].
    value: crate::PositionAreaAxis,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum AreaAxis {
    Horizontal,
    Vertical,
    Block,
    Inline,
}

/// The `<position-area>` token for one keyword (CSS Anchor Positioning 1 §3.1.2).
fn area_token(tok: &Token) -> Option<AreaToken> {
    use crate::PositionAreaAxis as A;
    let k = kw(tok)?;
    let xy = |axis, value| {
        Some(AreaToken {
            family: Some(AreaFamily::Xy),
            axis: Some(axis),
            value,
        })
    };
    let logical = |family, axis, value| {
        Some(AreaToken {
            family: Some(family),
            axis: Some(axis),
            value,
        })
    };
    let short = |family, value| {
        Some(AreaToken {
            family: Some(family),
            axis: None,
            value,
        })
    };
    match k.as_str() {
        "center" => Some(AreaToken {
            family: None,
            axis: None,
            value: A::Center,
        }),
        "span-all" => Some(AreaToken {
            family: None,
            axis: None,
            value: A::SpanAll,
        }),
        "left" => xy(AreaAxis::Horizontal, A::Left),
        "right" => xy(AreaAxis::Horizontal, A::Right),
        "span-left" => xy(AreaAxis::Horizontal, A::SpanLeft),
        "span-right" => xy(AreaAxis::Horizontal, A::SpanRight),
        "x-start" => xy(AreaAxis::Horizontal, A::XStart),
        "x-end" => xy(AreaAxis::Horizontal, A::XEnd),
        "span-x-start" => xy(AreaAxis::Horizontal, A::SpanXStart),
        "span-x-end" => xy(AreaAxis::Horizontal, A::SpanXEnd),
        "self-x-start" => xy(AreaAxis::Horizontal, A::SelfXStart),
        "self-x-end" => xy(AreaAxis::Horizontal, A::SelfXEnd),
        "span-self-x-start" => xy(AreaAxis::Horizontal, A::SpanSelfXStart),
        "span-self-x-end" => xy(AreaAxis::Horizontal, A::SpanSelfXEnd),
        "top" => xy(AreaAxis::Vertical, A::Top),
        "bottom" => xy(AreaAxis::Vertical, A::Bottom),
        "span-top" => xy(AreaAxis::Vertical, A::SpanTop),
        "span-bottom" => xy(AreaAxis::Vertical, A::SpanBottom),
        "y-start" => xy(AreaAxis::Vertical, A::YStart),
        "y-end" => xy(AreaAxis::Vertical, A::YEnd),
        "span-y-start" => xy(AreaAxis::Vertical, A::SpanYStart),
        "span-y-end" => xy(AreaAxis::Vertical, A::SpanYEnd),
        "self-y-start" => xy(AreaAxis::Vertical, A::SelfYStart),
        "self-y-end" => xy(AreaAxis::Vertical, A::SelfYEnd),
        "span-self-y-start" => xy(AreaAxis::Vertical, A::SpanSelfYStart),
        "span-self-y-end" => xy(AreaAxis::Vertical, A::SpanSelfYEnd),
        "block-start" => logical(AreaFamily::Logical, AreaAxis::Block, A::Start),
        "block-end" => logical(AreaFamily::Logical, AreaAxis::Block, A::End),
        "span-block-start" => logical(AreaFamily::Logical, AreaAxis::Block, A::SpanStart),
        "span-block-end" => logical(AreaFamily::Logical, AreaAxis::Block, A::SpanEnd),
        "inline-start" => logical(AreaFamily::Logical, AreaAxis::Inline, A::Start),
        "inline-end" => logical(AreaFamily::Logical, AreaAxis::Inline, A::End),
        "span-inline-start" => logical(AreaFamily::Logical, AreaAxis::Inline, A::SpanStart),
        "span-inline-end" => logical(AreaFamily::Logical, AreaAxis::Inline, A::SpanEnd),
        "self-block-start" => logical(AreaFamily::SelfLogical, AreaAxis::Block, A::Start),
        "self-block-end" => logical(AreaFamily::SelfLogical, AreaAxis::Block, A::End),
        "span-self-block-start" => logical(AreaFamily::SelfLogical, AreaAxis::Block, A::SpanStart),
        "span-self-block-end" => logical(AreaFamily::SelfLogical, AreaAxis::Block, A::SpanEnd),
        "self-inline-start" => logical(AreaFamily::SelfLogical, AreaAxis::Inline, A::Start),
        "self-inline-end" => logical(AreaFamily::SelfLogical, AreaAxis::Inline, A::End),
        "span-self-inline-start" => {
            logical(AreaFamily::SelfLogical, AreaAxis::Inline, A::SpanStart)
        }
        "span-self-inline-end" => logical(AreaFamily::SelfLogical, AreaAxis::Inline, A::SpanEnd),
        "start" => short(AreaFamily::ShortLogical, A::Start),
        "end" => short(AreaFamily::ShortLogical, A::End),
        "span-start" => short(AreaFamily::ShortLogical, A::SpanStart),
        "span-end" => short(AreaFamily::ShortLogical, A::SpanEnd),
        "self-start" => short(AreaFamily::ShortSelf, A::Start),
        "self-end" => short(AreaFamily::ShortSelf, A::End),
        "span-self-start" => short(AreaFamily::ShortSelf, A::SpanStart),
        "span-self-end" => short(AreaFamily::ShortSelf, A::SpanEnd),
        _ => None,
    }
}

/// `position-area`: `none | <position-area>` (CSS Anchor Positioning 1 §3.1). The
/// unambiguous keywords of the accepted family get one axis, the ambiguous one takes the
/// opposite axis; two ambiguous keywords are block-axis then inline-axis; a single
/// unambiguous keyword gets `span-all` on the other axis and a single ambiguous one is
/// repeated. Only one keyword of each axis is accepted.
fn parse_position_area(toks: &[Token]) -> Option<crate::PositionArea> {
    use crate::PositionArea as P;
    use crate::PositionAreaAxis as A;
    if toks.is_empty() || toks.len() > 2 {
        return None;
    }
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(P::None);
    }
    let a = area_token(&toks[0])?;
    if toks.len() == 1 {
        return Some(match a.family {
            None => P::Logical {
                block: a.value,
                inline: a.value,
            },
            Some(AreaFamily::Xy) => match a.axis {
                Some(AreaAxis::Horizontal) => P::Physical {
                    horizontal: a.value,
                    vertical: A::SpanAll,
                },
                Some(AreaAxis::Vertical) => P::Physical {
                    horizontal: A::SpanAll,
                    vertical: a.value,
                },
                _ => return None,
            },
            Some(AreaFamily::Logical) => match a.axis {
                Some(AreaAxis::Block) => P::Logical {
                    block: a.value,
                    inline: A::SpanAll,
                },
                Some(AreaAxis::Inline) => P::Logical {
                    block: A::SpanAll,
                    inline: a.value,
                },
                _ => return None,
            },
            Some(AreaFamily::SelfLogical) => match a.axis {
                Some(AreaAxis::Block) => P::SelfLogical {
                    block: a.value,
                    inline: A::SpanAll,
                },
                Some(AreaAxis::Inline) => P::SelfLogical {
                    block: A::SpanAll,
                    inline: a.value,
                },
                _ => return None,
            },
            Some(AreaFamily::ShortLogical) => P::Logical {
                block: a.value,
                inline: a.value,
            },
            Some(AreaFamily::ShortSelf) => P::SelfLogical {
                block: a.value,
                inline: a.value,
            },
        });
    }
    let b = area_token(&toks[1])?;
    // The family a pair belongs to: the explicit family of a token; `center` and
    // `span-all` fit every family; short logical and short self keywords are both
    // ambiguous about their axis and belong to their own family.
    let family = match (a.family, b.family) {
        (None, None) => AreaFamily::ShortLogical,
        (None, Some(f)) | (Some(f), None) => f,
        (Some(f), Some(g)) if f == g => f,
        _ => return None,
    };
    let logical = |block, inline| {
        if family == AreaFamily::Logical {
            P::Logical { block, inline }
        } else {
            P::SelfLogical { block, inline }
        }
    };
    match family {
        AreaFamily::Xy => {
            let (h, v) = match (a.axis, b.axis) {
                (Some(AreaAxis::Horizontal), Some(AreaAxis::Vertical)) => (a.value, b.value),
                (Some(AreaAxis::Vertical), Some(AreaAxis::Horizontal)) => (b.value, a.value),
                (Some(AreaAxis::Horizontal), None) => (a.value, b.value),
                (None, Some(AreaAxis::Horizontal)) => (b.value, a.value),
                (Some(AreaAxis::Vertical), None) => (b.value, a.value),
                (None, Some(AreaAxis::Vertical)) => (a.value, b.value),
                // Two keywords on the same axis.
                _ => return None,
            };
            Some(P::Physical {
                horizontal: h,
                vertical: v,
            })
        }
        AreaFamily::Logical | AreaFamily::SelfLogical => {
            // One keyword per axis: an explicit keyword takes its axis and the other
            // (ambiguous, or the explicit keyword of the other axis) the remaining one.
            let (block, inline) = match (a.axis, b.axis) {
                (Some(AreaAxis::Block), Some(AreaAxis::Inline)) => (a.value, b.value),
                (Some(AreaAxis::Inline), Some(AreaAxis::Block)) => (b.value, a.value),
                (Some(AreaAxis::Block), None) => (a.value, b.value),
                (None, Some(AreaAxis::Block)) => (b.value, a.value),
                (Some(AreaAxis::Inline), None) => (b.value, a.value),
                (None, Some(AreaAxis::Inline)) => (a.value, b.value),
                _ => return None,
            };
            Some(logical(block, inline))
        }
        AreaFamily::ShortLogical | AreaFamily::ShortSelf => {
            // Both are ambiguous about the axis: the first is the block axis and the
            // second the inline axis.
            let block = a.value;
            let inline = b.value;
            Some(if family == AreaFamily::ShortLogical {
                P::Logical { block, inline }
            } else {
                P::SelfLogical { block, inline }
            })
        }
    }
}

/// A `position-try-order` keyword (`normal`, `most-width`, ...).
fn parse_position_try_order(toks: &[Token]) -> Option<crate::PositionTryOrder> {
    use crate::PositionTryOrder as O;
    let [t] = toks else {
        return None;
    };
    Some(match kw(t)?.as_str() {
        "normal" => O::Normal,
        "most-width" => O::MostWidth,
        "most-height" => O::MostHeight,
        "most-block-size" => O::MostBlockSize,
        "most-inline-size" => O::MostInlineSize,
        _ => return None,
    })
}

/// `position-try-fallbacks`: `none | [ <dashed-ident> || <try-tactic> ]#` (CSS Anchor
/// Positioning 1 §4.1): at most [`crate::MAX_POSITION_TRY_FALLBACKS`] comma-separated
/// items of a name and/or try tactic keywords, each at most once per item.
fn parse_position_try_fallbacks(toks: &[Token]) -> Option<Vec<crate::PositionTryFallback>> {
    if toks.is_empty() {
        return None;
    }
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(Vec::new());
    }
    // Each item has at most 4 components (a name and up to 3 tactics); check before
    // splitting, so a huge list is rejected without allocating.
    if toks.len() > 5 * crate::MAX_POSITION_TRY_FALLBACKS - 1 {
        return None;
    }
    let parts = split_commas(toks);
    if parts.len() > crate::MAX_POSITION_TRY_FALLBACKS {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let comps = components(part)?;
        if comps.is_empty() || comps.len() > 4 {
            return None;
        }
        let mut name: Option<Arc<str>> = None;
        let mut tactic = crate::PositionTryTactic::default();
        for c in comps {
            let [t] = c else {
                return None;
            };
            if let Some(k) = kw(t) {
                let dup = match k.as_str() {
                    "flip-block" => {
                        let d = tactic.flip_block;
                        tactic.flip_block = true;
                        d
                    }
                    "flip-inline" => {
                        let d = tactic.flip_inline;
                        tactic.flip_inline = true;
                        d
                    }
                    "flip-start" => {
                        let d = tactic.flip_start;
                        tactic.flip_start = true;
                        d
                    }
                    _ => false,
                };
                if dup {
                    return None;
                }
                if matches!(k.as_str(), "flip-block" | "flip-inline" | "flip-start") {
                    continue;
                }
            }
            if name.is_some() {
                return None;
            }
            name = Some(Arc::from(dashed_ident(t)?));
        }
        if name.is_none() && tactic.is_none() {
            return None;
        }
        out.push(crate::PositionTryFallback { name, tactic });
    }
    Some(out)
}

/// The `position-try` shorthand: `normal | [<'position-try-order'> ||
/// <'position-try-fallbacks'>]` (CSS Anchor Positioning 1 §4.4). `normal` alone resets
/// both longhands; an omitted longhand gets its initial value.
fn parse_position_try_shorthand(
    toks: &[Token],
) -> Option<(Vec<crate::PositionTryFallback>, crate::PositionTryOrder)> {
    if let [t] = toks
        && kw(t).as_deref() == Some("normal")
    {
        return Some((Vec::new(), crate::PositionTryOrder::Normal));
    }
    let comps = components(toks)?;
    if comps.is_empty() {
        return None;
    }
    // An order keyword is one of the components; the others are the fallback list.
    let mut order: Option<crate::PositionTryOrder> = None;
    let mut rest: Vec<Token> = Vec::new();
    for c in comps {
        if let Some(o) = parse_position_try_order(c) {
            if order.replace(o).is_some() {
                return None;
            }
            continue;
        }
        rest.extend_from_slice(c);
    }
    let order = order.unwrap_or(crate::PositionTryOrder::Normal);
    if rest.is_empty() {
        return Some((Vec::new(), order));
    }
    let fallbacks = parse_position_try_fallbacks(&rest)?;
    Some((fallbacks, order))
}

/// `container-type`: `normal | [ [ size | inline-size ] || scroll-state ]` (CSS Conditional Rules
/// 5 §5.1). `size` and `inline-size` are mutually exclusive and no keyword may repeat.
fn parse_container_type(toks: &[Token]) -> Option<crate::ContainerType> {
    if toks.is_empty() {
        return None;
    }
    if toks.len() == 1 && kw(&toks[0])?.as_str() == "normal" {
        return Some(crate::ContainerType::Normal);
    }
    let (mut size, mut inline, mut scroll) = (false, false, false);
    for tok in toks {
        match kw(tok)?.as_str() {
            "size" if !size && !inline => size = true,
            "inline-size" if !size && !inline => inline = true,
            "scroll-state" if !scroll => scroll = true,
            _ => return None,
        }
    }
    Some(match (size, inline, scroll) {
        (true, false, true) => crate::ContainerType::SizeScrollState,
        (false, true, true) => crate::ContainerType::InlineSizeScrollState,
        (true, false, false) => crate::ContainerType::Size,
        (false, true, false) => crate::ContainerType::InlineSize,
        (false, false, true) => crate::ContainerType::ScrollState,
        _ => return None,
    })
}

/// A specified grid track breadth.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecBreadth {
    FitContent(Lp),
    Length(Lp),
    /// A `calc-size()` breadth (CSS Box Sizing 4 §7), resolved by the grid track sizing
    /// algorithm.
    CalcSize(Box<SpecCalcSize>),
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
}

/// A specified `grid-template-columns` / `-rows` value.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SpecTemplate {
    pub(crate) tracks: Vec<SpecTrack>,
    /// (line in `0..=tracks.len()`, name, written after the auto repeat).
    pub(crate) names: Vec<(usize, Arc<str>, bool)>,
    pub(crate) repeat: Option<SpecRepeat>,
    /// `subgrid`: the tracks come from the parent grid (CSS Grid 2 §7.2.5).
    pub(crate) subgrid: bool,
    pub(crate) masonry: bool,
    /// The line names of a subgrid's `repeat(auto-fill, <line-names>+)`, one pattern entry per
    /// line.
    pub(crate) auto_names: Vec<Vec<Arc<str>>>,
}

/// A specified `repeat(auto-fill | auto-fit, ...)`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecRepeat {
    pub(crate) fit: bool,
    pub(crate) at: usize,
    pub(crate) tracks: Vec<SpecTrack>,
    pub(crate) names: Vec<(usize, Arc<str>)>,
}

/// A specified grid track size (`min` and `max` of `minmax()`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecTrack {
    pub(crate) min: SpecBreadth,
    pub(crate) max: SpecBreadth,
}

/// One specified `box-shadow` layer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShadowSpec {
    pub(crate) color: ColorValue,
    pub(crate) x: Lp,
    pub(crate) y: Lp,
    /// Never negative.
    pub(crate) blur: Lp,
    pub(crate) spread: Lp,
    pub(crate) inset: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DeclValue {
    Inherit,
    Initial,
    Unset,
    /// `revert` / `revert-layer`: resolved while sorting the cascade (Cascade 5 §7.3), so
    /// they never reach the computed-value step.
    Revert,
    RevertLayer,
    Specified(Value),
}

/// One declaration: a longhand (shorthands are expanded at parse time), a longhand whose
/// value contains `var()`, or a custom property.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub(crate) kind: DeclKind,
    pub(crate) important: bool,
    /// Valid in quirks mode only (see [`crate::quirks`]).
    pub(crate) quirk: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DeclKind {
    /// A longhand with a value parsed at parse time.
    Longhand(Prop, DeclValue),
    /// A longhand set by a declaration containing `var()`, parsed at computed-value time.
    /// All longhands of one shorthand share the same pending value.
    Pending(Prop, Arc<PendingValue>),
    /// A custom property (`--name`, case-sensitive).
    Custom(Arc<str>, CustomValue),
    /// A flow-relative property (`margin-inline-start`, ...): the longhand (a `Longhand` or
    /// `Pending`) to apply under each `(writing mode, direction)` flow, in
    /// `crate::logical::flow_index` order. The cascade picks one by the element's computed
    /// writing mode and direction, in declaration order.
    Logical(Box<[DeclKind; crate::logical::FLOWS]>),
}

type Out = Vec<(Prop, DeclValue)>;

fn spec(out: &mut Out, p: Prop, v: Value) {
    out.push((p, DeclValue::Specified(v)));
}

fn ident(tok: &Token) -> Option<&str> {
    match tok {
        Token::Ident(s) => Some(s),
        _ => None,
    }
}

fn white_space_collapse(tok: &Token) -> Option<WhiteSpaceCollapse> {
    match kw(tok)?.as_str() {
        "collapse" => Some(WhiteSpaceCollapse::Collapse),
        "preserve" => Some(WhiteSpaceCollapse::Preserve),
        "preserve-breaks" => Some(WhiteSpaceCollapse::PreserveBreaks),
        "preserve-spaces" => Some(WhiteSpaceCollapse::PreserveSpaces),
        "break-spaces" => Some(WhiteSpaceCollapse::BreakSpaces),
        _ => None,
    }
}

/// One keyword of `white-space-trim`: `discard-before`, `discard-after` or `discard-inner`.
fn white_space_trim_keyword(tok: &Token) -> Option<WhiteSpaceTrim> {
    let mut t = WhiteSpaceTrim::NONE;
    match kw(tok)?.as_str() {
        "discard-before" => t.discard_before = true,
        "discard-after" => t.discard_after = true,
        "discard-inner" => t.discard_inner = true,
        _ => return None,
    }
    Some(t)
}

/// `white-space-trim`: `none | discard-before || discard-after || discard-inner`: `none`
/// alone, otherwise 1 to 3 distinct discard keywords in any order (CSS Text 4 §4.2).
fn parse_white_space_trim(toks: &[Token]) -> Option<WhiteSpaceTrim> {
    if toks.is_empty() || toks.len() > 3 {
        return None;
    }
    if toks.len() == 1 && kw(&toks[0]).as_deref() == Some("none") {
        return Some(WhiteSpaceTrim::NONE);
    }
    let mut out = WhiteSpaceTrim::NONE;
    for t in toks {
        let k = white_space_trim_keyword(t)?;
        if (k.discard_before && out.discard_before)
            || (k.discard_after && out.discard_after)
            || (k.discard_inner && out.discard_inner)
        {
            return None;
        }
        out.discard_before |= k.discard_before;
        out.discard_after |= k.discard_after;
        out.discard_inner |= k.discard_inner;
    }
    Some(out)
}

fn wrap_mode(tok: &Token) -> Option<TextWrapMode> {
    match kw(tok)?.as_str() {
        "wrap" => Some(TextWrapMode::Wrap),
        "nowrap" => Some(TextWrapMode::Nowrap),
        _ => None,
    }
}

/// `pretty` keeps the last line of a block from being much shorter than the others; `stable`
/// is a hint that layout treats as `auto` (nothing is re-flowed on edit).
fn wrap_style(tok: &Token) -> Option<TextWrapStyle> {
    match kw(tok)?.as_str() {
        "auto" => Some(TextWrapStyle::Auto),
        "balance" => Some(TextWrapStyle::Balance),
        "pretty" => Some(TextWrapStyle::Pretty),
        "stable" => Some(TextWrapStyle::Stable),
        _ => None,
    }
}

/// One keyword of `text-box-trim`: `none | trim-start | trim-end | trim-both`.
fn trim_keyword(tok: &Token) -> Option<crate::TextBoxTrim> {
    match kw(tok)?.as_str() {
        "none" => Some(crate::TextBoxTrim::None),
        "trim-start" => Some(crate::TextBoxTrim::TrimStart),
        "trim-end" => Some(crate::TextBoxTrim::TrimEnd),
        "trim-both" => Some(crate::TextBoxTrim::TrimBoth),
        _ => None,
    }
}

/// The `<text-edge>` grammar of `text-box-edge` and `line-fit-edge` (CSS Inline Layout 3
/// §5.2): an over keyword (`text`, `cap`, `ex`, `ideographic`, `ideographic-ink`), an under
/// keyword (`text`, `alphabetic`, `ideographic`, `ideographic-ink`), or a single keyword. A
/// single `text`, `ideographic` or `ideographic-ink` sets both edges to it; a single `cap` or
/// `ex` implies `text` for the under edge. A lone `alphabetic` is invalid.
fn parse_text_edge_tokens(toks: &[&Token]) -> Option<(crate::TextBoxOver, crate::TextBoxUnder)> {
    use crate::{TextBoxOver, TextBoxUnder};
    let word = |t: &Token| kw(t);
    match toks {
        [t] => match word(t)?.as_str() {
            "text" => Some((TextBoxOver::Text, TextBoxUnder::Text)),
            "ideographic" => Some((TextBoxOver::Ideographic, TextBoxUnder::Ideographic)),
            "ideographic-ink" => Some((TextBoxOver::IdeographicInk, TextBoxUnder::IdeographicInk)),
            "cap" => Some((TextBoxOver::Cap, TextBoxUnder::Text)),
            "ex" => Some((TextBoxOver::Ex, TextBoxUnder::Text)),
            _ => None,
        },
        [o, u] => {
            let over = match word(o)?.as_str() {
                "text" => TextBoxOver::Text,
                "cap" => TextBoxOver::Cap,
                "ex" => TextBoxOver::Ex,
                "ideographic" => TextBoxOver::Ideographic,
                "ideographic-ink" => TextBoxOver::IdeographicInk,
                _ => return None,
            };
            let under = match word(u)?.as_str() {
                "text" => TextBoxUnder::Text,
                "alphabetic" => TextBoxUnder::Alphabetic,
                "ideographic" => TextBoxUnder::Ideographic,
                "ideographic-ink" => TextBoxUnder::IdeographicInk,
                _ => return None,
            };
            Some((over, under))
        }
        _ => None,
    }
}

/// `text-box-edge`: `auto | <text-edge>` (CSS Inline Layout 3 §6.3).
fn parse_text_box_edge_tokens(toks: &[&Token]) -> Option<crate::TextBoxEdge> {
    if let [t] = toks
        && kw(t).as_deref() == Some("auto")
    {
        return Some(crate::TextBoxEdge::Auto);
    }
    let (over, under) = parse_text_edge_tokens(toks)?;
    Some(crate::TextBoxEdge::Edges { over, under })
}

/// `line-fit-edge`: `leading | <text-edge>` (CSS Inline Layout 3 §5.2).
fn parse_line_fit_edge_tokens(toks: &[&Token]) -> Option<crate::LineFitEdge> {
    if let [t] = toks
        && kw(t).as_deref() == Some("leading")
    {
        return Some(crate::LineFitEdge::Leading);
    }
    let (over, under) = parse_text_edge_tokens(toks)?;
    Some(crate::LineFitEdge::Edges { over, under })
}

/// A legacy `<compat-auto>` keyword of `appearance`; all of them behave like `auto`.
fn compat_appearance(k: &str) -> Option<crate::CompatAppearance> {
    use crate::CompatAppearance::*;
    Some(match k {
        "searchfield" => Searchfield,
        "textarea" => Textarea,
        "push-button" => PushButton,
        "square-button" => SquareButton,
        "menulist-button" => MenulistButton,
        "button" => Button,
        "textfield" => Textfield,
        "checkbox" => Checkbox,
        "radio" => Radio,
        "menulist" => Menulist,
        "listbox" => Listbox,
        "meter" => Meter,
        "progress-bar" => ProgressBar,
        "slider-horizontal" => SliderHorizontal,
        _ => return None,
    })
}

fn kw(tok: &Token) -> Option<String> {
    ident(tok).map(|s| s.to_ascii_lowercase())
}

/// All longhands a property name (longhand or shorthand) sets, for CSS-wide keywords.
pub(crate) fn longhands_of(name: &str) -> Option<Vec<Prop>> {
    let all = |f: fn(Side) -> Prop| SIDES.iter().map(|&s| f(s)).collect::<Vec<_>>();
    let border_all = || {
        let mut v = all(Prop::border_width);
        v.extend(all(Prop::border_style));
        v.extend(all(Prop::border_color));
        v
    };
    let one_side = |s: Side| {
        vec![
            Prop::border_width(s),
            Prop::border_style(s),
            Prop::border_color(s),
        ]
    };
    Some(match name {
        "display" => vec![Prop::Display, Prop::WebkitBox],
        "color" => vec![Prop::Color],
        "background-color" => vec![Prop::BackgroundColor],
        "content" => vec![Prop::Content],
        "counter-reset" => vec![Prop::CounterReset],
        "counter-increment" => vec![Prop::CounterIncrement],
        "counter-set" => vec![Prop::CounterSet],
        "quotes" => vec![Prop::Quotes],
        "text-overflow" => vec![Prop::TextOverflow],
        "scrollbar-width" => vec![Prop::ScrollbarWidth],
        "scrollbar-gutter" => vec![Prop::ScrollbarGutter],
        "scrollbar-color" => vec![Prop::ScrollbarColor],
        "background-image" => vec![Prop::BackgroundImage],
        "background-size" => vec![Prop::BackgroundSize],
        "background-repeat" => vec![Prop::BackgroundRepeat],
        "background-origin" => vec![Prop::BackgroundOrigin],
        "background-clip" => vec![Prop::BackgroundClip],
        "background-attachment" => vec![Prop::BackgroundAttachment],
        "background-blend-mode" => vec![Prop::BackgroundBlendMode],
        "background-position-x" => vec![Prop::BackgroundPositionX],
        "background-position-y" => vec![Prop::BackgroundPositionY],
        "background-position" => vec![Prop::BackgroundPositionX, Prop::BackgroundPositionY],
        "background" => vec![
            Prop::BackgroundColor,
            Prop::BackgroundImage,
            Prop::BackgroundSize,
            Prop::BackgroundRepeat,
            Prop::BackgroundOrigin,
            Prop::BackgroundClip,
            Prop::BackgroundAttachment,
            Prop::BackgroundBlendMode,
            Prop::BackgroundPositionX,
            Prop::BackgroundPositionY,
        ],
        "margin" => all(Prop::margin),
        "margin-top" => vec![Prop::MarginTop],
        "margin-right" => vec![Prop::MarginRight],
        "margin-bottom" => vec![Prop::MarginBottom],
        "margin-left" => vec![Prop::MarginLeft],
        "scroll-margin" => all(Prop::scroll_margin),
        "scroll-margin-top" => vec![Prop::ScrollMarginTop],
        "scroll-margin-right" => vec![Prop::ScrollMarginRight],
        "scroll-margin-bottom" => vec![Prop::ScrollMarginBottom],
        "scroll-margin-left" => vec![Prop::ScrollMarginLeft],
        "scroll-padding" => all(Prop::scroll_padding),
        "scroll-padding-top" => vec![Prop::ScrollPaddingTop],
        "scroll-padding-right" => vec![Prop::ScrollPaddingRight],
        "scroll-padding-bottom" => vec![Prop::ScrollPaddingBottom],
        "scroll-padding-left" => vec![Prop::ScrollPaddingLeft],
        "scroll-snap-type" => vec![Prop::ScrollSnapType],
        "scroll-snap-align" => vec![Prop::ScrollSnapAlign],
        "scroll-snap-stop" => vec![Prop::ScrollSnapStop],
        "overscroll-behavior" => vec![Prop::OverscrollBehaviorX, Prop::OverscrollBehaviorY],
        "overscroll-behavior-x" => vec![Prop::OverscrollBehaviorX],
        "overscroll-behavior-y" => vec![Prop::OverscrollBehaviorY],
        "anchor-name" => vec![Prop::AnchorName],
        "position-anchor" => vec![Prop::PositionAnchor],
        "anchor-scope" => vec![Prop::AnchorScope],
        "position-area" => vec![Prop::PositionArea],
        "position-try-fallbacks" => vec![Prop::PositionTryFallbacks],
        "position-try-order" => vec![Prop::PositionTryOrder],
        "interpolate-size" => vec![Prop::InterpolateSize],
        "position-try" => vec![Prop::PositionTryFallbacks, Prop::PositionTryOrder],
        "padding" => all(Prop::padding),
        "padding-top" => vec![Prop::PaddingTop],
        "padding-right" => vec![Prop::PaddingRight],
        "padding-bottom" => vec![Prop::PaddingBottom],
        "padding-left" => vec![Prop::PaddingLeft],
        "border-width" => all(Prop::border_width),
        "border-style" => all(Prop::border_style),
        "border-color" => all(Prop::border_color),
        "border-top-width" => vec![Prop::BorderTopWidth],
        "border-right-width" => vec![Prop::BorderRightWidth],
        "border-bottom-width" => vec![Prop::BorderBottomWidth],
        "border-left-width" => vec![Prop::BorderLeftWidth],
        "border-top-style" => vec![Prop::BorderTopStyle],
        "border-right-style" => vec![Prop::BorderRightStyle],
        "border-bottom-style" => vec![Prop::BorderBottomStyle],
        "border-left-style" => vec![Prop::BorderLeftStyle],
        "border-top-color" => vec![Prop::BorderTopColor],
        "border-right-color" => vec![Prop::BorderRightColor],
        "border-bottom-color" => vec![Prop::BorderBottomColor],
        "border-left-color" => vec![Prop::BorderLeftColor],
        "outline" => vec![Prop::OutlineWidth, Prop::OutlineStyle, Prop::OutlineColor],
        "outline-width" => vec![Prop::OutlineWidth],
        "outline-style" => vec![Prop::OutlineStyle],
        "outline-color" => vec![Prop::OutlineColor],
        "outline-offset" => vec![Prop::OutlineOffset],
        "column-count" => vec![Prop::ColumnCount],
        "column-width" => vec![Prop::ColumnWidth],
        "columns" => vec![Prop::ColumnWidth, Prop::ColumnCount],
        "column-rule-width" => vec![Prop::ColumnRuleWidth],
        "column-rule-style" => vec![Prop::ColumnRuleStyle],
        "column-rule-color" => vec![Prop::ColumnRuleColor],
        "row-rule-width" => vec![Prop::RowRuleWidth],
        "row-rule-style" => vec![Prop::RowRuleStyle],
        "row-rule-color" => vec![Prop::RowRuleColor],
        "rule-width" => vec![Prop::ColumnRuleWidth, Prop::RowRuleWidth],
        "rule-style" => vec![Prop::ColumnRuleStyle, Prop::RowRuleStyle],
        "rule-color" => vec![Prop::ColumnRuleColor, Prop::RowRuleColor],
        "column-rule" => vec![
            Prop::ColumnRuleWidth,
            Prop::ColumnRuleStyle,
            Prop::ColumnRuleColor,
        ],
        "column-fill" => vec![Prop::ColumnFill],
        "column-span" => vec![Prop::ColumnSpan],
        "break-before" => vec![Prop::BreakBefore],
        "break-after" => vec![Prop::BreakAfter],
        "break-inside" => vec![Prop::BreakInside],
        "page-break-before" => vec![Prop::BreakBefore],
        "page-break-after" => vec![Prop::BreakAfter],
        "page-break-inside" => vec![Prop::BreakInside],
        "border" => {
            // `border` resets the `border-image-*` longhands too (CSS Backgrounds 3 §4.4).
            let mut v = border_all();
            v.extend(BORDER_IMAGE_PROPS);
            v
        }
        "border-image-source" => vec![Prop::BorderImageSource],
        "border-image-slice" => vec![Prop::BorderImageSlice],
        "border-image-width" => vec![Prop::BorderImageWidth],
        "border-image-outset" => vec![Prop::BorderImageOutset],
        "border-image-repeat" => vec![Prop::BorderImageRepeat],
        "border-image" => BORDER_IMAGE_PROPS.to_vec(),
        "border-top" => one_side(Side::Top),
        "border-right" => one_side(Side::Right),
        "border-bottom" => one_side(Side::Bottom),
        "border-left" => one_side(Side::Left),
        "width" => vec![Prop::Width],
        "height" => vec![Prop::Height],
        "font" => vec![
            Prop::FontStyle,
            Prop::FontWeight,
            Prop::FontSize,
            Prop::LineHeight,
            Prop::FontFamily,
            Prop::FontPalette,
            Prop::FontVariantCaps,
            Prop::FontVariantAlternates,
            Prop::FontVariantLigatures,
            Prop::FontVariantNumeric,
            Prop::FontVariantEmoji,
            Prop::FontFeatureSettings,
            Prop::FontKerning,
            Prop::FontStretch,
            Prop::FontOpticalSizing,
            Prop::FontVariationSettings,
            Prop::FontSizeAdjust,
        ],
        "min-width" => vec![Prop::MinWidth],
        "max-width" => vec![Prop::MaxWidth],
        "min-height" => vec![Prop::MinHeight],
        "max-height" => vec![Prop::MaxHeight],
        "box-sizing" => vec![Prop::BoxSizing],
        "field-sizing" => vec![Prop::FieldSizing],
        "box-decoration-break" => vec![Prop::BoxDecorationBreak],
        "font-size" => vec![Prop::FontSize],
        "font-weight" => vec![Prop::FontWeight],
        "font-style" => vec![Prop::FontStyle],
        "font-palette" => vec![Prop::FontPalette],
        "font-variant" => vec![
            Prop::FontVariantLigatures,
            Prop::FontVariantCaps,
            Prop::FontVariantAlternates,
            Prop::FontVariantNumeric,
            Prop::FontVariantEastAsian,
            Prop::FontVariantPosition,
            Prop::FontVariantEmoji,
        ],
        "font-variant-caps" => vec![Prop::FontVariantCaps],
        "font-variant-alternates" => vec![Prop::FontVariantAlternates],
        "font-variant-east-asian" => vec![Prop::FontVariantEastAsian],
        "font-variant-emoji" => vec![Prop::FontVariantEmoji],
        "font-variant-ligatures" => vec![Prop::FontVariantLigatures],
        "font-variant-numeric" => vec![Prop::FontVariantNumeric],
        "font-variant-position" => vec![Prop::FontVariantPosition],
        "font-feature-settings" => vec![Prop::FontFeatureSettings],
        "font-kerning" => vec![Prop::FontKerning],
        "font-stretch" | "font-width" => vec![Prop::FontStretch],
        "font-optical-sizing" => vec![Prop::FontOpticalSizing],
        "font-variation-settings" => vec![Prop::FontVariationSettings],
        "font-size-adjust" => vec![Prop::FontSizeAdjust],
        "ruby-position" => vec![Prop::RubyPosition],
        "ruby-align" => vec![Prop::RubyAlign],
        "orphans" => vec![Prop::Orphans],
        "widows" => vec![Prop::Widows],
        "font-synthesis" => vec![
            Prop::FontSynthesisWeight,
            Prop::FontSynthesisStyle,
            Prop::FontSynthesisSmallCaps,
            Prop::FontSynthesisPosition,
        ],
        "font-synthesis-weight" => vec![Prop::FontSynthesisWeight],
        "font-synthesis-style" => vec![Prop::FontSynthesisStyle],
        "font-synthesis-position" => vec![Prop::FontSynthesisPosition],
        "font-synthesis-small-caps" => vec![Prop::FontSynthesisSmallCaps],
        "font-family" => vec![Prop::FontFamily],
        "line-height" => vec![Prop::LineHeight],
        "text-align" => vec![Prop::TextAlign],
        "text-align-last" => vec![Prop::TextAlignLast],
        "text-justify" => vec![Prop::TextJustify],
        "text-combine-upright" => vec![Prop::TextCombineUpright],
        "text-autospace" => vec![Prop::TextAutospace],
        "text-spacing-trim" => vec![Prop::TextSpacingTrim],
        "direction" => vec![Prop::Direction],
        "unicode-bidi" => vec![Prop::UnicodeBidi],
        "writing-mode" => vec![Prop::WritingMode],
        "text-orientation" => vec![Prop::TextOrientation],
        "white-space" => vec![
            Prop::WhiteSpaceCollapse,
            Prop::TextWrapMode,
            Prop::WhiteSpaceTrim,
        ],
        "white-space-collapse" => vec![Prop::WhiteSpaceCollapse],
        "white-space-trim" => vec![Prop::WhiteSpaceTrim],
        "text-wrap" => vec![Prop::TextWrapMode, Prop::TextWrapStyle],
        "text-wrap-mode" => vec![Prop::TextWrapMode],
        "text-wrap-style" => vec![Prop::TextWrapStyle],
        "text-box-trim" => vec![Prop::TextBoxTrim],
        "text-box-edge" => vec![Prop::TextBoxEdge],
        "text-box" => vec![Prop::TextBoxTrim, Prop::TextBoxEdge],
        "line-fit-edge" => vec![Prop::LineFitEdge],
        "line-clamp" | "-webkit-line-clamp" => vec![Prop::LineClamp],
        "-webkit-box-orient" => vec![Prop::WebkitBoxOrient],
        "-webkit-box-align" => vec![Prop::WebkitBoxAlign],
        "-webkit-box-pack" => vec![Prop::WebkitBoxPack],
        "-webkit-box-direction" => vec![Prop::WebkitBoxDirection],
        "-webkit-box-flex" => vec![Prop::WebkitBoxFlex],
        "visibility" => vec![Prop::Visibility],
        "touch-action" => vec![Prop::TouchAction],
        "scroll-behavior" => vec![Prop::ScrollBehavior],
        "pointer-events" => vec![Prop::PointerEvents],
        "cursor" => vec![Prop::Cursor],
        "user-select" | "-webkit-user-select" => vec![Prop::UserSelect],
        "box-shadow" => vec![Prop::BoxShadow],
        "text-shadow" => vec![Prop::TextShadow],
        "text-transform" => vec![Prop::TextTransform],
        "letter-spacing" => vec![Prop::LetterSpacing],
        "word-spacing" => vec![Prop::WordSpacing],
        "tab-size" => vec![Prop::TabSize],
        "border-spacing" => vec![Prop::BorderSpacing],
        "border-collapse" => vec![Prop::BorderCollapse],
        "caption-side" => vec![Prop::CaptionSide],
        "contain" => vec![Prop::Contain],
        "content-visibility" => vec![Prop::ContentVisibility],
        "contain-intrinsic-width" => vec![Prop::ContainIntrinsicWidth],
        "contain-intrinsic-height" => vec![Prop::ContainIntrinsicHeight],
        "contain-intrinsic-size" => vec![Prop::ContainIntrinsicWidth, Prop::ContainIntrinsicHeight],
        "table-layout" => vec![Prop::TableLayout],
        "empty-cells" => vec![Prop::EmptyCells],
        "text-indent" => vec![Prop::TextIndent],
        "vertical-align" => vec![
            Prop::VerticalAlign,
            Prop::AlignmentBaseline,
            Prop::BaselineSource,
        ],
        "baseline-source" => vec![Prop::BaselineSource],
        "alignment-baseline" => vec![Prop::AlignmentBaseline],
        "dominant-baseline" => vec![Prop::DominantBaseline],
        "math-depth" => vec![Prop::MathDepth],
        "math-style" => vec![Prop::MathStyle],
        "word-break" => vec![Prop::WordBreak],
        "flex-direction" => vec![Prop::FlexDirection],
        "flex-flow" => vec![Prop::FlexDirection, Prop::FlexWrap],
        "flex-wrap" => vec![Prop::FlexWrap],
        "align-content" => vec![Prop::AlignContent],
        "gap" | "grid-gap" => vec![Prop::RowGap, Prop::ColumnGap],
        "row-gap" | "grid-row-gap" => vec![Prop::RowGap],
        "column-gap" | "grid-column-gap" => vec![Prop::ColumnGap],
        "order" => vec![Prop::Order],
        "flex-grow" => vec![Prop::FlexGrow],
        "flex-shrink" => vec![Prop::FlexShrink],
        "flex-basis" => vec![Prop::FlexBasis],
        "flex" => vec![Prop::FlexGrow, Prop::FlexShrink, Prop::FlexBasis],
        "justify-content" => vec![Prop::JustifyContent],
        "align-items" => vec![Prop::AlignItems],
        "align-self" => vec![Prop::AlignSelf],
        "justify-items" => vec![Prop::JustifyItems],
        "justify-self" => vec![Prop::JustifySelf],
        "grid-template-columns" => vec![Prop::GridTemplateColumns],
        "grid-template-rows" => vec![Prop::GridTemplateRows],
        "grid-template-areas" => vec![Prop::GridTemplateAreas],
        "grid-template" => vec![
            Prop::GridTemplateRows,
            Prop::GridTemplateColumns,
            Prop::GridTemplateAreas,
        ],
        "grid" => vec![
            Prop::GridTemplateRows,
            Prop::GridTemplateColumns,
            Prop::GridTemplateAreas,
            Prop::GridAutoRows,
            Prop::GridAutoColumns,
            Prop::GridAutoFlow,
        ],
        "grid-area" => vec![
            Prop::GridRowStart,
            Prop::GridColumnStart,
            Prop::GridRowEnd,
            Prop::GridColumnEnd,
        ],
        "grid-auto-columns" => vec![Prop::GridAutoColumns],
        "grid-auto-rows" => vec![Prop::GridAutoRows],
        "grid-auto-flow" => vec![Prop::GridAutoFlow],
        "grid-lanes-direction" => vec![Prop::GridLanesDirection],
        "fit-tolerance" => vec![Prop::FitTolerance],
        "grid-column-start" => vec![Prop::GridColumnStart],
        "grid-column-end" => vec![Prop::GridColumnEnd],
        "grid-row-start" => vec![Prop::GridRowStart],
        "grid-row-end" => vec![Prop::GridRowEnd],
        "grid-column" => vec![Prop::GridColumnStart, Prop::GridColumnEnd],
        "grid-row" => vec![Prop::GridRowStart, Prop::GridRowEnd],
        // `word-wrap` is the legacy alias of `overflow-wrap` (CSS Text 3 §5.5).
        "overflow-wrap" | "word-wrap" => vec![Prop::OverflowWrap],
        "line-break" => vec![Prop::LineBreak],
        "hyphens" => vec![Prop::Hyphens],
        "list-style-type" => vec![Prop::ListStyleType],
        "list-style-position" => vec![Prop::ListStylePosition],
        "list-style-image" => vec![Prop::ListStyleImage],
        "list-style" => vec![
            Prop::ListStyleType,
            Prop::ListStylePosition,
            Prop::ListStyleImage,
        ],
        "text-decoration" => vec![
            Prop::TextDecorationLine,
            Prop::TextDecorationColor,
            Prop::TextDecorationStyle,
            Prop::TextDecorationThickness,
        ],
        "text-decoration-line" => vec![Prop::TextDecorationLine],
        "text-decoration-color" => vec![Prop::TextDecorationColor],
        "text-decoration-style" => vec![Prop::TextDecorationStyle],
        "text-decoration-thickness" => vec![Prop::TextDecorationThickness],
        "text-decoration-skip-ink" => vec![Prop::TextDecorationSkipInk],
        "hanging-punctuation" => vec![Prop::HangingPunctuation],
        "initial-letter" => vec![Prop::InitialLetter],
        "text-underline-offset" => vec![Prop::TextUnderlineOffset],
        "text-underline-position" => vec![Prop::TextUnderlinePosition],
        "text-emphasis-style" => vec![Prop::TextEmphasisStyle],
        "text-emphasis-color" => vec![Prop::TextEmphasisColor],
        "text-emphasis-position" => vec![Prop::TextEmphasisPosition],
        "text-emphasis" => vec![Prop::TextEmphasisStyle, Prop::TextEmphasisColor],
        "-webkit-text-stroke-width" => vec![Prop::WebkitTextStrokeWidth],
        "-webkit-text-stroke-color" => vec![Prop::WebkitTextStrokeColor],
        "-webkit-text-stroke" => vec![Prop::WebkitTextStrokeWidth, Prop::WebkitTextStrokeColor],
        "-webkit-text-fill-color" => vec![Prop::WebkitTextFillColor],
        "paint-order" => vec![Prop::PaintOrder],
        "opacity" => vec![Prop::Opacity],
        "transform" => vec![Prop::Transform],
        "transform-origin" => vec![Prop::TransformOrigin],
        "translate" => vec![Prop::Translate],
        "rotate" => vec![Prop::Rotate],
        "scale" => vec![Prop::Scale],
        "perspective" => vec![Prop::Perspective],
        "perspective-origin" => vec![Prop::PerspectiveOrigin],
        "filter" => vec![Prop::Filter],
        "backdrop-filter" => vec![Prop::BackdropFilter],
        "clip-path" => vec![Prop::ClipPath],
        "clip" => vec![Prop::Clip],
        "shape-outside" => vec![Prop::ShapeOutside],
        "shape-image-threshold" => vec![Prop::ShapeImageThreshold],
        "shape-margin" => vec![Prop::ShapeMargin],
        "mask-image" => vec![Prop::MaskImage],
        "mask-mode" => vec![Prop::MaskMode],
        "mask-repeat" => vec![Prop::MaskRepeat],
        "mask-position" => vec![Prop::MaskPosition],
        "mask-size" => vec![Prop::MaskSize],
        "mask-origin" => vec![Prop::MaskOrigin],
        "mask-clip" => vec![Prop::MaskClip],
        "mask-composite" => vec![Prop::MaskComposite],
        "mask-border-source" => vec![Prop::MaskBorderSource],
        "mask-border-slice" => vec![Prop::MaskBorderSlice],
        "mask-border-width" => vec![Prop::MaskBorderWidth],
        "mask-border-outset" => vec![Prop::MaskBorderOutset],
        "mask-border-repeat" => vec![Prop::MaskBorderRepeat],
        "mask-border-mode" => vec![Prop::MaskBorderMode],
        "mask-border" => MASK_BORDER_PROPS.to_vec(),
        "-webkit-mask-box-image-source" => vec![Prop::MaskBorderSource],
        "-webkit-mask-box-image-slice" => vec![Prop::MaskBorderSlice],
        "-webkit-mask-box-image-width" => vec![Prop::MaskBorderWidth],
        "-webkit-mask-box-image-outset" => vec![Prop::MaskBorderOutset],
        "-webkit-mask-box-image-repeat" => vec![Prop::MaskBorderRepeat],
        "-webkit-mask-box-image" => {
            let mut v = MASK_BORDER_PROPS.to_vec();
            v.retain(|p| *p != Prop::MaskBorderMode);
            v
        }
        "mask" => {
            let mut v = vec![
                Prop::MaskImage,
                Prop::MaskMode,
                Prop::MaskRepeat,
                Prop::MaskPosition,
                Prop::MaskSize,
                Prop::MaskOrigin,
                Prop::MaskClip,
                Prop::MaskComposite,
            ];
            v.extend(MASK_BORDER_PROPS);
            v
        }
        "mix-blend-mode" => vec![Prop::MixBlendMode],
        "isolation" => vec![Prop::Isolation],
        "backface-visibility" => vec![Prop::BackfaceVisibility],
        "transform-style" => vec![Prop::TransformStyle],
        "will-change" => vec![Prop::WillChange],
        "aspect-ratio" => vec![Prop::AspectRatio],
        "object-fit" => vec![Prop::ObjectFit],
        "object-position" => vec![Prop::ObjectPosition],
        "object-view-box" => vec![Prop::ObjectViewBox],
        "image-rendering" => vec![Prop::ImageRendering],
        "image-orientation" => vec![Prop::ImageOrientation],
        "accent-color" => vec![Prop::AccentColor],
        "caret-color" => vec![Prop::CaretColor],
        "fill" => vec![Prop::Fill],
        "stroke" => vec![Prop::Stroke],
        "fill-opacity" => vec![Prop::FillOpacity],
        "stroke-opacity" => vec![Prop::StrokeOpacity],
        "fill-rule" => vec![Prop::FillRule],
        "clip-rule" => vec![Prop::ClipRule],
        "stroke-width" => vec![Prop::StrokeWidth],
        "stroke-linecap" => vec![Prop::StrokeLinecap],
        "stroke-linejoin" => vec![Prop::StrokeLinejoin],
        "stroke-miterlimit" => vec![Prop::StrokeMiterlimit],
        "stroke-dasharray" => vec![Prop::StrokeDasharray],
        "stroke-dashoffset" => vec![Prop::StrokeDashoffset],
        "text-anchor" => vec![Prop::TextAnchor],
        "stop-color" => vec![Prop::StopColor],
        "stop-opacity" => vec![Prop::StopOpacity],
        "vector-effect" => vec![Prop::VectorEffect],
        "cx" => vec![Prop::Cx],
        "cy" => vec![Prop::Cy],
        "r" => vec![Prop::R],
        "rx" => vec![Prop::Rx],
        "ry" => vec![Prop::Ry],
        "x" => vec![Prop::X],
        "y" => vec![Prop::Y],
        "d" => vec![Prop::D],
        "appearance" => vec![Prop::Appearance],
        "color-scheme" => vec![Prop::ColorScheme],
        "animation-name" => vec![Prop::AnimationName],
        "animation-duration" => vec![Prop::AnimationDuration],
        "animation-timing-function" => vec![Prop::AnimationTimingFunction],
        "animation-delay" => vec![Prop::AnimationDelay],
        "animation-iteration-count" => vec![Prop::AnimationIterationCount],
        "animation-direction" => vec![Prop::AnimationDirection],
        "animation-fill-mode" => vec![Prop::AnimationFillMode],
        "animation-play-state" => vec![Prop::AnimationPlayState],
        "animation-composition" => vec![Prop::AnimationComposition],
        "animation-timeline" => vec![Prop::AnimationTimeline],
        "animation-range-start" => vec![Prop::AnimationRangeStart],
        "animation-range-end" => vec![Prop::AnimationRangeEnd],
        "animation-range" => vec![Prop::AnimationRangeStart, Prop::AnimationRangeEnd],
        "animation" => vec![
            Prop::AnimationName,
            Prop::AnimationDuration,
            Prop::AnimationTimingFunction,
            Prop::AnimationDelay,
            Prop::AnimationIterationCount,
            Prop::AnimationDirection,
            Prop::AnimationFillMode,
            Prop::AnimationPlayState,
            Prop::AnimationTimeline,
            Prop::AnimationRangeStart,
            Prop::AnimationRangeEnd,
        ],
        "transition-property" => vec![Prop::TransitionProperty],
        "transition-duration" => vec![Prop::TransitionDuration],
        "transition-timing-function" => vec![Prop::TransitionTimingFunction],
        "transition-delay" => vec![Prop::TransitionDelay],
        "transition-behavior" => vec![Prop::TransitionBehavior],
        "scroll-timeline-name" => vec![Prop::ScrollTimelineName],
        "scroll-timeline-axis" => vec![Prop::ScrollTimelineAxis],
        "scroll-timeline" => vec![Prop::ScrollTimelineName, Prop::ScrollTimelineAxis],
        "timeline-scope" => vec![Prop::TimelineScope],
        "view-timeline-name" => vec![Prop::ViewTimelineName],
        "view-timeline-axis" => vec![Prop::ViewTimelineAxis],
        "view-timeline-inset" => vec![Prop::ViewTimelineInset],
        "view-timeline" => vec![
            Prop::ViewTimelineName,
            Prop::ViewTimelineAxis,
            Prop::ViewTimelineInset,
        ],
        "transition" => crate::transition::TRANSITION_PROPS.to_vec(),
        "container-type" => vec![Prop::ContainerType],
        "container-name" => vec![Prop::ContainerName],
        "container" => vec![Prop::ContainerName, Prop::ContainerType],
        "position" => vec![Prop::Position],
        "float" => vec![Prop::Float],
        "clear" => vec![Prop::Clear],
        "z-index" => vec![Prop::ZIndex],
        "zoom" => vec![Prop::Zoom],
        "inset" => vec![Prop::Top, Prop::Right, Prop::Bottom, Prop::Left],
        "place-items" => vec![Prop::AlignItems, Prop::JustifyItems],
        "place-content" => vec![Prop::AlignContent, Prop::JustifyContent],
        "place-self" => vec![Prop::AlignSelf, Prop::JustifySelf],
        "top" => vec![Prop::Top],
        "right" => vec![Prop::Right],
        "bottom" => vec![Prop::Bottom],
        "left" => vec![Prop::Left],
        "overflow" => vec![Prop::OverflowX, Prop::OverflowY],
        "overflow-anchor" => vec![Prop::OverflowAnchor],
        "overflow-clip-margin" => vec![Prop::OverflowClipMargin],
        "overflow-x" => vec![Prop::OverflowX],
        "overflow-y" => vec![Prop::OverflowY],
        "border-top-left-radius" => vec![Prop::BorderTopLeftRadius],
        "border-top-right-radius" => vec![Prop::BorderTopRightRadius],
        "border-bottom-right-radius" => vec![Prop::BorderBottomRightRadius],
        "border-bottom-left-radius" => vec![Prop::BorderBottomLeftRadius],
        "border-radius" => CORNER_PROPS.to_vec(),
        "corner-top-left-shape" => vec![Prop::CornerTopLeftShape],
        "corner-top-right-shape" => vec![Prop::CornerTopRightShape],
        "corner-bottom-right-shape" => vec![Prop::CornerBottomRightShape],
        "corner-bottom-left-shape" => vec![Prop::CornerBottomLeftShape],
        "corner-shape" => CORNER_SHAPE_PROPS.to_vec(),
        "corner-top-shape" => vec![Prop::CornerTopLeftShape, Prop::CornerTopRightShape],
        "corner-right-shape" => vec![Prop::CornerTopRightShape, Prop::CornerBottomRightShape],
        "corner-bottom-shape" => vec![Prop::CornerBottomLeftShape, Prop::CornerBottomRightShape],
        "corner-left-shape" => vec![Prop::CornerTopLeftShape, Prop::CornerBottomLeftShape],
        "corner-top-left" => vec![Prop::CornerTopLeftShape, Prop::BorderTopLeftRadius],
        "corner-top-right" => vec![Prop::CornerTopRightShape, Prop::BorderTopRightRadius],
        "corner-bottom-right" => vec![Prop::CornerBottomRightShape, Prop::BorderBottomRightRadius],
        "corner-bottom-left" => vec![Prop::CornerBottomLeftShape, Prop::BorderBottomLeftRadius],
        "corner-top" => vec![
            Prop::CornerTopLeftShape,
            Prop::CornerTopRightShape,
            Prop::BorderTopLeftRadius,
            Prop::BorderTopRightRadius,
        ],
        "corner-right" => vec![
            Prop::CornerTopRightShape,
            Prop::CornerBottomRightShape,
            Prop::BorderTopRightRadius,
            Prop::BorderBottomRightRadius,
        ],
        "corner-bottom" => vec![
            Prop::CornerBottomLeftShape,
            Prop::CornerBottomRightShape,
            Prop::BorderBottomLeftRadius,
            Prop::BorderBottomRightRadius,
        ],
        "corner-left" => vec![
            Prop::CornerTopLeftShape,
            Prop::CornerBottomLeftShape,
            Prop::BorderTopLeftRadius,
            Prop::BorderBottomLeftRadius,
        ],
        "corner" => {
            let mut v = CORNER_SHAPE_PROPS.to_vec();
            v.extend(CORNER_PROPS);
            v
        }
        _ => return None,
    })
}

/// Expands a 1..=4 value box shorthand (`margin`, `padding`, `border-width`, ...).
/// `border-radius` shorthand: 1..=4 horizontal radii, optionally `/` and 1..=4 vertical radii.
/// Returns the corners in top-left, top-right, bottom-right, bottom-left order.
pub(crate) fn border_radius_values(toks: &[Token]) -> Option<[(Lp, Lp); 4]> {
    let parts = components(toks)?;
    let slash = parts.iter().position(|p| matches!(p, [Token::Delim('/')]));
    let radii = |ps: &[&[Token]]| -> Option<[Lp; 4]> {
        if ps.is_empty() || ps.len() > 4 {
            return None;
        }
        expand_box(
            ps.iter()
                .map(|p| parse_lp(p, false))
                .collect::<Option<Vec<_>>>()?,
        )
    };
    let (h, v) = match slash {
        Some(i) => (radii(&parts[..i])?, radii(&parts[i + 1..])?),
        None => {
            let h = radii(&parts)?;
            (h.clone(), h)
        }
    };
    let [h0, h1, h2, h3] = h;
    let [v0, v1, v2, v3] = v;
    Some([(h0, v0), (h1, v1), (h2, v2), (h3, v3)])
}

fn box_values<T: Clone>(toks: &[Token], one: impl Fn(&[Token]) -> Option<T>) -> Option<[T; 4]> {
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let v: Vec<T> = parts.into_iter().map(one).collect::<Option<_>>()?;
    expand_box(v)
}

/// Expands 1..=4 values to the four sides (top, right, bottom, left) by the CSS rules.
fn expand_box<T: Clone>(v: Vec<T>) -> Option<[T; 4]> {
    Some(match v.as_slice() {
        [a] => [a.clone(), a.clone(), a.clone(), a.clone()],
        [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
        [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
        [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    })
}

/// One side of `scroll-margin`: a `<length>` (no percentages); negative values are allowed.
fn scroll_margin_one(toks: &[Token]) -> Option<Lp> {
    parse_length_only(toks, true)
}

/// One axis keyword of `scroll-snap-type` with `strict`; `block` is `y` and `inline` is `x`
/// (writing mode is always `horizontal-tb`).
fn kw1(toks: &[Token]) -> Option<String> {
    match toks {
        [t] => kw(t),
        _ => None,
    }
}

fn snap_type_axis(k: &str, strict: crate::ScrollSnapStrictness) -> Option<crate::ScrollSnapType> {
    use crate::ScrollSnapType::{Both, X, Y};
    Some(match k {
        "x" => X(strict),
        "y" | "block" => Y(strict),
        "inline" => X(strict),
        "both" => Both(strict),
        _ => return None,
    })
}

/// One keyword of `overscroll-behavior-x` / `-y`: `auto`, `contain` or `none`.
fn parse_overscroll(toks: &[Token]) -> Option<crate::OverscrollBehavior> {
    Some(match kw1(toks)?.as_str() {
        "auto" => crate::OverscrollBehavior::Auto,
        "contain" => crate::OverscrollBehavior::Contain,
        "none" => crate::OverscrollBehavior::None,
        _ => return None,
    })
}

/// `scroll-snap-type`: `none`, or `[ x | y | block | inline | both ] [ mandatory | proximity ]?`;
/// the strictness defaults to `proximity`.
fn parse_snap_type(toks: &[Token]) -> Option<crate::ScrollSnapType> {
    use crate::ScrollSnapStrictness::{Mandatory, Proximity};
    let parts = components(toks)?;
    match parts.as_slice() {
        [a] => {
            let k = kw1(a)?;
            if k == "none" {
                return Some(crate::ScrollSnapType::None);
            }
            snap_type_axis(&k, Proximity)
        }
        [a, b] => {
            let axis = kw1(a)?;
            let strict = match kw1(b)?.as_str() {
                "mandatory" => Mandatory,
                "proximity" => Proximity,
                _ => return None,
            };
            snap_type_axis(&axis, strict)
        }
        _ => None,
    }
}

/// One keyword of `scroll-snap-align`.
fn snap_align_keyword(toks: &[Token]) -> Option<crate::SnapAlign> {
    Some(match kw1(toks)?.as_str() {
        "none" => crate::SnapAlign::None,
        "start" => crate::SnapAlign::Start,
        "end" => crate::SnapAlign::End,
        "center" => crate::SnapAlign::Center,
        _ => return None,
    })
}

/// `scroll-snap-align`: one or two of `[ none | start | end | center ]`; the first is the block
/// axis and the second the inline axis, and one value sets both.
fn parse_snap_align(toks: &[Token]) -> Option<crate::ScrollSnapAlign> {
    let parts = components(toks)?;
    let (block, inline) = match parts.as_slice() {
        [a] => {
            let v = snap_align_keyword(a)?;
            (v, v)
        }
        [a, b] => (snap_align_keyword(a)?, snap_align_keyword(b)?),
        _ => return None,
    };
    Some(crate::ScrollSnapAlign { block, inline })
}

/// `break-before` / `break-after`, or the legacy `page-break-before` / `page-break-after`
/// when `legacy` (CSS Fragmentation 3 §3.1): `legacy` accepts only `auto | always | avoid |
/// left | right`, and `always` maps to `BreakBetween::Always` (a forced break on screen).
fn parse_break_between(toks: &[Token], legacy: bool) -> Option<BreakBetween> {
    let k = kw1(toks)?;
    Some(match (k.as_str(), legacy) {
        ("auto", _) => BreakBetween::Auto,
        ("avoid", _) => BreakBetween::Avoid,
        ("always", _) => BreakBetween::Always,
        ("left", _) => BreakBetween::Left,
        ("right", _) => BreakBetween::Right,
        (_, true) => return None,
        ("all", false) => BreakBetween::All,
        ("avoid-page", false) => BreakBetween::AvoidPage,
        ("page", false) => BreakBetween::Page,
        ("recto", false) => BreakBetween::Recto,
        ("verso", false) => BreakBetween::Verso,
        ("avoid-column", false) => BreakBetween::AvoidColumn,
        ("column", false) => BreakBetween::Column,
        ("avoid-region", false) => BreakBetween::AvoidRegion,
        ("region", false) => BreakBetween::Region,
        _ => return None,
    })
}

/// `break-inside` (CSS Fragmentation 3 §3.2).
fn parse_break_inside(toks: &[Token]) -> Option<BreakInside> {
    Some(match kw1(toks)?.as_str() {
        "auto" => BreakInside::Auto,
        "avoid" => BreakInside::Avoid,
        "avoid-page" => BreakInside::AvoidPage,
        "avoid-column" => BreakInside::AvoidColumn,
        "avoid-region" => BreakInside::AvoidRegion,
        _ => return None,
    })
}

fn border_width_one(toks: &[Token]) -> Option<Lp> {
    let [tok] = toks else {
        return parse_calc_lp(toks, false);
    };
    if let Some(k) = kw(tok) {
        return match k.as_str() {
            "thin" => Some(Lp::Len(Length::Px(1.0))),
            "medium" => Some(Lp::Len(Length::Px(3.0))),
            "thick" => Some(Lp::Len(Length::Px(5.0))),
            _ => None,
        };
    }
    parse_length(tok).filter(|l| !l.is_negative()).map(Lp::Len)
}

fn border_style_one(toks: &[Token]) -> Option<BorderStyle> {
    let [tok] = toks else {
        return None;
    };
    match kw(tok)?.as_str() {
        "none" => Some(BorderStyle::None),
        "hidden" => Some(BorderStyle::Hidden),
        "solid" => Some(BorderStyle::Solid),
        "dashed" => Some(BorderStyle::Dashed),
        "dotted" => Some(BorderStyle::Dotted),
        "double" => Some(BorderStyle::Double),
        "groove" => Some(BorderStyle::Groove),
        "ridge" => Some(BorderStyle::Ridge),
        "inset" => Some(BorderStyle::Inset),
        "outset" => Some(BorderStyle::Outset),
        _ => None,
    }
}

/// `outline-style`: `auto` is the UA focus ring; `hidden` is not allowed.
fn outline_style_one(toks: &[Token]) -> Option<BorderStyle> {
    let [tok] = toks else {
        return None;
    };
    match kw(tok)?.as_str() {
        "auto" => Some(BorderStyle::Auto),
        "hidden" => None,
        _ => border_style_one(toks),
    }
}

/// `outline-offset`: any length (negative allowed), no percentage.
fn outline_offset_one(toks: &[Token]) -> Option<Lp> {
    let [tok] = toks else {
        return parse_calc_lp(toks, false);
    };
    parse_length(tok).map(Lp::Len)
}

/// `outline` components in any order; omitted ones take their initial value.
fn outline_components(toks: &[Token]) -> Option<(Lp, BorderStyle, ColorValue)> {
    line_components(toks, outline_style_one)
}

/// `<line-width> || <line-style> || <color>` with the given style parser (`outline`,
/// `column-rule`).
fn line_components(
    toks: &[Token],
    style_one: fn(&[Token]) -> Option<BorderStyle>,
) -> Option<(Lp, BorderStyle, ColorValue)> {
    if toks.is_empty() {
        return None;
    }
    let (mut w, mut s, mut c) = (None, None, None);
    let mut i = 0;
    while i < toks.len() {
        let len = components(&toks[i..])
            .and_then(|p| p.first().map(|f| f.len()))
            .unwrap_or(1);
        let part = &toks[i..i + len];
        if w.is_none()
            && let Some(x) = border_width_one(part)
        {
            w = Some(x);
            i += len;
            continue;
        }
        if s.is_none()
            && let Some(x) = style_one(part)
        {
            s = Some(x);
            i += len;
            continue;
        }
        if c.is_none()
            && let Some((x, n)) = parse_color(&toks[i..])
        {
            c = Some(x);
            i += n;
            continue;
        }
        return None;
    }
    Some((
        w.unwrap_or(Lp::Len(Length::Px(3.0))),
        s.unwrap_or(BorderStyle::None),
        c.unwrap_or(ColorValue::CurrentColor),
    ))
}

/// At most this many `box-shadow` layers are kept (the first ones, which paint on top);
/// further layers are dropped. Bounds the work and memory a hostile list can cause.
pub const MAX_BOX_SHADOWS: usize = 16;

/// `box-shadow: none | <shadow>#` (CSS Backgrounds 3 §7.1), where
/// `<shadow> = <color>? && [<length>{2} <length [0,∞]>? <length>?] && inset?`: the lengths
/// are contiguous, colour and `inset` may come before or after them, each at most once.
fn parse_box_shadow(toks: &[Token]) -> Option<Vec<ShadowSpec>> {
    parse_shadow_list(toks, false)
}

/// `text-shadow: none | [<color>? && <length>{2,3}]#` (CSS Text Decoration 3 §4.1): like
/// `box-shadow` without `inset` and spread; the shadow count is capped like `box-shadow`'s.
fn parse_text_shadow(toks: &[Token]) -> Option<Vec<ShadowSpec>> {
    parse_shadow_list(toks, true)
}

fn parse_shadow_list(toks: &[Token], text: bool) -> Option<Vec<ShadowSpec>> {
    let parts = components(toks)?;
    if let [[t]] = parts.as_slice()
        && kw(t).as_deref() == Some("none")
    {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for layer in parts.split(|p| matches!(p, [Token::Comma])) {
        let spec = parse_shadow_layer(layer, text)?;
        if out.len() < MAX_BOX_SHADOWS {
            out.push(spec);
        }
    }
    Some(out)
}

pub(crate) fn parse_shadow_layer(parts: &[&[Token]], text: bool) -> Option<ShadowSpec> {
    let (mut color, mut inset) = (None, false);
    let mut lens: Vec<Lp> = Vec::new();
    // Whether the length run has ended (a colour or `inset` came after it).
    let mut closed = false;
    for part in parts {
        if let [t] = part
            && !text
            && kw(t).as_deref() == Some("inset")
        {
            if inset {
                return None;
            }
            inset = true;
            closed = !lens.is_empty();
        } else if let Some(c) = parse_single_color(part) {
            if color.is_some() {
                return None;
            }
            color = Some(c);
            closed = !lens.is_empty();
        } else {
            let lp = match part {
                [t] => parse_length(t).map(Lp::Len),
                _ => parse_calc_lp(part, false),
            }?;
            if closed || lens.len() == if text { 3 } else { 4 } {
                return None;
            }
            lens.push(lp);
        }
    }
    if lens.len() < 2 {
        return None;
    }
    let negative = |l: &Lp| matches!(l, Lp::Len(l) if l.is_negative());
    if lens.get(2).is_some_and(negative) {
        return None;
    }
    let zero = || Lp::Len(Length::Px(0.0));
    let mut it = lens.into_iter();
    let (x, y) = (it.next()?, it.next()?);
    Some(ShadowSpec {
        color: color.unwrap_or(ColorValue::CurrentColor),
        x,
        y,
        blur: it.next().unwrap_or_else(zero),
        spread: it.next().unwrap_or_else(zero),
        inset,
    })
}

fn color_one(toks: &[Token]) -> Option<ColorValue> {
    parse_single_color(toks)
}

/// `border` / `border-<side>` components, in any order; omitted ones take their initial value.
fn border_components(toks: &[Token]) -> Option<(Lp, BorderStyle, ColorValue)> {
    if toks.is_empty() {
        return None;
    }
    let (mut w, mut s, mut c) = (None, None, None);
    let mut i = 0;
    while i < toks.len() {
        // A calc()-style group is one component; colour functions parse themselves.
        let len = components(&toks[i..])
            .and_then(|p| p.first().map(|f| f.len()))
            .unwrap_or(1);
        let part = &toks[i..i + len];
        if w.is_none()
            && let Some(x) = border_width_one(part)
        {
            w = Some(x);
            i += len;
            continue;
        }
        if s.is_none()
            && let Some(x) = border_style_one(part)
        {
            s = Some(x);
            i += len;
            continue;
        }
        if c.is_none()
            && let Some((x, n)) = parse_color(&toks[i..])
        {
            c = Some(x);
            i += n;
            continue;
        }
        return None;
    }
    Some((
        w.unwrap_or(Lp::Len(Length::Px(3.0))),
        s.unwrap_or(BorderStyle::None),
        c.unwrap_or(ColorValue::CurrentColor),
    ))
}

fn list_style_position_kw(k: &str) -> Option<ListStylePosition> {
    match k {
        "outside" => Some(ListStylePosition::Outside),
        "inside" => Some(ListStylePosition::Inside),
        _ => None,
    }
}

/// `list-style-image`: `none | <url> | <image-set()>`.
fn parse_list_style_image(toks: &[Token]) -> Option<Option<background::SpecImg>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(None);
    }
    if let Some(set) = crate::image_set::parse_image_set(toks) {
        return Some(Some(background::SpecImg::Set(set)));
    }
    let (url, end) = crate::background::url_at(toks, 0)?;
    if end != toks.len() {
        return None;
    }
    Some(Some(background::SpecImg::Url(url)))
}

/// `list-style: [type] [position] [image]` in any order.
fn parse_list_style(
    toks: &[Token],
) -> Option<(
    ListStyleType,
    ListStylePosition,
    Option<background::SpecImg>,
)> {
    let mut image = None;
    let mut ty = None;
    let mut pos = None;
    let mut nones = 0u8;
    let mut i = 0;
    while i < toks.len() {
        if let Some((set, next)) = crate::image_set::parse_image_set_call(toks, i) {
            if image.replace(background::SpecImg::Set(set)).is_some() {
                return None;
            }
            i = next;
            continue;
        }
        if let Some((url, next)) = crate::background::url_at(toks, i) {
            if image.replace(background::SpecImg::Url(url)).is_some() {
                return None;
            }
            i = next;
            continue;
        }
        let t = &toks[i];
        if let Token::Function(f) = t
            && f.eq_ignore_ascii_case("symbols")
        {
            let (end, closed) = crate::parser::skip_block(toks, i);
            if !closed {
                return None;
            }
            if ty
                .replace(crate::counter_style::parse_symbols_function(&toks[i..end])?)
                .is_some()
            {
                return None;
            }
            i = end;
            continue;
        }
        i += 1;
        if let Some(k) = kw(t) {
            if k == "none" {
                nones += 1;
                continue;
            }
            if let Some(p) = list_style_position_kw(&k) {
                if pos.replace(p).is_some() {
                    return None;
                }
                continue;
            }
        }
        if ty.replace(parse_list_style_type_token(t, true)?).is_some() {
            return None;
        }
    }
    // `none` is the type and/or the image; with an explicit type it is the image.
    let max_nones = 2 - u8::from(ty.is_some()) - u8::from(image.is_some());
    if nones > max_nones {
        return None;
    }
    let ty = ty.unwrap_or(if nones > 0 {
        ListStyleType::None
    } else {
        ListStyleType::Disc
    });
    Some((ty, pos.unwrap_or(ListStylePosition::Outside), image))
}

fn parse_font_size(toks: &[Token]) -> Option<FontSizeValue> {
    if let [tok] = toks
        && let Some(k) = kw(tok)
    {
        let px = match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "smaller" => return Some(FontSizeValue::Smaller),
            "larger" => return Some(FontSizeValue::Larger),
            "math" => return Some(FontSizeValue::Math),
            _ => return None,
        };
        return Some(FontSizeValue::Absolute(px));
    }
    Some(match parse_lp(toks, false)? {
        Lp::Len(l) => FontSizeValue::Length(l),
        Lp::Percent(p) => FontSizeValue::Percent(p),
        Lp::Calc(c) => FontSizeValue::Calc(c),
    })
}

/// `math-depth`: `auto-add | add(<integer>) | <integer>` (MathML Core §4.5). Integers are
/// clamped to the `i32` range; fractions and exponents are invalid.
fn parse_math_depth(toks: &[Token]) -> Option<MathDepthValue> {
    let integer = |tok: &Token| match tok {
        Token::Number { value, is_int } if *is_int => Some(if value.is_nan() {
            0
        } else {
            value.clamp(i32::MIN as f64, i32::MAX as f64) as i32
        }),
        _ => None,
    };
    match toks {
        [t] => match kw(t).as_deref() {
            Some("auto-add") => Some(MathDepthValue::AutoAdd),
            _ => integer(t).map(MathDepthValue::Absolute),
        },
        [Token::Function(name), t, Token::RParen] if name.eq_ignore_ascii_case("add") => {
            integer(t).map(MathDepthValue::Add)
        }
        _ => None,
    }
}

fn parse_font_weight(tok: &Token) -> Option<FontWeightValue> {
    if let Some(k) = kw(tok) {
        return match k.as_str() {
            "normal" => Some(FontWeightValue::Absolute(400)),
            "bold" => Some(FontWeightValue::Absolute(700)),
            "bolder" => Some(FontWeightValue::Bolder),
            "lighter" => Some(FontWeightValue::Lighter),
            _ => None,
        };
    }
    match tok {
        Token::Number { value, .. } if (1.0..=1000.0).contains(value) => Some(
            FontWeightValue::Absolute(value.round().clamp(100.0, 900.0) as u16),
        ),
        _ => None,
    }
}

/// The angle of `oblique <angle>` in degrees. It must carry a unit (a unitless `0` is not
/// accepted) and lie within -90..=90 (CSS Fonts 4 §2.3); anything else is invalid.
fn oblique_angle(tok: &Token) -> Option<f32> {
    match tok {
        Token::Dimension { .. } => {
            crate::gradient::parse_angle(tok).filter(|a| (-90.0..=90.0).contains(a))
        }
        _ => None,
    }
}

/// The fixed longhands of a system font keyword (`caption`, `icon`, `menu`, `message-box`,
/// `small-caption`, `status-bar`; CSS Fonts 4 §7). The specification leaves the values to the
/// platform; this engine uses bundled `sans-serif` faces and fixed sizes so that output is
/// independent of the host (`caption`, `menu` and `message-box` are 13px, `icon` and
/// `status-bar` 12px and `small-caption` 10px, all upright at weight 400).
struct SystemFont {
    size: f32,
    weight: u16,
    style: FontStyle,
    family: GenericFamily,
}

/// The system font keywords and their fixed sizes, in declaration order.
const SYSTEM_FONTS: [(&str, f32); 6] = [
    ("caption", 13.0),
    ("icon", 12.0),
    ("menu", 13.0),
    ("message-box", 13.0),
    ("small-caption", 10.0),
    ("status-bar", 12.0),
];

/// The canonical spelling of the system font keyword `keyword`, matched ASCII case-insensitively.
pub(crate) fn system_font_keyword(keyword: &str) -> Option<&'static str> {
    SYSTEM_FONTS
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(keyword))
        .map(|(k, _)| *k)
}

fn system_font(keyword: &str) -> Option<SystemFont> {
    let (_, size) = SYSTEM_FONTS
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(keyword))?;
    Some(SystemFont {
        size: *size,
        weight: 400,
        style: FontStyle::Normal,
        family: GenericFamily::SansSerif,
    })
}

/// Sets the font subproperties that `font` resets to their initial values when a value does not
/// give them; `stretch` is the specified `font-stretch` percentage (`None` for `normal`).
fn reset_font_longhands(out: &mut Out, stretch: Option<f32>) {
    spec(
        out,
        Prop::FontPalette,
        Value::FontPalette(crate::FontPalette::Normal),
    );
    spec(
        out,
        Prop::FontVariantAlternates,
        Value::FontVariantAlternates(FontVariantAlternates::default()),
    );
    spec(
        out,
        Prop::FontVariantLigatures,
        Value::FontVariantLigatures(FontVariantLigatures::default()),
    );
    spec(
        out,
        Prop::FontVariantNumeric,
        Value::FontVariantNumeric(FontVariantNumeric::default()),
    );
    spec(
        out,
        Prop::FontVariantEastAsian,
        Value::FontVariantEastAsian(FontVariantEastAsian::default()),
    );
    spec(
        out,
        Prop::FontVariantPosition,
        Value::FontVariantPosition(FontVariantPosition::Normal),
    );
    spec(
        out,
        Prop::FontVariantEmoji,
        Value::FontVariantEmoji(FontVariantEmoji::Normal),
    );
    spec(
        out,
        Prop::FontFeatureSettings,
        Value::FontFeatureSettings(Vec::new()),
    );
    spec(
        out,
        Prop::FontKerning,
        Value::FontKerning(FontKerning::Auto),
    );
    spec(
        out,
        Prop::FontStretch,
        Value::Number(SpecNumber::known(stretch.unwrap_or(100.0))),
    );
    spec(
        out,
        Prop::FontOpticalSizing,
        Value::FontOpticalSizing(FontOpticalSizing::Auto),
    );
    spec(
        out,
        Prop::FontVariationSettings,
        Value::FontVariationSettings(Vec::new()),
    );
    spec(
        out,
        Prop::FontSizeAdjust,
        Value::FontSizeAdjust(crate::font_features::SpecSizeAdjust::None),
    );
}

/// `font` (CSS Fonts 4): `[ <style> || <variant> || <weight> || <stretch> ]? <size>
/// [ / <line-height> ]? <family>`, or one of the system font keywords as the whole value. The
/// optional prefix items may come in any order, each at most once; `normal` stands for any of
/// them. `small-caps` (the only `font-variant` value the shorthand accepts) sets
/// `font-variant-caps`; `font-stretch` keywords select the preferred width. A system font
/// keyword (`caption`, `icon`, `menu`, `message-box`, `small-caption` or `status-bar`) maps to
/// fixed longhands (see [`system_font`]) and cannot be mixed with other components. Longhands
/// not set explicitly reset to their initial values.
pub(crate) fn parse_font_shorthand(toks: &[Token], out: &mut Out) -> Option<()> {
    if let [tok] = toks
        && let Some(k) = kw(tok)
        && let Some(system) = system_font(&k)
    {
        spec(out, Prop::FontStyle, Value::FontStyle(system.style));
        spec(
            out,
            Prop::FontWeight,
            Value::FontWeight(FontWeightValue::Absolute(system.weight)),
        );
        spec(
            out,
            Prop::FontSize,
            Value::FontSize(FontSizeValue::Absolute(system.size)),
        );
        spec(
            out,
            Prop::FontVariantCaps,
            Value::FontVariantCaps(FontVariantCaps::Normal),
        );
        spec(
            out,
            Prop::LineHeight,
            Value::LineHeight(LineHeightValue::Normal),
        );
        spec(
            out,
            Prop::FontFamily,
            Value::FontFamily(
                system.family,
                Arc::from(Vec::new()),
                Arc::from("sans-serif"),
            ),
        );
        reset_font_longhands(out, None);
        return Some(());
    }
    let mut style = None;
    let mut weight = None;
    let (mut variant, mut stretch) = (false, None);
    let mut normals = 0;
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        if i >= 4 {
            break;
        }
        if let Some(k) = kw(t) {
            match k.as_str() {
                "normal" => normals += 1,
                "italic" if style.is_none() => style = Some(FontStyle::Italic),
                "oblique" if style.is_none() => {
                    // An angle directly after `oblique` belongs to it.
                    style = Some(match toks.get(i + 1).and_then(oblique_angle) {
                        Some(a) => {
                            i += 1;
                            FontStyle::Oblique(a)
                        }
                        None => FontStyle::Italic,
                    });
                }
                "small-caps" if !variant => variant = true,
                "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
                | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded"
                    if stretch.is_none() =>
                {
                    stretch = Some(crate::font_face::parse_stretch(std::slice::from_ref(t))?.0);
                }
                "bold" | "bolder" | "lighter" if weight.is_none() => {
                    weight = parse_font_weight(t);
                }
                _ => break,
            }
        } else if weight.is_none()
            && let Token::Number { .. } = t
            && let Some(w) = parse_font_weight(t)
        {
            weight = Some(w);
        } else {
            break;
        }
        i += 1;
    }
    // `normal` fills any of the four optional slots, but only as many as are left.
    let set = usize::from(style.is_some()) + usize::from(weight.is_some());
    if normals + set + usize::from(variant) + usize::from(stretch.is_some()) > 4 {
        return None;
    }
    // Size and line-height are one component each; a `calc()` spans several tokens.
    let component_end = |at: usize| match toks.get(at) {
        Some(Token::Function(_) | Token::LParen) => Some(crate::parser::skip_block(toks, at).0),
        Some(_) => Some(at + 1),
        None => None,
    };
    let size_end = component_end(i)?;
    let size = parse_font_size(&toks[i..size_end])?;
    i = size_end;
    let mut line_height = LineHeightValue::Normal;
    if matches!(toks.get(i), Some(Token::Delim('/'))) {
        let lh_end = component_end(i + 1)?;
        line_height = parse_line_height(&toks[i + 1..lh_end])?;
        i = lh_end;
    }
    let (family, names, list) = parse_font_family(&toks[i..])?;
    if toks[i..].is_empty() {
        return None;
    }
    spec(
        out,
        Prop::FontStyle,
        Value::FontStyle(style.unwrap_or(FontStyle::Normal)),
    );
    spec(
        out,
        Prop::FontWeight,
        Value::FontWeight(weight.unwrap_or(FontWeightValue::Absolute(400))),
    );
    spec(out, Prop::FontSize, Value::FontSize(size));
    spec(
        out,
        Prop::FontVariantCaps,
        Value::FontVariantCaps(if variant {
            FontVariantCaps::SmallCaps
        } else {
            FontVariantCaps::Normal
        }),
    );
    spec(out, Prop::LineHeight, Value::LineHeight(line_height));
    spec(
        out,
        Prop::FontFamily,
        Value::FontFamily(family, names, list),
    );
    // The shorthand resets the other font properties it covers to their initial values.
    reset_font_longhands(out, stretch);
    Some(())
}

/// Families that everyone has under some name: the bundled fonts stand for them.
const KNOWN_FAMILIES: &[(GenericFamily, &[&str])] = &[
    (
        GenericFamily::Monospace,
        &[
            "courier",
            "courier new",
            "liberation mono",
            "dejavu sans mono",
        ],
    ),
    (
        GenericFamily::Serif,
        &[
            "times",
            "times new roman",
            "liberation serif",
            "dejavu serif",
        ],
    ),
    (
        GenericFamily::SansSerif,
        &["arial", "helvetica", "liberation sans", "dejavu sans"],
    ),
];

/// What other families look like, for a list with nothing else to go by. The rest are taken for
/// the initial font.
const LIKE_FAMILIES: &[(GenericFamily, &[&str])] = &[
    (
        GenericFamily::Monospace,
        &[
            "ui-monospace",
            "consolas",
            "menlo",
            "monaco",
            "lucida console",
            "andale mono",
            "ubuntu mono",
            "fira code",
            "fira mono",
            "source code pro",
            "sf mono",
            "sfmono-regular",
            "roboto mono",
            "noto sans mono",
            "cascadia code",
            "cascadia mono",
            "jetbrains mono",
            "inconsolata",
        ],
    ),
    (
        GenericFamily::SansSerif,
        &[
            "system-ui",
            "ui-sans-serif",
            "ui-rounded",
            "-apple-system",
            "blinkmacsystemfont",
            "segoe ui",
            "helvetica neue",
            "roboto",
            "verdana",
            "tahoma",
            "geneva",
            "trebuchet ms",
            "lucida grande",
            "lucida sans unicode",
            "calibri",
            "candara",
            "open sans",
            "noto sans",
            "ubuntu",
            "cantarell",
            "inter",
        ],
    ),
];

/// The most named families kept from one `font-family` list, and the longest name kept (bytes).
/// The names only matter with system fonts, and bound what a hostile list can make us store.
pub(crate) const MAX_FAMILY_NAMES: usize = 16;
const MAX_FAMILY_NAME_LEN: usize = 128;

/// The generic family a list resolves to (the first entry that names a font we have), and the
/// named families before the first generic keyword, in their original case.
fn parse_font_family(toks: &[Token]) -> Option<(GenericFamily, Arc<[String]>, Arc<str>)> {
    let mut list = String::new();
    let mut found: Option<GenericFamily> = None;
    let mut like: Option<GenericFamily> = None;
    let mut classify = |name: &str| {
        like = like.or_else(|| classify_named(name, LIKE_FAMILIES));
        classify_named(name, KNOWN_FAMILIES)
    };
    let mut names: Vec<String> = Vec::new();
    let mut generic_seen = false;
    for entry in toks.split(|t| matches!(t, Token::Comma)) {
        let mut named: Option<String> = None;
        if !list.is_empty() {
            list.push_str(", ");
        }
        let family = match entry {
            [] => return None,
            [Token::String(s)] => {
                named = Some(s.to_string());
                if GENERIC_NAMES.iter().any(|g| g.eq_ignore_ascii_case(s)) {
                    list.push_str(&format!("\"{s}\""));
                } else {
                    list.push_str(&crate::computed_value::family_name(s));
                }
                classify(&s.to_ascii_lowercase())
            }
            idents => {
                let mut words = Vec::new();
                let mut original = Vec::new();
                for t in idents {
                    let w = ident(t)?;
                    if matches!(
                        w.to_ascii_lowercase().as_str(),
                        "inherit" | "initial" | "unset" | "revert" | "default"
                    ) {
                        return None;
                    }
                    words.push(w.to_ascii_lowercase());
                    original.push(w.to_string());
                }
                match words.as_slice() {
                    [w] if GENERIC_NAMES.contains(&w.as_str()) => list.push_str(w),
                    _ => list.push_str(&crate::computed_value::family_name(&original.join(" "))),
                }
                if let [single] = words.as_slice() {
                    match single.as_str() {
                        "serif" => {
                            generic_seen = true;
                            Some(GenericFamily::Serif)
                        }
                        "sans-serif" => {
                            generic_seen = true;
                            Some(GenericFamily::SansSerif)
                        }
                        "monospace" => {
                            generic_seen = true;
                            Some(GenericFamily::Monospace)
                        }
                        _ => {
                            named = Some(original.join(" "));
                            classify(single)
                        }
                    }
                } else {
                    named = Some(original.join(" "));
                    classify(&words.join(" "))
                }
            }
        };
        if let Some(n) = named
            && !generic_seen
            && names.len() < MAX_FAMILY_NAMES
            && n.len() <= MAX_FAMILY_NAME_LEN
        {
            names.push(n);
        }
        if found.is_none() {
            found = family;
        }
    }
    // Lists with only unknown names fall back to what they look like, else the initial family.
    Some((
        found.or(like).unwrap_or(GenericFamily::Serif),
        names.into(),
        list.into(),
    ))
}

/// The generic family keywords (CSS Fonts 4 §2.1.3): a quoted name that is one of these stays
/// quoted in the serialized list.
const GENERIC_NAMES: [&str; 13] = [
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "math",
    "emoji",
    "fangsong",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
];

fn classify_named(name: &str, families: &[(GenericFamily, &[&str])]) -> Option<GenericFamily> {
    let mut all = families.iter();
    all.find(|(_, names)| names.contains(&name))
        .map(|(family, _)| *family)
}

/// `max-width` / `max-height`: `none` (stored as `Auto`, meaning no limit), a length, a
/// percentage or a `calc()`; `auto` itself is invalid.
fn flex_direction_kw(k: &str) -> Option<FlexDirection> {
    Some(match k {
        "row" => FlexDirection::Row,
        "row-reverse" => FlexDirection::RowReverse,
        "column" => FlexDirection::Column,
        "column-reverse" => FlexDirection::ColumnReverse,
        _ => return None,
    })
}

fn flex_wrap_kw(k: &str) -> Option<FlexWrap> {
    Some(match k {
        "nowrap" => FlexWrap::NoWrap,
        "wrap" => FlexWrap::Wrap,
        "wrap-reverse" => FlexWrap::WrapReverse,
        _ => return None,
    })
}

/// `row-gap` / `column-gap`: `normal` (`None`) or a non-negative length-percentage.
fn parse_gap(toks: &[Token]) -> Option<Option<Lp>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("normal")
    {
        return Some(None);
    }
    Some(Some(parse_lp(toks, false)?))
}

/// `orphans` / `widows`: an integer >= 1, clamped to `MAX_ORPHANS_WIDOWS`.
fn parse_fragment_lines(toks: &[Token]) -> Option<u32> {
    match toks {
        [Token::Number { value, is_int }] if *is_int && value.is_finite() && *value >= 1.0 => {
            Some(value.min(f64::from(crate::MAX_ORPHANS_WIDOWS)) as u32)
        }
        _ => None,
    }
}

/// `column-count`: `auto` (`Some(None)`) or an integer >= 1, clamped to `MAX_COLUMN_COUNT`.
/// The outer `None` is a parse failure.
fn column_count(toks: &[Token]) -> Option<Option<u32>> {
    match toks {
        [t] if kw(t).as_deref() == Some("auto") => Some(None),
        [Token::Number { value, is_int }] if *is_int && value.is_finite() && *value >= 1.0 => {
            Some(Some(value.min(f64::from(crate::MAX_COLUMN_COUNT)) as u32))
        }
        _ => None,
    }
}

/// `column-width`: `auto` (`Some(None)`) or a positive length (no percentage). The outer `None`
/// is a parse failure.
fn column_width(toks: &[Token]) -> Option<Option<Lp>> {
    match toks {
        [t] if kw(t).as_deref() == Some("auto") => Some(None),
        [t] => match parse_length(t) {
            Some(l) if !l.is_negative() && !l.is_zero() => Some(Some(Lp::Len(l))),
            _ => None,
        },
        _ => parse_calc_lp(toks, false).map(Some),
    }
}

/// `auto` and the length (`None` is `none`) of one `contain-intrinsic-*` value.
type SpecContainIntrinsic = (bool, Option<Lp>);

/// One `contain-intrinsic-width` / `-height` value (CSS Sizing 4 §5.1): `auto? [none | <length>]`.
/// The length is non-negative and has no percentage; `calc()` is allowed. `(auto, None)` is
/// `none`, `(false, None)` is the initial value.
fn parse_contain_intrinsic(toks: &[Token]) -> Option<SpecContainIntrinsic> {
    let (auto, rest) = match toks.split_first() {
        Some((t, rest)) if kw(t).as_deref() == Some("auto") && !rest.is_empty() => (true, rest),
        _ => (false, toks),
    };
    match rest {
        [t] if kw(t).as_deref() == Some("none") => Some((auto, None)),
        [t] => match parse_length(t) {
            Some(l) if !l.is_negative() => Some((auto, Some(Lp::Len(l)))),
            _ => None,
        },
        _ => parse_calc_lp(rest, false).map(|l| (auto, Some(l))),
    }
}

/// The `contain-intrinsic-size` shorthand: the components are one or two values; `auto` is its
/// own component followed by the value it belongs to.
fn split_contain_intrinsic(
    parts: &[&[Token]],
) -> Option<(SpecContainIntrinsic, SpecContainIntrinsic)> {
    // Group the components: an `auto` component joins the next one.
    let mut groups: Vec<Vec<Token>> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let mut g = parts[i].to_vec();
        if matches!(parts[i], [t] if kw(t).as_deref() == Some("auto")) {
            g.extend_from_slice(parts.get(i + 1)?);
            i += 1;
        }
        groups.push(g);
        i += 1;
    }
    match groups.as_slice() {
        [a] => {
            let v = parse_contain_intrinsic(a)?;
            Some((v.clone(), v))
        }
        [a, b] => Some((parse_contain_intrinsic(a)?, parse_contain_intrinsic(b)?)),
        _ => None,
    }
}

/// A `<flex>` value (`1fr`): a non-negative number of `fr`.
fn parse_fr(tok: &Token) -> Option<f32> {
    match tok {
        Token::Dimension { value, unit, .. }
            if unit.eq_ignore_ascii_case("fr") && value.is_finite() && *value >= 0.0 =>
        {
            Some((*value as f32).min(1e9))
        }
        _ => None,
    }
}

/// One `<track-breadth>` (`flexible` allows `<flex>`) or `<inflexible-breadth>`.
fn parse_breadth(toks: &[Token], flexible: bool) -> Option<SpecBreadth> {
    if let [Token::Function(name), ..] = toks
        && name.eq_ignore_ascii_case("calc-size")
    {
        return Some(SpecBreadth::CalcSize(Box::new(parse_calc_size(toks, 0)?)));
    }
    if let [t] = toks {
        if let Some(k) = kw(t) {
            return Some(match k.as_str() {
                "auto" => SpecBreadth::Auto,
                "min-content" => SpecBreadth::MinContent,
                "max-content" => SpecBreadth::MaxContent,
                _ => return None,
            });
        }
        if let Some(f) = parse_fr(t) {
            return flexible.then_some(SpecBreadth::Fr(f));
        }
    }
    Some(SpecBreadth::Length(parse_lp(toks, false)?))
}

/// One `<track-size>`: a breadth or `minmax(<inflexible-breadth>, <track-breadth>)`.
/// A fit-content() track can stand alone or be repeated but cannot be a minmax() argument.
fn parse_track_size(toks: &[Token]) -> Option<SpecTrack> {
    if let Some(Token::Function(name)) = toks.first()
        && name.eq_ignore_ascii_case("fit-content")
        && toks.last() == Some(&Token::RParen)
    {
        return Some(SpecTrack {
            min: SpecBreadth::Auto,
            max: SpecBreadth::FitContent(parse_lp(&toks[1..toks.len() - 1], false)?),
        });
    }
    if let Some(Token::Function(name)) = toks.first()
        && name.eq_ignore_ascii_case("minmax")
    {
        if toks.last() != Some(&Token::RParen) {
            return None;
        }
        let args = split_commas(&toks[1..toks.len() - 1]);
        let [min, max] = args.as_slice() else {
            return None;
        };
        return Some(SpecTrack {
            min: parse_breadth(min, false)?,
            max: parse_breadth(max, true)?,
        });
    }
    let b = parse_breadth(toks, true)?;
    Some(match b {
        SpecBreadth::Fr(_) => SpecTrack {
            min: SpecBreadth::Auto,
            max: b,
        },
        b => SpecTrack {
            min: b.clone(),
            max: b,
        },
    })
}

/// Whether a `calc-size()` track breadth has a definite basis, the nested bases resolved to
/// the innermost one (at most 8 deep, as `parse_calc_size` caps it).
fn calc_size_definite(cs: &SpecCalcSize, depth: usize) -> bool {
    if depth > MAX_CALC_SIZE_DEPTH {
        return false;
    }
    match &cs.basis {
        SpecCalcSizeBasis::Length(_) | SpecCalcSizeBasis::Any => true,
        SpecCalcSizeBasis::CalcSize(inner) => calc_size_definite(inner, depth + 1),
        _ => false,
    }
}

/// Whether a `calc-size()` track breadth takes its size from the items' content.
fn calc_size_content(cs: &SpecCalcSize, depth: usize) -> bool {
    if depth > MAX_CALC_SIZE_DEPTH {
        return false;
    }
    match &cs.basis {
        SpecCalcSizeBasis::Auto
        | SpecCalcSizeBasis::MinContent
        | SpecCalcSizeBasis::MaxContent
        | SpecCalcSizeBasis::FitContent
        | SpecCalcSizeBasis::Stretch => true,
        SpecCalcSizeBasis::CalcSize(inner) => calc_size_content(inner, depth + 1),
        _ => false,
    }
}

/// A `<fixed-size>` (CSS Grid 1 §7.2.3): one of its two breadths is a length or percentage,
/// or a `calc-size()` with a definite basis.
fn is_fixed_size(t: &SpecTrack) -> bool {
    let fixed = |b: &SpecBreadth| match b {
        SpecBreadth::Length(_) => true,
        SpecBreadth::CalcSize(cs) => calc_size_definite(cs, 0),
        _ => false,
    };
    fixed(&t.min) || fixed(&t.max)
}

/// A track of an auto repeat whose size the items' content gives (CSS Grid 3 §3.1.1): neither
/// breadth is a length, percentage or flex, so the track has no definite size. Its size comes
/// from its items (see `axis_template` in `lode-layout`).
fn is_content_sized(t: &SpecTrack) -> bool {
    let content = |b: &SpecBreadth| match b {
        SpecBreadth::Auto | SpecBreadth::MinContent | SpecBreadth::MaxContent => true,
        SpecBreadth::CalcSize(cs) => calc_size_content(cs, 0),
        _ => false,
    };
    content(&t.min) && content(&t.max)
}

/// `grid-auto-columns` / `grid-auto-rows`: one or more `<track-size>`s, at most `max` (further
/// tracks are dropped). `repeat()`, line names, `fit-content()`, `subgrid` and `masonry` are
/// invalid.
fn parse_track_list(toks: &[Token], max: usize) -> Option<Vec<SpecTrack>> {
    let mut out = Vec::new();
    for part in components(toks)? {
        let t = parse_track_size(part)?;
        if out.len() < max {
            out.push(t);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A `<custom-ident>` for a line or area name: not `span`, `auto` or a CSS-wide keyword.
fn custom_ident(tok: &Token) -> Option<&str> {
    let s = ident(tok)?;
    let l = s.to_ascii_lowercase();
    (!matches!(
        l.as_str(),
        "span" | "auto" | "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "default"
    ))
    .then_some(s)
}

/// `[name name ...]` at `toks[i]` (a `[`): the names and the index after the `]`.
fn parse_line_names(toks: &[Token], i: usize) -> Option<(Vec<Arc<str>>, usize)> {
    let mut names = Vec::new();
    let mut j = i + 1;
    loop {
        match toks.get(j)? {
            Token::RBracket => return Some((names, j + 1)),
            t => names.push(Arc::from(custom_ident(t)?)),
        }
        j += 1;
    }
}

/// Collects the tracks and line names of a `<track-list>` body (the arguments of a repeat or
/// the top level): `[names]? <track-size> [names]? ...`.
struct TemplateParts {
    tracks: Vec<SpecTrack>,
    names: Vec<(usize, Arc<str>)>,
}

/// Parses `[<line-names>? <track-size>]* <line-names>?` (no repeats), at most `max` tracks.
fn parse_simple_list(toks: &[Token], max: usize) -> Option<TemplateParts> {
    let mut parts = TemplateParts {
        tracks: Vec::new(),
        names: Vec::new(),
    };
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Token::LBracket {
            let (names, next) = parse_line_names(toks, i)?;
            for n in names {
                if parts.names.len() < MAX_GRID_LINE_NAMES {
                    parts.names.push((parts.tracks.len(), n));
                }
            }
            i = next;
            continue;
        }
        let end = if matches!(toks[i], Token::Function(_)) {
            let (end, closed) = skip_block(toks, i);
            if !closed {
                return None;
            }
            end
        } else {
            i + 1
        };
        let t = parse_track_size(&toks[i..end])?;
        if parts.tracks.len() >= max {
            return None;
        }
        parts.tracks.push(t);
        i = end;
    }
    Some(parts)
}

/// `subgrid <line-name-list>?` (CSS Grid 2 §7.2.5): a subgrid has no tracks of its own; the
/// line names apply to its lines. Each `[names]` block before a name repeat names the next
/// line, each block after it names one of the last lines, and `repeat(auto-fill, [names]+)`
/// (the keyword written first or last) names the lines between them in a repeating pattern.
/// The list is truncated to the subgrid's used tracks at layout time.
fn parse_subgrid(toks: &[Token]) -> Option<SpecTemplate> {
    let mut out = SpecTemplate {
        subgrid: true,
        ..SpecTemplate::default()
    };
    // Line-name blocks before the name repeat number lines from the start; the blocks written
    // after it name the last lines and count from the end (§7.2.5 truncates the list to the
    // subgrid's used tracks).
    let mut line = 0usize;
    let mut tail = 0usize;
    let mut after = false;
    let mut i = 1;
    while i < toks.len() {
        match &toks[i] {
            Token::LBracket => {
                let (names, next) = parse_line_names(toks, i)?;
                let at = if after {
                    let at = tail;
                    tail += 1;
                    at
                } else {
                    let at = line;
                    line += 1;
                    at
                };
                for n in names {
                    if out.names.len() < MAX_GRID_LINE_NAMES {
                        out.names.push((at, n, after));
                    }
                }
                i = next;
            }
            Token::Function(name) if name.eq_ignore_ascii_case("repeat") => {
                let (end, closed) = skip_block(toks, i);
                if !closed || end < i + 2 {
                    return None;
                }
                let args = split_commas(&toks[i + 1..end - 1]);
                let mut pattern: Vec<Vec<Arc<str>>> = Vec::new();
                let mut auto = false;
                for &arg in &args {
                    if let [Token::Ident(k)] = arg {
                        // A name repeat takes `auto-fill` (not `auto-fit`), once.
                        if !k.eq_ignore_ascii_case("auto-fill") {
                            return None;
                        }
                        if auto {
                            return None;
                        }
                        auto = true;
                        continue;
                    }
                    let mut j = 0;
                    if arg.is_empty() {
                        return None;
                    }
                    while j < arg.len() {
                        if arg[j] != Token::LBracket {
                            return None;
                        }
                        let (names, next) = parse_line_names(arg, j)?;
                        if pattern.len() >= MAX_GRID_LINE_NAMES {
                            return None;
                        }
                        pattern.push(names);
                        j = next;
                    }
                }
                if !auto || pattern.is_empty() || after {
                    return None;
                }
                out.auto_names = pattern;
                after = true;
                i = end;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// `grid-template-columns` / `-rows`: `none`, `subgrid <line-name-list>?`, or a track list with
/// line names, `repeat(<integer>, ...)` and one `repeat(auto-fill | auto-fit, ...)` whose
/// tracks (and all others then) are fixed sizes; a track of the repeat may also be
/// content-sized (`auto`, `min-content`, `max-content`, CSS Grid 3 §3.1.1). The list stops at
/// `max` tracks. `masonry` must stand alone.
fn parse_template(toks: &[Token], max: usize) -> Option<SpecTemplate> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(SpecTemplate::default());
    }
    if let [t] = toks
        && kw(t).as_deref() == Some("masonry")
    {
        return Some(SpecTemplate {
            masonry: true,
            ..Default::default()
        });
    }
    if toks.first().and_then(kw).is_some_and(|k| k == "subgrid") {
        return parse_subgrid(toks);
    }
    let mut out = SpecTemplate::default();
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Token::LBracket {
            let (names, next) = parse_line_names(toks, i)?;
            for n in names {
                if out.names.len() < MAX_GRID_LINE_NAMES {
                    out.names.push((out.tracks.len(), n, out.repeat.is_some()));
                }
            }
            i = next;
            continue;
        }
        let end = if matches!(toks[i], Token::Function(_)) {
            let (end, closed) = skip_block(toks, i);
            if !closed {
                return None;
            }
            end
        } else {
            i + 1
        };
        let part = &toks[i..end];
        i = end;
        match part.first() {
            Some(Token::Function(name)) if name.eq_ignore_ascii_case("repeat") => {
                if part.last() != Some(&Token::RParen) {
                    return None;
                }
                let args = split_commas(&part[1..part.len() - 1]);
                let [count, list] = args.as_slice() else {
                    return None;
                };
                let auto = match count {
                    [Token::Ident(k)] if k.eq_ignore_ascii_case("auto-fill") => Some(false),
                    [Token::Ident(k)] if k.eq_ignore_ascii_case("auto-fit") => Some(true),
                    _ => None,
                };
                if let Some(fit) = auto {
                    if out.repeat.is_some() {
                        return None;
                    }
                    let inner = parse_simple_list(list, max)?;
                    if inner.tracks.is_empty() {
                        return None;
                    }
                    out.repeat = Some(SpecRepeat {
                        fit,
                        at: out.tracks.len(),
                        tracks: inner.tracks,
                        names: inner.names,
                    });
                    continue;
                }
                let [
                    Token::Number {
                        value,
                        is_int: true,
                    },
                ] = count
                else {
                    return None;
                };
                if !value.is_finite() || *value < 1.0 {
                    return None;
                }
                let inner = parse_simple_list(list, max)?;
                if inner.tracks.is_empty() {
                    return None;
                }
                // Each repetition adds at least one track, so this is bounded by `max`.
                let mut n = *value;
                while n >= 1.0 && out.tracks.len() < max {
                    let base = out.tracks.len();
                    for (line, name) in &inner.names {
                        if base + line <= max && out.names.len() < MAX_GRID_LINE_NAMES {
                            out.names
                                .push((base + line, name.clone(), out.repeat.is_some()));
                        }
                    }
                    let room = max - out.tracks.len();
                    out.tracks.extend(inner.tracks.iter().take(room).cloned());
                    n -= 1.0;
                }
            }
            _ => {
                let t = parse_track_size(part)?;
                if out.tracks.len() < max {
                    out.tracks.push(t);
                }
            }
        }
    }
    let n = out.tracks.len();
    out.names.retain(|(line, _, _)| *line <= n);
    if let Some(r) = &out.repeat {
        // With an auto repeat every track outside it must be a fixed size. Level 3 (§3.1.1)
        // allows content-sized tracks in the repeat itself, whose number `lode-layout` counts
        // from the items' content. A flexible track stays invalid (this engine does not size
        // an auto repeat from `fr` tracks).
        if !out.tracks.iter().all(is_fixed_size)
            || r.tracks.len() > max
            || !r
                .tracks
                .iter()
                .all(|t| is_fixed_size(t) || is_content_sized(t))
        {
            return None;
        }
    } else if out.tracks.is_empty() {
        return None;
    }
    Some(out)
}

/// `grid-template-areas`: `none`, or one or more strings of cell tokens (names and `.`) with
/// the same number of cells, whose named cells form rectangles.
fn parse_template_areas(toks: &[Token]) -> Option<Option<GridTemplateAreas>> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some(None);
    }
    // name -> (first row, last row, first column, last column, cells), in first-seen order.
    let mut names: Vec<(&str, [usize; 5])> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let (mut rows, mut cols) = (0usize, 0usize);
    for t in toks {
        let Token::String(row) = t else {
            return None;
        };
        if rows >= MAX_GRID_TEMPLATE_TRACKS {
            return None;
        }
        let mut col = 0usize;
        let mut rest = row.as_str();
        loop {
            rest = rest.trim_start_matches([' ', '\t', '\n']);
            let Some(first) = rest.chars().next() else {
                break;
            };
            let name_char = |c: char| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii();
            let len = if first == '.' {
                rest.find(|c| c != '.').unwrap_or(rest.len())
            } else if name_char(first) {
                rest.find(|c| !name_char(c)).unwrap_or(rest.len())
            } else {
                return None;
            };
            let (cell, tail) = rest.split_at(len);
            rest = tail;
            if col >= MAX_GRID_TEMPLATE_TRACKS {
                return None;
            }
            if first != '.' {
                let i = match index.get(cell) {
                    Some(&i) => i,
                    None => {
                        if names.len() >= MAX_GRID_AREAS {
                            return None;
                        }
                        names.push((cell, [rows, rows, col, col, 0]));
                        index.insert(cell, names.len() - 1);
                        names.len() - 1
                    }
                };
                let b = &mut names[i].1;
                b[0] = b[0].min(rows);
                b[1] = b[1].max(rows);
                b[2] = b[2].min(col);
                b[3] = b[3].max(col);
                b[4] += 1;
            }
            col += 1;
        }
        if col == 0 || (rows > 0 && col != cols) {
            return None;
        }
        cols = col;
        rows += 1;
    }
    if rows == 0 {
        return None;
    }
    let mut areas = Vec::with_capacity(names.len());
    for (name, [r0, r1, c0, c1, n]) in names {
        // Every cell has one name, so a full bounding box is a rectangle.
        if n != (r1 - r0 + 1) * (c1 - c0 + 1) {
            return None;
        }
        areas.push(NamedArea {
            name: Arc::from(name),
            row_start: r0,
            row_end: r1 + 1,
            col_start: c0,
            col_end: c1 + 1,
        });
    }
    Some(Some(GridTemplateAreas { rows, cols, areas }))
}

/// One `<grid-line>`: `auto`, a non-zero integer, `<custom-ident>`, `<integer> <custom-ident>`
/// or `span` with an integer and / or a custom ident.
fn parse_grid_line(toks: &[Token]) -> Option<GridLine> {
    let int = |t: &Token| match t {
        Token::Number {
            value,
            is_int: true,
        } if value.is_finite() => Some(*value),
        _ => None,
    };
    let is_span = |t: &Token| kw(t).as_deref() == Some("span");
    let max_line = f64::from(MAX_GRID_LINE);
    let line = |v: f64| (v != 0.0).then(|| v.clamp(-max_line, max_line) as i32);
    let span = |v: f64| (v >= 1.0).then(|| v.min(f64::from(MAX_GRID_SPAN)) as u32);
    match toks {
        [t] => {
            if kw(t).as_deref() == Some("auto") {
                return Some(GridLine::Auto);
            }
            if let Some(name) = custom_ident(t) {
                return Some(GridLine::Ident(Arc::from(name)));
            }
            Some(GridLine::Line(line(int(t)?)?))
        }
        [a, b] => {
            if is_span(a) || is_span(b) {
                let other = if is_span(a) { b } else { a };
                if is_span(other) {
                    return None;
                }
                return match (int(other), custom_ident(other)) {
                    (Some(n), _) => Some(GridLine::Span(span(n)?)),
                    (None, Some(name)) => Some(GridLine::SpanNamed {
                        name: Arc::from(name),
                        n: 1,
                    }),
                    _ => None,
                };
            }
            let (n, name) = match (int(a), int(b)) {
                (Some(n), None) => (n, custom_ident(b)?),
                (None, Some(n)) => (n, custom_ident(a)?),
                _ => return None,
            };
            Some(GridLine::Named {
                name: Arc::from(name),
                n: line(n)?,
            })
        }
        [a, b, c] => {
            let spans = [a, b, c].iter().filter(|t| is_span(t)).count();
            if spans != 1 {
                return None;
            }
            let rest: Vec<&Token> = [a, b, c].into_iter().filter(|t| !is_span(t)).collect();
            let (n, name) = match (int(rest[0]), int(rest[1])) {
                (Some(n), None) => (n, custom_ident(rest[1])?),
                (None, Some(n)) => (n, custom_ident(rest[0])?),
                _ => return None,
            };
            Some(GridLine::SpanNamed {
                name: Arc::from(name),
                n: span(n)?,
            })
        }
        _ => None,
    }
}

/// The `grid-row-end`-style default of an omitted side: the same name when `other` is a bare
/// identifier, else `auto`.
fn omitted_line(other: &GridLine) -> GridLine {
    match other {
        GridLine::Ident(_) => other.clone(),
        _ => GridLine::Auto,
    }
}

/// `grid-column` / `grid-row`: `<grid-line> [ / <grid-line> ]?`.
fn parse_grid_placement(toks: &[Token]) -> Option<(GridLine, GridLine)> {
    let mut parts = toks.split(|t| *t == Token::Delim('/'));
    let start = parse_grid_line(parts.next()?)?;
    let end = match parts.next() {
        Some(e) => parse_grid_line(e)?,
        None => omitted_line(&start),
    };
    parts.next().is_none().then_some((start, end))
}

/// `grid-area`: `<grid-line> [ / <grid-line> ]{0,3}`, the sides in the order row-start,
/// column-start, row-end, column-end; omitted ones copy a bare identifier or are `auto`.
fn parse_grid_area(toks: &[Token]) -> Option<[GridLine; 4]> {
    let mut lines = Vec::new();
    for part in toks.split(|t| *t == Token::Delim('/')) {
        if lines.len() == 4 {
            return None;
        }
        lines.push(parse_grid_line(part)?);
    }
    let mut it = lines.into_iter();
    let row_start = it.next()?;
    let col_start = it.next().unwrap_or_else(|| omitted_line(&row_start));
    let row_end = it.next().unwrap_or_else(|| omitted_line(&row_start));
    let col_end = it.next().unwrap_or_else(|| omitted_line(&col_start));
    Some([row_start, col_start, row_end, col_end])
}

/// `none` or an explicit track list (no auto repeat), the columns of `grid-template` / `grid`.
fn parse_explicit_tracks(toks: &[Token]) -> Option<SpecTemplate> {
    parse_template(toks, MAX_GRID_TEMPLATE_TRACKS).filter(|t| t.repeat.is_none())
}

/// `grid-template`: `none`, `<'grid-template-rows'> / <'grid-template-columns'>`, or one or more
/// rows of `[<line-names>? <string> <track-size>? <line-names>?]` (the strings form the areas,
/// the sizes the rows, `auto` when omitted) optionally followed by `/ <explicit-track-list>`.
fn parse_grid_template(
    toks: &[Token],
) -> Option<(SpecTemplate, SpecTemplate, Option<GridTemplateAreas>)> {
    if let [t] = toks
        && kw(t).as_deref() == Some("none")
    {
        return Some((SpecTemplate::default(), SpecTemplate::default(), None));
    }
    let mut parts = toks.split(|t| *t == Token::Delim('/'));
    let first = parts.next()?;
    let second = parts.next();
    if parts.next().is_some() {
        return None;
    }
    if !first.iter().any(|t| matches!(t, Token::String(_))) {
        // `<rows> / <columns>`: both are needed.
        let rows = parse_template(first, MAX_GRID_TEMPLATE_TRACKS)?;
        return Some((rows, parse_explicit_tracks(second?)?, None));
    }
    let cols = match second {
        Some(c) => parse_explicit_tracks(c)?,
        None => SpecTemplate::default(),
    };
    let mut rows = SpecTemplate::default();
    let mut strings = Vec::new();
    let mut i = 0;
    while i < first.len() {
        match &first[i] {
            Token::LBracket => {
                let (names, next) = parse_line_names(first, i)?;
                for n in names {
                    if rows.names.len() < MAX_GRID_LINE_NAMES {
                        // The line before the next row (the line after the last string so far).
                        rows.names.push((strings.len(), n, false));
                    }
                }
                i = next;
            }
            Token::String(_) => {
                if strings.len() >= MAX_GRID_TEMPLATE_TRACKS {
                    return None;
                }
                strings.push(first[i].clone());
                i += 1;
                // The row's own size: one token or function, unless a name list or the next
                // string follows.
                let end = match first.get(i) {
                    Some(Token::Function(_)) => {
                        let (e, closed) = skip_block(first, i);
                        if !closed {
                            return None;
                        }
                        e
                    }
                    Some(Token::LBracket | Token::String(_)) | None => i,
                    Some(_) => i + 1,
                };
                rows.tracks.push(if end > i {
                    parse_track_size(&first[i..end])?
                } else {
                    auto_track()
                });
                i = end;
            }
            _ => return None,
        }
    }
    let areas = parse_template_areas(&strings)??;
    Some((rows, cols, Some(areas)))
}

fn auto_track() -> SpecTrack {
    SpecTrack {
        min: SpecBreadth::Auto,
        max: SpecBreadth::Auto,
    }
}

/// The longhands of a `grid` shorthand.
struct GridShorthand {
    rows: SpecTemplate,
    cols: SpecTemplate,
    areas: Option<GridTemplateAreas>,
    auto_rows: Vec<SpecTrack>,
    auto_cols: Vec<SpecTrack>,
    flow: GridAutoFlow,
}

/// `[ auto-flow && dense? ] <track-size>*`: whether `dense` is given and the auto tracks (one
/// `auto` track when none are written); `None` when `toks` do not start with `auto-flow`.
fn parse_auto_flow_part(toks: &[Token]) -> Option<Option<(bool, Vec<SpecTrack>)>> {
    let (mut auto_flow, mut dense) = (false, false);
    let mut i = 0;
    while let Some(k) = toks.get(i).and_then(kw) {
        match k.as_str() {
            "auto-flow" if !auto_flow => auto_flow = true,
            "dense" if !dense => dense = true,
            _ => break,
        }
        i += 1;
    }
    if !auto_flow {
        return Some(None);
    }
    let rest = &toks[i..];
    let tracks = if rest.is_empty() {
        vec![auto_track()]
    } else {
        parse_track_list(rest, MAX_GRID_AUTO_TRACKS)?
    };
    Some(Some((dense, tracks)))
}

/// `grid`: a `grid-template` value (the auto longhands reset), or
/// `<'grid-template-rows'> / auto-flow && dense? <'grid-auto-columns'>?`, or
/// `auto-flow && dense? <'grid-auto-rows'>? / <'grid-template-columns'>`.
fn parse_grid_shorthand(toks: &[Token]) -> Option<GridShorthand> {
    let mut parts = toks.split(|t| *t == Token::Delim('/'));
    let first = parts.next()?;
    if let (Some(second), None) = (parts.next(), parts.next()) {
        if let Some((dense, auto_rows)) = parse_auto_flow_part(first)? {
            return Some(GridShorthand {
                rows: SpecTemplate::default(),
                cols: parse_explicit_tracks(second)?,
                areas: None,
                auto_rows,
                auto_cols: vec![auto_track()],
                flow: if dense {
                    GridAutoFlow::RowDense
                } else {
                    GridAutoFlow::Row
                },
            });
        }
        if let Some((dense, auto_cols)) = parse_auto_flow_part(second)? {
            return Some(GridShorthand {
                rows: parse_explicit_tracks(first)?,
                cols: SpecTemplate::default(),
                areas: None,
                auto_rows: vec![auto_track()],
                auto_cols,
                flow: if dense {
                    GridAutoFlow::ColumnDense
                } else {
                    GridAutoFlow::Column
                },
            });
        }
    }
    let (rows, cols, areas) = parse_grid_template(toks)?;
    Some(GridShorthand {
        rows,
        cols,
        areas,
        auto_rows: vec![auto_track()],
        auto_cols: vec![auto_track()],
        flow: GridAutoFlow::Row,
    })
}

/// `grid-auto-flow`: `[ row | column ] || dense`.
fn parse_grid_auto_flow(toks: &[Token]) -> Option<GridAutoFlow> {
    let (mut column, mut dense, mut axis) = (false, false, false);
    if toks.is_empty() || toks.len() > 2 {
        return None;
    }
    for t in toks {
        match kw(t)?.as_str() {
            "row" if !axis => axis = true,
            "column" if !axis => {
                axis = true;
                column = true;
            }
            "dense" if !dense => dense = true,
            _ => return None,
        }
    }
    Some(match (column, dense) {
        (false, false) => GridAutoFlow::Row,
        (true, false) => GridAutoFlow::Column,
        (false, true) => GridAutoFlow::RowDense,
        (true, true) => GridAutoFlow::ColumnDense,
    })
}

/// `grid-lanes-direction`: `normal | [ row | column ] || track-reverse || fill-reverse`. The
/// keywords come in any order, each at most once; one of `row` and `column` is needed unless
/// the value is `normal`.
fn parse_grid_lanes_direction(toks: &[Token]) -> Option<crate::GridLanesDirection> {
    if let [t] = toks
        && kw(t).as_deref() == Some("normal")
    {
        return Some(crate::GridLanesDirection::default());
    }
    if toks.is_empty() || toks.len() > 3 {
        return None;
    }
    let mut d = crate::GridLanesDirection::default();
    let mut axis = None;
    for t in toks {
        match kw(t)?.as_str() {
            k @ ("row" | "column") if axis.is_none() => {
                axis = Some(if k == "row" {
                    crate::LanesAxis::Row
                } else {
                    crate::LanesAxis::Column
                });
            }
            "track-reverse" if !d.track_reverse => d.track_reverse = true,
            "fill-reverse" if !d.fill_reverse => d.fill_reverse = true,
            _ => return None,
        }
    }
    d.axis = axis?;
    Some(d)
}

/// A specified `fit-tolerance`: `normal | infinite | <length-percentage [0,∞]>`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecFitTolerance {
    Normal,
    Infinite,
    Size(Lp),
}

/// `fit-tolerance`: `normal | infinite | <length-percentage [0,∞]>`.
fn parse_fit_tolerance(toks: &[Token]) -> Option<SpecFitTolerance> {
    if let [t] = toks {
        match kw(t).as_deref() {
            Some("normal") => return Some(SpecFitTolerance::Normal),
            Some("infinite") => return Some(SpecFitTolerance::Infinite),
            _ => {}
        }
    }
    Some(SpecFitTolerance::Size(parse_lp(toks, false)?))
}

/// A `flex-grow` / `flex-shrink` factor: a non-negative number or a math function. The
/// computed value is clamped to a sane maximum in the cascade.
fn flex_factor(toks: &[Token]) -> Option<SpecNumber> {
    match toks {
        [Token::Number { value, .. }] if *value >= 0.0 => {
            Some(SpecNumber::Known(f64::from((*value as f32).min(1e9))))
        }
        [Token::Number { .. }] => None,
        _ => SpecNumber::from_math(toks),
    }
}

/// Splits `safe` or `unsafe` from an alignment (CSS Box Alignment 3 §4.4): whether it is `safe`,
/// and the position, which has to be one that can overflow. `unsafe` is how alignment works
/// without either, so it is not kept.
fn overflow_position(toks: &[Token]) -> Option<(bool, &[Token])> {
    let [first, rest @ ..] = toks else {
        return Some((false, toks));
    };
    let safe = match kw(first).as_deref() {
        Some("safe") => true,
        Some("unsafe") => false,
        _ => return Some((false, toks)),
    };
    let [t] = rest else {
        return None;
    };
    matches!(
        kw(t)?.as_str(),
        "center"
            | "start"
            | "end"
            | "self-start"
            | "self-end"
            | "flex-start"
            | "flex-end"
            | "left"
            | "right"
    )
    .then_some((safe, rest))
}

/// `align-items` / `align-self` keyword (`first baseline` computes to `baseline`,
/// `last baseline` is `LastBaseline`).
fn align_keyword(toks: &[Token]) -> Option<AlignItems> {
    let (safe, toks) = overflow_position(toks)?;
    let k: Vec<String> = toks.iter().map(kw).collect::<Option<_>>()?;
    let k: Vec<&str> = k.iter().map(String::as_str).collect();
    Some(match k.as_slice() {
        ["normal"] | ["stretch"] => AlignItems::Stretch,
        ["flex-end"] if safe => AlignItems::SafeFlexEnd,
        ["center"] if safe => AlignItems::SafeCenter,
        ["end"] if safe => AlignItems::SafeEnd,
        ["flex-start"] => AlignItems::FlexStart,
        ["flex-end"] => AlignItems::FlexEnd,
        ["center"] => AlignItems::Center,
        ["anchor-center"] => AlignItems::AnchorCenter,
        ["baseline"] | ["first", "baseline"] => AlignItems::Baseline,
        ["last", "baseline"] => AlignItems::LastBaseline,
        ["start"] => AlignItems::Start,
        ["end"] => AlignItems::End,
        ["self-start"] => AlignItems::SelfStart,
        ["self-end"] => AlignItems::SelfEnd,
        ["flow-start"] => AlignItems::FlowStart,
        ["flow-end"] => AlignItems::FlowEnd,
        _ => return None,
    })
}

/// `justify-items` / `justify-self` keyword: those of [`align_keyword`], `left` and `right`.
fn justify_keyword(toks: &[Token]) -> Option<AlignItems> {
    match overflow_position(toks)?.1 {
        [t] if kw(t).as_deref() == Some("left") => Some(AlignItems::Left),
        [t] if kw(t).as_deref() == Some("right") => Some(AlignItems::Right),
        _ => align_keyword(toks),
    }
}

/// `flex-basis`: `auto`, `content` (`None`), or a non-negative length-percentage.
fn parse_flex_basis(toks: &[Token]) -> Option<Value> {
    if let [t] = toks
        && kw(t).as_deref() == Some("content")
    {
        return Some(Value::FlexBasis(None));
    }
    // `calc-size()` (CSS Values 5 §10.5) resolves against the flex item's main size.
    if let Some(size @ (Value::Size(_) | Value::CalcSize(_))) = parse_size(toks, false) {
        return Some(size);
    }
    Some(Value::FlexBasis(Some(parse_lpa(toks, false)?)))
}

/// The `flex` shorthand: `none | [ <grow> <shrink>? || <basis> ]`. An omitted grow or shrink
/// is 1, an omitted basis `0%`.
fn parse_flex(toks: &[Token]) -> Option<(SpecNumber, SpecNumber, Value)> {
    if let [t] = toks {
        match kw(t).as_deref() {
            Some("none") => {
                return Some((
                    SpecNumber::Known(0.0),
                    SpecNumber::Known(0.0),
                    Value::FlexBasis(Some(Lpa::Auto)),
                ));
            }
            Some("auto") => {
                return Some((
                    SpecNumber::Known(1.0),
                    SpecNumber::Known(1.0),
                    Value::FlexBasis(Some(Lpa::Auto)),
                ));
            }
            _ => {}
        }
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let (mut grow, mut shrink, mut basis) = (None, None, None);
    let mut prev_grow = false;
    for p in parts {
        let is_number = matches!(p, [Token::Number { .. }])
            || (matches!(p.first(), Some(Token::Function(_))) && flex_factor(p).is_some());
        if is_number && grow.is_none() {
            grow = Some(flex_factor(p)?);
            prev_grow = true;
            continue;
        }
        if is_number && shrink.is_none() && prev_grow {
            shrink = Some(flex_factor(p)?);
        } else if basis.is_none() {
            // A number here can only be a unitless `0` basis (rejected by `parse_lpa` otherwise).
            basis = Some(parse_flex_basis(p)?);
        } else {
            return None;
        }
        prev_grow = false;
    }
    Some((
        grow.unwrap_or(SpecNumber::Known(1.0)),
        shrink.unwrap_or(SpecNumber::Known(1.0)),
        basis.unwrap_or(Value::FlexBasis(Some(Lpa::Percent(0.0)))),
    ))
}

/// `clip: auto | rect(<top>, <right>, <bottom>, <left>)` (Masking 1 §8.1): each side is a length
/// from the top or left border edge, or `auto` (`None`). The commas may be left out.
fn parse_clip(toks: &[Token]) -> Option<Option<Box<[Option<Lp>; 4]>>> {
    if let [t] = toks {
        return (kw(t).as_deref() == Some("auto")).then_some(None);
    }
    let [Token::Function(name), inner @ .., Token::RParen] = toks else {
        return None;
    };
    if !name.eq_ignore_ascii_case("rect") {
        return None;
    }
    let sides = split_commas(inner);
    let sides = match sides.len() {
        4 => sides,
        1 => components(inner)?,
        _ => return None,
    };
    let sides: Vec<Option<Lp>> = sides
        .into_iter()
        .map(|side| match side {
            [t] if kw(t).as_deref() == Some("auto") => Some(None),
            side => crate::values::parse_length_only(side, true).map(Some),
        })
        .collect::<Option<_>>()?;
    Some(Some(Box::new(sides.try_into().ok()?)))
}

fn parse_max(toks: &[Token]) -> Option<Lpa> {
    if let [Token::Ident(i)] = toks {
        return i.eq_ignore_ascii_case("none").then_some(Lpa::Auto);
    }
    match crate::values::parse_lpa_anchored(toks, false, false)? {
        Lpa::Auto => None,
        v => Some(v),
    }
}

fn parse_line_height(toks: &[Token]) -> Option<LineHeightValue> {
    let [tok] = toks else {
        // A calc() is either a number (a factor) or a length-percentage.
        if let Some(n) = SpecNumber::from_math(toks) {
            return Some(LineHeightValue::Number(n));
        }
        return Some(match parse_calc_lp(toks, true)? {
            Lp::Len(l) => LineHeightValue::Length(l),
            Lp::Percent(p) => LineHeightValue::Percent(p),
            Lp::Calc(c) => LineHeightValue::Calc(c),
        });
    };
    if let Some(k) = kw(tok) {
        return (k == "normal").then_some(LineHeightValue::Normal);
    }
    match tok {
        Token::Number { value, .. } if *value >= 0.0 => Some(LineHeightValue::Number(
            SpecNumber::known(crate::values::finite(*value as f32)),
        )),
        _ => Some(match parse_lp(toks, false)? {
            Lp::Len(l) => LineHeightValue::Length(l),
            Lp::Percent(p) => LineHeightValue::Percent(p),
            Lp::Calc(c) => LineHeightValue::Calc(c),
        }),
    }
}

/// `text-decoration-line`: `none` or one to three distinct line keywords in any order.
fn parse_decoration_line(toks: &[Token]) -> Option<TextDecorationLine> {
    let mut line = TextDecorationLine::NONE;
    for (i, t) in toks.iter().enumerate() {
        match kw(t)?.as_str() {
            "none" if i == 0 && toks.len() == 1 => return Some(line),
            "underline" if !line.underline => line.underline = true,
            "overline" if !line.overline => line.overline = true,
            "line-through" if !line.line_through => line.line_through = true,
            _ => return None,
        }
    }
    (!toks.is_empty()).then_some(line)
}

/// `hanging-punctuation` (CSS Text 3 §8.2.1): `none | [first || [force-end | allow-end] || last]`.
/// Each keyword at most once; `force-end` and `allow-end` exclude each other.
fn parse_hanging_punctuation(toks: &[Token]) -> Option<crate::HangingPunctuation> {
    use crate::HangingEnd;
    let mut v = crate::HangingPunctuation::default();
    let mut end_seen = false;
    let mut seen = 0usize;
    for t in toks {
        seen += 1;
        match kw(t)?.as_str() {
            "none" if toks.len() == 1 => return Some(v),
            "first" if !v.first => v.first = true,
            "last" if !v.last => v.last = true,
            "force-end" if !end_seen => {
                end_seen = true;
                v.end = HangingEnd::Force;
            }
            "allow-end" if !end_seen => {
                end_seen = true;
                v.end = HangingEnd::Allow;
            }
            _ => return None,
        }
    }
    (seen > 0).then_some(v)
}

/// `initial-letter` (CSS Inline Layout 3 §7.3): `normal | <number [1,∞]> <integer [1,∞]> |
/// <number [1,∞]> && [drop | raise]?`. The number and the integer may be `calc()` expressions
/// that resolve at parse time; a math result is clamped to its allowed range (CSS Values 4
/// §10.1) and a math `<integer>` is rounded to the nearest integer, ties towards positive
/// infinity. Literal values out of range are invalid. Size and sink are clamped to
/// [`crate::MAX_INITIAL_LETTER_LINES`].
fn parse_initial_letter(toks: &[Token]) -> Option<crate::InitialLetter> {
    let parts = components(toks)?;
    if let [one] = parts.as_slice()
        && one.len() == 1
        && kw(&one[0]).as_deref() == Some("normal")
    {
        return Some(crate::InitialLetter::Normal);
    }
    let is_kw =
        |part: &[Token], name: &str| part.len() == 1 && kw(&part[0]).as_deref() == Some(name);
    // `<number> && [drop | raise]?` in either order, or `<number> <integer>`.
    let (number, tail) = match parts.as_slice() {
        [number] => (*number, None),
        [a, b] if is_kw(a, "drop") || is_kw(a, "raise") => (*b, Some(*a)),
        [a, b] => (*a, Some(*b)),
        _ => return None,
    };
    let max = crate::MAX_INITIAL_LETTER_LINES as f64;
    let math = |part: &[Token]| match crate::calc::parse_math(part)? {
        crate::calc::CalcValue::Number(n) if n.is_finite() => Some(n),
        _ => None,
    };
    let size = match number {
        [Token::Number { value, .. }] => {
            if !value.is_finite() || *value < 1.0 {
                return None;
            }
            (*value).min(max) as f32
        }
        _ => math(number)?.clamp(1.0, max) as f32,
    };
    let sink = match tail {
        None => crate::InitialLetterSink::Omitted,
        Some(part) if is_kw(part, "drop") => crate::InitialLetterSink::Drop,
        Some(part) if is_kw(part, "raise") => crate::InitialLetterSink::Raise,
        Some(part) => match part {
            [
                Token::Number {
                    value,
                    is_int: true,
                },
            ] if value.is_finite() && *value >= 1.0 => {
                crate::InitialLetterSink::Lines((*value).min(max) as u32)
            }
            _ => {
                let n = math(part)?;
                let lines = (n + 0.5).floor().clamp(1.0, max);
                crate::InitialLetterSink::Lines(lines as u32)
            }
        },
    };
    Some(crate::InitialLetter::Drop { size, sink })
}

/// A specified `text-decoration-thickness`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ThicknessValue {
    Auto,
    FromFont,
    Lp(Lp),
}

fn parse_decoration_style_kw(k: &str) -> Option<TextDecorationStyle> {
    Some(match k {
        "solid" => TextDecorationStyle::Solid,
        "double" => TextDecorationStyle::Double,
        "dotted" => TextDecorationStyle::Dotted,
        "dashed" => TextDecorationStyle::Dashed,
        "wavy" => TextDecorationStyle::Wavy,
        _ => return None,
    })
}

/// `text-decoration-thickness`: `auto`, `from-font`, a non-negative length or percentage (of
/// 1em) or a `calc()` of those.
fn parse_decoration_thickness(toks: &[Token]) -> Option<ThicknessValue> {
    if let [t] = toks
        && let Some(k) = kw(t)
    {
        return match k.as_str() {
            "auto" => Some(ThicknessValue::Auto),
            "from-font" => Some(ThicknessValue::FromFont),
            _ => None,
        };
    }
    parse_lp(toks, false).map(ThicknessValue::Lp)
}

/// `text-underline-offset`: `auto`, or a length, percentage (of 1em) or `calc()`, negative
/// allowed. `None` is `auto`.
fn parse_underline_offset(toks: &[Token]) -> Option<Option<Lp>> {
    if let [t] = toks
        && let Some(k) = kw(t)
    {
        return (k == "auto").then_some(None);
    }
    parse_lp(toks, true).map(Some)
}

type DecorationShorthand = (
    TextDecorationLine,
    ColorValue,
    TextDecorationStyle,
    ThicknessValue,
);

/// `text-decoration`: line keywords, a colour, a style keyword and a thickness (`auto`,
/// `from-font`, a single non-negative length or percentage token; no `calc()` here), in any
/// order, each at most once. Omitted components take their initial value.
fn parse_text_decoration(toks: &[Token]) -> Option<DecorationShorthand> {
    let mut line = TextDecorationLine::NONE;
    let mut color = None;
    let mut style = None;
    let mut thickness = None;
    let mut none_seen = false;
    let mut i = 0;
    while i < toks.len() {
        if let Some(k) = kw(&toks[i]) {
            match k.as_str() {
                "none" if !none_seen && line.is_none() => none_seen = true,
                "underline" if !line.underline && !none_seen => line.underline = true,
                "overline" if !line.overline && !none_seen => line.overline = true,
                "line-through" if !line.line_through && !none_seen => line.line_through = true,
                "solid" | "double" | "dotted" | "dashed" | "wavy" if style.is_none() => {
                    style = parse_decoration_style_kw(&k);
                }
                "auto" | "from-font" if thickness.is_none() => {
                    thickness = parse_decoration_thickness(&toks[i..=i]);
                }
                _ => {
                    if color.is_some() {
                        return None;
                    }
                    let (c, n) = parse_color(&toks[i..])?;
                    color = Some(c);
                    i += n;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        if matches!(
            toks[i],
            Token::Dimension { .. } | Token::Percentage(_) | Token::Number { .. }
        ) {
            if thickness.is_some() {
                return None;
            }
            thickness = Some(ThicknessValue::Lp(parse_lp(&toks[i..=i], false)?));
            i += 1;
            continue;
        }
        if color.is_some() {
            return None;
        }
        let (c, n) = parse_color(&toks[i..])?;
        color = Some(c);
        i += n;
    }
    Some((
        line,
        color.unwrap_or(ColorValue::CurrentColor),
        style.unwrap_or(TextDecorationStyle::Solid),
        thickness.unwrap_or(ThicknessValue::Auto),
    ))
}

/// `opacity`: a number or percentage, clamped to `0..=1`; NaN becomes 0.
pub(crate) fn parse_opacity(tok: &Token) -> Option<f32> {
    let v = match tok {
        Token::Number { value, .. } => *value as f32,
        Token::Percentage(p) => *p as f32 / 100.0,
        _ => return None,
    };
    Some(if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) })
}

/// `shape-image-threshold`: an `<opacity-value>` (a number, percentage or `calc()` number),
/// clamped to `0..=1` (CSS Shapes 1 §4).
fn parse_shape_image_threshold(toks: &[Token]) -> Option<SpecNumber> {
    parse_number_percent_spec(toks)
}

/// `zoom`: `normal | reset | <number [0,∞]> | <percentage [0,∞]>` (CSS Viewport 1 §4;
/// `reset` is a deliberate legacy extension, see [`crate::Zoom`]). Numbers and percentages
/// may come from a math function; a negative or non-finite value is invalid, `0` and `0%`
/// compute to `1`, and results are clamped to [`crate::MAX_ZOOM`].
fn parse_zoom(toks: &[Token]) -> Option<crate::Zoom> {
    if let [t] = toks
        && let Some(k) = kw(t)
    {
        return match k.as_str() {
            "normal" => Some(crate::Zoom::Factor(1.0)),
            "reset" => Some(crate::Zoom::Reset),
            _ => None,
        };
    }
    let n = match toks {
        [Token::Number { value, .. }] => *value,
        [Token::Percentage(p)] => *p / 100.0,
        _ => match crate::calc::parse_math(toks)? {
            crate::calc::CalcValue::Number(n) => n,
            crate::calc::CalcValue::Dim(c) if c.is_plain() => {
                let l = c.value;
                let unitless = l.px == 0.0
                    && l.em == 0.0
                    && l.rem == 0.0
                    && l.vw == 0.0
                    && l.vh == 0.0
                    && l.vmin == 0.0
                    && l.vmax == 0.0
                    && l.ch == 0.0
                    && l.ex == 0.0
                    && l.lh == 0.0
                    && l.cqw == 0.0
                    && l.cqh == 0.0
                    && l.cqi == 0.0
                    && l.cqb == 0.0
                    && l.cqmin == 0.0
                    && l.cqmax == 0.0
                    && l.sz == 0.0;
                if !unitless {
                    return None;
                }
                l.pct / 100.0
            }
            _ => return None,
        },
    };
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    if n == 0.0 {
        return Some(crate::Zoom::Factor(1.0));
    }
    let f = n as f32;
    Some(crate::Zoom::Factor(if f == 0.0 {
        1.0
    } else {
        f.min(crate::MAX_ZOOM)
    }))
}

/// `z-index`: `auto` or an integer. Integers beyond the `i32` range are clamped to it; a
/// number with a fraction or exponent is invalid. A math function rounds at computed-value time
/// (CSS Values 4 §10.12).
fn parse_z_index(toks: &[Token]) -> Option<Option<SpecNumber>> {
    if let [tok] = toks {
        if kw(tok).as_deref() == Some("auto") {
            return Some(None);
        }
        if let Token::Number {
            value,
            is_int: true,
        } = tok
        {
            return Some(Some(SpecNumber::Known(*value)));
        }
    }
    SpecNumber::from_math(toks).map(Some)
}

fn overflow_keyword(tok: &Token) -> Option<Overflow> {
    Some(match kw(tok)?.as_str() {
        "visible" => Overflow::Visible,
        "hidden" => Overflow::Hidden,
        "clip" => Overflow::Clip,
        "scroll" => Overflow::Scroll,
        // The legacy name of `auto`.
        "auto" | "overlay" => Overflow::Auto,
        _ => return None,
    })
}

/// `overflow-clip-margin`: `<visual-box> || <length [0,∞]>` (at most one of each, any order,
/// at least one). A negative literal is invalid, math is clamped at computed-value time.
fn parse_overflow_clip_margin(toks: &[Token]) -> Option<(OverflowClipBox, Lp)> {
    let visual_box = |t: &Token| match kw(t)?.as_str() {
        "content-box" => Some(OverflowClipBox::ContentBox),
        "padding-box" => Some(OverflowClipBox::PaddingBox),
        "border-box" => Some(OverflowClipBox::BorderBox),
        _ => None,
    };
    let (b, rest) = if let Some(b) = visual_box(toks.first()?) {
        (b, &toks[1..])
    } else if let Some(b) = visual_box(toks.last()?) {
        (b, &toks[..toks.len() - 1])
    } else {
        (OverflowClipBox::default(), toks)
    };
    let len = if rest.is_empty() {
        Lp::Len(Length::Px(0.0))
    } else {
        parse_length_only(rest, false)?
    };
    Some((b, len))
}

/// `color-scheme: normal | [light | dark]+ && only?` (CSS Color Adjust 1 §2.1): `normal` alone,
/// or one or more of `light` and `dark` with at most one `only`, in any order. The value keeps
/// the order of the schemes (the first is what `only` uses) and is canonicalised to a
/// [`crate::ColorScheme`]. `only` without a scheme is invalid, as are other keywords.
fn parse_color_scheme(toks: &[Token]) -> Option<crate::ColorScheme> {
    use crate::ColorScheme;
    if let [t] = toks
        && kw(t).as_deref() == Some("normal")
    {
        return Some(ColorScheme::Normal);
    }
    let (mut light, mut dark, mut only) = (false, false, false);
    // Whether the first scheme of the list is `dark` (`None` while the list is empty).
    let mut first_dark: Option<bool> = None;
    for t in toks {
        match kw(t)?.as_str() {
            "light" => {
                first_dark.get_or_insert(false);
                light = true;
            }
            "dark" => {
                first_dark.get_or_insert(true);
                dark = true;
            }
            "only" if !only => only = true,
            _ => return None,
        }
    }
    let dark_first = first_dark?;
    Some(match (only, light, dark, dark_first) {
        // `only` keeps the first scheme only.
        (true, _, _, true) => ColorScheme::OnlyDark,
        (true, _, _, false) => ColorScheme::OnlyLight,
        (false, true, true, false) => ColorScheme::LightDark,
        (false, true, true, true) => ColorScheme::DarkLight,
        (false, true, false, _) => ColorScheme::Light,
        (false, false, true, _) => ColorScheme::Dark,
        // One of `light` and `dark` is set when `any` is true.
        _ => return None,
    })
}

/// `overflow`: one or two keywords, `<x> [<y>]`; a single keyword sets both axes.
fn parse_overflow(toks: &[Token]) -> Option<(Overflow, Overflow)> {
    match toks {
        [a] => {
            let a = overflow_keyword(a)?;
            Some((a, a))
        }
        [a, b] => Some((overflow_keyword(a)?, overflow_keyword(b)?)),
        _ => None,
    }
}

/// Parses the value of declaration `name` (lower-case) and expands it to longhands into `out`.
/// `toks` must contain no whitespace tokens. Returns an error message when the property is
/// unknown or the value invalid; `out` is only extended on success.
/// Keyword values that the parser accepts (so the declaration is valid and inherits, cascades
/// and so on) but that compute to something else because the feature is not implemented.
/// `@supports` evaluates these as unsupported, so pages that feature-test for grid, flex or
/// out-of-flow positioning take their fallback path. Whoever implements one of these values
/// MUST remove its entry here. Deliberately not listed (partial but useful, so `@supports` is
/// true): `overflow(-x|-y): scroll | auto` (clip like `hidden`, overlay scrollbars) and
/// `visibility: collapse` (same as `hidden` outside tables).
const UNIMPLEMENTED_KEYWORDS: &[(&str, &[&str])] = &[];

/// Longest generated text of one `::before` / `::after` in bytes; longer `content` strings are
/// cut at a character boundary (CSS has no limit; this bounds memory and layout work).
pub const MAX_CONTENT_BYTES: usize = 64 * 1024;

/// Features kept in one `will-change` list (`will-change: a, b, ...`); a longer list is invalid.
pub const MAX_WILL_CHANGE_FEATURES: usize = 32;

/// Bytes of one `will-change` feature name; a longer name is invalid.
const MAX_WILL_CHANGE_NAME_BYTES: usize = 256;

/// Whether `value` (the tokens after the colon, `!important` removed, whitespace allowed) is a
/// single keyword listed in [`UNIMPLEMENTED_KEYWORDS`] for `name`.
pub(crate) fn is_unimplemented_value(name: &str, value: &[Token]) -> bool {
    let mut it = value.iter().filter(|t| **t != Token::Whitespace);
    let (Some(t), None) = (it.next(), it.next()) else {
        return false;
    };
    let Some(k) = kw(t) else { return false };
    UNIMPLEMENTED_KEYWORDS
        .iter()
        .any(|(n, ks)| *n == name && ks.contains(&k.as_str()))
}

/// A CSS-wide keyword (`inherit`, `initial`, `unset`, `revert`, `revert-layer`).
pub(crate) fn wide_keyword(t: &Token) -> Option<DeclValue> {
    match kw(t).as_deref() {
        Some("inherit") => Some(DeclValue::Inherit),
        Some("initial") => Some(DeclValue::Initial),
        Some("unset") => Some(DeclValue::Unset),
        Some("revert") => Some(DeclValue::Revert),
        Some("revert-layer") => Some(DeclValue::RevertLayer),
        _ => None,
    }
}

/// Parses the value of `name`.
pub(crate) fn parse_property(name: &str, toks: &[Token], out: &mut Out) -> Result<(), String> {
    if name == "all" {
        // Cascade 5 §3.2: `all` takes only a CSS-wide keyword and sets every longhand except
        // `direction` and `unicode-bidi` (and custom properties, which are not longhands here).
        let wide = match toks {
            [t] => wide_keyword(t),
            _ => None,
        };
        let Some(w) = wide else {
            return Err("invalid value for `all`".into());
        };
        out.extend(
            ALL_PROPS
                .iter()
                .filter(|p| !matches!(p, Prop::Direction | Prop::UnicodeBidi))
                .map(|&p| (p, w.clone())),
        );
        return Ok(());
    }
    let Some(longhands) = longhands_of(name) else {
        return Err(format!("unsupported property `{name}`"));
    };
    if toks.is_empty() {
        return Err(format!("empty value for `{name}`"));
    }
    if let [t] = toks {
        let wide = wide_keyword(t);
        if let Some(w) = wide {
            out.extend(longhands.into_iter().map(|p| (p, w.clone())));
            return Ok(());
        }
    }
    let parse = |toks: &[Token]| {
        let mut tmp: Out = Vec::new();
        parse_specified(name, toks, &mut tmp).map(|()| tmp)
    };
    match parse(toks).or_else(|| crate::fold::parse_folded(toks, parse)) {
        Some(values) => {
            out.extend(values);
            Ok(())
        }
        None => Err(format!("invalid value for `{name}`")),
    }
}

/// The legacy `display` that a two- or three-keyword value stands for (CSS Display 3 §2.1):
/// `<display-outside> || <display-inside>` or `[<display-outside>? && [flow | flow-root]? &&
/// list-item]`. `ruby` inner displays and an inline list item have no box here: invalid. `run-in`
/// is accepted on its own (and with the `flow` inner display it implies): its layout rules are in
/// `lode-layout`'s box generation.
fn parse_display_pair(toks: &[Token]) -> Option<Display> {
    if toks.len() > 3 {
        return None;
    }
    // The `<display-outside>` kind: 0 block, 1 inline, 2 run-in.
    let (mut outside, mut inside, mut list_item) = (None, None, false);
    for t in toks {
        match kw(t)?.as_str() {
            k @ ("block" | "inline" | "run-in") => {
                let kind = match k {
                    "inline" => 1,
                    "run-in" => 2,
                    _ => 0,
                };
                if outside.replace(kind).is_some() {
                    return None;
                }
            }
            k @ ("flow" | "flow-root" | "table" | "flex" | "grid" | "grid-lanes" | "ruby"
            | "math") => {
                if inside.replace(k.to_owned()).is_some() {
                    return None;
                }
            }
            "list-item" => {
                if std::mem::replace(&mut list_item, true) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let outside = outside.unwrap_or(0);
    let inline = outside == 1;
    let inside = inside.as_deref();
    if list_item {
        return match (outside, inside) {
            (0, None | Some("flow")) => Some(Display::ListItem),
            (0, Some("flow-root")) => Some(Display::FlowRootListItem),
            _ => None,
        };
    }
    // Two keywords that are not one of each kind (`block block`) were rejected above.
    if toks.len() != 2 {
        return None;
    }
    if outside == 2 {
        // `run-in <display-inside>`: only the flow inner display has a box here (a run-in that
        // inlinifies its contents, CSS Display 3 §5); the other inner displays are invalid.
        return match inside? {
            "flow" => Some(Display::RunIn),
            _ => None,
        };
    }
    Some(match (inline, inside?) {
        (false, "flow") => Display::Block,
        (true, "flow") => Display::Inline,
        (false, "math") => Display::BlockMath,
        (true, "math") => Display::InlineMath,
        (false, "flow-root") => Display::FlowRoot,
        (true, "flow-root") => Display::InlineBlock,
        (false, "table") => Display::Table,
        (true, "table") => Display::InlineTable,
        (true, "ruby") => Display::Ruby,
        (false, "flex") => Display::Flex,
        (true, "flex") => Display::InlineFlex,
        (false, "grid") => Display::Grid,
        (true, "grid") => Display::InlineGrid,
        (false, "grid-lanes") => Display::GridLanes,
        (true, "grid-lanes") => Display::InlineGridLanes,
        _ => return None,
    })
}

/// Parses one `<corner-shape-value>` (CSS Borders 4 §3.7): a keyword or `superellipse()`.
pub(crate) fn parse_corner_shape_component(part: &[Token]) -> Option<crate::CornerShape> {
    use crate::CornerShape;
    if let [Token::Ident(name)] = part {
        return match name.to_ascii_lowercase().as_str() {
            "round" => Some(CornerShape::Superellipse(1.0)),
            "bevel" => Some(CornerShape::Superellipse(0.0)),
            "squircle" => Some(CornerShape::Superellipse(2.0)),
            "scoop" => Some(CornerShape::Superellipse(-1.0)),
            "square" => Some(CornerShape::Square),
            "notch" => Some(CornerShape::Notch),
            _ => None,
        };
    }
    let [Token::Function(name), inner @ .., Token::RParen] = part else {
        return None;
    };
    if !name.eq_ignore_ascii_case("superellipse") {
        return None;
    }
    let k = match inner {
        [Token::Ident(i)] if i.eq_ignore_ascii_case("infinity") => {
            return Some(CornerShape::Square);
        }
        [Token::Ident(i)] if i.eq_ignore_ascii_case("-infinity") => {
            return Some(CornerShape::Notch);
        }
        [Token::Number { value, .. }] => *value,
        _ => match crate::calc::parse_math(inner)? {
            crate::calc::CalcValue::Number(n) => n,
            _ => return None,
        },
    };
    Some(if k.is_nan() {
        CornerShape::Superellipse(0.0)
    } else if k == f64::INFINITY {
        CornerShape::Square
    } else if k == f64::NEG_INFINITY {
        CornerShape::Notch
    } else if k > f64::from(f32::MAX) {
        CornerShape::Superellipse(f32::MAX)
    } else if k < f64::from(-f32::MAX) {
        CornerShape::Superellipse(-f32::MAX)
    } else {
        CornerShape::Superellipse(k as f32)
    })
}

/// The components of a corner sizing or shaping shorthand value.
struct CornerParts<'a> {
    /// Shape components with their values.
    shapes: Vec<(&'a [Token], crate::CornerShape)>,
    /// Radius components before `/` (or all of them without a slash).
    horizontal: Vec<(&'a [Token], Lp)>,
    /// Radius components after `/`.
    vertical: Vec<(&'a [Token], Lp)>,
    slash: bool,
}

/// Splits the components of a `corner`, `corner-*` or `corner-*-shape` value into its shape
/// block and its radius block, in either order (`<shape> || <radius>`). A slash separates the
/// horizontal and vertical radii and belongs to the radius block. Returns `None` for
/// interleaved blocks, a slash without both radius sides, or unknown components.
fn corner_parts(toks: &[Token]) -> Option<CornerParts<'_>> {
    let comps = components(toks)?;
    if comps.is_empty() {
        return None;
    }
    // 1 for a shape, 2 for a radius or slash.
    let mut kinds: Vec<(u8, &[Token])> = Vec::with_capacity(comps.len());
    for comp in comps {
        let is_slash = matches!(comp, [Token::Delim('/')]);
        let kind = if is_slash || parse_corner_shape_component(comp).is_none() {
            2
        } else {
            1
        };
        kinds.push((kind, comp));
    }
    let mut runs = 0u8;
    let mut prev = 0;
    for &(k, _) in &kinds {
        if k != prev {
            runs += 1;
            prev = k;
        }
    }
    if runs > 2 {
        return None;
    }
    let mut slash_at = None;
    for (i, &(_, comp)) in kinds.iter().enumerate() {
        if matches!(comp, [Token::Delim('/')]) && slash_at.replace(i).is_some() {
            return None;
        }
    }
    if let Some(i) = slash_at {
        let is_radius = |j: usize| {
            kinds
                .get(j)
                .is_some_and(|(k, c)| *k == 2 && !matches!(c, [Token::Delim('/')]))
        };
        if i == 0 || i + 1 >= kinds.len() || !is_radius(i - 1) || !is_radius(i + 1) {
            return None;
        }
    }
    let mut shapes = Vec::new();
    let mut horizontal = Vec::new();
    let mut vertical = Vec::new();
    for (i, &(kind, comp)) in kinds.iter().enumerate() {
        if matches!(comp, [Token::Delim('/')]) {
            continue;
        }
        if kind == 1 {
            shapes.push((comp, parse_corner_shape_component(comp)?));
        } else {
            let lp = parse_lp(comp, false)?;
            if slash_at.is_some_and(|s| i > s) {
                vertical.push((comp, lp));
            } else {
                horizontal.push((comp, lp));
            }
        }
    }
    Some(CornerParts {
        shapes,
        horizontal,
        vertical,
        slash: slash_at.is_some(),
    })
}

/// Expands `values` to `n` corners (1, 2 or 4) by the corner-copy rules.
fn expand_corners<T: Clone>(values: &[T], n: usize) -> Option<Vec<T>> {
    Some(match (n, values) {
        (1, [a]) => vec![a.clone()],
        (2, [a]) => vec![a.clone(), a.clone()],
        (2, [a, b]) => vec![a.clone(), b.clone()],
        (4, [a]) => vec![a.clone(), a.clone(), a.clone(), a.clone()],
        (4, [a, b]) => vec![a.clone(), b.clone(), a.clone(), b.clone()],
        (4, [a, b, c]) => vec![a.clone(), b.clone(), c.clone(), b.clone()],
        (4, [a, b, c, d]) => vec![a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    })
}

/// Parses the radius block of a corner shorthand into one `(horizontal, vertical)` pair per
/// corner; `None` when the shorthand omits the radius component (initial `0px`).
fn corner_radii(parts: &CornerParts<'_>, n: usize) -> Option<Option<Vec<(Lp, Lp)>>> {
    if parts.horizontal.is_empty() && parts.vertical.is_empty() && !parts.slash {
        return Some(None);
    }
    if n == 1 {
        // `<border-top-left-radius>`: one or two values, or `h / v` with one on each side.
        if parts.slash {
            if parts.horizontal.len() != 1 || parts.vertical.len() != 1 {
                return None;
            }
            return Some(Some(vec![(
                parts.horizontal[0].1.clone(),
                parts.vertical[0].1.clone(),
            )]));
        }
        let h = &parts.horizontal;
        if h.is_empty() || h.len() > 2 {
            return None;
        }
        let vertical = if h.len() == 2 {
            h[1].1.clone()
        } else {
            h[0].1.clone()
        };
        return Some(Some(vec![(h[0].1.clone(), vertical)]));
    }
    let h: Vec<Lp> = parts.horizontal.iter().map(|(_, v)| v.clone()).collect();
    if h.is_empty() || h.len() > n {
        return None;
    }
    let h = expand_corners(&h, n)?;
    let v = if parts.slash {
        let v: Vec<Lp> = parts.vertical.iter().map(|(_, v)| v.clone()).collect();
        if v.is_empty() || v.len() > n {
            return None;
        }
        expand_corners(&v, n)?
    } else {
        h.clone()
    };
    Some(Some(h.into_iter().zip(v).collect()))
}

/// The two corners of a logical side shorthand's value, as token lists per corner: the shape
/// block and the radius block expanded in start/end order. Used by `logical.rs` to map a
/// logical side shorthand to physical longhands per flow.
pub(crate) struct CornerSidePieces {
    pub shapes: Option<[Vec<Token>; 2]>,
    pub horizontal: Option<[Vec<Token>; 2]>,
    pub vertical: Option<[Vec<Token>; 2]>,
}

/// Splits a `corner-*-shape` side shorthand value into its two shape components.
pub(crate) fn corner_side_shapes(toks: &[Token]) -> Option<[Vec<Token>; 2]> {
    let parts = corner_parts(toks)?;
    if parts.slash || !parts.horizontal.is_empty() {
        return None;
    }
    if parts.shapes.is_empty() || parts.shapes.len() > 2 {
        return None;
    }
    let vals: Vec<Vec<Token>> = parts.shapes.iter().map(|(t, _)| t.to_vec()).collect();
    expand_corners(&vals, 2)?.try_into().ok()
}

/// Splits a `corner-<side>` sizing shorthand value into per-corner shape and radius tokens.
pub(crate) fn corner_side_pieces(toks: &[Token]) -> Option<CornerSidePieces> {
    let parts = corner_parts(toks)?;
    let shapes = if parts.shapes.is_empty() {
        None
    } else {
        if parts.shapes.len() > 2 {
            return None;
        }
        let vals: Vec<Vec<Token>> = parts.shapes.iter().map(|(t, _)| t.to_vec()).collect();
        Some(expand_corners(&vals, 2)?.try_into().ok()?)
    };
    let (horizontal, vertical) =
        if parts.horizontal.is_empty() && parts.vertical.is_empty() && !parts.slash {
            (None, None)
        } else {
            if parts.horizontal.is_empty() || parts.horizontal.len() > 2 {
                return None;
            }
            let h: Vec<Vec<Token>> = parts.horizontal.iter().map(|(t, _)| t.to_vec()).collect();
            let h_exp = expand_corners(&h, 2)?;
            let v_exp = if parts.slash {
                if parts.vertical.is_empty() || parts.vertical.len() > 2 {
                    return None;
                }
                let v: Vec<Vec<Token>> = parts.vertical.iter().map(|(t, _)| t.to_vec()).collect();
                expand_corners(&v, 2)?
            } else {
                h_exp.clone()
            };
            (Some(h_exp.try_into().ok()?), Some(v_exp.try_into().ok()?))
        };
    if shapes.is_none() && horizontal.is_none() {
        return None;
    }
    Some(CornerSidePieces {
        shapes,
        horizontal,
        vertical,
    })
}

/// Parses `corner`, `corner-<side>` and `corner-<corner>` (CSS Borders 4 §3.9).
fn parse_corner_sizing(name: &str, toks: &[Token], out: &mut Out) -> Option<()> {
    let (shape_props, radius_props): (&[Prop], &[Prop]) = match name {
        "corner-top-left" => (&[Prop::CornerTopLeftShape], &[Prop::BorderTopLeftRadius]),
        "corner-top-right" => (&[Prop::CornerTopRightShape], &[Prop::BorderTopRightRadius]),
        "corner-bottom-right" => (
            &[Prop::CornerBottomRightShape],
            &[Prop::BorderBottomRightRadius],
        ),
        "corner-bottom-left" => (
            &[Prop::CornerBottomLeftShape],
            &[Prop::BorderBottomLeftRadius],
        ),
        "corner-top" => (
            &[Prop::CornerTopLeftShape, Prop::CornerTopRightShape],
            &[Prop::BorderTopLeftRadius, Prop::BorderTopRightRadius],
        ),
        "corner-right" => (
            &[Prop::CornerTopRightShape, Prop::CornerBottomRightShape],
            &[Prop::BorderTopRightRadius, Prop::BorderBottomRightRadius],
        ),
        "corner-bottom" => (
            &[Prop::CornerBottomLeftShape, Prop::CornerBottomRightShape],
            &[Prop::BorderBottomLeftRadius, Prop::BorderBottomRightRadius],
        ),
        "corner-left" => (
            &[Prop::CornerTopLeftShape, Prop::CornerBottomLeftShape],
            &[Prop::BorderTopLeftRadius, Prop::BorderBottomLeftRadius],
        ),
        "corner" => (&CORNER_SHAPE_PROPS, &CORNER_PROPS),
        _ => return None,
    };
    let n = shape_props.len();
    let parts = corner_parts(toks)?;
    let shapes_exp = if parts.shapes.is_empty() {
        None
    } else {
        if parts.shapes.len() > n {
            return None;
        }
        let vals: Vec<crate::CornerShape> = parts.shapes.iter().map(|(_, s)| *s).collect();
        Some(expand_corners(&vals, n)?)
    };
    let radii_exp = corner_radii(&parts, n)?;
    if shapes_exp.is_none() && radii_exp.is_none() {
        return None;
    }
    for (i, &p) in shape_props.iter().enumerate() {
        let shape = shapes_exp
            .as_ref()
            .map_or(crate::CornerShape::ROUND, |v| v[i]);
        spec(out, p, Value::CornerShape(shape));
    }
    let zero = Lp::Len(Length::Px(0.0));
    for (i, &p) in radius_props.iter().enumerate() {
        let (h, v) = radii_exp
            .as_ref()
            .map_or((zero.clone(), zero.clone()), |r| r[i].clone());
        spec(out, p, Value::Radius(h, v));
    }
    Some(())
}

/// Parses `corner-shape` and the physical `corner-*-shape` shorthands (CSS Borders 4 §3.8).
fn parse_corner_shape_shorthand(name: &str, toks: &[Token], out: &mut Out) -> Option<()> {
    let props: &[Prop] = match name {
        "corner-shape" => &CORNER_SHAPE_PROPS,
        "corner-top-shape" => &[Prop::CornerTopLeftShape, Prop::CornerTopRightShape],
        "corner-right-shape" => &[Prop::CornerTopRightShape, Prop::CornerBottomRightShape],
        "corner-bottom-shape" => &[Prop::CornerBottomLeftShape, Prop::CornerBottomRightShape],
        "corner-left-shape" => &[Prop::CornerTopLeftShape, Prop::CornerBottomLeftShape],
        _ => return None,
    };
    let parts = corner_parts(toks)?;
    if parts.slash || !parts.horizontal.is_empty() {
        return None;
    }
    let n = props.len();
    if parts.shapes.is_empty() || parts.shapes.len() > n {
        return None;
    }
    let vals: Vec<crate::CornerShape> = parts.shapes.iter().map(|(_, s)| *s).collect();
    for (p, s) in props.iter().copied().zip(expand_corners(&vals, n)?) {
        spec(out, p, Value::CornerShape(s));
    }
    Some(())
}

fn parse_specified(name: &str, toks: &[Token], out: &mut Out) -> Option<()> {
    let one = || if let [t] = toks { Some(t) } else { None };
    let lp_one = |allow_negative: bool| parse_lp(toks, allow_negative);
    match name {
        "display" => {
            // A multi-keyword value (`block flow`, `inline flex`, `flow-root list-item`, ...;
            // CSS Display 3 §2) maps to the equivalent legacy display; a combination that has
            // none here is invalid.
            let (d, webkit_box) = if toks.len() > 1 {
                (parse_display_pair(toks)?, false)
            } else {
                let name = kw(one()?)?;
                // The cascade makes a flex container of a `-webkit-box` that does not clamp lines.
                let d = match crate::alias::keyword(&name, &["flex", "inline-flex"]) {
                    "block" | "-webkit-box" => Display::Block,
                    "grid" => Display::Grid,
                    "inline-grid" => Display::InlineGrid,
                    "grid-lanes" => Display::GridLanes,
                    "inline-grid-lanes" => Display::InlineGridLanes,
                    "flow-root" => Display::FlowRoot,
                    "table" => Display::Table,
                    "inline-table" => Display::InlineTable,
                    "table-row-group" => Display::TableRowGroup,
                    "table-header-group" => Display::TableHeaderGroup,
                    "table-footer-group" => Display::TableFooterGroup,
                    "table-row" => Display::TableRow,
                    "table-column-group" => Display::TableColumnGroup,
                    "table-column" => Display::TableColumn,
                    "table-cell" => Display::TableCell,
                    "table-caption" => Display::TableCaption,
                    "flex" => Display::Flex,
                    "inline-flex" => Display::InlineFlex,
                    "inline" => Display::Inline,
                    "inline-block" | "-webkit-inline-box" => Display::InlineBlock,
                    "ruby" => Display::Ruby,
                    "math" => Display::BlockMath,
                    "ruby-base" => Display::RubyBase,
                    "ruby-text" => Display::RubyText,
                    "ruby-base-container" => Display::RubyBaseContainer,
                    "ruby-text-container" => Display::RubyTextContainer,
                    "list-item" => Display::ListItem,
                    "contents" => Display::Contents,
                    "run-in" => Display::RunIn,
                    "none" => Display::None,
                    _ => return None,
                };
                (d, matches!(&*name, "-webkit-box" | "-webkit-inline-box"))
            };
            spec(out, Prop::Display, Value::Display(d));
            spec(out, Prop::WebkitBox, Value::Flag(webkit_box));
        }
        "color" => spec(out, Prop::Color, Value::Color(parse_single_color(toks)?)),
        "background-color" => spec(
            out,
            Prop::BackgroundColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "background-image" => spec(
            out,
            Prop::BackgroundImage,
            Value::BgImage(background::parse_bg_image(toks)?),
        ),
        "background-size" => spec(
            out,
            Prop::BackgroundSize,
            Value::BgSize(background::parse_size(toks)?),
        ),
        "background-repeat" => spec(
            out,
            Prop::BackgroundRepeat,
            Value::BgRepeat(background::parse_repeat(toks)?),
        ),
        "background-origin" => spec(
            out,
            Prop::BackgroundOrigin,
            Value::BgBox(background::parse_box(toks)?),
        ),
        "background-clip" => spec(
            out,
            Prop::BackgroundClip,
            Value::BgBox(background::parse_clip(toks)?),
        ),
        "background-attachment" => spec(
            out,
            Prop::BackgroundAttachment,
            Value::BgAttachment(background::parse_attachment(toks)?),
        ),
        "background-blend-mode" => spec(
            out,
            Prop::BackgroundBlendMode,
            Value::BgBlend(background::parse_blend_modes(toks)?),
        ),
        "background-position-x" => spec(
            out,
            Prop::BackgroundPositionX,
            Value::BgPosAxis(background::parse_position_axis(toks, true)?),
        ),
        "background-position-y" => spec(
            out,
            Prop::BackgroundPositionY,
            Value::BgPosAxis(background::parse_position_axis(toks, false)?),
        ),
        "background-position" => {
            let v = background::parse_position_list(toks)?;
            spec(
                out,
                Prop::BackgroundPositionX,
                Value::BgPosAxis(v.iter().map(|p| p.x.clone()).collect()),
            );
            spec(
                out,
                Prop::BackgroundPositionY,
                Value::BgPosAxis(v.iter().map(|p| p.y.clone()).collect()),
            );
        }
        "background" => {
            let b = background::parse_shorthand(toks)?;
            let l = &b.layers;
            spec(out, Prop::BackgroundColor, Value::Color(b.color));
            spec(
                out,
                Prop::BackgroundImage,
                Value::BgImage(l.iter().map(|x| x.image.clone()).collect()),
            );
            spec(
                out,
                Prop::BackgroundSize,
                Value::BgSize(l.iter().map(|x| x.size.clone()).collect()),
            );
            spec(
                out,
                Prop::BackgroundRepeat,
                Value::BgRepeat(l.iter().map(|x| x.repeat).collect()),
            );
            spec(
                out,
                Prop::BackgroundOrigin,
                Value::BgBox(l.iter().map(|x| x.origin).collect()),
            );
            spec(
                out,
                Prop::BackgroundClip,
                Value::BgBox(l.iter().map(|x| x.clip).collect()),
            );
            spec(
                out,
                Prop::BackgroundAttachment,
                Value::BgAttachment(l.iter().map(|x| x.attachment).collect()),
            );
            // The shorthand resets `background-blend-mode` to `normal`.
            spec(
                out,
                Prop::BackgroundBlendMode,
                Value::BgBlend(vec![BlendMode::Normal]),
            );
            spec(
                out,
                Prop::BackgroundPositionX,
                Value::BgPosAxis(l.iter().map(|x| x.position.x.clone()).collect()),
            );
            spec(
                out,
                Prop::BackgroundPositionY,
                Value::BgPosAxis(l.iter().map(|x| x.position.y.clone()).collect()),
            );
        }
        "margin" => {
            let v = box_values(toks, parse_margin)?;
            for s in SIDES {
                spec(out, Prop::margin(s), v[s as usize].clone());
            }
        }
        "inset" => {
            let v = box_values(toks, |t| parse_inset(t, true))?;
            for (p, v) in [Prop::Top, Prop::Right, Prop::Bottom, Prop::Left]
                .into_iter()
                .zip(v)
            {
                spec(out, p, v);
            }
        }
        "place-items" | "place-content" | "place-self" => {
            // `<align-*> <justify-*>?`: one value is used for both axes, and must be valid
            // for both longhands (`place-items: auto` is invalid, `align-items` has no `auto`).
            let (align, justify) = match name {
                "place-items" => ("align-items", "justify-items"),
                "place-content" => ("align-content", "justify-content"),
                _ => ("align-self", "justify-self"),
            };
            let parts = components(toks)?;
            // `[first | last]? baseline` and `[safe | unsafe]? <position>` are one value of two
            // identifiers.
            let ident = |c: &[Token]| match c {
                [t] => kw(t),
                _ => None,
            };
            let mut values: Vec<Vec<Token>> = Vec::new();
            let mut parts = parts.into_iter();
            while let Some(p) = parts.next() {
                let mut value = p.to_vec();
                if matches!(
                    ident(p).as_deref(),
                    Some("first" | "last" | "safe" | "unsafe")
                ) {
                    value.extend_from_slice(parts.next()?);
                }
                values.push(value);
            }
            let (a, j) = match values.as_slice() {
                [a] => (a, a),
                [a, j] => (a, j),
                _ => return None,
            };
            parse_specified(align, a, out)?;
            parse_specified(justify, j, out)?;
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            let p = longhands_of(name)?[0];
            spec(out, p, parse_margin(toks)?);
        }
        "scroll-margin" => {
            let v = box_values(toks, scroll_margin_one)?;
            for s in SIDES {
                spec(
                    out,
                    Prop::scroll_margin(s),
                    Value::Lp(v[s as usize].clone()),
                );
            }
        }
        "scroll-margin-top"
        | "scroll-margin-right"
        | "scroll-margin-bottom"
        | "scroll-margin-left" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Lp(scroll_margin_one(toks)?));
        }
        "scroll-padding" => {
            let v = box_values(toks, |t| parse_lpa(t, false))?;
            for s in SIDES {
                spec(
                    out,
                    Prop::scroll_padding(s),
                    Value::Lpa(v[s as usize].clone()),
                );
            }
        }
        "scroll-padding-top"
        | "scroll-padding-right"
        | "scroll-padding-bottom"
        | "scroll-padding-left" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Lpa(parse_lpa(toks, false)?));
        }
        "scroll-snap-type" => spec(
            out,
            Prop::ScrollSnapType,
            Value::ScrollSnapType(parse_snap_type(toks)?),
        ),
        "scroll-snap-align" => spec(
            out,
            Prop::ScrollSnapAlign,
            Value::ScrollSnapAlign(parse_snap_align(toks)?),
        ),
        "scroll-snap-stop" => {
            let v = match kw(one()?)?.as_str() {
                "normal" => crate::ScrollSnapStop::Normal,
                "always" => crate::ScrollSnapStop::Always,
                _ => return None,
            };
            spec(out, Prop::ScrollSnapStop, Value::ScrollSnapStop(v));
        }
        "overscroll-behavior-x" | "overscroll-behavior-y" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Overscroll(parse_overscroll(toks)?));
        }
        "overscroll-behavior" => {
            let parts = components(toks)?;
            let (x, y) = match parts.as_slice() {
                [a] => {
                    let v = parse_overscroll(a)?;
                    (v, v)
                }
                [a, b] => (parse_overscroll(a)?, parse_overscroll(b)?),
                _ => return None,
            };
            spec(out, Prop::OverscrollBehaviorX, Value::Overscroll(x));
            spec(out, Prop::OverscrollBehaviorY, Value::Overscroll(y));
        }
        "anchor-name" => spec(
            out,
            Prop::AnchorName,
            Value::AnchorName(parse_anchor_names(toks)?),
        ),
        "position-anchor" => spec(
            out,
            Prop::PositionAnchor,
            Value::PositionAnchor(parse_position_anchor(toks)?),
        ),
        "anchor-scope" => spec(
            out,
            Prop::AnchorScope,
            Value::AnchorScope(parse_anchor_scope(toks)?),
        ),
        "position-area" => spec(
            out,
            Prop::PositionArea,
            Value::PositionArea(parse_position_area(toks)?),
        ),
        "position-try-fallbacks" => spec(
            out,
            Prop::PositionTryFallbacks,
            Value::PositionTryFallbacks(parse_position_try_fallbacks(toks)?),
        ),
        "position-try-order" => spec(
            out,
            Prop::PositionTryOrder,
            Value::PositionTryOrder(parse_position_try_order(toks)?),
        ),
        "interpolate-size" => {
            let [t] = toks else {
                return None;
            };
            let v = match kw(t)?.as_str() {
                "numeric-only" => crate::InterpolateSize::NumericOnly,
                "allow-keywords" => crate::InterpolateSize::AllowKeywords,
                _ => return None,
            };
            spec(out, Prop::InterpolateSize, Value::InterpolateSize(v));
        }
        "position-try" => {
            let (fallbacks, order) = parse_position_try_shorthand(toks)?;
            spec(
                out,
                Prop::PositionTryFallbacks,
                Value::PositionTryFallbacks(fallbacks),
            );
            spec(out, Prop::PositionTryOrder, Value::PositionTryOrder(order));
        }
        "corner-top-left-shape"
        | "corner-top-right-shape"
        | "corner-bottom-right-shape"
        | "corner-bottom-left-shape" => {
            let p = longhands_of(name)?[0];
            let parts = components(toks)?;
            let [part] = parts.as_slice() else {
                return None;
            };
            spec(
                out,
                p,
                Value::CornerShape(parse_corner_shape_component(part)?),
            );
        }
        "corner-shape"
        | "corner-top-shape"
        | "corner-right-shape"
        | "corner-bottom-shape"
        | "corner-left-shape" => parse_corner_shape_shorthand(name, toks, out)?,
        "corner"
        | "corner-top"
        | "corner-right"
        | "corner-bottom"
        | "corner-left"
        | "corner-top-left"
        | "corner-top-right"
        | "corner-bottom-right"
        | "corner-bottom-left" => parse_corner_sizing(name, toks, out)?,
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            let p = longhands_of(name)?[0];
            let parts = components(toks)?;
            let (h, v) = match parts.as_slice() {
                [a] => (parse_lp(a, false)?, parse_lp(a, false)?),
                [a, b] => (parse_lp(a, false)?, parse_lp(b, false)?),
                _ => return None,
            };
            spec(out, p, Value::Radius(h, v));
        }
        "border-radius" => {
            let v = border_radius_values(toks)?;
            for (p, (h, v)) in CORNER_PROPS.into_iter().zip(v) {
                spec(out, p, Value::Radius(h, v));
            }
        }
        "padding" => {
            let v = box_values(toks, |t| parse_lp(t, false))?;
            for s in SIDES {
                spec(out, Prop::padding(s), Value::Lp(v[s as usize].clone()));
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Lp(lp_one(false)?));
        }
        "border-width" => {
            let v = box_values(toks, border_width_one)?;
            for s in SIDES {
                spec(
                    out,
                    Prop::border_width(s),
                    Value::BorderWidth(v[s as usize].clone()),
                );
            }
        }
        "border-style" => {
            let v = box_values(toks, border_style_one)?;
            for s in SIDES {
                spec(
                    out,
                    Prop::border_style(s),
                    Value::BorderStyle(v[s as usize]),
                );
            }
        }
        "border-color" => {
            let v = box_values(toks, color_one)?;
            for s in SIDES {
                spec(
                    out,
                    Prop::border_color(s),
                    Value::Color(v[s as usize].clone()),
                );
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::BorderWidth(border_width_one(toks)?));
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::BorderStyle(border_style_one(toks)?));
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Color(parse_single_color(toks)?));
        }
        "border-image-source" => spec(
            out,
            Prop::BorderImageSource,
            Value::BorderImageSource(border_image::parse_source(toks)?),
        ),
        "border-image-slice" => spec(
            out,
            Prop::BorderImageSlice,
            Value::BorderImageSlice(border_image::parse_slice(toks)?),
        ),
        "border-image-width" => spec(
            out,
            Prop::BorderImageWidth,
            Value::BorderImageWidth(border_image::parse_width(toks)?),
        ),
        "border-image-outset" => spec(
            out,
            Prop::BorderImageOutset,
            Value::BorderImageOutset(border_image::parse_outset(toks)?),
        ),
        "border-image-repeat" => spec(
            out,
            Prop::BorderImageRepeat,
            Value::BorderImageRepeat(border_image::parse_repeat(toks)?),
        ),
        "border-image" => {
            let b = border_image::parse_shorthand(toks)?;
            spec(
                out,
                Prop::BorderImageSource,
                Value::BorderImageSource(b.source),
            );
            spec(
                out,
                Prop::BorderImageSlice,
                Value::BorderImageSlice(b.slice),
            );
            spec(
                out,
                Prop::BorderImageWidth,
                Value::BorderImageWidth(b.width),
            );
            spec(
                out,
                Prop::BorderImageOutset,
                Value::BorderImageOutset(b.outset),
            );
            spec(
                out,
                Prop::BorderImageRepeat,
                Value::BorderImageRepeat(b.repeat),
            );
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (w, s, c) = border_components(toks)?;
            let sides: &[Side] = match name {
                "border-top" => &[Side::Top],
                "border-right" => &[Side::Right],
                "border-bottom" => &[Side::Bottom],
                "border-left" => &[Side::Left],
                _ => &SIDES,
            };
            for &side in sides {
                spec(out, Prop::border_width(side), Value::BorderWidth(w.clone()));
                spec(out, Prop::border_style(side), Value::BorderStyle(s));
                spec(out, Prop::border_color(side), Value::Color(c.clone()));
            }
            if name == "border" {
                // The `border` shorthand also resets `border-image` (CSS Backgrounds 3 §4.4).
                for p in BORDER_IMAGE_PROPS {
                    out.push((p, DeclValue::Initial));
                }
            }
        }
        "outline" => {
            let (w, s, c) = outline_components(toks)?;
            spec(out, Prop::OutlineWidth, Value::BorderWidth(w));
            spec(out, Prop::OutlineStyle, Value::BorderStyle(s));
            spec(out, Prop::OutlineColor, Value::Color(c));
        }
        "outline-width" => spec(
            out,
            Prop::OutlineWidth,
            Value::BorderWidth(border_width_one(toks)?),
        ),
        "outline-style" => spec(
            out,
            Prop::OutlineStyle,
            Value::BorderStyle(outline_style_one(toks)?),
        ),
        "outline-color" => spec(
            out,
            Prop::OutlineColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "outline-offset" => spec(
            out,
            Prop::OutlineOffset,
            Value::BorderWidth(outline_offset_one(toks)?),
        ),
        "column-count" => spec(
            out,
            Prop::ColumnCount,
            Value::ColumnCount(column_count(toks)?),
        ),
        "column-width" => spec(
            out,
            Prop::ColumnWidth,
            Value::ColumnWidth(column_width(toks)?),
        ),
        "columns" => {
            // `<'column-width'> || <'column-count'>`, each possibly `auto`.
            let parts = components(toks)?;
            let (mut w, mut c) = (None, None);
            if parts.is_empty() || parts.len() > 2 {
                return None;
            }
            for part in parts {
                let is_auto = matches!(part, [t] if kw(t).as_deref() == Some("auto"));
                if is_auto {
                    // `auto` fills whichever slot is still open (both when written twice).
                    if w.is_none() {
                        w = Some(None);
                    } else if c.is_none() {
                        c = Some(None);
                    } else {
                        return None;
                    }
                } else if c.is_none()
                    && let Some(n) = column_count(part)
                {
                    c = Some(n);
                } else if w.is_none()
                    && let Some(x) = column_width(part)
                {
                    w = Some(x);
                } else {
                    return None;
                }
            }
            spec(
                out,
                Prop::ColumnWidth,
                Value::ColumnWidth(w.unwrap_or(None)),
            );
            spec(
                out,
                Prop::ColumnCount,
                Value::ColumnCount(c.unwrap_or(None)),
            );
        }
        "column-rule-width" | "row-rule-width" | "rule-width" => {
            let list = crate::gap_rules::parse_list(toks, border_width_one)?;
            let p = match name {
                "column-rule-width" => Prop::ColumnRuleWidth,
                "row-rule-width" => Prop::RowRuleWidth,
                _ => {
                    spec(out, Prop::RowRuleWidth, Value::GapRuleWidth(list.clone()));
                    Prop::ColumnRuleWidth
                }
            };
            spec(out, p, Value::GapRuleWidth(list));
        }
        "column-rule-style" | "row-rule-style" | "rule-style" => {
            let list = crate::gap_rules::parse_list(toks, border_style_one)?;
            let p = match name {
                "column-rule-style" => Prop::ColumnRuleStyle,
                "row-rule-style" => Prop::RowRuleStyle,
                _ => {
                    spec(out, Prop::RowRuleStyle, Value::GapRuleStyle(list.clone()));
                    Prop::ColumnRuleStyle
                }
            };
            spec(out, p, Value::GapRuleStyle(list));
        }
        "column-rule-color" | "row-rule-color" | "rule-color" => {
            let list = crate::gap_rules::parse_list(toks, parse_single_color)?;
            let p = match name {
                "column-rule-color" => Prop::ColumnRuleColor,
                "row-rule-color" => Prop::RowRuleColor,
                _ => {
                    spec(out, Prop::RowRuleColor, Value::GapRuleColor(list.clone()));
                    Prop::ColumnRuleColor
                }
            };
            spec(out, p, Value::GapRuleColor(list));
        }
        "column-rule" => {
            let (w, s, c) = line_components(toks, border_style_one)?;
            spec(
                out,
                Prop::ColumnRuleWidth,
                Value::GapRuleWidth(crate::gap_rules::SpecGapList::single(w)),
            );
            spec(
                out,
                Prop::ColumnRuleStyle,
                Value::GapRuleStyle(crate::gap_rules::SpecGapList::single(s)),
            );
            spec(
                out,
                Prop::ColumnRuleColor,
                Value::GapRuleColor(crate::gap_rules::SpecGapList::single(c)),
            );
        }
        "column-fill" => {
            let [t] = toks else {
                return None;
            };
            let f = match kw(t)?.as_str() {
                "balance" => crate::ColumnFill::Balance,
                "auto" => crate::ColumnFill::Auto,
                _ => return None,
            };
            spec(out, Prop::ColumnFill, Value::ColumnFill(f));
        }
        "column-span" => {
            let [t] = toks else {
                return None;
            };
            let v = match kw(t)?.as_str() {
                "none" => crate::ColumnSpan::None,
                "all" => crate::ColumnSpan::All,
                _ => return None,
            };
            spec(out, Prop::ColumnSpan, Value::ColumnSpan(v));
        }
        "break-before" => {
            let v = parse_break_between(toks, false)?;
            spec(out, Prop::BreakBefore, Value::BreakBetween(v));
        }
        "break-after" => {
            let v = parse_break_between(toks, false)?;
            spec(out, Prop::BreakAfter, Value::BreakBetween(v));
        }
        "break-inside" => {
            let v = parse_break_inside(toks)?;
            spec(out, Prop::BreakInside, Value::BreakInside(v));
        }
        "page-break-before" => {
            let v = parse_break_between(toks, true)?;
            spec(out, Prop::BreakBefore, Value::BreakBetween(v));
        }
        "page-break-after" => {
            let v = parse_break_between(toks, true)?;
            spec(out, Prop::BreakAfter, Value::BreakBetween(v));
        }
        "page-break-inside" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => BreakInside::Auto,
                "avoid" => BreakInside::Avoid,
                _ => return None,
            };
            spec(out, Prop::BreakInside, Value::BreakInside(v));
        }
        "orphans" => spec(
            out,
            Prop::Orphans,
            Value::FragmentLines(parse_fragment_lines(toks)?),
        ),
        "widows" => spec(
            out,
            Prop::Widows,
            Value::FragmentLines(parse_fragment_lines(toks)?),
        ),
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
            let (prop, max) = match name {
                "width" => (Prop::Width, false),
                "height" => (Prop::Height, false),
                "min-width" => (Prop::MinWidth, false),
                "min-height" => (Prop::MinHeight, false),
                "max-width" => (Prop::MaxWidth, true),
                _ => (Prop::MaxHeight, true),
            };
            spec(out, prop, parse_size(toks, max)?);
        }
        "box-sizing" => {
            let b = match kw(one()?)?.as_str() {
                "content-box" => BoxSizing::ContentBox,
                "border-box" => BoxSizing::BorderBox,
                _ => return None,
            };
            spec(out, Prop::BoxSizing, Value::BoxSizing(b));
        }
        "field-sizing" => {
            let v = match kw(one()?)?.as_str() {
                "fixed" => FieldSizing::Fixed,
                "content" => FieldSizing::Content,
                _ => return None,
            };
            spec(out, Prop::FieldSizing, Value::FieldSizing(v));
        }
        "box-decoration-break" => {
            let b = match kw(one()?)?.as_str() {
                "slice" => crate::BoxDecorationBreak::Slice,
                "clone" => crate::BoxDecorationBreak::Clone,
                _ => return None,
            };
            spec(out, Prop::BoxDecorationBreak, Value::BoxDecorationBreak(b));
        }
        "font" => parse_font_shorthand(toks, out)?,
        "font-palette" => spec(
            out,
            Prop::FontPalette,
            Value::FontPalette(crate::FontPalette::parse(one()?)?),
        ),
        // `font-variant` combines the ligatures, caps, alternates, numeric, east-asian,
        // position and emoji keywords the engine implements; `petite-caps`, `unicase`,
        // `titling-caps` and the other cap keywords are invalid.
        "font-variant" => {
            let v = crate::font_feature_values::parse_font_variant_shorthand(toks)?;
            spec(
                out,
                Prop::FontVariantLigatures,
                Value::FontVariantLigatures(v.ligatures),
            );
            spec(out, Prop::FontVariantCaps, Value::FontVariantCaps(v.caps));
            spec(
                out,
                Prop::FontVariantAlternates,
                Value::FontVariantAlternates(v.alternates),
            );
            spec(
                out,
                Prop::FontVariantNumeric,
                Value::FontVariantNumeric(v.numeric),
            );
            spec(
                out,
                Prop::FontVariantEastAsian,
                Value::FontVariantEastAsian(v.east_asian),
            );
            spec(
                out,
                Prop::FontVariantPosition,
                Value::FontVariantPosition(v.position),
            );
            spec(
                out,
                Prop::FontVariantEmoji,
                Value::FontVariantEmoji(v.emoji),
            );
        }
        "font-variant-caps" => {
            let c = match kw(one()?)?.as_str() {
                "normal" => FontVariantCaps::Normal,
                k => FontVariantCaps::keyword(k)?,
            };
            spec(out, Prop::FontVariantCaps, Value::FontVariantCaps(c));
        }
        "font-variant-alternates" => spec(
            out,
            Prop::FontVariantAlternates,
            Value::FontVariantAlternates(crate::font_feature_values::parse_variant_alternates(
                toks,
            )?),
        ),
        "font-variant-east-asian" => spec(
            out,
            Prop::FontVariantEastAsian,
            Value::FontVariantEastAsian(crate::font_features::parse_variant_east_asian(toks)?),
        ),
        "font-variant-emoji" => spec(
            out,
            Prop::FontVariantEmoji,
            Value::FontVariantEmoji(crate::font_features::parse_variant_emoji(toks)?),
        ),
        "font-variant-ligatures" => spec(
            out,
            Prop::FontVariantLigatures,
            Value::FontVariantLigatures(crate::font_features::parse_variant_ligatures(toks)?),
        ),
        "font-variant-numeric" => spec(
            out,
            Prop::FontVariantNumeric,
            Value::FontVariantNumeric(crate::font_features::parse_variant_numeric(toks)?),
        ),
        "font-variant-position" => spec(
            out,
            Prop::FontVariantPosition,
            Value::FontVariantPosition(crate::font_features::parse_variant_position(toks)?),
        ),
        "font-feature-settings" => spec(
            out,
            Prop::FontFeatureSettings,
            Value::FontFeatureSettings(crate::font_features::parse_feature_settings(toks)?),
        ),
        "font-kerning" => spec(
            out,
            Prop::FontKerning,
            Value::FontKerning(crate::font_features::parse_kerning(toks)?),
        ),
        "font-stretch" | "font-width" => {
            let width = crate::font_face::parse_stretch(std::slice::from_ref(one()?))?.0;
            if !width.is_finite() {
                return None;
            }
            spec(
                out,
                Prop::FontStretch,
                Value::Number(SpecNumber::known(width)),
            );
        }
        "font-optical-sizing" => spec(
            out,
            Prop::FontOpticalSizing,
            Value::FontOpticalSizing(crate::font_features::parse_optical_sizing(toks)?),
        ),
        "font-variation-settings" => spec(
            out,
            Prop::FontVariationSettings,
            Value::FontVariationSettings(crate::font_features::parse_variation_settings(toks)?),
        ),
        "font-size-adjust" => spec(
            out,
            Prop::FontSizeAdjust,
            Value::FontSizeAdjust(crate::font_features::parse_size_adjust(toks)?),
        ),
        // `none | [ weight || style || small-caps || position ]`
        // Each keyword allows that synthesis, the others are turned off.
        "font-synthesis" => {
            let (mut weight, mut style, mut caps) = (false, false, false);
            let mut position = false;
            let mut none = false;
            for t in toks {
                let seen = match kw(t)?.as_str() {
                    "none" => std::mem::replace(&mut none, true),
                    "weight" => std::mem::replace(&mut weight, true),
                    "style" => std::mem::replace(&mut style, true),
                    "position" => std::mem::replace(&mut position, true),
                    "small-caps" => std::mem::replace(&mut caps, true),
                    _ => return None,
                };
                if seen {
                    return None;
                }
            }
            if toks.is_empty() || (none && toks.len() > 1) {
                return None;
            }
            spec(
                out,
                Prop::FontSynthesisPosition,
                Value::FontSynthesis(position),
            );
            spec(out, Prop::FontSynthesisWeight, Value::FontSynthesis(weight));
            spec(out, Prop::FontSynthesisStyle, Value::FontSynthesis(style));
            spec(
                out,
                Prop::FontSynthesisSmallCaps,
                Value::FontSynthesis(caps),
            );
        }
        "font-synthesis-weight"
        | "font-synthesis-style"
        | "font-synthesis-small-caps"
        | "font-synthesis-position" => {
            let on = match kw(one()?)?.as_str() {
                "auto" => true,
                "none" => false,
                _ => return None,
            };
            let p = match name {
                "font-synthesis-weight" => Prop::FontSynthesisWeight,
                "font-synthesis-style" => Prop::FontSynthesisStyle,
                "font-synthesis-position" => Prop::FontSynthesisPosition,
                _ => Prop::FontSynthesisSmallCaps,
            };
            spec(out, p, Value::FontSynthesis(on));
        }
        "font-size" => spec(out, Prop::FontSize, Value::FontSize(parse_font_size(toks)?)),
        "math-depth" => spec(
            out,
            Prop::MathDepth,
            Value::MathDepth(parse_math_depth(toks)?),
        ),
        "math-style" => {
            let v = match kw(one()?)?.as_str() {
                "normal" => crate::MathStyle::Normal,
                "compact" => crate::MathStyle::Compact,
                _ => return None,
            };
            spec(out, Prop::MathStyle, Value::MathStyle(v));
        }
        "font-weight" => spec(
            out,
            Prop::FontWeight,
            Value::FontWeight(parse_font_weight(one()?)?),
        ),
        "font-style" => {
            let s = match (kw(toks.first()?)?.as_str(), toks.len()) {
                ("normal", 1) => FontStyle::Normal,
                ("italic" | "oblique", 1) => FontStyle::Italic,
                ("oblique", 2) => FontStyle::Oblique(oblique_angle(&toks[1])?),
                _ => return None,
            };
            spec(out, Prop::FontStyle, Value::FontStyle(s));
        }
        "font-family" => spec(out, Prop::FontFamily, {
            let (family, names, list) = parse_font_family(toks)?;
            Value::FontFamily(family, names, list)
        }),
        "line-height" => spec(
            out,
            Prop::LineHeight,
            Value::LineHeight(parse_line_height(toks)?),
        ),
        "text-align" => {
            // `start` / `end` stay symbolic and resolve against `direction` in layout;
            // Character alignment takes a single string and an optional fallback alignment.
            let pair = match toks {
                [Token::String(s)] => Some((s, TextAlign::Start)),
                [Token::String(s), t] | [t, Token::String(s)] => Some((
                    s,
                    match kw(t)?.as_str() {
                        "start" => TextAlign::Start,
                        "end" => TextAlign::End,
                        "left" => TextAlign::Left,
                        "right" => TextAlign::Right,
                        "center" => TextAlign::Center,
                        _ => return None,
                    },
                )),
                _ => None,
            };
            if let Some((s, align)) = pair {
                let mut chars = s.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                spec(out, Prop::TextAlign, Value::TextAlignChar(c, align));
                return Some(());
            }
            let a = match kw(one()?)?.as_str() {
                "left" => TextAlign::Left,
                "right" => TextAlign::Right,
                "start" => TextAlign::Start,
                "end" => TextAlign::End,
                "center" => TextAlign::Center,
                "justify" => TextAlign::Justify,
                "-webkit-left" => TextAlign::WebkitLeft,
                "-webkit-right" => TextAlign::WebkitRight,
                "-webkit-center" => TextAlign::WebkitCenter,
                "match-parent" | "-webkit-match-parent" => {
                    spec(out, Prop::TextAlign, Value::TextAlignMatchParent);
                    return Some(());
                }
                "justify-all" => {
                    // CSS Text 3 §6.1: `text-align` is a shorthand of `text-align-all` and
                    // `text-align-last`; `justify-all` sets both to `justify`, so a later
                    // `text-align-last` declaration wins over the implied value.
                    spec(out, Prop::TextAlign, Value::TextAlign(TextAlign::Justify));
                    spec(
                        out,
                        Prop::TextAlignLast,
                        Value::TextAlignLast(TextAlignLast::Justify),
                    );
                    return Some(());
                }
                _ => return None,
            };
            spec(out, Prop::TextAlign, Value::TextAlign(a));
        }
        "text-align-last" => {
            let a = match kw(one()?)?.as_str() {
                "auto" => TextAlignLast::Auto,
                "left" => TextAlignLast::Left,
                "right" => TextAlignLast::Right,
                "start" => TextAlignLast::Start,
                "end" => TextAlignLast::End,
                "center" => TextAlignLast::Center,
                "justify" => TextAlignLast::Justify,
                _ => return None,
            };
            spec(out, Prop::TextAlignLast, Value::TextAlignLast(a));
        }
        "text-justify" => {
            // CSS Text 3 §6.4: `distribute` is the legacy alias of `inter-character`.
            let j = match kw(one()?)?.as_str() {
                "auto" => TextJustify::Auto,
                "none" => TextJustify::None,
                "inter-word" => TextJustify::InterWord,
                "inter-character" | "distribute" => TextJustify::InterCharacter,
                _ => return None,
            };
            spec(out, Prop::TextJustify, Value::TextJustify(j));
        }
        "direction" => {
            let d = match kw(one()?)?.as_str() {
                "ltr" => Direction::Ltr,
                "rtl" => Direction::Rtl,
                _ => return None,
            };
            spec(out, Prop::Direction, Value::Direction(d));
        }
        "unicode-bidi" => {
            let b = match kw(one()?)?.as_str() {
                "normal" => UnicodeBidi::Normal,
                "embed" => UnicodeBidi::Embed,
                "isolate" | "-webkit-isolate" => UnicodeBidi::Isolate,
                "bidi-override" => UnicodeBidi::BidiOverride,
                "isolate-override" => UnicodeBidi::IsolateOverride,
                "plaintext" => UnicodeBidi::Plaintext,
                _ => return None,
            };
            spec(out, Prop::UnicodeBidi, Value::UnicodeBidi(b));
        }
        "writing-mode" => {
            // CSS Writing Modes 4 §3.1. `sideways-rl` and `sideways-lr` are not supported (the
            // declaration is invalid). The SVG 1.1 values map as the spec's table says.
            let m = match kw(one()?)?.as_str() {
                "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => WritingMode::HorizontalTb,
                "vertical-rl" | "tb" | "tb-rl" => WritingMode::VerticalRl,
                "vertical-lr" => WritingMode::VerticalLr,
                _ => return None,
            };
            spec(out, Prop::WritingMode, Value::WritingMode(m));
        }
        "text-orientation" => {
            let o = match kw(one()?)?.as_str() {
                "mixed" => TextOrientation::Mixed,
                "upright" => TextOrientation::Upright,
                "sideways" => TextOrientation::Sideways,
                _ => return None,
            };
            spec(out, Prop::TextOrientation, Value::TextOrientation(o));
        }
        "text-combine-upright" => {
            let c = if let [
                k,
                Token::Number {
                    value,
                    is_int: true,
                },
            ] = toks
            {
                if kw(k)? != "digits" {
                    return None;
                }
                match *value {
                    2. => TextCombineUpright::Digits,
                    3. => TextCombineUpright::Digits3,
                    4. => TextCombineUpright::Digits4,
                    _ => return None,
                }
            } else {
                match kw(one()?)?.as_str() {
                    "none" => TextCombineUpright::None,
                    "all" => TextCombineUpright::All,
                    "digits" => TextCombineUpright::Digits,
                    _ => return None,
                }
            };
            spec(out, Prop::TextCombineUpright, Value::TextCombineUpright(c));
        }
        "text-autospace" => {
            let a = if let [x, y] = toks {
                match (kw(x)?.as_str(), kw(y)?.as_str()) {
                    ("ideograph-alpha", "ideograph-numeric")
                    | ("ideograph-numeric", "ideograph-alpha") => TextAutospace::AlphaNumeric,
                    _ => return None,
                }
            } else {
                match kw(one()?)?.as_str() {
                    "normal" => TextAutospace::Normal,
                    "auto" => TextAutospace::Auto,
                    "ideograph-alpha" => TextAutospace::Alpha,
                    "ideograph-numeric" => TextAutospace::Numeric,
                    "no-autospace" => TextAutospace::NoAutospace,
                    _ => return None,
                }
            };
            spec(out, Prop::TextAutospace, Value::TextAutospace(a));
        }
        "text-spacing-trim" => {
            let t = match kw(one()?)?.as_str() {
                "normal" => TextSpacingTrim::Normal,
                "space-all" => TextSpacingTrim::SpaceAll,
                "space-first" => TextSpacingTrim::SpaceFirst,
                "trim-start" => TextSpacingTrim::TrimStart,
                "trim-both" => TextSpacingTrim::TrimBoth,
                "trim-all" => TextSpacingTrim::TrimAll,
                "punctuation" => TextSpacingTrim::Punctuation,
                _ => return None,
            };
            spec(out, Prop::TextSpacingTrim, Value::TextSpacingTrim(t));
        }
        "ruby-position" => {
            let p = match kw(one()?)?.as_str() {
                "over" => crate::RubyPosition::Over,
                "under" => crate::RubyPosition::Under,
                "alternate" => crate::RubyPosition::Alternate,
                "inter-character" => crate::RubyPosition::InterCharacter,
                _ => return None,
            };
            spec(out, Prop::RubyPosition, Value::RubyPosition(p));
        }
        "ruby-align" => {
            let a = match kw(one()?)?.as_str() {
                "start" => crate::RubyAlign::Start,
                "center" => crate::RubyAlign::Center,
                "space-between" => crate::RubyAlign::SpaceBetween,
                "space-around" => crate::RubyAlign::SpaceAround,
                _ => return None,
            };
            spec(out, Prop::RubyAlign, Value::RubyAlign(a));
        }
        "white-space" => {
            // `normal | pre | pre-wrap | pre-line | <'white-space-collapse'> ||
            // <'text-wrap-mode'> || <'white-space-trim'>`; an omitted part is its initial value.
            let legacy = |t: &Token| match kw(t)?.as_str() {
                "normal" => Some(WhiteSpace::Normal),
                "pre" => Some(WhiteSpace::Pre),
                "pre-wrap" => Some(WhiteSpace::PreWrap),
                "pre-line" => Some(WhiteSpace::PreLine),
                _ => None,
            };
            let (collapse, mode, trim) = if let [t] = toks
                && let Some(w) = legacy(t)
            {
                (w.collapse(), w.wrap_mode(), WhiteSpaceTrim::NONE)
            } else {
                let (mut collapse, mut mode, mut trim) = (None, None, WhiteSpaceTrim::NONE);
                let mut none = false;
                if toks.is_empty() || toks.len() > 5 {
                    return None;
                }
                for t in toks {
                    if let Some(m) = wrap_mode(t) {
                        if mode.replace(m).is_some() {
                            return None;
                        }
                    } else if let Some(c) = white_space_collapse(t) {
                        if collapse.replace(c).is_some() {
                            return None;
                        }
                    } else if kw(t).as_deref() == Some("none") {
                        if none {
                            return None;
                        }
                        none = true;
                    } else {
                        let k = white_space_trim_keyword(t)?;
                        if (k.discard_before && trim.discard_before)
                            || (k.discard_after && trim.discard_after)
                            || (k.discard_inner && trim.discard_inner)
                        {
                            return None;
                        }
                        trim.discard_before |= k.discard_before;
                        trim.discard_after |= k.discard_after;
                        trim.discard_inner |= k.discard_inner;
                    }
                }
                if none && (trim.discard_before || trim.discard_after || trim.discard_inner) {
                    return None;
                }
                (
                    collapse.unwrap_or(WhiteSpaceCollapse::Collapse),
                    mode.unwrap_or(TextWrapMode::Wrap),
                    trim,
                )
            };
            spec(
                out,
                Prop::WhiteSpaceCollapse,
                Value::WhiteSpaceCollapse(collapse),
            );
            spec(out, Prop::TextWrapMode, Value::TextWrapMode(mode));
            spec(out, Prop::WhiteSpaceTrim, Value::WhiteSpaceTrim(trim));
        }
        "white-space-collapse" => spec(
            out,
            Prop::WhiteSpaceCollapse,
            Value::WhiteSpaceCollapse(white_space_collapse(one()?)?),
        ),
        "white-space-trim" => spec(
            out,
            Prop::WhiteSpaceTrim,
            Value::WhiteSpaceTrim(parse_white_space_trim(toks)?),
        ),
        "text-wrap-mode" => spec(
            out,
            Prop::TextWrapMode,
            Value::TextWrapMode(wrap_mode(one()?)?),
        ),
        "text-wrap-style" => spec(
            out,
            Prop::TextWrapStyle,
            Value::TextWrapStyle(wrap_style(one()?)?),
        ),
        "text-wrap" => {
            // `<'text-wrap-mode'> || <'text-wrap-style'>`; an omitted part is its initial value.
            let (mut mode, mut style) = (None, None);
            if toks.is_empty() || toks.len() > 2 {
                return None;
            }
            for t in toks {
                if let Some(m) = wrap_mode(t) {
                    if mode.replace(m).is_some() {
                        return None;
                    }
                } else if style.replace(wrap_style(t)?).is_some() {
                    return None;
                }
            }
            spec(
                out,
                Prop::TextWrapMode,
                Value::TextWrapMode(mode.unwrap_or(TextWrapMode::Wrap)),
            );
            spec(
                out,
                Prop::TextWrapStyle,
                Value::TextWrapStyle(style.unwrap_or(TextWrapStyle::Auto)),
            );
        }
        "text-box-trim" => {
            let [t] = toks else {
                return None;
            };
            spec(out, Prop::TextBoxTrim, Value::TextBoxTrim(trim_keyword(t)?));
        }
        "text-box-edge" => spec(
            out,
            Prop::TextBoxEdge,
            Value::TextBoxEdge(parse_text_box_edge_tokens(
                &toks.iter().collect::<Vec<_>>(),
            )?),
        ),
        "line-fit-edge" => spec(
            out,
            Prop::LineFitEdge,
            Value::LineFitEdge(parse_line_fit_edge_tokens(
                &toks.iter().collect::<Vec<_>>(),
            )?),
        ),
        "text-box" => {
            // `normal | <'text-box-trim'> || <'text-box-edge'>`; an omitted trim is
            // `trim-both`, an omitted edge `auto`, and `normal` is both initial values.
            if toks.len() > 3 {
                return None;
            }
            let mut trim = None;
            let mut edge_toks: Vec<&Token> = Vec::new();
            for t in toks {
                if let Some(v) = trim_keyword(t) {
                    if trim.replace(v).is_some() {
                        return None;
                    }
                } else {
                    edge_toks.push(t);
                }
            }
            let edge = if trim.is_none()
                && edge_toks.len() == 1
                && kw(edge_toks[0]).as_deref() == Some("normal")
            {
                trim = Some(crate::TextBoxTrim::None);
                crate::TextBoxEdge::Auto
            } else if edge_toks.is_empty() {
                crate::TextBoxEdge::Auto
            } else {
                parse_text_box_edge_tokens(&edge_toks)?
            };
            spec(
                out,
                Prop::TextBoxTrim,
                Value::TextBoxTrim(trim.unwrap_or(crate::TextBoxTrim::TrimBoth)),
            );
            spec(out, Prop::TextBoxEdge, Value::TextBoxEdge(edge));
        }
        "line-clamp" | "-webkit-line-clamp" => {
            let legacy = name.starts_with('-');
            let count = |t: &Token| match t {
                Token::Number {
                    value,
                    is_int: true,
                } if value.is_finite() && *value >= 1.0 => {
                    Some((*value).min(f64::from(crate::MAX_LINE_CLAMP)) as u32)
                }
                _ => None,
            };
            let mut marker = TextOverflowSide::Ellipsis;
            let mut limits = toks;
            if !legacy && let Some((last, rest)) = toks.split_last() {
                match last {
                    Token::String(s) if s.len() <= MAX_TEXT_OVERFLOW_BYTES => {
                        marker = TextOverflowSide::String(Arc::from(s.as_str()));
                        limits = rest;
                    }
                    _ if kw(last).as_deref() == Some("no-ellipsis") => {
                        marker = TextOverflowSide::Clip;
                        limits = rest;
                    }
                    _ => {}
                }
            }
            let auto = |t: &Token| !legacy && kw(t).as_deref() == Some("auto");
            let value = match limits {
                [t] if auto(t) => Value::LineClampAuto(None, marker),
                [t] if toks.len() == 1 && kw(t).as_deref() == Some("none") => {
                    Value::LineClamp(None, legacy, marker)
                }
                [t] => Value::LineClamp(Some(count(t)?), legacy, marker),
                [a, b] if auto(a) => Value::LineClampAuto(Some(count(b)?), marker),
                [a, b] if auto(b) => Value::LineClampAuto(Some(count(a)?), marker),
                _ => return None,
            };
            spec(out, Prop::LineClamp, value);
        }
        "-webkit-box-orient" => {
            let vertical = match kw(one()?)?.as_str() {
                "vertical" | "block-axis" => true,
                "horizontal" | "inline-axis" => false,
                _ => return None,
            };
            spec(out, Prop::WebkitBoxOrient, Value::Flag(vertical));
        }
        "-webkit-box-align" => {
            let a = match kw(one()?)?.as_str() {
                "stretch" => AlignItems::Stretch,
                "start" => AlignItems::FlexStart,
                "end" => AlignItems::FlexEnd,
                "center" => AlignItems::Center,
                "baseline" => AlignItems::Baseline,
                _ => return None,
            };
            spec(out, Prop::WebkitBoxAlign, Value::AlignItems(a));
        }
        "-webkit-box-pack" => {
            let j = match kw(one()?)?.as_str() {
                "start" => JustifyContent::FlexStart,
                "end" => JustifyContent::FlexEnd,
                "center" => JustifyContent::Center,
                "justify" => JustifyContent::SpaceBetween,
                _ => return None,
            };
            spec(out, Prop::WebkitBoxPack, Value::JustifyContent(j));
        }
        "-webkit-box-direction" => {
            let reverse = match kw(one()?)?.as_str() {
                "normal" => false,
                "reverse" => true,
                _ => return None,
            };
            spec(out, Prop::WebkitBoxDirection, Value::Flag(reverse));
        }
        "-webkit-box-flex" => spec(out, Prop::WebkitBoxFlex, Value::Number(flex_factor(toks)?)),
        "transform" => spec(
            out,
            Prop::Transform,
            Value::Transform(parse_transform(toks)?),
        ),
        "translate" => spec(
            out,
            Prop::Translate,
            Value::Translate(individual::parse_translate(toks)?),
        ),
        "rotate" => spec(
            out,
            Prop::Rotate,
            Value::Rotate(individual::parse_rotate(toks)?),
        ),
        "scale" => spec(
            out,
            Prop::Scale,
            Value::Scale(individual::parse_scale(toks)?),
        ),
        "filter" => spec(out, Prop::Filter, Value::Filter(parse_filter(toks)?)),
        "backdrop-filter" => spec(
            out,
            Prop::BackdropFilter,
            Value::Filter(parse_backdrop_filter(toks)?),
        ),
        "mask-image" => spec(
            out,
            Prop::MaskImage,
            Value::MaskImage(mask::parse_image(toks)?),
        ),
        "mask-mode" => spec(
            out,
            Prop::MaskMode,
            Value::MaskMode(mask::parse_mode(toks)?),
        ),
        "mask-repeat" => spec(
            out,
            Prop::MaskRepeat,
            Value::BgRepeat(background::parse_repeat(toks)?),
        ),
        "mask-position" => spec(
            out,
            Prop::MaskPosition,
            Value::MaskPos(mask::parse_position_list(toks)?),
        ),
        "mask-size" => spec(
            out,
            Prop::MaskSize,
            Value::BgSize(background::parse_size(toks)?),
        ),
        "mask-origin" => spec(
            out,
            Prop::MaskOrigin,
            Value::BgBox(mask::parse_origin(toks)?),
        ),
        "mask-clip" => spec(
            out,
            Prop::MaskClip,
            Value::MaskClip(mask::parse_clip(toks)?),
        ),
        "mask-composite" => spec(
            out,
            Prop::MaskComposite,
            Value::MaskComposite(mask::parse_composite(toks)?),
        ),
        "mask-border-source" | "-webkit-mask-box-image-source" => spec(
            out,
            Prop::MaskBorderSource,
            Value::BorderImageSource(mask_border::parse_source(toks)?),
        ),
        "mask-border-slice" | "-webkit-mask-box-image-slice" => spec(
            out,
            Prop::MaskBorderSlice,
            Value::BorderImageSlice(mask_border::parse_slice(toks)?),
        ),
        "mask-border-width" | "-webkit-mask-box-image-width" => spec(
            out,
            Prop::MaskBorderWidth,
            Value::BorderImageWidth(mask_border::parse_width(toks)?),
        ),
        "mask-border-outset" | "-webkit-mask-box-image-outset" => spec(
            out,
            Prop::MaskBorderOutset,
            Value::BorderImageOutset(mask_border::parse_outset(toks)?),
        ),
        "mask-border-repeat" | "-webkit-mask-box-image-repeat" => spec(
            out,
            Prop::MaskBorderRepeat,
            Value::BorderImageRepeat(mask_border::parse_repeat(toks)?),
        ),
        "mask-border-mode" => spec(
            out,
            Prop::MaskBorderMode,
            Value::MaskBorderMode(mask_border::parse_mode(toks)?),
        ),
        "mask-border" | "-webkit-mask-box-image" => {
            let webkit = name == "-webkit-mask-box-image";
            let b = mask_border::parse_shorthand(toks, webkit)?;
            spec(
                out,
                Prop::MaskBorderSource,
                Value::BorderImageSource(b.source),
            );
            spec(out, Prop::MaskBorderSlice, Value::BorderImageSlice(b.slice));
            spec(out, Prop::MaskBorderWidth, Value::BorderImageWidth(b.width));
            spec(
                out,
                Prop::MaskBorderOutset,
                Value::BorderImageOutset(b.outset),
            );
            spec(
                out,
                Prop::MaskBorderRepeat,
                Value::BorderImageRepeat(b.repeat),
            );
            if !webkit {
                spec(out, Prop::MaskBorderMode, Value::MaskBorderMode(b.mode));
            }
        }
        "mask" => {
            let l = mask::parse_shorthand(toks)?;
            spec(
                out,
                Prop::MaskImage,
                Value::MaskImage(l.iter().map(|x| x.image.clone()).collect()),
            );
            spec(
                out,
                Prop::MaskMode,
                Value::MaskMode(l.iter().map(|x| x.mode).collect()),
            );
            spec(
                out,
                Prop::MaskRepeat,
                Value::BgRepeat(l.iter().map(|x| x.repeat).collect()),
            );
            spec(
                out,
                Prop::MaskPosition,
                Value::MaskPos(l.iter().map(|x| x.position.clone()).collect()),
            );
            spec(
                out,
                Prop::MaskSize,
                Value::BgSize(l.iter().map(|x| x.size.clone()).collect()),
            );
            spec(
                out,
                Prop::MaskOrigin,
                Value::BgBox(l.iter().map(|x| x.origin).collect()),
            );
            spec(
                out,
                Prop::MaskClip,
                Value::MaskClip(l.iter().map(|x| x.clip).collect()),
            );
            spec(
                out,
                Prop::MaskComposite,
                Value::MaskComposite(l.iter().map(|x| x.composite).collect()),
            );
            // The `mask` shorthand also resets `mask-border-*` to their initial values.
            for p in MASK_BORDER_PROPS {
                out.push((p, DeclValue::Initial));
            }
        }
        "clip" => spec(out, Prop::Clip, Value::Clip(parse_clip(toks)?)),
        "clip-path" => spec(out, Prop::ClipPath, Value::ClipPath(parse_clip_path(toks)?)),
        "shape-outside" => spec(
            out,
            Prop::ShapeOutside,
            Value::ShapeOutside(parse_shape_outside(toks)?.map(Box::new)),
        ),
        "shape-image-threshold" => spec(
            out,
            Prop::ShapeImageThreshold,
            Value::Number(parse_shape_image_threshold(toks)?),
        ),
        "shape-margin" => spec(out, Prop::ShapeMargin, Value::Lp(lp_one(false)?)),
        "mix-blend-mode" => {
            let v = match kw(one()?)?.as_str() {
                "plus-lighter" => BlendMode::PlusLighter,
                k => BlendMode::from_keyword(k)?,
            };
            spec(out, Prop::MixBlendMode, Value::MixBlendMode(v));
        }
        "isolation" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => false,
                "isolate" => true,
                _ => return None,
            };
            spec(out, Prop::Isolation, Value::Isolation(v));
        }
        "backface-visibility" => {
            let v = match kw(one()?)?.as_str() {
                "visible" => false,
                "hidden" => true,
                _ => return None,
            };
            spec(out, Prop::BackfaceVisibility, Value::BackfaceVisibility(v));
        }
        "transform-style" => {
            let v = match kw(one()?)?.as_str() {
                "flat" => crate::TransformStyle::Flat,
                "preserve-3d" => crate::TransformStyle::Preserve3d,
                _ => return None,
            };
            spec(out, Prop::TransformStyle, Value::TransformStyle(v));
        }
        "will-change" => spec(
            out,
            Prop::WillChange,
            Value::WillChange(parse_will_change(toks)?),
        ),
        "container-type" => spec(
            out,
            Prop::ContainerType,
            Value::ContainerType(parse_container_type(toks)?),
        ),
        "container-name" => spec(
            out,
            Prop::ContainerName,
            Value::ContainerName(parse_container_names(toks)?),
        ),
        "container" => {
            // `<container-name> [ / <container-type> ]`; an omitted type is `normal`.
            let (names, ty) = match toks.iter().position(|t| *t == Token::Delim('/')) {
                Some(i) => {
                    let ty = &toks[i + 1..];
                    if ty.is_empty() {
                        return None;
                    }
                    (&toks[..i], parse_container_type(ty)?)
                }
                None => (toks, crate::ContainerType::Normal),
            };
            spec(
                out,
                Prop::ContainerName,
                Value::ContainerName(parse_container_names(names)?),
            );
            spec(out, Prop::ContainerType, Value::ContainerType(ty));
        }
        "object-fit" => {
            let v = match kw(one()?)?.as_str() {
                "fill" => crate::ObjectFit::Fill,
                "contain" => crate::ObjectFit::Contain,
                "cover" => crate::ObjectFit::Cover,
                "none" => crate::ObjectFit::None,
                "scale-down" => crate::ObjectFit::ScaleDown,
                _ => return None,
            };
            spec(out, Prop::ObjectFit, Value::ObjectFit(v));
        }
        "object-position" => spec(
            out,
            Prop::ObjectPosition,
            Value::ObjectPosition(crate::gradient::parse_position(toks)?),
        ),
        "object-view-box" => spec(
            out,
            Prop::ObjectViewBox,
            Value::ObjectViewBox(parse_view_box(toks)?),
        ),
        "image-rendering" => {
            // The other three are hints for the default smoothing.
            let v = match kw(one()?)?.as_str() {
                "auto" | "smooth" | "high-quality" | "-webkit-optimize-contrast" => {
                    crate::ImageRendering::Auto
                }
                "pixelated" => crate::ImageRendering::Pixelated,
                "crisp-edges" => crate::ImageRendering::CrispEdges,
                _ => return None,
            };
            spec(out, Prop::ImageRendering, Value::ImageRendering(v));
        }
        "image-orientation" => {
            // The deprecated `<angle> || flip` forms are invalid (they applied to content
            // images only).
            let v = match kw(one()?)?.as_str() {
                "from-image" => crate::ImageOrientation::FromImage,
                "none" => crate::ImageOrientation::None,
                _ => return None,
            };
            spec(out, Prop::ImageOrientation, Value::ImageOrientation(v));
        }
        "aspect-ratio" => spec(out, Prop::AspectRatio, {
            let (r, auto) = crate::aspect::parse_aspect_ratio(toks)?;
            Value::AspectRatio(r, auto)
        }),
        "transform-origin" => {
            let (x, y) = parse_transform_origin(toks)?;
            spec(out, Prop::TransformOrigin, Value::TransformOrigin(x, y));
        }
        "perspective" => {
            let v = match toks {
                [Token::Ident(i)] if i.eq_ignore_ascii_case("none") => None,
                _ => match parse_length_only(toks, false)? {
                    Lp::Len(len) => Some(len),
                    _ => return None,
                },
            };
            spec(out, Prop::Perspective, Value::Perspective(v));
        }
        "perspective-origin" => {
            let (x, y) = parse_perspective_origin(toks)?;
            spec(out, Prop::PerspectiveOrigin, Value::PerspectiveOrigin(x, y));
        }
        "box-shadow" => spec(
            out,
            Prop::BoxShadow,
            Value::BoxShadow(parse_box_shadow(toks)?),
        ),
        "text-shadow" => spec(
            out,
            Prop::TextShadow,
            Value::TextShadow(parse_text_shadow(toks)?),
        ),
        "visibility" => {
            // `collapse` only differs from `hidden` on table rows, row groups, columns and
            // column groups (the table layout); flex items are not supported.
            let v = match kw(one()?)?.as_str() {
                "visible" => Visibility::Visible,
                "hidden" => Visibility::Hidden,
                "collapse" => Visibility::Collapse,
                _ => return None,
            };
            spec(out, Prop::Visibility, Value::Visibility(v));
        }
        "touch-action" => {
            let words = toks.iter().map(kw).collect::<Option<Vec<_>>>()?;
            let v = crate::TouchAction::parse(&words)?;
            spec(out, Prop::TouchAction, Value::TouchAction(v));
        }
        "scroll-behavior" => {
            let v = match kw(one()?)?.as_str() {
                "smooth" => true,
                "auto" => false,
                _ => return None,
            };
            spec(out, Prop::ScrollBehavior, Value::SmoothScroll(v));
        }
        "pointer-events" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => PointerEvents::Auto,
                "none" => PointerEvents::None,
                k => PointerEvents::Svg(
                    PointerEvents::SVG
                        .into_iter()
                        .find(|v| v.eq_ignore_ascii_case(k))?,
                ),
            };
            spec(out, Prop::PointerEvents, Value::PointerEvents(v));
        }
        "user-select" | "-webkit-user-select" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => UserSelect::Auto,
                "none" => UserSelect::None,
                "text" => UserSelect::Text,
                "all" => UserSelect::All,
                _ => return None,
            };
            spec(out, Prop::UserSelect, Value::UserSelect(v));
        }
        "cursor" => {
            let mut candidates = Vec::new();
            let mut i = 0;
            while let Some((url, end)) = background::url_at(toks, i) {
                if candidates.len() >= 8 {
                    return None;
                }
                i = end;
                let hotspot = if let [
                    Token::Number { value: x, .. },
                    Token::Number { value: y, .. },
                    ..,
                ] = &toks[i..]
                {
                    i += 2;
                    Some((finite(*x as f32), finite(*y as f32)))
                } else {
                    None
                };
                if !matches!(toks.get(i), Some(Token::Comma)) {
                    return None;
                }
                i += 1;
                candidates.push(crate::CursorSource {
                    url: Arc::from(url),
                    hotspot,
                });
            }
            let [last] = &toks[i..] else {
                return None;
            };
            let v = Cursor::from_keyword(&kw(last)?)?;
            spec(out, Prop::Cursor, Value::Cursor(v, candidates.into()));
        }
        "text-transform" => {
            // `none | [capitalize | uppercase | lowercase] || full-width || full-size-kana`:
            // each part at most once, `none` alone.
            let (mut case, mut extra) = (None, TextTransformExtra::default());
            let mut none = false;
            for t in toks {
                match kw(t)?.as_str() {
                    "none" if !none => none = true,
                    "uppercase" if case.is_none() => case = Some(TextTransform::Uppercase),
                    "lowercase" if case.is_none() => case = Some(TextTransform::Lowercase),
                    "capitalize" if case.is_none() => case = Some(TextTransform::Capitalize),
                    "full-width" if !extra.full_width => extra.full_width = true,
                    "full-size-kana" if !extra.full_size_kana => extra.full_size_kana = true,
                    _ => return None,
                }
            }
            if none && toks.len() != 1 || toks.is_empty() {
                return None;
            }
            let t = case.unwrap_or(TextTransform::None);
            spec(out, Prop::TextTransform, Value::TextTransform(t, extra));
        }
        "letter-spacing" => {
            let v = match toks {
                [t] if kw(t).as_deref() == Some("normal") => Lp::Len(Length::Px(0.0)),
                // A percentage is of the font size (CSS Text 4 §8.2).
                _ => parse_lp(toks, true)?,
            };
            spec(out, Prop::LetterSpacing, Value::Lp(v));
        }
        "word-spacing" => {
            // `normal`, a length or a percentage of the font size (CSS Text 4 §8.1).
            let v = match toks {
                [t] if kw(t).as_deref() == Some("normal") => Lp::Len(Length::Px(0.0)),
                _ => parse_lp(toks, true)?,
            };
            spec(out, Prop::WordSpacing, Value::Lp(v));
        }
        "tab-size" => {
            // A non-negative number (a count of spaces) or a non-negative length (CSS Text 3 §4.2).
            match toks {
                [Token::Number { value, .. }] if *value >= 0.0 => {
                    spec(out, Prop::TabSize, Value::Number(SpecNumber::Known(*value)));
                }
                [Token::Number { .. } | Token::Percentage(_)] => return None,
                [_] => spec(out, Prop::TabSize, Value::Lp(parse_lp(toks, false)?)),
                _ => match SpecNumber::from_math(toks) {
                    Some(n) => spec(out, Prop::TabSize, Value::Number(n)),
                    None => spec(out, Prop::TabSize, Value::Lp(parse_calc_lp(toks, false)?)),
                },
            }
        }
        "border-spacing" => {
            // One or two non-negative lengths (CSS 2.1 §17.6.1); a single value is both axes.
            let parts = components(toks)?;
            let length = |t: &[Token]| match t {
                [Token::Percentage(_)] => None,
                [_] => parse_lp(t, false),
                _ => parse_calc_lp(t, false),
            };
            let (h, v) = match parts.as_slice() {
                [a] => (length(a)?, length(a)?),
                [a, b] => (length(a)?, length(b)?),
                _ => return None,
            };
            spec(out, Prop::BorderSpacing, Value::Spacing(h, v));
        }
        "border-collapse" => {
            let v = match kw(one()?)?.as_str() {
                "separate" => BorderCollapse::Separate,
                "collapse" => BorderCollapse::Collapse,
                _ => return None,
            };
            spec(out, Prop::BorderCollapse, Value::BorderCollapse(v));
        }
        "caption-side" => {
            let v = match kw(one()?)?.as_str() {
                "top" => CaptionSide::Top,
                "bottom" => CaptionSide::Bottom,
                _ => return None,
            };
            spec(out, Prop::CaptionSide, Value::CaptionSide(v));
        }
        "contain-intrinsic-width" => {
            let (auto, len) = parse_contain_intrinsic(toks)?;
            spec(
                out,
                Prop::ContainIntrinsicWidth,
                Value::ContainIntrinsic(auto, len),
            );
        }
        "contain-intrinsic-height" => {
            let (auto, len) = parse_contain_intrinsic(toks)?;
            spec(
                out,
                Prop::ContainIntrinsicHeight,
                Value::ContainIntrinsic(auto, len),
            );
        }
        "contain-intrinsic-size" => {
            // One value for both axes, or width then height.
            let parts = components(toks)?;
            let (w, h) = split_contain_intrinsic(&parts)?;
            spec(
                out,
                Prop::ContainIntrinsicWidth,
                Value::ContainIntrinsic(w.0, w.1),
            );
            spec(
                out,
                Prop::ContainIntrinsicHeight,
                Value::ContainIntrinsic(h.0, h.1),
            );
        }
        "contain" => {
            let mut words = Vec::with_capacity(toks.len().min(8));
            for t in toks.iter().filter(|t| **t != Token::Whitespace) {
                words.push(kw(t)?);
            }
            let v = crate::Contain::parse(words.iter().map(|w| w.as_str()))?;
            spec(out, Prop::Contain, Value::Contain(v));
        }
        "content-visibility" => {
            let v = match kw(one()?)?.as_str() {
                "visible" => crate::ContentVisibility::Visible,
                "hidden" => crate::ContentVisibility::Hidden,
                "auto" => crate::ContentVisibility::Auto,
                _ => return None,
            };
            spec(out, Prop::ContentVisibility, Value::ContentVisibility(v));
        }
        "table-layout" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => TableLayout::Auto,
                "fixed" => TableLayout::Fixed,
                _ => return None,
            };
            spec(out, Prop::TableLayout, Value::TableLayout(v));
        }
        "empty-cells" => {
            let v = match kw(one()?)?.as_str() {
                "show" => EmptyCells::Show,
                "hide" => EmptyCells::Hide,
                _ => return None,
            };
            spec(out, Prop::EmptyCells, Value::EmptyCells(v));
        }
        "word-break" => {
            let w = match kw(one()?)?.as_str() {
                "normal" => WordBreak::Normal,
                "break-all" => WordBreak::BreakAll,
                "keep-all" => WordBreak::KeepAll,
                "break-word" => WordBreak::BreakWord,
                _ => return None,
            };
            spec(out, Prop::WordBreak, Value::WordBreak(w));
        }
        "overflow-wrap" | "word-wrap" => {
            let w = match kw(one()?)?.as_str() {
                "normal" => OverflowWrap::Normal,
                "break-word" => OverflowWrap::BreakWord,
                "anywhere" => OverflowWrap::Anywhere,
                _ => return None,
            };
            spec(out, Prop::OverflowWrap, Value::OverflowWrap(w));
        }
        "line-break" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => LineBreak::Auto,
                "loose" => LineBreak::Loose,
                "normal" => LineBreak::Normal,
                "strict" => LineBreak::Strict,
                "anywhere" => LineBreak::Anywhere,
                _ => return None,
            };
            spec(out, Prop::LineBreak, Value::LineBreak(v));
        }
        // `auto` needs hyphenation dictionaries: invalid.
        "hyphens" => {
            let h = match kw(one()?)?.as_str() {
                "auto" => Hyphens::Auto,
                "manual" => Hyphens::Manual,
                "none" => Hyphens::None,
                _ => return None,
            };
            spec(out, Prop::Hyphens, Value::Hyphens(h));
        }
        "text-indent" => {
            // `<length-percentage> && hanging? && each-line?` (CSS Text 3 §9.1): the length is
            // required, each keyword at most once, in any order.
            let parts = components(toks)?;
            let mut lp = None;
            let mut hanging = false;
            let mut each_line = false;
            for part in parts {
                match part {
                    [t] if kw(t).as_deref() == Some("hanging") && !hanging => hanging = true,
                    [t] if kw(t).as_deref() == Some("each-line") && !each_line => each_line = true,
                    _ if lp.is_none() => lp = Some(parse_lp(part, true)?),
                    _ => return None,
                }
            }
            spec(
                out,
                Prop::TextIndent,
                Value::TextIndent(lp?, hanging, each_line),
            );
        }
        "vertical-align" => {
            let v = match toks {
                [t] if ident(t).is_some() => Value::VerticalAlign(match kw(t)?.as_str() {
                    "baseline" => VerticalAlign::Baseline,
                    "sub" => VerticalAlign::Sub,
                    "super" => VerticalAlign::Super,
                    "text-top" => VerticalAlign::TextTop,
                    "text-bottom" => VerticalAlign::TextBottom,
                    "middle" => VerticalAlign::Middle,
                    "top" => VerticalAlign::Top,
                    "bottom" => VerticalAlign::Bottom,
                    _ => return None,
                }),
                [_] => Value::Lp(lp_one(true)?),
                _ => Value::Lp(parse_calc_lp(toks, true)?),
            };
            // The CSS 2 keyword/shift remains in vertical_align for line and table
            // layout. Reset the other longhands in the same cascade position.
            spec(out, Prop::VerticalAlign, v);
            spec(
                out,
                Prop::AlignmentBaseline,
                Value::AlignmentBaseline(crate::AlignmentBaseline::Baseline),
            );
            spec(
                out,
                Prop::BaselineSource,
                Value::BaselineSource(crate::BaselineSource::Auto),
            );
        }
        "baseline-source" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => crate::BaselineSource::Auto,
                "first" => crate::BaselineSource::First,
                "last" => crate::BaselineSource::Last,
                _ => return None,
            };
            spec(out, Prop::BaselineSource, Value::BaselineSource(v));
        }
        "alignment-baseline" => {
            let v = match kw(one()?)?.as_str() {
                "baseline" => crate::AlignmentBaseline::Baseline,
                "text-bottom" => crate::AlignmentBaseline::TextBottom,
                "alphabetic" => crate::AlignmentBaseline::Alphabetic,
                "ideographic" => crate::AlignmentBaseline::Ideographic,
                "middle" => crate::AlignmentBaseline::Middle,
                "central" => crate::AlignmentBaseline::Central,
                "mathematical" => crate::AlignmentBaseline::Mathematical,
                "hanging" => crate::AlignmentBaseline::Hanging,
                "text-top" => crate::AlignmentBaseline::TextTop,
                // Legacy SVG 1.1 aliases, as in the SVG presentation attribute mapping.
                "text-before-edge" => crate::AlignmentBaseline::TextTop,
                "text-after-edge" => crate::AlignmentBaseline::TextBottom,
                _ => return None,
            };
            spec(out, Prop::AlignmentBaseline, Value::AlignmentBaseline(v));
        }
        "dominant-baseline" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => crate::DominantBaseline::Auto,
                "text-bottom" => crate::DominantBaseline::TextBottom,
                "alphabetic" => crate::DominantBaseline::Alphabetic,
                "ideographic" => crate::DominantBaseline::Ideographic,
                "middle" => crate::DominantBaseline::Middle,
                "central" => crate::DominantBaseline::Central,
                "mathematical" => crate::DominantBaseline::Mathematical,
                "hanging" => crate::DominantBaseline::Hanging,
                "text-top" => crate::DominantBaseline::TextTop,
                // Legacy SVG 1.1 aliases, as in the SVG presentation attribute mapping.
                "text-before-edge" => crate::DominantBaseline::TextTop,
                "text-after-edge" => crate::DominantBaseline::TextBottom,
                _ => return None,
            };
            spec(out, Prop::DominantBaseline, Value::DominantBaseline(v));
        }
        "list-style-type" => {
            let t = parse_list_style_type(toks, true)?;
            spec(out, Prop::ListStyleType, Value::ListStyleType(t));
        }
        "list-style-image" => {
            let image = parse_list_style_image(toks)?;
            spec(out, Prop::ListStyleImage, Value::ListStyleImage(image));
        }
        "list-style-position" => {
            let p = list_style_position_kw(&kw(one()?)?)?;
            spec(out, Prop::ListStylePosition, Value::ListStylePosition(p));
        }
        "list-style" => {
            let (t, p, image) = parse_list_style(toks)?;
            spec(out, Prop::ListStyleImage, Value::ListStyleImage(image));
            spec(out, Prop::ListStyleType, Value::ListStyleType(t));
            spec(out, Prop::ListStylePosition, Value::ListStylePosition(p));
        }
        "text-decoration-line" => spec(
            out,
            Prop::TextDecorationLine,
            Value::TextDecorationLine(parse_decoration_line(toks)?),
        ),
        "text-decoration-color" => spec(
            out,
            Prop::TextDecorationColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "text-decoration-style" => spec(
            out,
            Prop::TextDecorationStyle,
            Value::TextDecorationStyle(parse_decoration_style_kw(kw(one()?)?.as_str())?),
        ),
        "text-decoration-thickness" => spec(
            out,
            Prop::TextDecorationThickness,
            Value::TextDecorationThickness(parse_decoration_thickness(toks)?),
        ),
        "text-decoration-skip-ink" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => crate::TextDecorationSkipInk::Auto,
                "none" => crate::TextDecorationSkipInk::None,
                "all" => crate::TextDecorationSkipInk::All,
                _ => return None,
            };
            spec(
                out,
                Prop::TextDecorationSkipInk,
                Value::TextDecorationSkipInk(v),
            );
        }
        "hanging-punctuation" => spec(
            out,
            Prop::HangingPunctuation,
            Value::HangingPunctuation(parse_hanging_punctuation(toks)?),
        ),
        "initial-letter" => spec(
            out,
            Prop::InitialLetter,
            Value::InitialLetter(parse_initial_letter(toks)?),
        ),
        "text-underline-offset" => spec(
            out,
            Prop::TextUnderlineOffset,
            Value::TextUnderlineOffset(parse_underline_offset(toks)?),
        ),
        "text-underline-position" => spec(
            out,
            Prop::TextUnderlinePosition,
            Value::TextUnderlinePosition({
                use crate::TextUnderlinePosition::*;
                match toks {
                    [a] => match kw(a)?.as_str() {
                        "auto" => Auto,
                        "under" => Under,
                        "from-font" => FromFont,
                        "left" => Left,
                        "right" => Right,
                        _ => return None,
                    },
                    [a, b] => match (kw(a)?.as_str(), kw(b)?.as_str()) {
                        ("from-font", "left") | ("left", "from-font") => FromFontLeft,
                        ("from-font", "right") | ("right", "from-font") => FromFontRight,
                        ("under", "left") | ("left", "under") => UnderLeft,
                        ("under", "right") | ("right", "under") => UnderRight,
                        _ => return None,
                    },
                    _ => return None,
                }
            }),
        ),
        "text-emphasis-style" => spec(
            out,
            Prop::TextEmphasisStyle,
            Value::TextEmphasisStyle(crate::emphasis::parse_style(toks)?),
        ),
        "text-emphasis-color" => spec(
            out,
            Prop::TextEmphasisColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "text-emphasis-position" => spec(
            out,
            Prop::TextEmphasisPosition,
            Value::TextEmphasisPosition(crate::emphasis::parse_position(toks)?),
        ),
        "text-emphasis" => {
            let (style, color) = crate::emphasis::parse_shorthand(toks)?;
            spec(
                out,
                Prop::TextEmphasisStyle,
                Value::TextEmphasisStyle(style),
            );
            spec(out, Prop::TextEmphasisColor, Value::Color(color));
        }
        "-webkit-text-stroke-width" => spec(
            out,
            Prop::WebkitTextStrokeWidth,
            Value::TextStrokeWidth(crate::text_stroke::parse_width(toks)?),
        ),
        "-webkit-text-stroke-color" => spec(
            out,
            Prop::WebkitTextStrokeColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "-webkit-text-fill-color" => spec(
            out,
            Prop::WebkitTextFillColor,
            Value::Color(parse_single_color(toks)?),
        ),
        "-webkit-text-stroke" => {
            let (width, color) = crate::text_stroke::parse_shorthand(toks)?;
            spec(
                out,
                Prop::WebkitTextStrokeWidth,
                Value::TextStrokeWidth(width),
            );
            spec(out, Prop::WebkitTextStrokeColor, Value::Color(color));
        }
        "paint-order" => spec(
            out,
            Prop::PaintOrder,
            Value::PaintOrder(crate::text_stroke::parse_paint_order(toks)?),
        ),
        "text-decoration" => {
            let (line, color, style, thickness) = parse_text_decoration(toks)?;
            spec(
                out,
                Prop::TextDecorationLine,
                Value::TextDecorationLine(line),
            );
            spec(out, Prop::TextDecorationColor, Value::Color(color));
            spec(
                out,
                Prop::TextDecorationStyle,
                Value::TextDecorationStyle(style),
            );
            spec(
                out,
                Prop::TextDecorationThickness,
                Value::TextDecorationThickness(thickness),
            );
        }
        "opacity" => spec(
            out,
            Prop::Opacity,
            Value::Opacity(parse_number_percent_spec(toks)?),
        ),
        "z-index" => spec(out, Prop::ZIndex, Value::ZIndex(parse_z_index(toks)?)),
        "zoom" => spec(out, Prop::Zoom, Value::Zoom(parse_zoom(toks)?)),
        "position" => {
            let v = match kw(one()?)?.as_str() {
                "static" => Position::Static,
                "sticky" | "-webkit-sticky" => Position::Sticky,
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                _ => return None,
            };
            spec(out, Prop::Position, Value::Position(v));
        }
        "float" => {
            let v = match kw(one()?)?.as_str() {
                "none" => Float::None,
                "left" => Float::Left,
                "right" => Float::Right,
                "inline-start" => Float::InlineStart,
                "inline-end" => Float::InlineEnd,
                _ => return None,
            };
            spec(out, Prop::Float, Value::Float(v));
        }
        "clear" => {
            let v = match kw(one()?)?.as_str() {
                "none" => Clear::None,
                "left" => Clear::Left,
                "right" => Clear::Right,
                "both" => Clear::Both,
                "inline-start" => Clear::InlineStart,
                "inline-end" => Clear::InlineEnd,
                _ => return None,
            };
            spec(out, Prop::Clear, Value::Clear(v));
        }
        "top" | "right" | "bottom" | "left" => {
            let p = longhands_of(name)?[0];
            spec(out, p, parse_inset(toks, true)?);
        }
        "overflow" => {
            let (x, y) = parse_overflow(toks)?;
            spec(out, Prop::OverflowX, Value::Overflow(x));
            spec(out, Prop::OverflowY, Value::Overflow(y));
        }
        "overflow-x" | "overflow-y" => {
            let [t] = toks else { return None };
            let p = longhands_of(name)?[0];
            spec(out, p, Value::Overflow(overflow_keyword(t)?));
        }
        "content" => spec(
            out,
            Prop::Content,
            Value::Content(crate::content::parse_content(toks)?),
        ),
        "counter-reset" => spec(
            out,
            Prop::CounterReset,
            Value::CounterOps(crate::content::parse_counter_ops(toks, 0, true)?),
        ),
        "counter-increment" => spec(
            out,
            Prop::CounterIncrement,
            Value::CounterOps(crate::content::parse_counter_ops(toks, 1, false)?),
        ),
        "counter-set" => spec(
            out,
            Prop::CounterSet,
            Value::CounterOps(crate::content::parse_counter_ops(toks, 0, false)?),
        ),
        "quotes" => spec(
            out,
            Prop::Quotes,
            Value::Quotes(crate::content::parse_quotes(toks)?),
        ),
        "flex-direction" => {
            let d = flex_direction_kw(kw(one()?)?.as_str())?;
            spec(out, Prop::FlexDirection, Value::FlexDirection(d));
        }
        "flex-flow" => {
            // `<flex-direction> || <flex-wrap>`: each at most once, in either order.
            let parts = components(toks)?;
            let (mut dir, mut wrap) = (None, None);
            for p in &parts {
                let [t] = p else { return None };
                let k = kw(t)?;
                if wrap.is_none()
                    && let Some(w) = flex_wrap_kw(&k)
                {
                    wrap = Some(w);
                } else if dir.is_none() {
                    dir = Some(flex_direction_kw(&k)?);
                } else {
                    return None;
                }
            }
            if parts.is_empty() {
                return None;
            }
            let d = dir.unwrap_or(FlexDirection::Row);
            spec(out, Prop::FlexDirection, Value::FlexDirection(d));
            let w = wrap.unwrap_or(FlexWrap::NoWrap);
            spec(out, Prop::FlexWrap, Value::FlexWrap(w));
        }
        "flex-wrap" => {
            let w = flex_wrap_kw(&kw(one()?)?)?;
            spec(out, Prop::FlexWrap, Value::FlexWrap(w));
        }
        "align-content" => {
            let (safe, toks) = overflow_position(toks)?;
            let t = match toks {
                [t] => t,
                [first, t]
                    if kw(first).as_deref() == Some("first")
                        && kw(t).as_deref() == Some("baseline") =>
                {
                    t
                }
                _ => return None,
            };
            let a = match kw(t)?.as_str() {
                "baseline" => AlignContent::Baseline,
                "center" if safe => AlignContent::SafeCenter,
                "end" if safe => AlignContent::SafeEnd,
                "flex-end" if safe => AlignContent::SafeFlexEnd,
                "normal" | "stretch" => AlignContent::Stretch,
                "flex-start" => AlignContent::FlexStart,
                "flex-end" => AlignContent::FlexEnd,
                "center" => AlignContent::Center,
                "space-between" => AlignContent::SpaceBetween,
                "space-around" => AlignContent::SpaceAround,
                "space-evenly" => AlignContent::SpaceEvenly,
                "start" => AlignContent::Start,
                "end" => AlignContent::End,
                _ => return None,
            };
            spec(out, Prop::AlignContent, Value::AlignContent(a));
        }
        "gap" | "grid-gap" => {
            // `<row-gap> <column-gap>?`; one value sets both.
            let parts = components(toks)?;
            let (row, col) = match parts.as_slice() {
                [a] => (parse_gap(a)?, parse_gap(a)?),
                [a, b] => (parse_gap(a)?, parse_gap(b)?),
                _ => return None,
            };
            spec(out, Prop::RowGap, Value::Gap(row));
            spec(out, Prop::ColumnGap, Value::Gap(col));
        }
        "row-gap" | "grid-row-gap" => spec(out, Prop::RowGap, Value::Gap(parse_gap(toks)?)),
        "column-gap" | "grid-column-gap" => {
            spec(out, Prop::ColumnGap, Value::Gap(parse_gap(toks)?))
        }
        "order" => {
            let n = match toks {
                [
                    Token::Number {
                        value,
                        is_int: true,
                    },
                ] => SpecNumber::Known(*value),
                [Token::Number { .. }] => return None,
                _ => SpecNumber::from_math(toks)?,
            };
            spec(out, Prop::Order, Value::Order(n));
        }
        "flex-grow" => spec(out, Prop::FlexGrow, Value::Number(flex_factor(toks)?)),
        "flex-shrink" => spec(out, Prop::FlexShrink, Value::Number(flex_factor(toks)?)),
        "flex-basis" => spec(out, Prop::FlexBasis, parse_flex_basis(toks)?),
        "flex" => {
            let (grow, shrink, basis) = parse_flex(toks)?;
            spec(out, Prop::FlexGrow, Value::Number(grow));
            spec(out, Prop::FlexShrink, Value::Number(shrink));
            spec(out, Prop::FlexBasis, basis);
        }
        "justify-content" => {
            let (safe, toks) = overflow_position(toks)?;
            let [t] = toks else {
                return None;
            };
            let j = match kw(t)?.as_str() {
                "center" if safe => JustifyContent::SafeCenter,
                "end" if safe => JustifyContent::SafeEnd,
                "flex-end" if safe => JustifyContent::SafeFlexEnd,
                "normal" => JustifyContent::Normal,
                "stretch" => JustifyContent::Stretch,
                "flex-start" => JustifyContent::FlexStart,
                "flex-end" => JustifyContent::FlexEnd,
                "center" => JustifyContent::Center,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                "start" => JustifyContent::Start,
                "end" => JustifyContent::End,
                "left" => JustifyContent::Left,
                "right" => JustifyContent::Right,
                _ => return None,
            };
            spec(out, Prop::JustifyContent, Value::JustifyContent(j));
        }
        "align-items" => {
            let a = align_keyword(toks)?;
            spec(out, Prop::AlignItems, Value::AlignItems(a));
        }
        "align-self" => {
            let a = match toks {
                [t] if kw(t).as_deref() == Some("auto") => None,
                _ => Some(align_keyword(toks)?),
            };
            spec(out, Prop::AlignSelf, Value::AlignSelf(a));
        }
        "justify-items" => {
            let a = justify_keyword(toks)?;
            spec(out, Prop::JustifyItems, Value::AlignItems(a));
        }
        "justify-self" => {
            let a = match toks {
                [t] if kw(t).as_deref() == Some("auto") => None,
                _ => Some(justify_keyword(toks)?),
            };
            spec(out, Prop::JustifySelf, Value::JustifySelf(a));
        }
        "grid-template-columns" | "grid-template-rows" => {
            let p = longhands_of(name)?[0];
            let t = parse_template(toks, MAX_GRID_TEMPLATE_TRACKS)?;
            spec(out, p, Value::GridTemplate(t));
        }
        "grid-auto-columns" | "grid-auto-rows" => {
            let p = longhands_of(name)?[0];
            let tracks = parse_track_list(toks, MAX_GRID_AUTO_TRACKS)?;
            spec(out, p, Value::GridTracks(tracks));
        }
        "grid-template-areas" => {
            spec(
                out,
                Prop::GridTemplateAreas,
                Value::GridAreas(parse_template_areas(toks)?),
            );
        }
        "grid-template" => {
            let (rows, cols, areas) = parse_grid_template(toks)?;
            spec(out, Prop::GridTemplateRows, Value::GridTemplate(rows));
            spec(out, Prop::GridTemplateColumns, Value::GridTemplate(cols));
            spec(out, Prop::GridTemplateAreas, Value::GridAreas(areas));
        }
        "grid" => {
            let g = parse_grid_shorthand(toks)?;
            spec(out, Prop::GridTemplateRows, Value::GridTemplate(g.rows));
            spec(out, Prop::GridTemplateColumns, Value::GridTemplate(g.cols));
            spec(out, Prop::GridTemplateAreas, Value::GridAreas(g.areas));
            spec(out, Prop::GridAutoRows, Value::GridTracks(g.auto_rows));
            spec(out, Prop::GridAutoColumns, Value::GridTracks(g.auto_cols));
            spec(out, Prop::GridAutoFlow, Value::GridAutoFlow(g.flow));
        }
        "grid-auto-flow" => {
            spec(
                out,
                Prop::GridAutoFlow,
                Value::GridAutoFlow(parse_grid_auto_flow(toks)?),
            );
        }
        "grid-lanes-direction" => {
            spec(
                out,
                Prop::GridLanesDirection,
                Value::GridLanesDirection(parse_grid_lanes_direction(toks)?),
            );
        }
        "fit-tolerance" => {
            spec(
                out,
                Prop::FitTolerance,
                Value::FitTolerance(parse_fit_tolerance(toks)?),
            );
        }
        "grid-column-start" | "grid-column-end" | "grid-row-start" | "grid-row-end" => {
            let p = longhands_of(name)?[0];
            spec(out, p, Value::GridLine(parse_grid_line(toks)?));
        }
        "grid-column" => {
            let (s, e) = parse_grid_placement(toks)?;
            spec(out, Prop::GridColumnStart, Value::GridLine(s));
            spec(out, Prop::GridColumnEnd, Value::GridLine(e));
        }
        "grid-row" => {
            let (s, e) = parse_grid_placement(toks)?;
            spec(out, Prop::GridRowStart, Value::GridLine(s));
            spec(out, Prop::GridRowEnd, Value::GridLine(e));
        }
        "grid-area" => {
            let [rs, cs, re, ce] = parse_grid_area(toks)?;
            spec(out, Prop::GridRowStart, Value::GridLine(rs));
            spec(out, Prop::GridColumnStart, Value::GridLine(cs));
            spec(out, Prop::GridRowEnd, Value::GridLine(re));
            spec(out, Prop::GridColumnEnd, Value::GridLine(ce));
        }
        "overflow-anchor" => {
            let [t] = toks else { return None };
            let active = match kw(t).as_deref()? {
                "auto" => true,
                "none" => false,
                _ => return None,
            };
            spec(out, Prop::OverflowAnchor, Value::OverflowAnchor(active));
        }
        "overflow-clip-margin" => {
            let (b, l) = parse_overflow_clip_margin(toks)?;
            spec(
                out,
                Prop::OverflowClipMargin,
                Value::OverflowClipMargin(b, l),
            );
        }
        "text-overflow" => {
            // CSS Overflow 4 §4.1: `[ clip | ellipsis | <string> ]{1,2}`. A single
            // value applies to the inline-end edge; two values are line-left then
            // line-right. Strings are bounded for security (docs/SECURITY_MODEL.md).
            let side = |t: &Token| -> Option<TextOverflowSide> {
                match t {
                    Token::String(s) => {
                        if s.len() > MAX_TEXT_OVERFLOW_BYTES {
                            return None;
                        }
                        Some(TextOverflowSide::String(Arc::from(s.as_str())))
                    }
                    Token::Ident(_) => match kw(t)?.as_str() {
                        "clip" => Some(TextOverflowSide::Clip),
                        "ellipsis" => Some(TextOverflowSide::Ellipsis),
                        _ => None,
                    },
                    _ => None,
                }
            };
            let v = match toks {
                [a] => match side(a)? {
                    TextOverflowSide::Clip => TextOverflow::Clip,
                    TextOverflowSide::Ellipsis => TextOverflow::Ellipsis,
                    TextOverflowSide::String(s) => TextOverflow::String(s),
                },
                [a, b] => TextOverflow::Pair {
                    left: side(a)?,
                    right: side(b)?,
                },
                _ => return None,
            };
            spec(out, Prop::TextOverflow, Value::TextOverflow(v));
        }
        "animation"
        | "animation-name"
        | "animation-duration"
        | "animation-timing-function"
        | "animation-delay"
        | "animation-iteration-count"
        | "animation-direction"
        | "animation-fill-mode"
        | "animation-play-state" => {
            for (p, v) in crate::animation::parse(name, toks)? {
                spec(out, p, Value::Animation(v));
            }
            if name == "animation" {
                // The shorthand resets the scroll-driven longhands to their initial values.
                spec(
                    out,
                    Prop::AnimationTimeline,
                    Value::ScrollAnimation(crate::animation::AnimationValue::Timeline(vec![
                        crate::animation::AnimationTimeline::Auto,
                    ])),
                );
                spec(
                    out,
                    Prop::AnimationRangeStart,
                    Value::ScrollAnimation(crate::animation::AnimationValue::RangeStart(vec![
                        crate::animation::AnimationRange::Normal,
                    ])),
                );
                spec(
                    out,
                    Prop::AnimationRangeEnd,
                    Value::ScrollAnimation(crate::animation::AnimationValue::RangeEnd(vec![
                        crate::animation::AnimationRange::Normal,
                    ])),
                );
            }
        }
        "animation-composition"
        | "animation-timeline"
        | "animation-range-start"
        | "animation-range-end"
        | "animation-range"
        | "scroll-timeline-name"
        | "scroll-timeline-axis"
        | "scroll-timeline"
        | "timeline-scope"
        | "view-timeline-name"
        | "view-timeline-axis"
        | "view-timeline-inset"
        | "view-timeline" => {
            for (p, v) in crate::animation::parse_scroll(name, toks)? {
                spec(out, p, Value::ScrollAnimation(v));
            }
        }
        "transition-property"
        | "transition-duration"
        | "transition-timing-function"
        | "transition-delay"
        | "transition-behavior"
        | "transition" => {
            for (p, v) in crate::transition::parse(name, toks)? {
                spec(out, p, Value::Transition(v));
            }
        }
        "fill" | "stroke" | "fill-opacity" | "stroke-opacity" | "fill-rule" | "clip-rule"
        | "stroke-width" | "stroke-linecap" | "stroke-linejoin" | "stroke-miterlimit"
        | "stroke-dasharray" | "stroke-dashoffset" | "text-anchor" | "stop-color"
        | "stop-opacity" | "vector-effect" | "cx" | "cy" | "r" | "rx" | "ry" | "x" | "y" | "d" => {
            let p = crate::svg::prop(name)?;
            spec(out, p, Value::Svg(crate::svg::parse(p, toks)?));
        }
        "accent-color" | "caret-color" => {
            // `auto` or one colour (`currentcolor` and a relative colour resolve against the
            // element's own `color`).
            let p = longhands_of(name)?[0];
            let v = match toks {
                [t] if kw(t).as_deref() == Some("auto") => None,
                _ => Some(parse_single_color(toks)?),
            };
            spec(out, p, Value::ColorAuto(v));
        }
        "appearance" => {
            // `base`, `base-select` and two keywords are not supported (invalid).
            let v = match kw(one()?)?.as_str() {
                "none" => crate::Appearance::None,
                "auto" => crate::Appearance::Auto,
                k => crate::Appearance::Compat(compat_appearance(k)?),
            };
            spec(out, Prop::Appearance, Value::Appearance(v));
        }
        "color-scheme" => {
            spec(
                out,
                Prop::ColorScheme,
                Value::ColorScheme(parse_color_scheme(toks)?),
            );
        }
        "scrollbar-width" => {
            let v = match kw(one()?)?.as_str() {
                "auto" => ScrollbarWidth::Auto,
                "thin" => ScrollbarWidth::Thin,
                "none" => ScrollbarWidth::None,
                _ => return None,
            };
            spec(out, Prop::ScrollbarWidth, Value::ScrollbarWidth(v));
        }
        "scrollbar-gutter" => {
            // `auto | stable && both-edges?`: `stable` is required and each keyword at most
            // once, in either order.
            let mut stable = false;
            let mut both_edges = false;
            if let [t] = toks
                && kw(t).as_deref() == Some("auto")
            {
                spec(
                    out,
                    Prop::ScrollbarGutter,
                    Value::ScrollbarGutter(ScrollbarGutter::Auto),
                );
                return Some(());
            }
            if toks.is_empty() || toks.len() > 2 {
                return None;
            }
            for t in toks {
                match kw(t).as_deref() {
                    Some("stable") if !stable => stable = true,
                    Some("both-edges") if !both_edges => both_edges = true,
                    _ => return None,
                }
            }
            if !stable {
                return None;
            }
            let v = if both_edges {
                ScrollbarGutter::Stable { both_edges: true }
            } else {
                ScrollbarGutter::Stable { both_edges: false }
            };
            spec(out, Prop::ScrollbarGutter, Value::ScrollbarGutter(v));
        }
        "scrollbar-color" => {
            // `auto` or exactly two colours: thumb, then track.
            let v = match toks {
                [t] if kw(t).as_deref() == Some("auto") => None,
                _ => match components(toks)?.as_slice() {
                    [thumb, track] => {
                        Some((parse_single_color(thumb)?, parse_single_color(track)?))
                    }
                    _ => return None,
                },
            };
            spec(out, Prop::ScrollbarColor, Value::ScrollbarColor(v));
        }
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod all_props_tests {
    use super::*;

    #[test]
    fn all_props_lists_every_longhand_in_order() {
        assert_eq!(ALL_PROPS.len(), PROP_COUNT);
        for (i, p) in ALL_PROPS.iter().enumerate() {
            assert_eq!(*p as usize, i);
        }
    }
}
