//! Responsive images: choosing the source of an `<img>` from `srcset`, `sizes` and `<picture>`
//! (HTML §4.8.4.3 "selecting an image source", §4.8.4.3.1 "parse a srcset attribute").
//!
//! - [`parse_srcset`] follows the specification's tokenizer: a candidate is a URL (white space
//!   ends it, trailing commas are removed, commas inside it stay) and descriptors. Descriptors
//!   are `Nw` (a positive integer), `Nx` (a positive number) and `Nh` (a non-negative integer,
//!   parsed and ignored). A candidate with an invalid or repeated descriptor, or with `w` and
//!   `x` together, is dropped. Deviations: `0w` and `0x` are invalid (they would make the
//!   density zero or infinite), and at most [`MAX_SRCSET_CANDIDATES`] candidates are read (the
//!   rest of the attribute is ignored).
//! - [`choose`] picks the candidate: with `w` descriptors the density of each is its width over
//!   the `sizes` source size (a size under 1px counts as 1px, so the density stays finite) and
//!   candidates without `w` (the `src` fallback among them) are not considered, as in browsers;
//!   otherwise a candidate's density is its `x` value, 1 without one, and `src` is an implicit
//!   `1x` candidate that comes last. A later candidate with the density of an earlier one is
//!   dropped. The result is the candidate with the smallest density that is at least the device
//!   pixel ratio, or the one with the largest density.
//! - [`select_with_auto`] applies that to an element: the first `<source>` before the `<img>` in a
//!   `<picture>` whose `srcset` has a candidate, whose `media` matches and whose `type` is
//!   `image/bmp`, `image/png`, `image/jpeg`, `image/gif` or `image/webp` supplies `srcset` and `sizes` (and
//!   `src` is not used, nor is a `<source src>`); else the `<img>` does. At most
//!   [`MAX_PICTURE_SOURCES`] `<source>` elements are looked at.
//! - `sizes="auto"` (HTML §4.8.4.2.2, §4.8.4.3.11) is allowed only when the `<img>` allows
//!   auto-sizes: its `loading` attribute is `lazy` and its own `sizes` attribute value is exactly
//!   `auto` or starts with `auto,` (ASCII case-insensitive, no whitespace or comments before or
//!   after `auto`). An allowed `auto` entry uses the image's laid-out width (concrete object
//!   size) when one is given; without one the rest of the list decides (falling back to
//!   `100vw`), and [`Selection::pending_auto`] tells the caller that a later layout may change
//!   the choice.
//!
//! The density of the choice is what lets layout compute the natural size.

use lode_css::Viewport;
use lode_dom::{Document, NodeId};

/// Candidates read from one `srcset`; later ones are ignored.
pub(crate) const MAX_SRCSET_CANDIDATES: usize = 64;
/// `<source>` elements of a `<picture>` that are examined.
pub(crate) const MAX_PICTURE_SOURCES: usize = 64;

/// One candidate of a `srcset`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub url: String,
    /// The `w` descriptor.
    pub width: Option<u32>,
    /// The `x` descriptor.
    pub density: Option<f64>,
}

/// The source chosen for an image: the URL as written and its density.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chosen {
    pub url: String,
    pub density: f32,
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// Parses a `srcset` attribute value.
pub(crate) fn parse_srcset(input: &str) -> Vec<Candidate> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0;
    let mut out = Vec::new();
    while out.len() < MAX_SRCSET_CANDIDATES {
        // Skip white space and commas.
        while pos < chars.len() && (is_ws(chars[pos]) || chars[pos] == ',') {
            pos += 1;
        }
        if pos >= chars.len() {
            break;
        }
        let start = pos;
        while pos < chars.len() && !is_ws(chars[pos]) {
            pos += 1;
        }
        let mut url: String = chars[start..pos].iter().collect();
        let descriptors = if url.ends_with(',') {
            url.truncate(url.trim_end_matches(',').len());
            Vec::new()
        } else {
            tokenize_descriptors(&chars, &mut pos)
        };
        if url.is_empty() {
            continue;
        }
        if let Some(c) = parse_descriptors(url, &descriptors) {
            out.push(c);
        }
    }
    out
}

