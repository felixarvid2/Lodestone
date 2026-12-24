//! `mask-image`, `mask-mode`, `mask-repeat`, `mask-position`, `mask-size`, `mask-origin`,
//! `mask-clip`, `mask-composite` and the `mask` shorthand (CSS Masking 1 §6.1 to §6.7).
//!
//! Every property is a comma-separated list with one entry per mask layer, at most
//! [`crate::MAX_BACKGROUND_LAYERS`], parsed with the background layer code (positions, sizes,
//! repeat styles and boxes mean the same). A `mask-image` layer is `none`, a gradient, an `image-set()` or a
//! `url()` (an image; no SVG `<mask>` reference). `image()`, `cross-fade()` and
//! the like make the declaration invalid. The SVG boxes (`fill-box`, `stroke-box`, `view-box`)
//! and `margin-box` are invalid for `mask-origin` and `mask-clip`. The `mask-border-*`
//! properties and `mask-type` are not supported; the `mask` shorthand therefore does not reset
//! them. The `-webkit-mask-*` aliases are not supported.

use crate::background::{
    self, SpecBgSize, SpecDim, box_keyword, ident_lc, layers_of, parse_repeat_layer,
    parse_size_layer, repeat_style, size_end, url_at,
};
use crate::border_image::SpecSource;
use crate::gradient::{
    SpecAxis, SpecPoint, is_gradient_function, parse_gradient_call, parse_position,
};
use crate::tokenizer::Token;
use crate::{BackgroundBox, BackgroundRepeat, BackgroundRepeatStyle, MaskComposite, MaskMode};

fn keyword_list<T: Copy>(toks: &[Token], pick: fn(&str) -> Option<T>) -> Option<Vec<T>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => pick(&ident_lc(t)?),
            _ => None,
        })
        .collect()
}

fn mode_keyword(s: &str) -> Option<MaskMode> {
    Some(match s {
        "alpha" => MaskMode::Alpha,
        "luminance" => MaskMode::Luminance,
        "match-source" => MaskMode::MatchSource,
        _ => return None,
    })
}

fn composite_keyword(s: &str) -> Option<MaskComposite> {
    Some(match s {
        "add" => MaskComposite::Add,
        "subtract" => MaskComposite::Subtract,
        "intersect" => MaskComposite::Intersect,
        "exclude" => MaskComposite::Exclude,
        _ => return None,
    })
}

pub(crate) fn parse_mode(toks: &[Token]) -> Option<Vec<MaskMode>> {
    keyword_list(toks, mode_keyword)
}

pub(crate) fn parse_composite(toks: &[Token]) -> Option<Vec<MaskComposite>> {
    keyword_list(toks, composite_keyword)
}

/// Translates the operators of `-webkit-mask-composite` to those of `mask-composite`.
pub(crate) fn standard_composite(toks: &mut [Token]) {
    for t in toks {
        let Token::Ident(k) = t else { continue };
        *k = match k.to_ascii_lowercase().as_str() {
            "source-over" => "add",
            "source-in" => "intersect",
            "source-out" => "subtract",
            "xor" => "exclude",
            _ => continue,
        }
        .into();
    }
}

/// `mask-clip`: a box, or `no-clip` (`None`).
pub(crate) fn parse_clip(toks: &[Token]) -> Option<Vec<Option<BackgroundBox>>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] if ident_lc(t).as_deref() == Some("no-clip") => Some(None),
            [t] => mask_box(t).map(Some),
            _ => None,
        })
        .collect()
}

/// A box of a mask layer. An element with a CSS box has no SVG boxes: `fill-box` is its content
/// box, `stroke-box` and `view-box` its border box (CSS Masking 1 §7.6).
fn mask_box(t: &Token) -> Option<BackgroundBox> {
    Some(match ident_lc(t)?.as_str() {
        "fill-box" => BackgroundBox::ContentBox,
        "stroke-box" | "view-box" => BackgroundBox::BorderBox,
        _ => return box_keyword(t),
    })
}

/// `mask-origin`: a list of boxes.
pub(crate) fn parse_origin(toks: &[Token]) -> Option<Vec<BackgroundBox>> {
    layers_of(toks)?
        .into_iter()
        .map(|l| match l {
            [t] => mask_box(t),
            _ => None,
        })
        .collect()
}

/// Masks and both border shorthands share the image source grammar.
pub(crate) fn parse_image(toks: &[Token]) -> Option<Vec<Option<SpecSource>>> {
    layers_of(toks)?
        .into_iter()
        .map(crate::border_image::parse_source)
        .collect()
}

/// `mask-position`.
pub(crate) fn parse_position_list(toks: &[Token]) -> Option<Vec<SpecPoint>> {
    background::parse_position_list(toks)
}

