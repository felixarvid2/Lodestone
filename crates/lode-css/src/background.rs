//! `background-size`, `-position`, `-repeat`, `-origin`, `-clip` and the `background`
//! shorthand (CSS Backgrounds 3 §3).
//!
//! Tokens are whitespace-free. Every property is a comma-separated list with one entry per
//! layer, at most [`MAX_BACKGROUND_LAYERS`]. Sizes and positions share the bounded linear math parser.

use std::sync::Arc;

use crate::calc::SCalc;
use crate::cascade::{Resolved, resolve_calc};
use crate::gradient::{
    Side, SpecAxis, SpecGradient, SpecPoint, SpecPos, is_gradient_function, parse_gradient_call,
    parse_pos, parse_position, position_keyword, split_commas,
};
use crate::tokenizer::Token;
use crate::values::{ColorValue, Ctx, Length, Lp, finite, parse_color, parse_lp};
use crate::{
    BackgroundAttachment, BackgroundBox, BackgroundRepeat, BackgroundRepeatStyle, BackgroundSize,
    BackgroundSizeDim, BlendMode, MAX_BACKGROUND_LAYERS,
};

/// One dimension of a specified `background-size`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecDim {
    Auto,
    Len(Length),
    Percent(f32),
    Math(Arc<SCalc>),
}

/// A specified `background-size` layer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecBgSize {
    Cover,
    Contain,
    Dims(SpecDim, SpecDim),
}

impl SpecBgSize {
    pub(crate) fn compute(&self, ctx: &Ctx) -> BackgroundSize {
        let dim = |d: &SpecDim| match d {
            SpecDim::Auto => BackgroundSizeDim::Auto,
            SpecDim::Len(l) => BackgroundSizeDim::Px(finite(l.resolve(ctx)).max(0.0)),
            SpecDim::Percent(p) => BackgroundSizeDim::Percent(*p),
            SpecDim::Math(c) => match resolve_calc(c, ctx) {
                Resolved::Px(x) => BackgroundSizeDim::Px(x.max(0.0)),
                Resolved::Percent(p) => BackgroundSizeDim::Percent(p.max(0.0)),
                Resolved::Calc(c) if c.is_linear() => {
                    BackgroundSizeDim::Calc(c.value.percent, c.value.px)
                }
                Resolved::Calc(c) => BackgroundSizeDim::Math(Arc::new(c)),
            },
        };
        match self {
            SpecBgSize::Cover => BackgroundSize::Cover,
            SpecBgSize::Contain => BackgroundSize::Contain,
            SpecBgSize::Dims(w, h) => BackgroundSize::Dims(dim(w), dim(h)),
        }
    }
}

