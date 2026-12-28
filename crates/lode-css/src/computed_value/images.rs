//! Computed gradients, layers, filters, shadows and basic shapes.
//! Each image layer follows the cascade's resolved parallel lists. A URL
//! occupies a layer but consumes no entry of the compact gradient list.
use super::{blend, color, lp, pair, percent, px, quad, scalar, string, url};
use crate::{
    BackgroundAttachment, BackgroundBox, BackgroundLayerStyle, BackgroundRepeat,
    BackgroundRepeatStyle, BackgroundSize, BackgroundSizeDim, BasicShape, BlendMode,
    BorderImageOutset, BorderImageRepeat, BorderImageSlice, BorderImageWidth, Color, ComputedStyle,
    FilterFunction, GeometryBox, Gradient, GradientDirection, GradientItem, GradientKind,
    GradientPoint, GradientPosition, MaskComposite, MaskLayerStyle, MaskMode, RadialExtent,
    RadialSize, ShapeRadius,
};

pub(crate) fn axis(p: f32, x: f32) -> String {
    if x == 0.0 {
        percent(p)
    } else if p == 0.0 {
        px(x)
    } else {
        format!(
            "calc({} {} {})",
            percent(p),
            if x < 0.0 { "-" } else { "+" },
            px(x.abs())
        )
    }
}

pub(crate) fn point(p: GradientPoint) -> String {
    format!(
        "{} {}",
        axis(p.x_percent, p.x_px),
        axis(p.y_percent, p.y_px)
    )
}

pub(crate) fn stop(p: GradientPosition) -> String {
    match p {
        GradientPosition::Px(x) => px(x),
        GradientPosition::Calc(p, x) => axis(p, x),
        GradientPosition::Percent(v) => percent(v),
    }
}

pub(crate) fn radial(size: RadialSize) -> String {
    match size {
        RadialSize::Circle(r) => px(r),
        RadialSize::Ellipse(x, y) => format!("{} {}", stop(x), stop(y)),
        RadialSize::Extent { circle, extent } => {
            let shape = if circle { "circle" } else { "" };
            let extent = match extent {
                RadialExtent::ClosestSide => "closest-side",
                RadialExtent::FarthestSide => "farthest-side",
                RadialExtent::ClosestCorner => "closest-corner",
                RadialExtent::FarthestCorner => "",
            };
            format!("{shape} {extent}").trim().into()
        }
    }
}

pub(super) fn gradient(g: &Gradient) -> String {
    let (kind, mut prelude) = match g.kind {
        GradientKind::Linear(dir) => (
            "linear",
            match dir {
                GradientDirection::Angle(180.0) => String::new(),
                GradientDirection::Angle(a) => format!("{}deg", scalar(a)),
                GradientDirection::Corner { right, bottom }
                | GradientDirection::Diagonal { right, bottom } => format!(
                    "to {} {}",
                    if right { "right" } else { "left" },
                    if bottom { "bottom" } else { "top" }
                ),
            },
        ),
        GradientKind::Radial { size, .. } => ("radial", radial(size)),
        GradientKind::Conic { from, .. } => (
            "conic",
            if from == 0.0 {
                String::new()
            } else {
                format!("from {}deg", scalar(from))
            },
        ),
    };
    if let GradientKind::Conic { center, .. } | GradientKind::Radial { center, .. } = g.kind
        && center != GradientPoint::CENTER
    {
        if !prelude.is_empty() {
            prelude.push(' ')
        }
        prelude.push_str(&format!("at {}", point(center)));
    }
    if let Some(method) = g.interpolation {
        if !prelude.is_empty() {
            prelude.push(' ');
        }
        prelude.push_str(&method.css());
    }
    let mut args = Vec::new();
    if !prelude.is_empty() {
        args.push(prelude)
    }
    for item in &g.items {
        args.push(match *item {
            GradientItem::Hint(p) => stop(p),
            GradientItem::Stop {
                color: c,
                position: Some(p),
            } => format!("{} {}", color(c), stop(p)),
            GradientItem::Stop {
                color: c,
                position: None,
            } => color(c),
        });
    }
    let prefix = if g.repeating { "repeating-" } else { "" };
    format!("{prefix}{kind}-gradient({})", args.join(", "))
}