/// One layer of the `mask` shorthand.
pub(crate) struct Layer {
    pub(crate) image: Option<SpecSource>,
    pub(crate) position: SpecPoint,
    pub(crate) size: SpecBgSize,
    pub(crate) repeat: BackgroundRepeat,
    pub(crate) origin: BackgroundBox,
    pub(crate) clip: Option<BackgroundBox>,
    pub(crate) mode: MaskMode,
    pub(crate) composite: MaskComposite,
}

/// `<mask-layer>` parts in any order, each at most once: `none`, a gradient or a `url()`,
/// `<position> [ / <size> ]?`, `<repeat-style>`, one or two boxes (one sets origin and clip, two
/// set origin then clip) or `no-clip` (which sets the clip only), a compositing operator and a
/// mode.
fn parse_layer(toks: &[Token]) -> Option<Layer> {
    let mut image: Option<Option<SpecSource>> = None;
    let mut position: Option<SpecPoint> = None;
    let mut size: Option<SpecBgSize> = None;
    let mut repeat: Option<BackgroundRepeat> = None;
    let mut boxes: Vec<BackgroundBox> = Vec::new();
    let mut no_clip = false;
    let mut mode: Option<MaskMode> = None;
    let mut composite: Option<MaskComposite> = None;
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let word = ident_lc(t);
        match t {
            Token::Function(name) if crate::image_set::is_image_set_function(name) => {
                if image.is_some() {
                    return None;
                }
                let (set, end) = crate::image_set::parse_image_set_call(toks, i)?;
                image = Some(Some(SpecSource::Set(std::sync::Arc::new(set))));
                i = end;
            }
            Token::Function(name) if is_gradient_function(name) => {
                if image.is_some() {
                    return None;
                }
                let (g, end) = parse_gradient_call(toks, i)?;
                image = Some(Some(SpecSource::Gradient(g)));
                i = end;
            }
            Token::Function(_) | Token::Url(_) if url_at(toks, i).is_some() => {
                if image.is_some() {
                    return None;
                }
                let (u, end) = url_at(toks, i)?;
                image = Some(Some(SpecSource::Url(u)));
                i = end;
            }
            _ if word.as_deref() == Some("none") => {
                if image.is_some() {
                    return None;
                }
                image = Some(None);
                i += 1;
            }
            _ if word.as_deref() == Some("no-clip") => {
                if no_clip || !boxes.is_empty() {
                    return None;
                }
                no_clip = true;
                i += 1;
            }
            _ if word.as_deref().and_then(mode_keyword).is_some() => {
                if mode.is_some() {
                    return None;
                }
                mode = word.as_deref().and_then(mode_keyword);
                i += 1;
            }
            _ if word.as_deref().and_then(composite_keyword).is_some() => {
                if composite.is_some() {
                    return None;
                }
                composite = word.as_deref().and_then(composite_keyword);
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
                let two = matches!(
                    word.as_deref(),
                    Some("repeat" | "no-repeat" | "space" | "round")
                ) && toks.get(i + 1).is_some_and(|n| repeat_style(n).is_some());
                let end = i + 1 + usize::from(two);
                repeat = Some(parse_repeat_layer(&toks[i..end])?);
                i = end;
            }
            _ if mask_box(t).is_some() => {
                if boxes.len() == 2 || no_clip {
                    return None;
                }
                boxes.extend(mask_box(t));
                i += 1;
            }
            _ if background::position_end(toks, i) > i => {
                if position.is_some() {
                    return None;
                }
                let end = background::position_end(toks, i);
                position = Some(parse_position(&toks[i..end])?);
                i = end;
                if matches!(toks.get(i), Some(Token::Delim('/'))) {
                    let end = size_end(toks, i + 1);
                    size = Some(parse_size_layer(&toks[i + 1..end])?);
                    i = end;
                }
            }
            // Other functions and unknown words.
            _ => return None,
        }
    }
    let (origin, clip) = match (boxes.as_slice(), no_clip) {
        ([], false) => (BackgroundBox::BorderBox, Some(BackgroundBox::BorderBox)),
        ([], true) => (BackgroundBox::BorderBox, None),
        ([b], _) => (*b, Some(*b)),
        ([o, c], _) => (*o, Some(*c)),
        _ => return None,
    };
    let zero = SpecAxis {
        percent: 0.0,
        len: None,
        lin: None,
        math: None,
    };
    Some(Layer {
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
        mode: mode.unwrap_or(MaskMode::MatchSource),
        composite: composite.unwrap_or(MaskComposite::Add),
    })
}

/// `mask` (CSS Masking 1 §6.7): a comma-separated list of layers. Longhands not given reset to
/// their initial values.
pub(crate) fn parse_shorthand(toks: &[Token]) -> Option<Vec<Layer>> {
    layers_of(toks)?.into_iter().map(parse_layer).collect()
}
