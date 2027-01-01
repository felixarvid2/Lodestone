//! Scaling computed lengths for `zoom` (CSS Viewport 1 §4).
//!
//! The computed values stay unscaled (CSSOM reports them unscaled). Layout uses a copy made by
//! [`ComputedStyle::scaled_for_zoom`], where the used value of every `<length>` is
//! pre-multiplied by the element's effective zoom. Values whose computed value is `auto` or a
//! plain `<percentage>` are left alone: a percentage resolves against its containing block
//! without scaling. A `calc()` that mixes px and a percentage is a math function (not a plain
//! percentage), so its whole value, including the percentage term, is scaled.
//!
//! Lengths are clamped to `±MAX_LENGTH` and font sizes to `0..=MAX_FONT_SIZE` as in the
//! cascade, so no non-finite or huge value leaves this crate.

use std::sync::Arc;

use crate::{
    BackgroundLayerStyle, BackgroundSize, BackgroundSizeDim, BasicShape, BorderImage,
    BorderImageOutset, BorderImageWidth, BorderRadius, Calc, CalcSize, CalcSizeBasis,
    ComputedStyle, ContentItem, CornerRadius, Edges, FilterFunction, FitTolerance, FlexBasis, Gap,
    Gradient, GradientItem, GradientKind, GradientPoint, GradientPosition, LengthPercentage,
    LengthPercentageAuto, Linear, MaskBorder, MaskLayerStyle, Nl, ObjectViewBox, RadialSize,
    ShapeRadius, SizeKeyword, TabSize, TemplateExtra, TextDecoration, TextDecorationThickness,
    TextUnderlineOffset, TrackBreadth, TrackSize, TransformFunction, VerticalAlign,
};

fn clamp_len(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-crate::cascade::MAX_LENGTH, crate::cascade::MAX_LENGTH)
    }
}

fn scale_len(v: f32, z: f32) -> f32 {
    clamp_len(v * z)
}

fn scale_font(v: f32, z: f32) -> f32 {
    let r = v * z;
    if r.is_nan() {
        0.0
    } else {
        r.clamp(0.0, crate::MAX_FONT_SIZE)
    }
}

/// Scales the pixels: a percentage is of a length that is scaled already.
fn scale_linear(l: &mut Linear, z: f32) {
    l.px = scale_len(l.px, z);
}

fn clamp64(v: f64) -> f64 {
    let m = f64::from(crate::cascade::MAX_LENGTH);
    if v.is_nan() { 0.0 } else { v.clamp(-m, m) }
}

/// Scales the pixels, not percentages and the `size` of `calc-size()`: the lengths these refer
/// to are scaled already.
fn scale_lin(l: &mut crate::calc::Lin, z: f32) {
    let z = f64::from(z);
    l.px = clamp64(l.px * z);
}

/// Prepares an argument of a function whose result is scaled instead.
fn unscale_linear(l: &mut Linear, z: f32) {
    l.percent /= z;
}

fn unscale_calc(c: &mut Calc, z: f32) {
    let bounds = c.lo.iter_mut().chain(&mut c.hi).flatten();
    for l in std::iter::once(&mut c.value).chain(bounds) {
        unscale_linear(l, z);
    }
    if let Some(n) = &mut c.nl {
        unscale_linear(&mut n.a, z);
        unscale_linear(&mut n.b, z);
    }
    if let Some(h) = &mut c.hypot {
        h.args.iter_mut().for_each(|l| unscale_linear(l, z));
    }
    if let Some(t) = &mut c.term {
        t.args.iter_mut().for_each(|a| unscale_calc(a, z));
    }
}

fn unscale_lin(l: &mut crate::calc::Lin, z: f32) {
    let z = f64::from(z);
    l.pct /= z;
    l.pct_seen /= z;
    l.sz /= z;
}

fn unscale_scalc(c: &mut crate::calc::SCalc, z: f32) {
    let bounds = c.lo.iter_mut().chain(&mut c.hi);
    for l in std::iter::once(&mut c.value).chain(bounds) {
        unscale_lin(l, z);
    }
    if let Some(n) = &mut c.nl {
        unscale_lin(&mut n.a, z);
        unscale_lin(&mut n.b, z);
    }
    if let Some(h) = &mut c.hypot {
        h.args.iter_mut().for_each(|l| unscale_lin(l, z));
    }
    if let Some(t) = &mut c.term {
        t.args.iter_mut().for_each(|a| unscale_scalc(a, z));
    }
}