/// A computed `image-set()`: every option in source order, `url("...") <resolution>x` with
/// `type("...")` when present.
pub(crate) fn image_set(s: &crate::ImageSet) -> String {
    let options: Vec<String> = s
        .options
        .iter()
        .map(|o| {
            let mut out = format!("{} {}x", url(&o.url), scalar(o.resolution));
            if let Some(m) = &o.mime {
                out.push_str(&format!(" type({})", string(m)));
            }
            out
        })
        .collect();
    format!("image-set({})", options.join(", "))
}

fn repeat(r: BackgroundRepeat) -> String {
    use BackgroundRepeatStyle::*;
    let one = |v| match v {
        Repeat => "repeat",
        NoRepeat => "no-repeat",
        Space => "space",
        Round => "round",
    };
    match (r.x, r.y) {
        (Repeat, NoRepeat) => "repeat-x".into(),
        (NoRepeat, Repeat) => "repeat-y".into(),
        (x, y) => pair(one(x).into(), one(y).into()),
    }
}
fn size(d: BackgroundSize) -> String {
    let dim = |v| match v {
        BackgroundSizeDim::Auto => "auto".into(),
        BackgroundSizeDim::Px(p) => px(p),
        BackgroundSizeDim::Percent(p) => percent(p),
        BackgroundSizeDim::Calc(p, x) => axis(p, x),
        BackgroundSizeDim::Math(c) => super::calc_text(&c),
    };
    match d {
        BackgroundSize::Cover => "cover".into(),
        BackgroundSize::Contain => "contain".into(),
        BackgroundSize::Dims(BackgroundSizeDim::Auto, BackgroundSizeDim::Auto) => "auto".into(),
        BackgroundSize::Dims(x, y) => format!("{} {}", dim(x), dim(y)),
    }
}
fn bounds(b: BackgroundBox) -> &'static str {
    match b {
        BackgroundBox::BorderBox => "border-box",
        BackgroundBox::PaddingBox => "padding-box",
        BackgroundBox::ContentBox => "content-box",
        BackgroundBox::Text => "text",
    }
}
fn attachment(a: BackgroundAttachment) -> &'static str {
    match a {
        BackgroundAttachment::Fixed => "fixed",
        BackgroundAttachment::Local => "local",
        BackgroundAttachment::Scroll => "scroll",
    }
}

pub(super) enum Layer {
    Image,
    Position,
    PositionX,
    PositionY,
    Size,
    Repeat,
    Origin,
    Clip,
    Attachment,
    BlendMode,
    Mode,
    Composite,
    All,
}

const INITIAL_SIZE: BackgroundSize =
    BackgroundSize::Dims(BackgroundSizeDim::Auto, BackgroundSizeDim::Auto);
const INITIAL_POSITION: GradientPoint = GradientPoint {
    x_percent: 0.0,
    y_percent: 0.0,
    x_px: 0.0,
    y_px: 0.0,
};
const INITIAL_REPEAT: BackgroundRepeat = BackgroundRepeat {
    x: BackgroundRepeatStyle::Repeat,
    y: BackgroundRepeatStyle::Repeat,
};

