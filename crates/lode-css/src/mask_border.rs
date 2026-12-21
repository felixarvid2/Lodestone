//! `mask-border-source`, `-slice`, `-width`, `-outset`, `-repeat`, `-mode` and the `mask-border`
//! shorthand (CSS Masking 1 §8), plus the `-webkit-mask-box-image` aliases.
//!
//! The image grammar is the `border-image` grammar with a mode keyword: the `border-image`
//! parser is reused (see `border_image.rs`). Omitted shorthand parts take the mask-border initial
//! values, which differ from `border-image`: `slice` is `0`, `width` is `auto` and `mode` is
//! `alpha`.

use crate::border_image::{self, SpecOutset, SpecSlice, SpecWidth};
use crate::tokenizer::Token;
use crate::{BorderImageRepeat, MaskBorderMode};

/// `mask-border-mode`: `alpha | luminance`.
pub(crate) fn parse_mode(toks: &[Token]) -> Option<MaskBorderMode> {
    match toks {
        [Token::Ident(s)] if s.eq_ignore_ascii_case("alpha") => Some(MaskBorderMode::Alpha),
        [Token::Ident(s)] if s.eq_ignore_ascii_case("luminance") => Some(MaskBorderMode::Luminance),
        _ => None,
    }
}

pub(crate) fn parse_source(toks: &[Token]) -> Option<Option<border_image::SpecSource>> {
    border_image::parse_source(toks)
}

pub(crate) fn parse_slice(toks: &[Token]) -> Option<SpecSlice> {
    border_image::parse_slice(toks)
}

pub(crate) fn parse_width(toks: &[Token]) -> Option<[SpecWidth; 4]> {
    border_image::parse_width(toks)
}

pub(crate) fn parse_outset(toks: &[Token]) -> Option<[SpecOutset; 4]> {
    border_image::parse_outset(toks)
}

pub(crate) fn parse_repeat(toks: &[Token]) -> Option<[BorderImageRepeat; 2]> {
    border_image::parse_repeat(toks)
}

/// The parsed longhands of one `mask-border` shorthand.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Parsed {
    pub(crate) source: Option<border_image::SpecSource>,
    pub(crate) slice: SpecSlice,
    pub(crate) width: [SpecWidth; 4],
    pub(crate) outset: [SpecOutset; 4],
    pub(crate) repeat: [BorderImageRepeat; 2],
    pub(crate) mode: MaskBorderMode,
}

/// `mask-border` (CSS Masking 1 §8.7) and `-webkit-mask-box-image`: the `border-image`
/// shorthand plus an optional `alpha | luminance` mode, with the mask-border initial values for
/// omitted parts. A `-webkit-mask-box-image` declaration takes the same grammar; the mode is
/// optional there too, so an old WebKit value without it parses.
pub(crate) fn parse_shorthand(toks: &[Token], webkit: bool) -> Option<Parsed> {
    let (parsed, mode) = border_image::parse_box_image_shorthand(toks, true)?;
    let _ = webkit;
    Some(Parsed {
        source: parsed.source,
        slice: parsed.slice,
        width: parsed.width,
        outset: parsed.outset,
        repeat: parsed.repeat,
        mode: mode.unwrap_or(MaskBorderMode::Alpha),
    })
}
