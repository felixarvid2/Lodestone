//! `image-set()` (CSS Images 4 §3.3): a list of image candidates, each a URL with a
//! resolution and an optional `type()`.
//!
//! Syntax: `image-set( <image-set-option># )` (and the `-webkit-image-set()` alias), where
//! `image-set-option = [ <image> | <string> ] [ <resolution> || type( <string> ) ]?`.
//! Only a `url()` or a bare string URL is a supported `<image>`; a gradient or any other
//! function makes the declaration invalid. A missing resolution is `1x`. Values with an
//! unsupported MIME type (`type()`) are kept for serialization but skipped when choosing;
//! the supported types are the formats the engine decodes: bmp, png, jpeg, gif, webp and
//! svg+xml (parameters of the MIME type are ignored).
//!
//! The option chosen for a device pixel ratio is the one with the smallest resolution at
//! least the ratio (within 1e-6), or the largest when none is; among options with the same
//! resolution the first wins. Limits: at most [`MAX_IMAGE_SET_OPTIONS`] options, URLs of at
//! most [`crate::background::MAX_URL_LEN`] bytes and type strings of at most
//! [`MAX_IMAGE_SET_TYPE_BYTES`] bytes; a longer list or string makes the declaration
//! invalid. A resolution must be a finite positive `<dimension>` in `dppx`/`x`, `dpi` or
//! `dpcm`; a math function is evaluated and range-checked too (NaN, zero, negative or an
//! infinity makes the declaration invalid).

use std::sync::Arc;

use crate::background::{MAX_URL_LEN, url_at};
use crate::parser::skip_block;
use crate::tokenizer::Token;

/// Most options of one `image-set()`.
pub const MAX_IMAGE_SET_OPTIONS: usize = 64;
/// Longest `type()` string of one `image-set()` option, in bytes.
pub const MAX_IMAGE_SET_TYPE_BYTES: usize = 256;

/// One option of a computed `image-set()`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSetOption {
    /// The URL as resolved (absolute when the sheet had a base URL).
    pub url: Arc<str>,
    /// Device pixels per CSS pixel (CSS `<resolution>` in `dppx`); positive and finite.
    pub resolution: f32,
    /// The `type()` string as written, if any.
    pub mime: Option<Arc<str>>,
}

/// A computed `image-set()` value.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSet {
    /// The options in source order, at most [`MAX_IMAGE_SET_OPTIONS`].
    pub options: Arc<[ImageSetOption]>,
    /// The option chosen for the device pixel ratio the style was computed for; `None`
    /// when no option has a supported `type()`.
    pub chosen: Option<usize>,
}

impl ImageSet {
    /// The option chosen for the device pixel ratio, if any.
    pub fn chosen(&self) -> Option<&ImageSetOption> {
        self.chosen.and_then(|i| self.options.get(i))
    }

    /// The chosen density used to scale natural image dimensions.
    pub fn density(&self) -> f32 {
        self.chosen().map_or(1., |o| o.resolution)
    }

    /// The bytes kept for this value: URL and `type()` strings, for the content budget.
    pub fn bytes(&self) -> usize {
        self.options
            .iter()
            .map(|o| o.url.len() + o.mime.as_ref().map_or(0, |m| m.len()))
            .sum()
    }
}

/// Whether `name` is the `image-set()` or `-webkit-image-set()` function.
pub(crate) fn is_image_set_function(name: &str) -> bool {
    name.eq_ignore_ascii_case("image-set") || name.eq_ignore_ascii_case("-webkit-image-set")
}

/// Whether `mime` names an image format the engine decodes (parameters ignored).
pub(crate) fn is_supported_type(mime: &str) -> bool {
    let essence = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| c.is_ascii_whitespace());
    [
        "image/bmp",
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/svg+xml",
    ]
    .iter()
    .any(|m| essence.eq_ignore_ascii_case(m))
}

/// The index of the option chosen for `dpr`, skipping options whose `type()` is not
/// supported and later options with a repeated resolution. `None` when no option is usable.
pub(crate) fn select(options: &[ImageSetOption], dpr: f32) -> Option<usize> {
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        f64::from(dpr)
    } else {
        1.0
    };
    // Keep the nearest density on each side. Strict comparisons preserve
    // source order on ties and avoid allocating and sorting on every restyle.
    let mut above: Option<(usize, f64)> = None;
    let mut below: Option<(usize, f64)> = None;
    for (i, o) in options.iter().enumerate() {
        if o.mime.as_deref().is_some_and(|m| !is_supported_type(m)) {
            continue;
        }
        let r = f64::from(o.resolution);
        if r >= dpr - 1e-6 {
            if above.is_none_or(|(_, old)| r < old) {
                above = Some((i, r));
            }
        } else if below.is_none_or(|(_, old)| r > old) {
            below = Some((i, r));
        }
    }
    above.or(below).map(|(i, _)| i)
}