fn scale_nl(n: &mut Nl, z: f32) {
    n.k = clamp_len(n.k * z);
    unscale_linear(&mut n.a, z);
    unscale_linear(&mut n.b, z);
}

fn scale_snl(n: &mut crate::calc::SNl, z: f32) {
    n.k = clamp64(n.k * f64::from(z));
    unscale_lin(&mut n.a, z);
    unscale_lin(&mut n.b, z);
}

fn scale_scalc(c: &mut crate::calc::SCalc, z: f32) {
    scale_lin(&mut c.value, z);
    for l in &mut c.lo {
        scale_lin(l, z);
    }
    for l in &mut c.hi {
        scale_lin(l, z);
    }
    if let Some(n) = &mut c.nl {
        scale_snl(n, z);
    }
    if let Some(h) = &mut c.hypot {
        for l in &mut h.args {
            scale_lin(l, z);
        }
    }
    if let Some(t) = &mut c.term {
        t.k = clamp64(t.k * f64::from(z));
        t.args.iter_mut().for_each(|a| unscale_scalc(a, z));
    }
}

fn scale_calc(c: &mut Calc, z: f32) {
    scale_linear(&mut c.value, z);
    for l in c.lo.iter_mut().flatten() {
        scale_linear(l, z);
    }
    for l in c.hi.iter_mut().flatten() {
        scale_linear(l, z);
    }
    if let Some(n) = &mut c.nl {
        scale_nl(n, z);
    }
    if let Some(h) = &mut c.hypot {
        for l in &mut h.args {
            scale_linear(l, z);
        }
    }
    if let Some(t) = &mut c.term {
        t.k = clamp_len(t.k * z);
        t.args.iter_mut().for_each(|a| unscale_calc(a, z));
    }
}

fn scale_lp(v: &mut LengthPercentage, z: f32) {
    match v {
        LengthPercentage::Px(p) => *p = scale_len(*p, z),
        LengthPercentage::Percent(_) => {}
        LengthPercentage::Calc(c) => scale_calc(Arc::make_mut(c), z),
    }
}

fn scale_lpa(v: &mut LengthPercentageAuto, z: f32) {
    match v {
        LengthPercentageAuto::Px(p) => *p = scale_len(*p, z),
        LengthPercentageAuto::Percent(_) | LengthPercentageAuto::Auto => {}
        LengthPercentageAuto::Calc(c) => scale_calc(Arc::make_mut(c), z),
        LengthPercentageAuto::Anchor(a) => {
            if let Some(f) = &mut Arc::make_mut(a).fallback {
                scale_lpa(f, z);
            }
        }
        LengthPercentageAuto::AnchorSize(a) => {
            if let Some(f) = &mut Arc::make_mut(a).fallback {
                scale_lpa(f, z);
            }
        }
    }
}

fn scale_gradient_point(p: &mut GradientPoint, z: f32) {
    p.x_px = scale_len(p.x_px, z);
    p.y_px = scale_len(p.y_px, z);
}

fn scale_gradient_position(p: &mut GradientPosition, z: f32) {
    if let GradientPosition::Px(v) | GradientPosition::Calc(_, v) = p {
        *v = scale_len(*v, z);
    }
}

fn scale_gradient(g: &mut Gradient, z: f32) {
    match &mut g.kind {
        GradientKind::Linear(_) => {}
        GradientKind::Radial { size, center } => {
            match size {
                RadialSize::Extent { .. } => {}
                RadialSize::Circle(r) => *r = scale_len(*r, z),
                RadialSize::Ellipse(rx, ry) => {
                    scale_gradient_position(rx, z);
                    scale_gradient_position(ry, z);
                }
            }
            scale_gradient_point(center, z);
        }
        GradientKind::Conic { center, .. } => scale_gradient_point(center, z),
    }
    for item in &mut g.items {
        match item {
            GradientItem::Stop { position, .. } => {
                if let Some(p) = position {
                    scale_gradient_position(p, z);
                }
            }
            GradientItem::Hint(p) => scale_gradient_position(p, z),
        }
    }
}