pub(crate) fn ident_lc(t: &Token) -> Option<String> {
    match t {
        Token::Ident(s) => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

/// `auto | <length-percentage [0,∞)>`.
pub(crate) fn parse_dim(t: &Token) -> Option<SpecDim> {
    if ident_lc(t).as_deref() == Some("auto") {
        return Some(SpecDim::Auto);
    }
    match parse_pos(t)? {
        SpecPos::Len(l) => {
            let negative = matches!(l, Length::Px(v) | Length::Em(v) | Length::Rem(v)
                | Length::Ch(v) | Length::Ex(v) | Length::Lh(v) | Length::Rlh(v) | Length::Vw(v) | Length::Vh(v)
                | Length::Vmin(v) | Length::Vmax(v) | Length::Cqw(v) | Length::Cqh(v)
| Length::Cqi(v)
| Length::Cqb(v)
                | Length::Cqmin(v) | Length::Cqmax(v) if v < 0.0);
            (!negative).then_some(SpecDim::Len(l))
        }
        SpecPos::Percent(p) => (p >= 0.0).then_some(SpecDim::Percent(p)),
    }
}

/// One layer of `background-size`: `cover | contain | <dim>{1,2}`.
pub(crate) fn parse_size_layer(toks: &[Token]) -> Option<SpecBgSize> {
    let dim = |part: &[Token]| match part {
        [t] => parse_dim(t),
        [Token::Function(_), ..] => match parse_lp(part, false)? {
            Lp::Calc(c) => Some(SpecDim::Math(c)),
            Lp::Len(l) => Some(SpecDim::Len(l)),
            Lp::Percent(p) => Some(SpecDim::Percent(p)),
        },
        _ => None,
    };
    match crate::values::components(toks)?.as_slice() {
        [[t]] if ident_lc(t).as_deref() == Some("cover") => Some(SpecBgSize::Cover),
        [[t]] if ident_lc(t).as_deref() == Some("contain") => Some(SpecBgSize::Contain),
        [a] => Some(SpecBgSize::Dims(dim(a)?, SpecDim::Auto)),
        [a, b] => Some(SpecBgSize::Dims(dim(a)?, dim(b)?)),
        _ => None,
    }
}

pub(crate) fn layers_of(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let layers = split_commas(toks);
    (layers.len() <= MAX_BACKGROUND_LAYERS && layers.iter().all(|l| !l.is_empty()))
        .then_some(layers)
}

pub(crate) fn parse_size(toks: &[Token]) -> Option<Vec<SpecBgSize>> {
    layers_of(toks)?.into_iter().map(parse_size_layer).collect()
}

pub(crate) fn repeat_style(t: &Token) -> Option<BackgroundRepeatStyle> {
    Some(match ident_lc(t)?.as_str() {
        "repeat" => BackgroundRepeatStyle::Repeat,
        "no-repeat" => BackgroundRepeatStyle::NoRepeat,
        "space" => BackgroundRepeatStyle::Space,
        "round" => BackgroundRepeatStyle::Round,
        _ => return None,
    })
}

pub(crate) fn parse_repeat_layer(toks: &[Token]) -> Option<BackgroundRepeat> {
    use BackgroundRepeatStyle::{NoRepeat, Repeat};
    match toks {
        [t] => match ident_lc(t).as_deref() {
            Some("repeat-x") => Some(BackgroundRepeat {
                x: Repeat,
                y: NoRepeat,
            }),
            Some("repeat-y") => Some(BackgroundRepeat {
                x: NoRepeat,
                y: Repeat,
            }),
            _ => {
                let s = repeat_style(t)?;
                Some(BackgroundRepeat { x: s, y: s })
            }
        },
        [a, b] => Some(BackgroundRepeat {
            x: repeat_style(a)?,
            y: repeat_style(b)?,
        }),
        _ => None,
    }
}

pub(crate) fn parse_repeat(toks: &[Token]) -> Option<Vec<BackgroundRepeat>> {
    layers_of(toks)?
        .into_iter()
        .map(parse_repeat_layer)
        .collect()
}

pub(crate) fn box_keyword(t: &Token) -> Option<BackgroundBox> {
    Some(match ident_lc(t)?.as_str() {
        "border-box" => BackgroundBox::BorderBox,
        "padding-box" => BackgroundBox::PaddingBox,
        "content-box" => BackgroundBox::ContentBox,
        _ => return None,
    })
}

/// A `<bg-clip>` keyword: a box or `text` (CSS Backgrounds 4 §3.8).
pub(crate) fn clip_keyword(t: &Token) -> Option<BackgroundBox> {
    match ident_lc(t)?.as_str() {
        "text" => Some(BackgroundBox::Text),
        _ => box_keyword(t),
    }
}

/// `background-clip`: `[<visual-box> | border-area | text]#` (`border-area` is not supported).
pub(crate) fn parse_clip(toks: &[Token]) -> Option<Vec<BackgroundBox>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => clip_keyword(t),
            _ => None,
        })
        .collect()
}

/// `background-origin`.
pub(crate) fn parse_box(toks: &[Token]) -> Option<Vec<BackgroundBox>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => box_keyword(t),
            _ => None,
        })
        .collect()
}