/// The URL or bare-string candidate at `toks[i]` and the index after it.
fn candidate_url_at(toks: &[Token], i: usize) -> Option<(Arc<str>, usize)> {
    if let Some(Token::String(s)) = toks.get(i) {
        if s.len() > MAX_URL_LEN {
            return None;
        }
        return Some((Arc::from(s.as_str()), i + 1));
    }
    let (u, end) = url_at(toks, i)?;
    Some((Arc::from(u), end))
}

/// A `<resolution>` token in `dppx`: a finite positive dimension in `dppx`/`x`, `dpi` or
/// `dpcm`.
fn parse_resolution(t: &Token) -> Option<f32> {
    let Token::Dimension { value, unit, .. } = t else {
        return None;
    };
    if !(*value > 0.0 && value.is_finite()) {
        return None;
    }
    let per = match unit.to_ascii_lowercase().as_str() {
        "dppx" | "x" => 1.0,
        "dpi" => 1.0 / 96.0,
        "dpcm" => 2.54 / 96.0,
        _ => return None,
    };
    let r = (*value * per) as f32;
    (r.is_finite() && r > 0.0).then_some(r)
}

/// One `image-set-option`: an image URL, then an optional `<resolution>` and `type()`,
/// each at most once.
fn parse_option(toks: &[Token]) -> Option<ImageSetOption> {
    let (url, mut i) = candidate_url_at(toks, 0)?;
    let mut resolution: Option<f32> = None;
    let mut mime: Option<Arc<str>> = None;
    while i < toks.len() {
        match &toks[i] {
            t @ Token::Dimension { .. } => {
                if resolution.replace(parse_resolution(t)?).is_some() {
                    return None;
                }
                i += 1;
            }
            Token::Function(name) if crate::fold::is_math(name) => {
                let (end, closed) = skip_block(toks, i);
                if !closed {
                    return None;
                }
                let r = crate::fold::resolution(&toks[i..end])?;
                if resolution.replace(r).is_some() {
                    return None;
                }
                i = end;
            }
            Token::Function(name) if name.eq_ignore_ascii_case("type") => {
                let (end, closed) = skip_block(toks, i);
                if !closed {
                    return None;
                }
                let mut inner = toks[i + 1..end - 1]
                    .iter()
                    .filter(|t| **t != Token::Whitespace);
                let (Some(Token::String(m)), None) = (inner.next(), inner.next()) else {
                    return None;
                };
                if m.len() > MAX_IMAGE_SET_TYPE_BYTES {
                    return None;
                }
                if mime.replace(Arc::from(m.as_str())).is_some() {
                    return None;
                }
                i = end;
            }
            _ => return None,
        }
    }
    Some(ImageSetOption {
        url,
        resolution: resolution.unwrap_or(1.0),
        mime,
    })
}

/// Parses the `image-set()` / `-webkit-image-set()` call at `toks[i]` (a function token).
/// Returns the value (with no option chosen yet) and the index after the call.
pub(crate) fn parse_image_set_call(toks: &[Token], i: usize) -> Option<(ImageSet, usize)> {
    let Token::Function(name) = toks.get(i)? else {
        return None;
    };
    if !is_image_set_function(name) {
        return None;
    }
    let (end, closed) = skip_block(toks, i);
    if !closed {
        return None;
    }
    let inner = &toks[i + 1..end - 1];
    let args = crate::gradient::split_commas(inner);
    if args.is_empty() || args.len() > MAX_IMAGE_SET_OPTIONS || args.iter().any(|a| a.is_empty()) {
        return None;
    }
    let mut options = Vec::with_capacity(args.len());
    for arg in args {
        options.push(parse_option(arg)?);
    }
    Some((
        ImageSet {
            options: Arc::from(options),
            chosen: None,
        },
        end,
    ))
}

/// Parses an `image-set()` that spans exactly `toks`; `None` for anything else.
pub(crate) fn parse_image_set(toks: &[Token]) -> Option<ImageSet> {
    let (set, end) = parse_image_set_call(toks, 0)?;
    (end == toks.len()).then_some(set)
}