fn scale_radius(radius: &mut ShapeRadius, z: f32) {
    if let ShapeRadius::Length(l) = radius {
        scale_lp(l, z);
    }
}

fn scale_shape(shape: &mut BasicShape, z: f32) {
    match shape {
        BasicShape::Inset {
            top,
            right,
            bottom,
            left,
            radius,
        } => {
            scale_lp(top, z);
            scale_lp(right, z);
            scale_lp(bottom, z);
            scale_lp(left, z);
            scale_border_radius(radius, z);
        }
        BasicShape::Circle { radius, x, y } => {
            scale_radius(radius, z);
            scale_lp(x, z);
            scale_lp(y, z);
        }
        BasicShape::Ellipse { rx, ry, x, y } => {
            scale_radius(rx, z);
            scale_radius(ry, z);
            scale_lp(x, z);
            scale_lp(y, z);
        }
        BasicShape::Polygon { points, .. } => {
            for (x, y) in points {
                scale_lp(x, z);
                scale_lp(y, z);
            }
        }
        BasicShape::Shape { from, commands, .. } => {
            scale_lp(&mut from.0, z);
            scale_lp(&mut from.1, z);
            let scale_cp = |c: &mut crate::ShapeControl| {
                scale_lp(&mut c.x, z);
                scale_lp(&mut c.y, z);
            };
            for c in commands {
                match c {
                    crate::ShapeCommand::Move { x, y, .. }
                    | crate::ShapeCommand::Line { x, y, .. } => {
                        scale_lp(x, z);
                        scale_lp(y, z);
                    }
                    crate::ShapeCommand::HLine { x, .. } => scale_lp(x, z),
                    crate::ShapeCommand::VLine { y, .. } => scale_lp(y, z),
                    crate::ShapeCommand::Curve { x, y, controls, .. } => {
                        scale_lp(x, z);
                        scale_lp(y, z);
                        controls.iter_mut().for_each(scale_cp);
                    }
                    crate::ShapeCommand::Smooth { x, y, control, .. } => {
                        scale_lp(x, z);
                        scale_lp(y, z);
                        if let Some(c) = control {
                            scale_cp(c);
                        }
                    }
                    crate::ShapeCommand::Arc { x, y, rx, ry, .. } => {
                        scale_lp(x, z);
                        scale_lp(y, z);
                        scale_lp(rx, z);
                        scale_lp(ry, z);
                    }
                    crate::ShapeCommand::Close => {}
                }
            }
        }
    }
}

fn scale_corner(c: &mut CornerRadius, z: f32) {
    scale_lp(&mut c.horizontal, z);
    scale_lp(&mut c.vertical, z);
}

fn scale_border_radius(r: &mut BorderRadius, z: f32) {
    scale_corner(&mut r.top_left, z);
    scale_corner(&mut r.top_right, z);
    scale_corner(&mut r.bottom_right, z);
    scale_corner(&mut r.bottom_left, z);
}

fn scale_size_dim(d: &mut BackgroundSizeDim, z: f32) {
    match d {
        BackgroundSizeDim::Px(v) | BackgroundSizeDim::Calc(_, v) => *v = scale_len(*v, z),
        BackgroundSizeDim::Math(c) => scale_calc(Arc::make_mut(c), z),
        BackgroundSizeDim::Auto | BackgroundSizeDim::Percent(_) => {}
    }
}

fn scale_size(s: &mut BackgroundSize, z: f32) {
    if let BackgroundSize::Dims(w, h) = s {
        scale_size_dim(w, z);
        scale_size_dim(h, z);
    }
}

fn scale_layer(l: &mut BackgroundLayerStyle, z: f32) {
    scale_size(&mut l.size, z);
    scale_gradient_point(&mut l.position, z);
}

fn scale_mask_layer(l: &mut MaskLayerStyle, z: f32) {
    scale_size(&mut l.size, z);
    scale_gradient_point(&mut l.position, z);
    if let Some(g) = &mut l.image {
        scale_gradient(g, z);
    }
}