pub(crate) fn attachment_keyword(t: &Token) -> Option<BackgroundAttachment> {
    Some(match ident_lc(t)?.as_str() {
        "scroll" => BackgroundAttachment::Scroll,
        "fixed" => BackgroundAttachment::Fixed,
        "local" => BackgroundAttachment::Local,
        _ => return None,
    })
}

/// `background-attachment`: `[scroll | fixed | local]#`.
pub(crate) fn parse_attachment(toks: &[Token]) -> Option<Vec<BackgroundAttachment>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => attachment_keyword(t),
            _ => None,
        })
        .collect()
}

/// `background-blend-mode`: `[<blend-mode>]#` (Compositing and Blending 1 §7.1).
pub(crate) fn parse_blend_modes(toks: &[Token]) -> Option<Vec<BlendMode>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => BlendMode::from_keyword(&ident_lc(t)?),
            _ => None,
        })
        .collect()
}

/// `background-position`: the full `<position>` syntax per layer.
pub(crate) fn parse_position_list(toks: &[Token]) -> Option<Vec<SpecPoint>> {
    layers_of(toks)?.into_iter().map(parse_position).collect()
}

/// `background-position-x` (`horizontal == true`) or `-y`: a keyword of that axis or
/// `center`, a length or percentage, or an edge keyword with an offset (`right 10px`).
pub(crate) fn parse_position_axis(toks: &[Token], horizontal: bool) -> Option<Vec<SpecAxis>> {
    let own = if horizontal { Side::X } else { Side::Y };
    layers_of(toks)?
        .into_iter()
        .map(|l| {
            let count = crate::values::components(l)?.len();
            if count > 2 {
                return None;
            }
            // Keywords of the other axis do not belong here.
            if l.iter()
                .any(|t| position_keyword(t).is_some_and(|(s, _)| s != own && s != Side::Either))
            {
                return None;
            }
            // Pad to a two-axis position: the other axis is `center`.
            let center = Token::Ident("center".into());
            let mut padded: Vec<Token> = Vec::new();
            if horizontal {
                padded.extend_from_slice(l);
                if count == 2 {
                    padded.push(center);
                }
            } else {
                padded.push(center);
                padded.extend_from_slice(l);
            }
            let p = parse_position(&padded)?;
            Some(if horizontal { p.x } else { p.y })
        })
        .collect()
}

/// A specified `background-image` layer that is not `none`: a gradient, a `url()` or an
/// `image-set()`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecImg {
    Gradient(SpecGradient),
    /// The URL as written (escapes resolved, not resolved against a base).
    Url(String),
    /// An `image-set()` (options with no chosen option yet).
    Set(crate::ImageSet),
}

/// A `url()` at `toks[i]`: the unquoted `url(a.png)` token, or `url(` + one string + `)`.
/// Returns the URL and the index after it. `url()` with modifiers (`url("a" x)`) or a bad url is
/// `None` (the declaration is invalid). An empty URL is one that never loads (CSS Values 4
/// §4.5.1); `@supports (mask: url())` is a common question.
pub(crate) fn url_at(toks: &[Token], i: usize) -> Option<(String, usize)> {
    let (url, end) = match toks.get(i)? {
        Token::Url(u) => (u.clone(), i + 1),
        Token::Function(name) if name.eq_ignore_ascii_case("url") => {
            let (end, closed) = crate::parser::skip_block(toks, i);
            let inner = &toks[i + 1..if closed { end - 1 } else { end }];
            match inner {
                [Token::String(u)] => (u.clone(), end),
                _ => return None,
            }
        }
        _ => return None,
    };
    (url.len() <= MAX_URL_LEN).then_some((url, end))
}

/// Longest `url()` (bytes) that is kept; a longer one makes the declaration invalid.
pub(crate) const MAX_URL_LEN: usize = 8192;