pub(super) fn background(style: &ComputedStyle, part: Layer) -> String {
    let default = BackgroundLayerStyle {
        has_image: false,
        image_density: 1.0,
        position: INITIAL_POSITION,
        size: INITIAL_SIZE,
        repeat: INITIAL_REPEAT,
        clip: style.background_color_clip,
        origin: BackgroundBox::PaddingBox,
        attachment: BackgroundAttachment::Scroll,
        blend_mode: BlendMode::Normal,
    };
    let layers = if style.background_layers.is_empty() {
        std::slice::from_ref(&default)
    } else {
        &style.background_layers
    };
    let mut gradients = style.background_image.iter();
    layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut image = || {
                if l.has_image {
                    gradients.next().map(gradient)
                } else {
                    style
                        .background_sets
                        .get(i)
                        .and_then(|v| v.as_deref())
                        .map(image_set)
                        .or_else(|| {
                            style
                                .background_urls
                                .get(i)
                                .and_then(|v| v.as_deref())
                                .map(url)
                        })
                }
                .unwrap_or_else(|| "none".into())
            };
            match part {
                Layer::Image => image(),
                Layer::Position => point(l.position),
                Layer::PositionX => axis(l.position.x_percent, l.position.x_px),
                Layer::PositionY => axis(l.position.y_percent, l.position.y_px),
                Layer::Repeat => repeat(l.repeat),
                Layer::Size => size(l.size.clone()),
                Layer::Clip => bounds(l.clip).into(),
                Layer::Origin => bounds(l.origin).into(),
                Layer::Attachment => attachment(l.attachment).into(),
                Layer::BlendMode => blend(l.blend_mode).into(),
                Layer::All => {
                    let c = if i + 1 == layers.len() {
                        format!("{} ", color(style.background_color))
                    } else {
                        String::new()
                    };
                    format!(
                        "{c}{} {} {} {} / {} {}",
                        image(),
                        repeat(l.repeat),
                        attachment(l.attachment),
                        point(l.position),
                        size(l.size.clone()),
                        pair(bounds(l.origin).into(), bounds(l.clip).into())
                    )
                }
                Layer::Mode | Layer::Composite => unreachable!(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn mask_mode(m: MaskMode) -> &'static str {
    match m {
        MaskMode::Alpha => "alpha",
        MaskMode::Luminance => "luminance",
        MaskMode::MatchSource => "match-source",
    }
}
fn composite(c: MaskComposite) -> &'static str {
    match c {
        MaskComposite::Add => "add",
        MaskComposite::Subtract => "subtract",
        MaskComposite::Intersect => "intersect",
        MaskComposite::Exclude => "exclude",
    }
}
pub(super) fn mask(s: &ComputedStyle, part: Layer) -> String {
    let default = MaskLayerStyle {
        source_set: None,
        image: None,
        url: None,
        size: INITIAL_SIZE,
        position: INITIAL_POSITION,
        repeat: INITIAL_REPEAT,
        mode: MaskMode::MatchSource,
        origin: BackgroundBox::BorderBox,
        clip: Some(BackgroundBox::BorderBox),
        composite: MaskComposite::Add,
    };
    let layers = if s.mask.is_empty() {
        std::slice::from_ref(&default)
    } else {
        &s.mask
    };
    layers
        .iter()
        .map(|l| {
            let image = || {
                if let Some(set) = &l.source_set {
                    return image_set(set);
                }
                if let Some(u) = &l.url {
                    return url(u);
                }
                l.image
                    .as_ref()
                    .map(gradient)
                    .unwrap_or_else(|| "none".into())
            };
            let clip = || l.clip.map_or("no-clip", bounds);
            match part {
                Layer::Image => image(),
                Layer::Position => point(l.position),
                Layer::Repeat => repeat(l.repeat),
                Layer::Size => size(l.size.clone()),
                Layer::Clip => clip().into(),
                Layer::Origin => bounds(l.origin).into(),
                Layer::Mode => mask_mode(l.mode).into(),
                Layer::Composite => composite(l.composite).into(),
                Layer::All => format!(
                    "{} {} / {} {} {} {} {}",
                    image(),
                    point(l.position),
                    size(l.size.clone()),
                    repeat(l.repeat),
                    pair(bounds(l.origin).into(), clip().into()),
                    composite(l.composite),
                    mask_mode(l.mode)
                ),
                Layer::PositionX | Layer::PositionY | Layer::Attachment | Layer::BlendMode => {
                    unreachable!()
                }
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn shadow(c: Color, x: f32, y: f32, r: f32) -> String {
    format!("{} {} {} {}", color(c), px(x), px(y), px(r))
}

pub(super) fn box_shadow(s: &ComputedStyle) -> String {
    if s.box_shadow.is_empty() {
        return "none".into();
    }
    s.box_shadow
        .iter()
        .map(|b| {
            let offset = shadow(b.color.unwrap_or(s.color), b.offset_x, b.offset_y, b.blur);
            format!(
                "{offset} {}{}",
                px(b.spread),
                if b.inset { " inset" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn text_shadow(s: &ComputedStyle) -> String {
    if s.text_shadow.is_empty() {
        return "none".into();
    }
    s.text_shadow
        .iter()
        .map(|b| shadow(b.color.unwrap_or(s.color), b.offset_x, b.offset_y, b.blur))
        .collect::<Vec<_>>()
        .join(", ")
}

fn filter_list(list: &[FilterFunction], color: Color) -> String {
    use FilterFunction::*;
    if list.is_empty() {
        return "none".into();
    }
    list.iter()
        .map(|f| match *f {
            Blur(v) => format!("blur({})", px(v)),
            Brightness(v) => format!("brightness({})", scalar(v)),
            Contrast(v) => format!("contrast({})", scalar(v)),
            Grayscale(v) => format!("grayscale({})", scalar(v)),
            HueRotate(a) => format!("hue-rotate({}deg)", scalar(a)),
            Invert(v) => format!("invert({})", scalar(v)),
            Opacity(v) => format!("opacity({})", scalar(v)),
            Saturate(v) => format!("saturate({})", scalar(v)),
            Sepia(v) => format!("sepia({})", scalar(v)),
            DropShadow {
                offset_x,
                offset_y,
                blur,
                color: c,
            } => format!(
                "drop-shadow({})",
                shadow(c.unwrap_or(color), offset_x, offset_y, blur)
            ),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn filters(s: &ComputedStyle) -> String {
    filter_list(&s.filter, s.color)
}

pub(super) fn backdrops(s: &ComputedStyle) -> String {
    filter_list(&s.backdrop_filter, s.color)
}

fn shape_radius(r: &ShapeRadius) -> String {
    match r {
        ShapeRadius::Length(v) => lp(v.clone()),
        ShapeRadius::ClosestSide => "closest-side".into(),
        ShapeRadius::FarthestSide => "farthest-side".into(),
    }
}

pub(super) fn radii(r: &crate::BorderRadius, u: Option<&super::UsedValues>) -> String {
    let corners = [&r.top_left, &r.top_right, &r.bottom_right, &r.bottom_left];
    let (w, h) = u.map_or((0.0, 0.0), |u| u.border_box);
    let x = quad(corners.map(|c| super::radius_axis(c.horizontal.clone(), u, w)));
    let y = quad(corners.map(|c| super::radius_axis(c.vertical.clone(), u, h)));
    if x == y { x } else { format!("{x} / {y}") }
}

/// A computed `object-view-box` (CSS Images 5 §5.1): `none`, or the shape function with
/// computed lengths and the percentages still in it (`rect()`'s `auto` is `0%` or `100%`).
pub(super) fn view_box(s: &ComputedStyle) -> String {
    let Some(vb) = &*s.object_view_box else {
        return "none".into();
    };
    match vb {
        crate::ObjectViewBox::Inset {
            top,
            right,
            bottom,
            left,
        } => {
            let edges = quad([top, right, bottom, left].map(|p| lp(p.clone())));
            format!("inset({edges})")
        }
        crate::ObjectViewBox::Rect {
            top,
            right,
            bottom,
            left,
        } => format!(
            "rect({} {} {} {})",
            lp(top.clone()),
            lp(right.clone()),
            lp(bottom.clone()),
            lp(left.clone())
        ),
        crate::ObjectViewBox::Xywh {
            x,
            y,
            width,
            height,
        } => format!(
            "xywh({} {} {} {})",
            lp(x.clone()),
            lp(y.clone()),
            lp(width.clone()),
            lp(height.clone())
        ),
    }
}

fn shape_control(c: &crate::ShapeControl) -> String {
    use crate::ShapeControlFrom::*;
    let suffix = match c.from {
        Absolute => "",
        FromStart => " from start",
        FromOrigin => " from origin",
        FromEnd => " from end",
    };
    format!("{} {}{suffix}", lp(c.x.clone()), lp(c.y.clone()))
}

pub(super) fn shape_function(
    evenodd: bool,
    from: &(crate::LengthPercentage, crate::LengthPercentage),
    commands: &[crate::ShapeCommand],
) -> String {
    use crate::ShapeCommand as C;
    let dir = |to: bool| if to { "to" } else { "by" };
    let mut parts = vec![format!(
        "{}from {} {}",
        if evenodd { "evenodd " } else { "" },
        lp(from.0.clone()),
        lp(from.1.clone())
    )];
    for c in commands {
        parts.push(match c {
            C::Move { to, x, y } => {
                format!("move {} {} {}", dir(*to), lp(x.clone()), lp(y.clone()))
            }
            C::Line { to, x, y } => {
                format!("line {} {} {}", dir(*to), lp(x.clone()), lp(y.clone()))
            }
            C::HLine { to, x } => format!("hline {} {}", dir(*to), lp(x.clone())),
            C::VLine { to, y } => format!("vline {} {}", dir(*to), lp(y.clone())),
            C::Curve { to, x, y, controls } => {
                let cs = controls
                    .iter()
                    .map(shape_control)
                    .collect::<Vec<_>>()
                    .join(" / ");
                format!(
                    "curve {} {} {} with {cs}",
                    dir(*to),
                    lp(x.clone()),
                    lp(y.clone())
                )
            }
            C::Smooth { to, x, y, control } => {
                let with = control
                    .as_ref()
                    .map(|c| format!(" with {}", shape_control(c)))
                    .unwrap_or_default();
                format!(
                    "smooth {} {} {}{with}",
                    dir(*to),
                    lp(x.clone()),
                    lp(y.clone())
                )
            }
            C::Arc {
                to,
                x,
                y,
                rx,
                ry,
                clockwise,
                large,
                rotate,
            } => {
                let r = if rx == ry {
                    lp(rx.clone())
                } else {
                    format!("{} {}", lp(rx.clone()), lp(ry.clone()))
                };
                let mut s = format!(
                    "arc {} {} {} of {r}",
                    dir(*to),
                    lp(x.clone()),
                    lp(y.clone())
                );
                if *clockwise {
                    s.push_str(" cw")
                }
                if *large {
                    s.push_str(" large")
                }
                if *rotate != 0.0 {
                    s.push_str(&format!(" rotate {}deg", scalar(*rotate)));
                }
                s
            }
            C::Close => "close".into(),
        });
    }
    format!("shape({})", parts.join(", "))
}

pub(super) fn clip(s: &ComputedStyle) -> String {
    let Some(clip) = &s.clip_path else {
        return "none".into();
    };
    let bounds = match clip.geometry_box {
        GeometryBox::BorderBox => "border-box",
        GeometryBox::ContentBox => "content-box",
        GeometryBox::PaddingBox => "padding-box",
        GeometryBox::MarginBox => "margin-box",
    };
    let Some(shape) = &clip.shape else {
        return bounds.into();
    };
    let at = |x: &crate::LengthPercentage, y: &crate::LengthPercentage| {
        format!("at {} {}", lp(x.clone()), lp(y.clone()))
    };
    let value = match shape {
        BasicShape::Circle { radius, x, y } => {
            format!("circle({} {})", shape_radius(radius), at(x, y))
        }
        BasicShape::Ellipse { rx, ry, x, y } => format!(
            "ellipse({} {} {})",
            shape_radius(rx),
            shape_radius(ry),
            at(x, y)
        ),
        BasicShape::Inset {
            top,
            right,
            bottom,
            left,
            radius,
        } => {
            let edges = quad([top, right, bottom, left].map(|p| lp(p.clone())));
            let round = radii(radius, None);
            if round == "0px" {
                format!("inset({edges})")
            } else {
                format!("inset({edges} round {round})")
            }
        }
        BasicShape::Polygon { evenodd, points } => {
            let list = points
                .iter()
                .map(|(x, y)| format!("{} {}", lp(x.clone()), lp(y.clone())))
                .collect::<Vec<_>>()
                .join(", ");
            format!("polygon({}{list})", if *evenodd { "evenodd, " } else { "" })
        }
        BasicShape::Shape {
            evenodd,
            from,
            commands,
        } => shape_function(*evenodd, from, commands),
    };
    if bounds == "border-box" {
        value
    } else {
        format!("{value} {bounds}")
    }
}

pub(super) fn mask_border_source(s: &ComputedStyle) -> String {
    if let Some(set) = &s.mask_border.source_set {
        return image_set(set);
    }
    if let Some(u) = &s.mask_border.source_url {
        return url(u);
    }
    s.mask_border
        .source
        .as_ref()
        .map(gradient)
        .unwrap_or_else(|| "none".into())
}
pub(super) fn mask_border_slice(s: &ComputedStyle) -> String {
    let image = &s.mask_border;
    let mut value = quad(image.slice.map(|x| match x {
        BorderImageSlice::Number(v) => scalar(v),
        BorderImageSlice::Percent(v) => percent(v),
    }));
    if image.fill {
        value.push_str(" fill")
    }
    value
}
pub(super) fn mask_border_width(s: &ComputedStyle) -> String {
    quad(s.mask_border.width.each_ref().map(|x| match x {
        BorderImageWidth::Number(v) => scalar(*v),
        BorderImageWidth::Length(v) => lp(v.clone()),
        BorderImageWidth::Auto => "auto".into(),
    }))
}
pub(super) fn mask_border_outset(s: &ComputedStyle) -> String {
    quad(s.mask_border.outset.map(|x| match x {
        BorderImageOutset::Number(v) => scalar(v),
        BorderImageOutset::Px(v) => px(v),
    }))
}
pub(super) fn mask_border_repeat(s: &ComputedStyle) -> String {
    let [x, y] = s.mask_border.repeat.map(|v| match v {
        BorderImageRepeat::Stretch => "stretch",
        BorderImageRepeat::Repeat => "repeat",
        BorderImageRepeat::Round => "round",
        BorderImageRepeat::Space => "space",
    });
    pair(x.into(), y.into())
}
pub(super) fn mask_border_mode(s: &ComputedStyle) -> String {
    match s.mask_border.mode {
        crate::MaskBorderMode::Alpha => "alpha",
        crate::MaskBorderMode::Luminance => "luminance",
    }
    .into()
}
pub(super) fn mask_border_all(s: &ComputedStyle) -> String {
    format!(
        "{} {} / {} / {} {} {}",
        mask_border_source(s),
        mask_border_slice(s),
        mask_border_width(s),
        mask_border_outset(s),
        mask_border_repeat(s),
        mask_border_mode(s)
    )
}
pub(super) fn border_source(s: &ComputedStyle) -> String {
    if let Some(set) = &s.border_image.source_set {
        return image_set(set);
    }
    if let Some(u) = &s.border_image.source_url {
        return url(u);
    }
    s.border_image
        .source
        .as_ref()
        .map(gradient)
        .unwrap_or_else(|| "none".into())
}

pub(super) fn shape_outside(s: &ComputedStyle) -> String {
    let Some(shape) = &s.shape_outside else {
        return "none".into();
    };
    if let Some(image) = &shape.image {
        return match image {
            crate::ShapeOutsideImage::Gradient(g) => gradient(g),
            crate::ShapeOutsideImage::Url(u) => url(u),
        };
    }
    let bounds = match shape.reference_box {
        GeometryBox::BorderBox => "border-box",
        GeometryBox::ContentBox => "content-box",
        GeometryBox::PaddingBox => "padding-box",
        GeometryBox::MarginBox => "margin-box",
    };
    let Some(basic) = &shape.shape else {
        return bounds.into();
    };
    let at = |x: &crate::LengthPercentage, y: &crate::LengthPercentage| {
        format!("at {} {}", lp(x.clone()), lp(y.clone()))
    };
    let value = match basic {
        BasicShape::Circle { radius, x, y } => {
            format!("circle({} {})", shape_radius(radius), at(x, y))
        }
        BasicShape::Ellipse { rx, ry, x, y } => format!(
            "ellipse({} {} {})",
            shape_radius(rx),
            shape_radius(ry),
            at(x, y)
        ),
        BasicShape::Inset {
            top,
            right,
            bottom,
            left,
            radius,
        } => {
            let edges = quad([top, right, bottom, left].map(|p| lp(p.clone())));
            let round = radii(radius, None);
            if round == "0px" {
                format!("inset({edges})")
            } else {
                format!("inset({edges} round {round})")
            }
        }
        BasicShape::Polygon { evenodd, points } => {
            let list = points
                .iter()
                .map(|(x, y)| format!("{} {}", lp(x.clone()), lp(y.clone())))
                .collect::<Vec<_>>()
                .join(", ");
            format!("polygon({}{list})", if *evenodd { "evenodd, " } else { "" })
        }
        BasicShape::Shape {
            evenodd,
            from,
            commands,
        } => shape_function(*evenodd, from, commands),
    };
    if bounds == "margin-box" {
        value
    } else {
        format!("{value} {bounds}")
    }
}
pub(super) fn border_slice(s: &ComputedStyle) -> String {
    let image = &s.border_image;
    let mut value = quad(image.slice.map(|x| match x {
        BorderImageSlice::Number(v) => scalar(v),
        BorderImageSlice::Percent(v) => percent(v),
    }));
    if image.fill {
        value.push_str(" fill")
    }
    value
}
pub(super) fn border_width(s: &ComputedStyle) -> String {
    quad(s.border_image.width.each_ref().map(|x| match x {
        BorderImageWidth::Number(v) => scalar(*v),
        BorderImageWidth::Length(v) => lp(v.clone()),
        BorderImageWidth::Auto => "auto".into(),
    }))
}
pub(super) fn border_outset(s: &ComputedStyle) -> String {
    quad(s.border_image.outset.map(|x| match x {
        BorderImageOutset::Number(v) => scalar(v),
        BorderImageOutset::Px(v) => px(v),
    }))
}
pub(super) fn border_repeat(s: &ComputedStyle) -> String {
    let [x, y] = s.border_image.repeat.map(|v| match v {
        BorderImageRepeat::Stretch => "stretch",
        BorderImageRepeat::Repeat => "repeat",
        BorderImageRepeat::Round => "round",
        BorderImageRepeat::Space => "space",
    });
    pair(x.into(), y.into())
}