fn scale_size_keyword(k: &mut SizeKeyword, z: f32) {
    match k {
        SizeKeyword::FitContentLp(l) | SizeKeyword::StretchLp(l) => scale_lp(l, z),
        SizeKeyword::CalcSize(c) => scale_calc_size(Arc::make_mut(c), z),
        _ => {}
    }
}

fn scale_calc_size(c: &mut CalcSize, z: f32) {
    match &mut c.basis {
        CalcSizeBasis::Length(l) => scale_lp(l, z),
        CalcSizeBasis::CalcSize(inner) => scale_calc_size(Arc::make_mut(inner), z),
        _ => {}
    }
    scale_scalc(&mut c.calc, z);
}

fn scale_track(t: &mut TrackSize, z: f32) {
    for b in [&mut t.min, &mut t.max] {
        match b {
            TrackBreadth::Length(l) | TrackBreadth::FitContent(l) => scale_lp(l, z),
            TrackBreadth::CalcSize(c) => scale_calc_size(Arc::make_mut(c), z),
            TrackBreadth::Fr(_)
            | TrackBreadth::MinContent
            | TrackBreadth::MaxContent
            | TrackBreadth::Auto => {}
        }
    }
}

fn scale_template(t: &mut TemplateExtra, z: f32) {
    if let Some(r) = &mut t.repeat {
        for t in &mut r.tracks {
            scale_track(t, z);
        }
    }
}

fn scale_gap(g: &mut Gap, z: f32) {
    if let Gap::Size(l) = g {
        scale_lp(l, z);
    }
}

fn scale_decoration(d: &mut TextDecoration, z: f32) {
    if let TextDecorationThickness::Px(v) = &mut d.thickness {
        *v = scale_len(*v, z);
    }
    if let TextUnderlineOffset::Px(v) = &mut d.underline_offset {
        *v = scale_len(*v, z);
    }
}

fn scale_filter(f: &mut FilterFunction, z: f32) {
    if let FilterFunction::DropShadow {
        offset_x,
        offset_y,
        blur,
        ..
    } = f
    {
        *offset_x = scale_len(*offset_x, z);
        *offset_y = scale_len(*offset_y, z);
        *blur = scale_len(*blur, z);
    }
}