/// The spec's descriptor tokenizer: from `pos` (after the URL) to the next top-level comma or
/// the end; leaves `pos` after it.
fn tokenize_descriptors(chars: &[char], pos: &mut usize) -> Vec<String> {
    #[derive(PartialEq)]
    enum State {
        InDescriptor,
        InParens,
        AfterDescriptor,
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut state = State::InDescriptor;
    loop {
        let c = chars.get(*pos).copied();
        match state {
            State::InDescriptor => match c {
                Some(c) if is_ws(c) => {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                        state = State::AfterDescriptor;
                    }
                }
                Some(',') => {
                    *pos += 1;
                    if !current.is_empty() {
                        out.push(current);
                    }
                    return out;
                }
                Some('(') => {
                    current.push('(');
                    state = State::InParens;
                }
                None => {
                    if !current.is_empty() {
                        out.push(current);
                    }
                    return out;
                }
                Some(c) => current.push(c),
            },
            State::InParens => match c {
                Some(')') => {
                    current.push(')');
                    state = State::InDescriptor;
                }
                None => {
                    out.push(current);
                    return out;
                }
                Some(c) => current.push(c),
            },
            State::AfterDescriptor => match c {
                Some(c) if is_ws(c) => {}
                None => return out,
                Some(_) => {
                    state = State::InDescriptor;
                    // Look at this character again.
                    continue;
                }
            },
        }
        *pos += 1;
    }
}

/// The spec's "valid non-negative integer": ASCII digits only.
fn parse_uint(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// The spec's "valid floating-point number" (no `+` sign, no trailing dot).
fn parse_float(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    if b.first() == Some(&b'-') {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = digits(&mut i);
        if frac == 0 {
            return None;
        }
    }
    if int == 0 && frac == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The spec's "parse descriptors" step; `None` when the candidate is dropped.
fn parse_descriptors(url: String, descriptors: &[String]) -> Option<Candidate> {
    let mut width: Option<u32> = None;
    let mut density: Option<f64> = None;
    let mut height: Option<u32> = None;
    for d in descriptors {
        let suffix = d.chars().last()?;
        let value = &d[..d.len() - suffix.len_utf8()];
        match suffix {
            'w' => {
                if width.is_some() || density.is_some() {
                    return None;
                }
                width = Some(parse_uint(value).filter(|w| *w > 0)?);
            }
            'x' => {
                if width.is_some() || density.is_some() || height.is_some() {
                    return None;
                }
                density = Some(parse_float(value).filter(|x| *x > 0.0)?);
            }
            'h' => {
                if height.is_some() || density.is_some() {
                    return None;
                }
                height = Some(parse_uint(value)?);
            }
            _ => return None,
        }
    }
    // `w` with `x`, or `h` with `x`, is excluded above; `h` alone has no density.
    Some(Candidate {
        url,
        width,
        density,
    })
}

/// Picks the source from `candidates` (and the `src` fallback), see the module docs.
/// `source_size` is evaluated only when a candidate has a width descriptor. `dpr` is the device
/// pixel ratio.
pub(crate) fn choose(
    candidates: &[Candidate],
    src: Option<&str>,
    source_size: impl FnOnce() -> f32,
    dpr: f32,
) -> Option<Chosen> {
    let has_w = candidates.iter().any(|c| c.width.is_some());
    let mut list: Vec<(String, f64)> = Vec::new();
    if has_w {
        let size = f64::from(source_size()).max(1.0);
        for c in candidates {
            if let Some(w) = c.width {
                list.push((c.url.clone(), f64::from(w) / size));
            }
        }
    } else {
        for c in candidates {
            list.push((c.url.clone(), c.density.unwrap_or(1.0)));
        }
        if let Some(src) = src {
            let src = src.trim_matches(is_ws);
            if !src.is_empty() {
                list.push((src.to_owned(), 1.0));
            }
        }
    }
    // A later candidate with the density of an earlier one is dropped.
    let mut unique: Vec<(String, f64)> = Vec::with_capacity(list.len());
    for (url, d) in list {
        if !unique.iter().any(|(_, e)| *e == d) {
            unique.push((url, d));
        }
    }
    unique.sort_by(|a, b| a.1.total_cmp(&b.1));
    let dpr = if dpr.is_finite() && dpr > 0.0 {
        dpr
    } else {
        1.0
    };
    let want = f64::from(dpr) - 1e-6;
    let index = unique
        .iter()
        .position(|(_, d)| *d >= want)
        .unwrap_or(unique.len().checked_sub(1)?);
    let (url, density) = unique.swap_remove(index);
    Some(Chosen {
        url,
        density: density as f32,
    })
}

/// The MIME types of `<source type>` that are supported (the formats `lode-image` decodes).
fn type_supported(t: &str) -> bool {
    let essence = t.split(';').next().unwrap_or("").trim_matches(is_ws);
    [
        "image/bmp",
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
    ]
    .iter()
    .any(|m| essence.eq_ignore_ascii_case(m))
}

/// The `srcset` and `sizes` of the `<source>` that applies to `img`, if any (see the module docs).
fn picture_source(
    doc: &Document,
    img: NodeId,
    vp: Viewport,
    env: &lode_css::Environment,
) -> Option<(Vec<Candidate>, String)> {
    let parent = doc.node(img).parent()?;
    if !doc.is_element(parent, "picture") {
        return None;
    }
    let mut seen = 0;
    for child in doc.children(parent) {
        if child == img {
            break;
        }
        let Some(source) = doc.element(child).filter(|e| e.name == "source") else {
            continue;
        };
        seen += 1;
        if seen > MAX_PICTURE_SOURCES {
            break;
        }
        let Some(srcset) = source.attr("srcset").filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        if source.attr("type").is_some_and(|t| !type_supported(t)) {
            continue;
        }
        if let Some(media) = source.attr("media")
            && !lode_css::MediaCondition::parse(media).matches_with_environment(vp, env)
        {
            continue;
        }
        let candidates = parse_srcset(srcset);
        if candidates.is_empty() {
            continue;
        }
        return Some((candidates, source.attr("sizes").unwrap_or("").to_owned()));
    }
    None
}

/// Whether the `<img>` `img` allows auto-sizes (HTML §4.8.4.2.2): its `loading` attribute is in
/// the Lazy state and its own `sizes` attribute value is exactly `auto` or starts with `auto,`
/// (ASCII case-insensitive, with nothing before or after `auto`).
pub(crate) fn allows_auto_sizes(doc: &Document, img: NodeId) -> bool {
    let Some(el) = doc.element(img) else {
        return false;
    };
    if !el
        .attr("loading")
        .is_some_and(|v| v.eq_ignore_ascii_case("lazy"))
    {
        return false;
    }
    let Some(sizes) = el.attr("sizes") else {
        return false;
    };
    let bytes = sizes.as_bytes();
    if bytes.len() == 4 {
        sizes.eq_ignore_ascii_case("auto")
    } else {
        bytes.len() > 4
            && sizes
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("auto"))
            && bytes[4] == b','
    }
}

/// The result of choosing a source: the chosen candidate (`None` when nothing is usable) and
/// whether an allowed `auto` entry had no width yet, so a later layout may change the choice.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Selection {
    pub chosen: Option<Chosen>,
    pub pending_auto: bool,
}