/// `background-image`: `[none | <gradient> | <url> | <image-set()>]#`. `none` layers are
/// `None`.
pub(crate) fn parse_bg_image(toks: &[Token]) -> Option<Vec<Option<SpecImg>>> {
    let layers = layers_of(toks)?;
    let mut out = Vec::with_capacity(layers.len());
    for layer in layers {
        if let Some((set, end)) = crate::image_set::parse_image_set_call(layer, 0) {
            if end != layer.len() {
                return None;
            }
            out.push(Some(SpecImg::Set(set)));
            continue;
        }
        if let Some((u, end)) = url_at(layer, 0) {
            if end != layer.len() {
                return None;
            }
            out.push(Some(SpecImg::Url(u)));
            continue;
        }
        let mut one = crate::gradient::parse_background_image(layer)?;
        if one.len() != 1 {
            return None;
        }
        out.push(one.pop()?.map(SpecImg::Gradient));
    }
    Some(out)
}

/// One layer of the `background` shorthand.
pub(crate) struct Layer {
    pub(crate) image: Option<SpecImg>,
    pub(crate) position: SpecPoint,
    pub(crate) size: SpecBgSize,
    pub(crate) repeat: BackgroundRepeat,
    pub(crate) origin: BackgroundBox,
    pub(crate) clip: BackgroundBox,
    pub(crate) attachment: BackgroundAttachment,
}

/// The parsed `background` shorthand: the colour and one [`Layer`] per comma-separated layer.
pub(crate) struct Shorthand {
    pub(crate) color: ColorValue,
    pub(crate) layers: Vec<Layer>,
}