impl ComputedStyle {
    /// A copy for layout with the used value of every length pre-multiplied by `zoom`
    /// (CSS Viewport 1 §4). Percentages and `auto` values are unchanged; a `calc()` mixing px
    /// and a percentage is scaled as a whole. The computed values of the original are not
    /// changed (CSSOM reports them unscaled).
    pub fn scaled_for_zoom(&self, zoom: f32) -> ComputedStyle {
        if !zoom.is_finite() || zoom < 0.0 {
            return self.clone();
        }
        if zoom == 1.0 {
            return self.clone();
        }
        let mut s = self.clone();
        s.font_size = scale_font(s.font_size, zoom);
        if let crate::LineHeight::Px(v) = &mut s.line_height {
            *v = scale_len(*v, zoom);
        }
        s.letter_spacing = scale_len(s.letter_spacing, zoom);
        s.word_spacing = scale_len(s.word_spacing, zoom);
        match &mut s.tab_size {
            TabSize::Length(v) => *v = scale_len(*v, zoom),
            TabSize::Count(_) => {}
        }
        s.border_spacing = (
            scale_len(s.border_spacing.0, zoom),
            scale_len(s.border_spacing.1, zoom),
        );
        scale_lp(&mut s.text_indent, zoom);
        if let VerticalAlign::Length(l) = &mut s.vertical_align {
            scale_lp(l, zoom);
        }
        if let Some(c) = &mut s.contain_intrinsic_width.length {
            *c = scale_len(*c, zoom);
        }
        if let Some(c) = &mut s.contain_intrinsic_height.length {
            *c = scale_len(*c, zoom);
        }
        for g in &mut s.background_image {
            scale_gradient(g, zoom);
        }
        // A gradient in generated content scales like a background gradient: its lengths are in
        // the layout style's units. Its default natural size is scaled by layout separately.
        if let Some(items) = &s.content
            && items.iter().any(|i| matches!(i, ContentItem::Gradient(_)))
        {
            let mut scaled_items = items.to_vec();
            for item in &mut scaled_items {
                if let ContentItem::Gradient(g) = item {
                    scale_gradient(Arc::make_mut(g), zoom);
                }
            }
            s.content = Some(Arc::from(scaled_items));
        }
        for l in &mut s.background_layers {
            scale_layer(l, zoom);
        }
        for e in [&mut s.scroll_padding, &mut s.inset] {
            for v in [&mut e.top, &mut e.right, &mut e.bottom, &mut e.left] {
                scale_lpa(v, zoom);
            }
        }
        for v in [
            &mut s.margin.top,
            &mut s.margin.right,
            &mut s.margin.bottom,
            &mut s.margin.left,
        ] {
            scale_lpa(v, zoom);
        }
        for e in [&mut s.padding] {
            for v in [&mut e.top, &mut e.right, &mut e.bottom, &mut e.left] {
                scale_lp(v, zoom);
            }
        }
        s.scroll_margin = Edges {
            top: scale_len(s.scroll_margin.top, zoom),
            right: scale_len(s.scroll_margin.right, zoom),
            bottom: scale_len(s.scroll_margin.bottom, zoom),
            left: scale_len(s.scroll_margin.left, zoom),
        };
        s.border_width = Edges {
            top: scale_len(s.border_width.top, zoom),
            right: scale_len(s.border_width.right, zoom),
            bottom: scale_len(s.border_width.bottom, zoom),
            left: scale_len(s.border_width.left, zoom),
        };
        scale_border_radius(&mut s.border_radius, zoom);
        if *s.border_image != BorderImage::default() {
            let bi = &mut *s.border_image;
            for w in &mut bi.width {
                if let BorderImageWidth::Length(l) = w {
                    scale_lp(l, zoom);
                }
            }
            for o in &mut bi.outset {
                if let BorderImageOutset::Px(v) = o {
                    *v = scale_len(*v, zoom);
                }
            }
            if let Some(g) = &mut bi.source {
                scale_gradient(g, zoom);
            }
        }
        if *s.mask_border != MaskBorder::default() {
            let mb = &mut s.mask_border;
            for w in &mut mb.width {
                if let BorderImageWidth::Length(l) = w {
                    scale_lp(l, zoom);
                }
            }
            for o in &mut mb.outset {
                if let BorderImageOutset::Px(v) = o {
                    *v = scale_len(*v, zoom);
                }
            }
            if let Some(g) = &mut mb.source {
                scale_gradient(g, zoom);
            }
        }
        s.outline_width = scale_len(s.outline_width, zoom);
        s.outline_offset = scale_len(s.outline_offset, zoom);
        s.webkit_text_stroke_width = scale_len(s.webkit_text_stroke_width, zoom);
        for sh in &mut s.box_shadow {
            sh.offset_x = scale_len(sh.offset_x, zoom);
            sh.offset_y = scale_len(sh.offset_y, zoom);
            sh.blur = scale_len(sh.blur, zoom);
            sh.spread = scale_len(sh.spread, zoom);
        }
        for sh in &mut s.text_shadow {
            sh.offset_x = scale_len(sh.offset_x, zoom);
            sh.offset_y = scale_len(sh.offset_y, zoom);
            sh.blur = scale_len(sh.blur, zoom);
        }
        for v in [
            &mut s.width,
            &mut s.height,
            &mut s.min_width,
            &mut s.max_width,
            &mut s.min_height,
            &mut s.max_height,
        ] {
            scale_lpa(v, zoom);
        }
        if s.size_keywords.any() {
            let all = &mut *s.size_keywords;
            for k in [
                &mut all.width,
                &mut all.min_width,
                &mut all.max_width,
                &mut all.height,
                &mut all.min_height,
                &mut all.max_height,
            ] {
                scale_size_keyword(k, zoom);
            }
        }
        if let TextDecorationThickness::Px(v) = &mut s.text_decoration_thickness {
            *v = scale_len(*v, zoom);
        }
        if let TextUnderlineOffset::Px(v) = &mut s.text_underline_offset {
            *v = scale_len(*v, zoom);
        }
        for d in &mut s.text_decorations {
            scale_decoration(d, zoom);
        }
        scale_gap(&mut s.row_gap, zoom);
        scale_gap(&mut s.column_gap, zoom);
        if let Some(w) = &mut s.column_width {
            *w = scale_len(*w, zoom);
        }
        for w in s.column_rule_width.values_mut() {
            *w = scale_len(*w, zoom);
        }
        for w in s.row_rule_width.values_mut() {
            *w = scale_len(*w, zoom);
        }
        match &mut s.flex_basis {
            FlexBasis::Size(l) => scale_lp(l, zoom),
            FlexBasis::Intrinsic(k) => scale_size_keyword(k, zoom),
            _ => {}
        }
        for t in &mut s.grid_template_columns {
            scale_track(t, zoom);
        }
        for t in &mut s.grid_template_rows {
            scale_track(t, zoom);
        }
        for t in &mut s.grid_auto_columns {
            scale_track(t, zoom);
        }
        for t in &mut s.grid_auto_rows {
            scale_track(t, zoom);
        }
        if let Some(e) = &mut s.grid_columns_extra {
            scale_template(Arc::make_mut(e), zoom);
        }
        if let Some(e) = &mut s.grid_rows_extra {
            scale_template(Arc::make_mut(e), zoom);
        }
        if let FitTolerance::Size(l) = &mut s.fit_tolerance {
            scale_lp(l, zoom);
        }
        s.overflow_clip_margin = scale_len(s.overflow_clip_margin, zoom);
        for f in &mut s.transform {
            if let TransformFunction::Translate(x, y) = f {
                scale_lp(x, zoom);
                scale_lp(y, zoom);
            }
        }
        if s.translate().is_some() {
            s.set_individual(|i| {
                if let Some(t) = &mut i.translate {
                    scale_lp(&mut t.x, zoom);
                    scale_lp(&mut t.y, zoom);
                    t.z = scale_len(t.z, zoom);
                }
            });
        }
        scale_lp(&mut s.transform_origin.x, zoom);
        scale_lp(&mut s.transform_origin.y, zoom);
        if let Some(d) = &mut s.perspective {
            *d = scale_len(*d, zoom);
        }
        scale_lp(&mut s.perspective_origin.x, zoom);
        scale_lp(&mut s.perspective_origin.y, zoom);
        for f in s.filter.iter_mut() {
            scale_filter(f, zoom);
        }
        for f in s.backdrop_filter.iter_mut() {
            scale_filter(f, zoom);
        }
        for side in s.clip.iter_mut().flatten().flatten() {
            *side = scale_len(*side, zoom);
        }
        if let Some(c) = &mut s.clip_path {
            let c = Arc::make_mut(c);
            if let Some(sh) = &mut c.shape {
                scale_shape(sh, zoom);
            }
        }
        if let Some(sh) = &mut s.shape_outside {
            let sh = Arc::make_mut(sh);
            if let Some(shape) = &mut sh.shape {
                scale_shape(shape, zoom);
            }
            if let Some(crate::ShapeOutsideImage::Gradient(g)) = &mut sh.image {
                scale_gradient(g, zoom);
            }
        }
        scale_lp(&mut s.shape_margin, zoom);
        for l in s.mask.iter_mut() {
            scale_mask_layer(l, zoom);
        }
        scale_gradient_point(&mut s.object_position, zoom);
        if s.object_view_box.is_some()
            && let Some(vb) = &mut *s.object_view_box
        {
            match vb {
                ObjectViewBox::Inset {
                    top,
                    right,
                    bottom,
                    left,
                }
                | ObjectViewBox::Rect {
                    top,
                    right,
                    bottom,
                    left,
                } => {
                    scale_lp(top, zoom);
                    scale_lp(right, zoom);
                    scale_lp(bottom, zoom);
                    scale_lp(left, zoom);
                }
                ObjectViewBox::Xywh {
                    x,
                    y,
                    width,
                    height,
                } => {
                    scale_lp(x, zoom);
                    scale_lp(y, zoom);
                    scale_lp(width, zoom);
                    scale_lp(height, zoom);
                }
            }
        }
        s
    }
}