/// Selects the image source of the `<img>` `img` for the viewport `vp` (its size in CSS px and
/// the device pixel ratio). `None` when nothing is usable.
#[cfg(test)]
fn select(doc: &Document, img: NodeId, vp: Viewport) -> Option<Chosen> {
    select_with_auto(doc, img, vp, &lode_css::Environment::default(), None).chosen
}

/// Selects the image source of `img`, with `auto_width` the image's laid-out width when it has
/// one (see the module docs).
pub(crate) fn select_with_auto(
    doc: &Document,
    img: NodeId,
    vp: Viewport,
    env: &lode_css::Environment,
    auto_width: Option<f32>,
) -> Selection {
    let Some(el) = doc.element(img) else {
        return Selection {
            chosen: None,
            pending_auto: false,
        };
    };
    let allow_auto = allows_auto_sizes(doc, img);
    let pick = |candidates: &[Candidate], src: Option<&str>, sizes: &str| -> Selection {
        let evaluated = candidates.iter().any(|c| c.width.is_some()).then(|| {
            lode_css::sizes_value_with_environment(sizes, vp, env, allow_auto, auto_width)
        });
        let (size, pending_auto) = match evaluated {
            Some(lode_css::SizesValue::PendingAuto(w)) => (w, true),
            Some(v) => (v.width(), false),
            None => (0.0, false),
        };
        Selection {
            chosen: choose(candidates, src, || size, vp.device_pixel_ratio),
            pending_auto,
        }
    };
    if let Some((candidates, sizes)) = picture_source(doc, img, vp, env) {
        return pick(&candidates, None, &sizes);
    }
    let candidates = el.attr("srcset").map(parse_srcset).unwrap_or_default();
    pick(&candidates, el.attr("src"), el.attr("sizes").unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(url: &str, width: Option<u32>, density: Option<f64>) -> Candidate {
        Candidate {
            url: url.to_owned(),
            width,
            density,
        }
    }

    #[test]
    fn parses_density_and_width_descriptors() {
        assert_eq!(
            parse_srcset("a.png, b.png 2x, c.png 1.5x"),
            [
                c("a.png", None, None),
                c("b.png", None, Some(2.0)),
                c("c.png", None, Some(1.5))
            ]
        );
        assert_eq!(
            parse_srcset("a.png 480w,b.png 800w"),
            [c("a.png", Some(480), None), c("b.png", Some(800), None)]
        );
        assert_eq!(
            parse_srcset("  \n a.png \t 2x \n , \n b.png  "),
            [c("a.png", None, Some(2.0)), c("b.png", None, None)]
        );
        assert_eq!(parse_srcset("a.png .5x")[0].density, Some(0.5));
        assert_eq!(parse_srcset("a.png 1e1x")[0].density, Some(10.0));
        assert_eq!(parse_srcset("a.png 2.0X"), []);
    }

    #[test]
    fn commas_inside_urls_stay_and_trailing_commas_go() {
        assert_eq!(
            parse_srcset("data:image/png;base64,AAA= 2x, b.png"),
            [
                c("data:image/png;base64,AAA=", None, Some(2.0)),
                c("b.png", None, None)
            ]
        );
        assert_eq!(parse_srcset("a,b.png 2x")[0].url, "a,b.png");
        // A URL ending in commas ends the candidate: no descriptors follow.
        assert_eq!(
            parse_srcset("a.png,,, b.png 2x"),
            [c("a.png", None, None), c("b.png", None, Some(2.0))]
        );
        assert_eq!(parse_srcset("a.png,2x"), [c("a.png,2x", None, None)]);
        assert_eq!(parse_srcset(", , a.png"), [c("a.png", None, None)]);
    }

    #[test]
    fn invalid_descriptors_drop_the_candidate_only() {
        let bad = [
            "a.png 2",
            "a.png x",
            "a.png w",
            "a.png -1x",
            "a.png +1x",
            "a.png 1.x",
            "a.png 1e x",
            "a.png 0x",
            "a.png 0w",
            "a.png 1.5w",
            "a.png -3w",
            "a.png 99999999999w",
            "a.png 2x 3x",
            "a.png 10w 20w",
            "a.png 10w 2x",
            "a.png 2x 10w",
            "a.png 2x 10h",
            "a.png foo",
            "a.png 2x bar",
        ];
        for s in bad {
            assert_eq!(parse_srcset(s), [], "{s}");
            assert_eq!(
                parse_srcset(&format!("{s}, ok.png")),
                [c("ok.png", None, None)],
                "{s}"
            );
        }
    }

    #[test]
    fn height_descriptor_is_parsed_and_ignored() {
        assert_eq!(parse_srcset("a.png 10h"), [c("a.png", None, None)]);
        assert_eq!(parse_srcset("a.png 10w 5h"), [c("a.png", Some(10), None)]);
        assert_eq!(parse_srcset("a.png 5h 10w"), [c("a.png", Some(10), None)]);
        // `h` must be an integer, and only once.
        assert_eq!(parse_srcset("a.png 1.5h"), []);
        assert_eq!(parse_srcset("a.png 5h 6h"), []);
    }

    #[test]
    fn parentheses_hide_commas_in_descriptors() {
        // Unknown descriptor with parentheses: invalid, but its comma does not end the candidate.
        assert_eq!(
            parse_srcset("a.png (foo, bar) 2x, b.png"),
            [c("b.png", None, None)]
        );
        assert_eq!(parse_srcset("a.png (unclosed, b.png"), []);
    }

    #[test]
    fn candidates_are_capped() {
        let s: String = (0..200).map(|i| format!("i{i}.png 1x,")).collect();
        let parsed = parse_srcset(&s);
        assert_eq!(parsed.len(), MAX_SRCSET_CANDIDATES);
        assert_eq!(parsed[0].url, "i0.png");
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in [
            "",
            ",",
            "(",
            "a (",
            "a 2x (",
            "\u{0}\u{1}",
            "é 2é",
            "a \u{3b1}x",
            "a 1\u{301}x",
        ] {
            let _ = parse_srcset(s);
        }
        let big = "a ".repeat(100_000);
        assert!(parse_srcset(&big).len() <= MAX_SRCSET_CANDIDATES);
        let big = "(".repeat(100_000);
        let _ = parse_srcset(&format!("a {big}"));
    }

    fn pick(set: &str, src: Option<&str>, size: f32, dpr: f32) -> Option<(String, f32)> {
        choose(&parse_srcset(set), src, || size, dpr).map(|c| (c.url, c.density))
    }

    #[test]
    fn density_descriptors_pick_the_smallest_that_covers_the_dpr() {
        let set = "one.png, two.png 2x, three.png 3x";
        assert_eq!(pick(set, None, 0.0, 1.0).unwrap().0, "one.png");
        assert_eq!(pick(set, None, 0.0, 1.5).unwrap().0, "two.png");
        assert_eq!(pick(set, None, 0.0, 2.0).unwrap().0, "two.png");
        assert_eq!(pick(set, None, 0.0, 2.5).unwrap().0, "three.png");
        // Past the largest: the largest.
        assert_eq!(pick(set, None, 0.0, 4.0).unwrap().0, "three.png");
        // Below the smallest: the smallest.
        assert_eq!(
            pick("a.png 2x, b.png 3x", None, 0.0, 1.0).unwrap().0,
            "a.png"
        );
        // Order in the attribute does not matter.
        assert_eq!(
            pick("b.png 2x, a.png 1x", None, 0.0, 1.0).unwrap().0,
            "a.png"
        );
        assert_eq!(pick(set, None, 0.0, 1.5).unwrap().1, 2.0);
    }

    #[test]
    fn src_is_an_implicit_1x_candidate() {
        assert_eq!(
            pick("big.png 2x", Some("small.png"), 0.0, 1.0).unwrap().0,
            "small.png"
        );
        assert_eq!(
            pick("big.png 2x", Some("small.png"), 0.0, 2.0).unwrap().0,
            "big.png"
        );
        // An explicit 1x (or a descriptor-less candidate) wins over `src`: the later duplicate goes.
        assert_eq!(
            pick("x1.png 1x, big.png 2x", Some("small.png"), 0.0, 1.0)
                .unwrap()
                .0,
            "x1.png"
        );
        assert_eq!(
            pick("plain.png", Some("small.png"), 0.0, 1.0).unwrap().0,
            "plain.png"
        );
        // Only `src`.
        assert_eq!(
            pick("", Some(" s.png "), 0.0, 3.0),
            Some(("s.png".to_owned(), 1.0))
        );
        assert_eq!(pick("", None, 0.0, 1.0), None);
        assert_eq!(pick("", Some("  "), 0.0, 1.0), None);
        assert_eq!(pick("bad 5", None, 0.0, 1.0), None);
    }

    #[test]
    fn duplicate_densities_keep_the_first() {
        assert_eq!(
            pick("a.png 2x, b.png 2x", None, 0.0, 2.0).unwrap().0,
            "a.png"
        );
        assert_eq!(pick("a.png, b.png 1x", None, 0.0, 1.0).unwrap().0, "a.png");
        assert_eq!(
            pick("a.png 100w, b.png 100w", None, 100.0, 1.0).unwrap().0,
            "a.png"
        );
    }

    #[test]
    fn width_descriptors_use_the_source_size() {
        let set = "s.png 400w, m.png 800w, l.png 1600w";
        // 400px wide slot: densities 1, 2, 4.
        assert_eq!(
            pick(set, None, 400.0, 1.0).unwrap(),
            ("s.png".to_owned(), 1.0)
        );
        assert_eq!(
            pick(set, None, 400.0, 1.5).unwrap(),
            ("m.png".to_owned(), 2.0)
        );
        assert_eq!(
            pick(set, None, 400.0, 2.0).unwrap(),
            ("m.png".to_owned(), 2.0)
        );
        assert_eq!(
            pick(set, None, 400.0, 3.0).unwrap(),
            ("l.png".to_owned(), 4.0)
        );
        // 1000px slot: 0.4, 0.8, 1.6.
        assert_eq!(pick(set, None, 1000.0, 1.0).unwrap().0, "l.png");
        assert_eq!(pick(set, None, 1000.0, 2.0).unwrap().0, "l.png");
        assert_eq!(pick(set, None, 100.0, 1.0).unwrap().0, "s.png");
        assert_eq!(pick(set, None, 1000.0, 1.0).unwrap().1, 1.6);
    }

    #[test]
    fn with_width_descriptors_the_src_and_x_candidates_are_not_used() {
        assert_eq!(
            pick("a.png 400w, b.png 2x", Some("src.png"), 400.0, 1.0)
                .unwrap()
                .0,
            "a.png"
        );
        assert_eq!(
            pick("a.png 400w", Some("src.png"), 400.0, 5.0).unwrap().0,
            "a.png"
        );
    }

    #[test]
    fn a_zero_source_size_stays_finite() {
        let (url, d) = pick("a.png 400w", None, 0.0, 1.0).unwrap();
        assert_eq!(url, "a.png");
        assert!(d.is_finite());
    }

    #[test]
    fn odd_pixel_ratios_are_tolerated() {
        for dpr in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e30] {
            assert!(pick("a.png 2x, b.png", None, 0.0, dpr).is_some());
        }
    }

    #[test]
    fn types_and_media() {
        assert!(type_supported("image/png"));
        assert!(type_supported(" IMAGE/WebP ; charset=x"));
        assert!(type_supported("image/bmp"));
        assert!(type_supported("image/jpeg"));
        assert!(type_supported("image/gif"));
        assert!(!type_supported("image/avif"));
        assert!(!type_supported("image/svg+xml"));
        assert!(!type_supported(""));
        assert!(!type_supported("text/html"));
    }

    fn vp(w: f32, dpr: f32) -> Viewport {
        Viewport {
            width: w,
            height: 600.0,
            device_pixel_ratio: dpr,
        }
    }

    fn first_img(doc: &Document) -> NodeId {
        doc.descendants(doc.root())
            .find(|&n| doc.is_element(n, "img"))
            .unwrap()
    }

    #[test]
    fn selects_for_an_element_with_sizes() {
        let doc = lode_html::parse(
            "<body><img src=s.png srcset='m.png 500w, l.png 1000w' sizes='(min-width: 600px) 500px, 100vw'>",
        );
        let img = first_img(&doc);
        assert_eq!(select(&doc, img, vp(800.0, 1.0)).unwrap().url, "m.png");
        assert_eq!(select(&doc, img, vp(800.0, 2.0)).unwrap().url, "l.png");
        // 300px wide viewport: slot 300px, densities 1.67 and 3.33.
        assert_eq!(select(&doc, img, vp(300.0, 1.0)).unwrap().url, "m.png");
        // No `sizes`: 100vw.
        let doc = lode_html::parse("<body><img srcset='m.png 500w, l.png 1000w'>");
        let img = first_img(&doc);
        assert_eq!(select(&doc, img, vp(900.0, 1.0)).unwrap().url, "l.png");
        assert_eq!(select(&doc, img, vp(400.0, 1.0)).unwrap().url, "m.png");
    }

    #[test]
    fn picture_media_and_sizes_use_current_insets() {
        let doc = lode_html::parse(
            "<picture><source media='(min-width:env(safe-area-inset-left))' sizes='(max-width:env(safe-area-inset-top)) 100px, 400px' srcset='small 100w, large 400w'><img src='fallback'></picture>",
        );
        let img = first_img(&doc);
        let mut env = lode_css::Environment::default();
        let chosen = |e: &lode_css::Environment| {
            select_with_auto(&doc, img, vp(400., 1.), e, None)
                .chosen
                .unwrap()
                .url
        };
        assert_eq!(chosen(&env), "large");
        env.safe_area_inset_top = 500.;
        assert_eq!(chosen(&env), "small");
        env.safe_area_inset_left = 500.;
        assert_eq!(chosen(&env), "fallback");
    }
    #[test]
    fn picture_takes_the_first_matching_supported_source() {
        let doc = lode_html::parse(
            "<body><picture>\
             <source srcset='wide.png' media='(min-width: 700px)'>\
             <source srcset='avif.avif' type='image/avif'>\
             <source srcset='webp.webp' type='image/webp'>\
             <img src='fallback.png'></picture>",
        );
        let img = first_img(&doc);
        assert_eq!(select(&doc, img, vp(800.0, 1.0)).unwrap().url, "wide.png");
        assert_eq!(select(&doc, img, vp(600.0, 1.0)).unwrap().url, "webp.webp");
    }

    #[test]
    fn picture_falls_back_to_the_img() {
        let doc = lode_html::parse(
            "<body><picture>\
             <source srcset='a.png' media='(min-width: 5000px)'>\
             <source src='ignored.png' type='image/png'>\
             <source srcset='   '>\
             <source srcset='bad 5'>\
             <source media='(min-width: 1px)'>\
             <img src='fallback.png' srcset='fb2.png 2x'></picture>",
        );
        let img = first_img(&doc);
        assert_eq!(
            select(&doc, img, vp(800.0, 1.0)).unwrap().url,
            "fallback.png"
        );
        assert_eq!(select(&doc, img, vp(800.0, 2.0)).unwrap().url, "fb2.png");
    }

    #[test]
    fn picture_source_has_its_own_sizes_and_no_src() {
        let doc = lode_html::parse(
            "<body><picture><source srcset='a.png 100w, b.png 400w' sizes='200px' type='image/png'>\
             <img src='s.png' sizes='50px' srcset='z.png 1000w'></picture>",
        );
        let img = first_img(&doc);
        // Densities 0.5 and 2.
        assert_eq!(select(&doc, img, vp(800.0, 1.0)).unwrap().url, "b.png");
        let c = select(&doc, img, vp(800.0, 2.0)).unwrap();
        assert_eq!((c.url.as_str(), c.density), ("b.png", 2.0));
    }

    #[test]
    fn sources_after_the_img_or_outside_a_picture_do_not_count() {
        let doc = lode_html::parse(
            "<body><picture><img src='s.png'><source srcset='late.png'></picture>\
             <div><source srcset='x.png'><img src='t.png'></div>",
        );
        let mut imgs = doc
            .descendants(doc.root())
            .filter(|&n| doc.is_element(n, "img"));
        assert_eq!(
            select(&doc, imgs.next().unwrap(), vp(800.0, 1.0))
                .unwrap()
                .url,
            "s.png"
        );
        assert_eq!(
            select(&doc, imgs.next().unwrap(), vp(800.0, 1.0))
                .unwrap()
                .url,
            "t.png"
        );
    }

    #[test]
    fn many_sources_are_bounded() {
        let mut html = String::from("<body><picture>");
        for _ in 0..MAX_PICTURE_SOURCES {
            html.push_str("<source srcset='n.png' media='(min-width: 9999px)'>");
        }
        html.push_str("<source srcset='late.png'><img src='s.png'></picture>");
        let doc = lode_html::parse(&html);
        let img = first_img(&doc);
        assert_eq!(select(&doc, img, vp(800.0, 1.0)).unwrap().url, "s.png");
    }

    fn auto_select(doc: &Document, img: NodeId, width: Option<f32>) -> Selection {
        select_with_auto(
            doc,
            img,
            vp(800.0, 1.0),
            &lode_css::Environment::default(),
            width,
        )
    }

    #[test]
    fn auto_sizes_use_the_laid_out_width() {
        let doc = lode_html::parse(
            "<body><img loading=lazy sizes=auto srcset='s.png 400w, l.png 1600w'>",
        );
        let img = first_img(&doc);
        // Slot 400px: densities 1 and 4; slot 800px (100vw): 0.5 and 2.
        let s = auto_select(&doc, img, Some(400.0));
        assert_eq!(
            (s.chosen.unwrap().url.as_str(), s.pending_auto),
            ("s.png", false)
        );
        let l = auto_select(&doc, img, None);
        assert_eq!(
            (l.chosen.unwrap().url.as_str(), l.pending_auto),
            ("l.png", true)
        );
        // A zero width is still a width (clamped to 1px by `choose`).
        let z = auto_select(&doc, img, Some(0.0));
        assert_eq!(z.chosen.unwrap().url, "s.png");
        assert!(!z.pending_auto);
        // Non-finite or negative widths are ignored.
        for bad in [f32::NAN, f32::INFINITY, -10.0] {
            assert_eq!(
                auto_select(&doc, img, Some(bad)).chosen.unwrap().url,
                "l.png"
            );
        }
    }

    #[test]
    fn auto_sizes_need_lazy_loading_and_the_literal_auto() {
        for (attrs, width, url, pending) in [
            // Not lazy: `auto` is invalid, 100vw (= 800px) picks l.png.
            ("loading=eager sizes=auto", Some(400.0), "l.png", false),
            // `sizes` must be literally `auto` or start with `auto,`.
            ("loading=lazy sizes=' auto '", Some(400.0), "l.png", false),
            ("loading=lazy sizes='  auto'", Some(400.0), "l.png", false),
            // Not the literal prefix `auto,`, so `auto` is skipped and `400px` decides.
            (
                "loading=lazy sizes='auto , 400px'",
                Some(400.0),
                "s.png",
                false,
            ),
            (
                "loading=lazy sizes='automatic'",
                Some(400.0),
                "l.png",
                false,
            ),
            ("loading=lazy sizes=AUTO", Some(400.0), "s.png", false),
            (
                "loading=lazy sizes='Auto, 400px'",
                Some(400.0),
                "s.png",
                false,
            ),
            (
                "loading=lazy sizes='auto, 200px'",
                Some(700.0),
                "l.png",
                false,
            ),
            ("loading=lazy sizes='auto, 200px'", None, "s.png", true),
        ] {
            let doc = lode_html::parse(&format!(
                "<body><img {attrs} srcset='s.png 400w, l.png 1600w'>"
            ));
            let img = first_img(&doc);
            let s = auto_select(&doc, img, width);
            assert_eq!(
                (s.chosen.unwrap().url.as_str(), s.pending_auto),
                (url, pending),
                "{attrs} at {width:?}"
            );
        }
    }

    #[test]
    fn auto_sizes_in_picture_sources() {
        let doc = lode_html::parse(
            "<body><picture><source sizes='auto' srcset='s.png 400w, l.png 1600w' type='image/png'>\
             <img loading=lazy sizes=auto srcset='x.png 2x'></picture>",
        );
        let img = first_img(&doc);
        assert_eq!(
            auto_select(&doc, img, Some(400.0)).chosen.unwrap().url,
            "s.png"
        );
        assert_eq!(auto_select(&doc, img, None).chosen.unwrap().url, "l.png");
        // The `img` must allow auto-sizes for the source's `auto` to count.
        let doc = lode_html::parse(
            "<body><picture><source sizes='auto' srcset='s.png 400w, l.png 1600w'>\
             <img loading=lazy srcset='x.png 2x'></picture>",
        );
        let img = first_img(&doc);
        assert_eq!(
            auto_select(&doc, img, Some(400.0)).chosen.unwrap().url,
            "l.png"
        );
    }

    #[test]
    fn auto_sizes_need_the_img_sizes_literal_but_a_source_may_have_conditions() {
        // The `img`'s `sizes` does not start with `auto`: auto-sizes not allowed, 50px skipped
        // by its condition and `auto` invalid -> 100vw (800px) -> l.png.
        let doc = lode_html::parse(
            "<body><img loading=lazy sizes='(max-width: 100px) 50px, auto' \
             srcset='s.png 400w, l.png 1600w'>",
        );
        let img = first_img(&doc);
        assert_eq!(
            auto_select(&doc, img, Some(400.0)).chosen.unwrap().url,
            "l.png"
        );
        // On a `<source>` the condition comes before `auto` and the `img` allows auto-sizes.
        let doc = lode_html::parse(
            "<body><picture><source sizes='(max-width: 100px) 50px, auto' \
             srcset='s.png 400w, l.png 1600w'><img loading=lazy sizes=auto></picture>",
        );
        let img = first_img(&doc);
        assert_eq!(
            auto_select(&doc, img, Some(400.0)).chosen.unwrap().url,
            "s.png"
        );
        // `auto` after a bare length is never reached.
        let doc = lode_html::parse(
            "<body><picture><source sizes='200px, auto' srcset='s.png 400w, l.png 1600w'>\
             <img loading=lazy sizes=auto></picture>",
        );
        let img = first_img(&doc);
        let s = auto_select(&doc, img, Some(400.0));
        assert_eq!(
            (s.chosen.unwrap().url.as_str(), s.pending_auto),
            ("s.png", false)
        );
    }
}