/// Consume at most two complete values after the slash. Leave a following
/// colour or image function for the rest of the shorthand.
pub(crate) fn size_end(toks: &[Token], mut i: usize) -> usize {
    for _ in 0..2 {
        let Some(t) = toks.get(i) else { break };
        if matches!(t, Token::Function(_)) {
            let (end, closed) = crate::parser::skip_block(toks, i);
            if !closed || parse_size_layer(&toks[i..end]).is_none() {
                break;
            }
            i = end;
        } else if parse_dim(t).is_some()
            || matches!(ident_lc(t).as_deref(), Some("cover" | "contain"))
        {
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// The index after the `<position>` at `toks[i]`: up to four values, of which each can be a math
/// function. `i` when none is there.
pub(crate) fn position_end(toks: &[Token], mut i: usize) -> usize {
    for _ in 0..4 {
        let Some(t) = toks.get(i) else { break };
        let end = match t {
            Token::Function(_) => crate::parser::skip_block(toks, i).0,
            _ => i + 1,
        };
        if position_keyword(t).is_none() && parse_position(&toks[i..end]).is_none() {
            break;
        }
        i = end;
    }
    i
}

/// `<bg-layer>` parts in any order: an image (`none`, a gradient or a `url()`), `<position> [ / <size> ]?`, `<repeat-style>`, an attachment keyword and
/// one or two box keywords (one sets origin and clip, two set origin then clip). The final
/// layer may also carry the colour. Each part at most once.
fn parse_layer(toks: &[Token], want_color: bool) -> Option<(Layer, Option<ColorValue>)> {
    let mut image: Option<Option<SpecImg>> = None;
    let mut position: Option<SpecPoint> = None;
    let mut size: Option<SpecBgSize> = None;
    let mut repeat: Option<BackgroundRepeat> = None;
    let mut attachment: Option<BackgroundAttachment> = None;
    let mut boxes: Vec<BackgroundBox> = Vec::new();
    let mut color: Option<ColorValue> = None;
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let word = ident_lc(t);
        match t {
            Token::Function(name) if is_gradient_function(name) => {
                if image.is_some() {
                    return None;
                }
                let (g, end) = parse_gradient_call(toks, i)?;
                image = Some(Some(SpecImg::Gradient(g)));
                i = end;
            }
            Token::Function(name) if crate::image_set::is_image_set_function(name) => {
                if image.is_some() {
                    return None;
                }
                let (s, end) = crate::image_set::parse_image_set_call(toks, i)?;
                image = Some(Some(SpecImg::Set(s)));
                i = end;
            }
            Token::Function(_) | Token::Url(_) if url_at(toks, i).is_some() => {
                if image.is_some() {
                    return None;
                }
                let (u, end) = url_at(toks, i)?;
                image = Some(Some(SpecImg::Url(u)));
                i = end;
            }
            _ if word.as_deref() == Some("none") => {
                if image.is_some() {
                    return None;
                }
                image = Some(None);
                i += 1;
            }
            _ if attachment_keyword(t).is_some() => {
                if attachment.is_some() {
                    return None;
                }
                attachment = attachment_keyword(t);
                i += 1;
            }
            _ if matches!(
                word.as_deref(),
                Some("repeat-x" | "repeat-y" | "repeat" | "no-repeat" | "space" | "round")
            ) =>
            {
                if repeat.is_some() {
                    return None;
                }
                // A second `<repeat-style>` directly after the first belongs to it.
                let two = matches!(
                    word.as_deref(),
                    Some("repeat" | "no-repeat" | "space" | "round")
                ) && toks.get(i + 1).is_some_and(|n| repeat_style(n).is_some());
                let end = i + 1 + usize::from(two);
                repeat = Some(parse_repeat_layer(&toks[i..end])?);
                i = end;
            }
            _ if clip_keyword(t).is_some() => {
                // `text` is only a clip, so only the last box may be `text`.
                if boxes.len() == 2 || boxes.contains(&BackgroundBox::Text) {
                    return None;
                }
                boxes.extend(clip_keyword(t));
                i += 1;
            }
            _ if position_end(toks, i) > i => {
                // `<position>` is up to four consecutive values.
                if position.is_some() {
                    return None;
                }
                let end = position_end(toks, i);
                position = Some(parse_position(&toks[i..end])?);
                i = end;
                if matches!(toks.get(i), Some(Token::Delim('/'))) {
                    let end = size_end(toks, i + 1);
                    size = Some(parse_size_layer(&toks[i + 1..end])?);
                    i = end;
                }
            }
            _ => {
                if !want_color || color.is_some() {
                    return None;
                }
                let (c, n) = parse_color(&toks[i..])?;
                color = Some(c);
                i += n;
            }
        }
    }
    let (origin, clip) = match boxes[..] {
        [] => (BackgroundBox::PaddingBox, BackgroundBox::BorderBox),
        // A lone `text` is the clip; the origin keeps its initial value.
        [BackgroundBox::Text] => (BackgroundBox::PaddingBox, BackgroundBox::Text),
        [b] => (b, b),
        [o, c] => (o, c),
        _ => return None,
    };
    let zero = SpecAxis {
        percent: 0.0,
        len: None,
        lin: None,
        math: None,
    };
    Some((
        Layer {
            image: image.flatten(),
            position: position.unwrap_or(SpecPoint {
                x: zero.clone(),
                y: zero,
            }),
            size: size.unwrap_or(SpecBgSize::Dims(SpecDim::Auto, SpecDim::Auto)),
            repeat: repeat.unwrap_or(BackgroundRepeat {
                x: BackgroundRepeatStyle::Repeat,
                y: BackgroundRepeatStyle::Repeat,
            }),
            origin,
            clip,
            attachment: attachment.unwrap_or(BackgroundAttachment::Scroll),
        },
        color,
    ))
}

/// `background` (CSS Backgrounds 3 §2.10): a comma-separated list of layers; only the last
/// may have a colour. Longhands not given reset to their initial values.
pub(crate) fn parse_shorthand(toks: &[Token]) -> Option<Shorthand> {
    let layers = layers_of(toks)?;
    let count = layers.len();
    let mut out = Vec::with_capacity(count);
    let mut color = ColorValue::Color(crate::Color::TRANSPARENT);
    for (n, l) in layers.into_iter().enumerate() {
        let (layer, c) = parse_layer(l, n + 1 == count)?;
        if let Some(c) = c {
            color = c;
        }
        out.push(layer);
    }
    Some(Shorthand { color, layers: out })
}
