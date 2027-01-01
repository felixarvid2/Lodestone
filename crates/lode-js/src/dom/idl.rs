//! HTML §2.6.1: the plain reflecting IDL attributes, and the interfaces of the HTML and SVG
//! elements that have nothing but those.
//!
//! Every attribute is one row of a table: the member, the content attribute and how the value is
//! converted. A getter reads the live content attribute; a setter goes through
//! [`node::attribute_value`] and [`node::set_named_attribute`], as `setAttribute` does, so Trusted
//! Types and the observers see every write. Members with behavior of their own stay in the module
//! that owns the behavior.

use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction};
use lode_dom::Namespace;

use super::{Builder, half, illegal, node, observer, read, this_element, type_error};

/// How a content attribute reflects.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Str,
    /// Resolved against the document's base URL; `""` when the attribute is missing.
    Url,
    Bool,
    /// A `long` or `unsigned long` with its default value.
    Int(i32),
    /// `unsigned long` limited to only positive numbers.
    Positive(i32),
    /// An `unsigned long` clamped to the inclusive range `(minimum, maximum)` (HTML §2.6.1,
    /// `[ReflectRange]`): the getter parses a non-negative integer and clamps it to the range
    /// (or returns the minimum when parsing fails), and the setter stores the given value when
    /// it fits in 0..=2^31-1 and the minimum otherwise.
    Range(i32, i32),
    /// The keywords, the value of a missing attribute and the value of any other text.
    Enum(&'static [&'static str], &'static str, &'static str),
}
use Kind::{Bool, Enum, Int, Positive, Range, Str, Url};

pub(super) struct Row(&'static str, &'static str, Kind);

const REFERRER: Kind = Enum(
    &[
        "no-referrer",
        "no-referrer-when-downgrade",
        "same-origin",
        "origin",
        "strict-origin",
        "origin-when-cross-origin",
        "strict-origin-when-cross-origin",
        "unsafe-url",
    ],
    "",
    "",
);
const PRIORITY: Kind = Enum(&["high", "low", "auto"], "auto", "auto");
const LOADING: Kind = Enum(&["lazy", "eager"], "eager", "eager");
const METHOD: &[&str] = &["get", "post", "dialog"];
const ENCODING: &[&str] = &[
    "application/x-www-form-urlencoded",
    "multipart/form-data",
    "text/plain",
];
const URLENCODED: &str = ENCODING[0];

const ALIGN: &[Row] = &[Row("align", "align", Str)];

/// The attributes of the interface `name` that no other module defines.
fn rows(name: &str) -> &'static [Row] {
    match name {
        "HTMLElement" => &[
            Row("accessKey", "accesskey", Str),
            Row("headingOffset", "headingoffset", Range(0, 8)),
            Row("headingReset", "headingreset", Bool),
            Row("nonce", "nonce", Str),
        ],
        "HTMLAnchorElement" => &[
            Row("charset", "charset", Str),
            Row("coords", "coords", Str),
            Row("name", "name", Str),
            Row("rev", "rev", Str),
            Row("shape", "shape", Str),
        ],
        "HTMLAreaElement" => &[
            Row("alt", "alt", Str),
            Row("coords", "coords", Str),
            Row("shape", "shape", Str),
            Row("noHref", "nohref", Bool),
        ],
        "HTMLBaseElement" => &[Row("target", "target", Str)],
        "HTMLBodyElement" => &[
            Row("aLink", "alink", Str),
            Row("background", "background", Str),
            Row("bgColor", "bgcolor", Str),
            Row("link", "link", Str),
            Row("text", "text", Str),
            Row("vLink", "vlink", Str),
        ],
        "HTMLTemplateElement" => &[
            Row(
                "shadowRootMode",
                "shadowrootmode",
                Enum(&["open", "closed"], "", ""),
            ),
            Row("shadowRootDelegatesFocus", "shadowrootdelegatesfocus", Bool),
            Row("shadowRootClonable", "shadowrootclonable", Bool),
            Row("shadowRootSerializable", "shadowrootserializable", Bool),
        ],
        "HTMLBRElement" => &[Row("clear", "clear", Str)],
        "HTMLDirectoryElement" | "HTMLDListElement" | "HTMLMenuElement" => {
            &[Row("compact", "compact", Bool)]
        }
        "HTMLDivElement" | "HTMLHeadingElement" | "HTMLParagraphElement" => ALIGN,
        "HTMLEmbedElement" => &[
            Row("align", "align", Str),
            Row("height", "height", Str),
            Row("name", "name", Str),
            Row("src", "src", Url),
            Row("type", "type", Str),
            Row("width", "width", Str),
        ],
        "HTMLFontElement" => &[
            Row("color", "color", Str),
            Row("face", "face", Str),
            Row("size", "size", Str),
        ],
        "HTMLFrameElement" => &[
            Row("frameBorder", "frameborder", Str),
            Row("longDesc", "longdesc", Url),
            Row("marginHeight", "marginheight", Str),
            Row("marginWidth", "marginwidth", Str),
            Row("name", "name", Str),
            Row("noResize", "noresize", Bool),
            Row("scrolling", "scrolling", Str),
            Row("src", "src", Url),
        ],
        "HTMLFrameSetElement" => &[Row("cols", "cols", Str), Row("rows", "rows", Str)],
        "HTMLFormElement" => &[
            Row("action", "action", Url),
            Row(
                "encoding",
                "enctype",
                Enum(ENCODING, URLENCODED, URLENCODED),
            ),
            Row("enctype", "enctype", Enum(ENCODING, URLENCODED, URLENCODED)),
            Row("method", "method", Enum(METHOD, "get", "get")),
            Row("rel", "rel", Str),
        ],
        "HTMLHRElement" => &[
            Row("align", "align", Str),
            Row("color", "color", Str),
            Row("noShade", "noshade", Bool),
            Row("size", "size", Str),
            Row("width", "width", Str),
        ],
        "HTMLHtmlElement" => &[Row("version", "version", Str)],
        "HTMLIFrameElement" => &[
            Row("align", "align", Str),
            Row("allow", "allow", Str),
            Row("allowFullscreen", "allowfullscreen", Bool),
            Row("frameBorder", "frameborder", Str),
            Row("height", "height", Str),
            Row("loading", "loading", LOADING),
            Row("longDesc", "longdesc", Url),
            Row("marginHeight", "marginheight", Str),
            Row("marginWidth", "marginwidth", Str),
            Row("name", "name", Str),
            Row("referrerPolicy", "referrerpolicy", REFERRER),
            Row("scrolling", "scrolling", Str),
            Row("width", "width", Str),
        ],
        "HTMLImageElement" => &[
            Row("align", "align", Str),
            Row("border", "border", Str),
            Row("hspace", "hspace", Int(0)),
            Row("isMap", "ismap", Bool),
            Row("longDesc", "longdesc", Url),
            Row("lowsrc", "lowsrc", Url),
            Row("name", "name", Str),
            Row("vspace", "vspace", Int(0)),
        ],
        "HTMLInputElement" => &[
            Row("align", "align", Str),
            Row("autocomplete", "autocomplete", Str),
            Row("useMap", "usemap", Str),
        ],
        "HTMLLegendElement" | "HTMLTableCaptionElement" => ALIGN,
        "HTMLLabelElement" => &[Row("htmlFor", "for", Str)],
        "HTMLLIElement" => &[Row("type", "type", Str), Row("value", "value", Int(0))],
        "HTMLLinkElement" => &[
            Row("charset", "charset", Str),
            Row("fetchPriority", "fetchpriority", PRIORITY),
            Row("hreflang", "hreflang", Str),
            Row("imageSizes", "imagesizes", Str),
            Row("imageSrcset", "imagesrcset", Str),
            Row("rev", "rev", Str),
            Row("target", "target", Str),
        ],
        "HTMLMapElement" => &[Row("name", "name", Str)],
        "HTMLMarqueeElement" => &[
            Row("behavior", "behavior", Str),
            Row("bgColor", "bgcolor", Str),
            Row("direction", "direction", Str),
            Row("height", "height", Str),
            Row("hspace", "hspace", Int(0)),
            Row("scrollAmount", "scrollamount", Int(6)),
            Row("scrollDelay", "scrolldelay", Int(85)),
            Row("trueSpeed", "truespeed", Bool),
            Row("vspace", "vspace", Int(0)),
            Row("width", "width", Str),
        ],
        "HTMLMetaElement" => &[Row("media", "media", Str), Row("scheme", "scheme", Str)],
        "HTMLModElement" => &[Row("cite", "cite", Url), Row("dateTime", "datetime", Str)],
        "HTMLObjectElement" => &[
            Row("align", "align", Str),
            Row("archive", "archive", Str),
            Row("border", "border", Str),
            Row("code", "code", Str),
            Row("codeBase", "codebase", Url),
            Row("codeType", "codetype", Str),
            Row("data", "data", Url),
            Row("declare", "declare", Bool),
            Row("height", "height", Str),
            Row("hspace", "hspace", Int(0)),
            Row("standby", "standby", Str),
            Row("type", "type", Str),
            Row("useMap", "usemap", Str),
            Row("vspace", "vspace", Int(0)),
            Row("width", "width", Str),
        ],
        "HTMLOListElement" => &[
            Row("compact", "compact", Bool),
            Row("reversed", "reversed", Bool),
            Row("start", "start", Int(1)),
            Row("type", "type", Str),
        ],
        "HTMLParamElement" => &[
            Row("name", "name", Str),
            Row("type", "type", Str),
            Row("value", "value", Str),
            Row("valueType", "valuetype", Str),
        ],
        "HTMLPreElement" => &[Row("width", "width", Int(0))],
        "HTMLQuoteElement" => &[Row("cite", "cite", Url)],
        "HTMLScriptElement" => &[
            Row("charset", "charset", Str),
            Row("event", "event", Str),
            Row("fetchPriority", "fetchpriority", PRIORITY),
            Row("htmlFor", "for", Str),
        ],
        "HTMLSelectElement" => &[Row("autocomplete", "autocomplete", Str)],
        "HTMLTextAreaElement" => &[Row("autocomplete", "autocomplete", Str)],
        "HTMLStyleElement" => &[Row("media", "media", Str), Row("type", "type", Str)],
        "HTMLTableElement" => &[
            Row("border", "border", Str),
            Row("frame", "frame", Str),
            Row("rules", "rules", Str),
            Row("summary", "summary", Str),
            Row("width", "width", Str),
        ],
        "HTMLTableCellElement" => &[
            Row("axis", "axis", Str),
            Row("ch", "char", Str),
            Row("chOff", "charoff", Str),
            Row("height", "height", Str),
            Row("noWrap", "nowrap", Bool),
            Row("width", "width", Str),
        ],
        "HTMLTableRowElement" | "HTMLTableSectionElement" => {
            &[Row("ch", "char", Str), Row("chOff", "charoff", Str)]
        }
        "HTMLTableColElement" => &[
            Row("align", "align", Str),
            Row("ch", "char", Str),
            Row("chOff", "charoff", Str),
            Row("span", "span", Positive(1)),
            Row("vAlign", "valign", Str),
            Row("width", "width", Str),
        ],
        "HTMLUListElement" => &[Row("compact", "compact", Bool), Row("type", "type", Str)],
        _ => &[],
    }
}

/// The interfaces of HTML elements whose members are all in this module, with their elements.
pub(super) const HTML: &[(&str, &str)] = &[
    ("base", "HTMLBaseElement"),
    ("blockquote q", "HTMLQuoteElement"),
    ("body", "HTMLBodyElement"),
    ("br", "HTMLBRElement"),
    ("col colgroup", "HTMLTableColElement"),
    ("del ins", "HTMLModElement"),
    ("dir", "HTMLDirectoryElement"),
    ("div", "HTMLDivElement"),
    ("dl", "HTMLDListElement"),
    ("embed", "HTMLEmbedElement"),
    ("font", "HTMLFontElement"),
    ("frame", "HTMLFrameElement"),
    ("frameset", "HTMLFrameSetElement"),
    ("h1 h2 h3 h4 h5 h6", "HTMLHeadingElement"),
    ("head", "HTMLHeadElement"),
    ("hr", "HTMLHRElement"),
    ("html", "HTMLHtmlElement"),
    ("label", "HTMLLabelElement"),
    ("legend", "HTMLLegendElement"),
    ("li", "HTMLLIElement"),
    ("listing pre xmp", "HTMLPreElement"),
    ("map", "HTMLMapElement"),
    ("marquee", "HTMLMarqueeElement"),
    ("menu", "HTMLMenuElement"),
    ("ol", "HTMLOListElement"),
    ("p", "HTMLParagraphElement"),
    ("param", "HTMLParamElement"),
    ("picture", "HTMLPictureElement"),
    ("span", "HTMLSpanElement"),
    ("title", "HTMLTitleElement"),
    ("ul", "HTMLUListElement"),
];

/// The interfaces of SVG elements: the elements, the interface and its parent. A parent comes
/// before its children.
pub(super) const SVG: &[(&str, &str, &str)] = &[
    ("", "SVGGraphicsElement", "SVGElement"),
    ("", "SVGGeometryElement", "SVGGraphicsElement"),
    ("", "SVGTextContentElement", "SVGGraphicsElement"),
    ("", "SVGTextPositioningElement", "SVGTextContentElement"),
    ("", "SVGGradientElement", "SVGElement"),
    ("", "SVGAnimationElement", "SVGElement"),
    ("", "SVGComponentTransferFunctionElement", "SVGElement"),
    ("a", "SVGAElement", "SVGGraphicsElement"),
    ("animate", "SVGAnimateElement", "SVGAnimationElement"),
    (
        "animateMotion",
        "SVGAnimateMotionElement",
        "SVGAnimationElement",
    ),
    (
        "animateTransform",
        "SVGAnimateTransformElement",
        "SVGAnimationElement",
    ),
    ("circle", "SVGCircleElement", "SVGGeometryElement"),
    ("clipPath", "SVGClipPathElement", "SVGElement"),
    ("defs", "SVGDefsElement", "SVGGraphicsElement"),
    ("desc", "SVGDescElement", "SVGElement"),
    ("ellipse", "SVGEllipseElement", "SVGGeometryElement"),
    ("feBlend", "SVGFEBlendElement", "SVGElement"),
    ("feColorMatrix", "SVGFEColorMatrixElement", "SVGElement"),
    (
        "feComponentTransfer",
        "SVGFEComponentTransferElement",
        "SVGElement",
    ),
    ("feComposite", "SVGFECompositeElement", "SVGElement"),
    (
        "feConvolveMatrix",
        "SVGFEConvolveMatrixElement",
        "SVGElement",
    ),
    (
        "feDiffuseLighting",
        "SVGFEDiffuseLightingElement",
        "SVGElement",
    ),
    (
        "feDisplacementMap",
        "SVGFEDisplacementMapElement",
        "SVGElement",
    ),
    ("feDistantLight", "SVGFEDistantLightElement", "SVGElement"),
    ("feDropShadow", "SVGFEDropShadowElement", "SVGElement"),
    ("feFlood", "SVGFEFloodElement", "SVGElement"),
    (
        "feFuncA",
        "SVGFEFuncAElement",
        "SVGComponentTransferFunctionElement",
    ),
    (
        "feFuncB",
        "SVGFEFuncBElement",
        "SVGComponentTransferFunctionElement",
    ),
    (
        "feFuncG",
        "SVGFEFuncGElement",
        "SVGComponentTransferFunctionElement",
    ),
    (
        "feFuncR",
        "SVGFEFuncRElement",
        "SVGComponentTransferFunctionElement",
    ),
    ("feGaussianBlur", "SVGFEGaussianBlurElement", "SVGElement"),
    ("feImage", "SVGFEImageElement", "SVGElement"),
    ("feMerge", "SVGFEMergeElement", "SVGElement"),
    ("feMergeNode", "SVGFEMergeNodeElement", "SVGElement"),
    ("feMorphology", "SVGFEMorphologyElement", "SVGElement"),
    ("feOffset", "SVGFEOffsetElement", "SVGElement"),
    ("fePointLight", "SVGFEPointLightElement", "SVGElement"),
    (
        "feSpecularLighting",
        "SVGFESpecularLightingElement",
        "SVGElement",
    ),
    ("feSpotLight", "SVGFESpotLightElement", "SVGElement"),
    ("feTile", "SVGFETileElement", "SVGElement"),
    ("feTurbulence", "SVGFETurbulenceElement", "SVGElement"),
    ("filter", "SVGFilterElement", "SVGElement"),
    (
        "foreignObject",
        "SVGForeignObjectElement",
        "SVGGraphicsElement",
    ),
    ("g", "SVGGElement", "SVGGraphicsElement"),
    ("image", "SVGImageElement", "SVGGraphicsElement"),
    ("line", "SVGLineElement", "SVGGeometryElement"),
    (
        "linearGradient",
        "SVGLinearGradientElement",
        "SVGGradientElement",
    ),
    ("marker", "SVGMarkerElement", "SVGElement"),
    ("mask", "SVGMaskElement", "SVGElement"),
    ("metadata", "SVGMetadataElement", "SVGElement"),
    ("mpath", "SVGMPathElement", "SVGElement"),
    ("path", "SVGPathElement", "SVGGeometryElement"),
    ("pattern", "SVGPatternElement", "SVGElement"),
    ("polygon", "SVGPolygonElement", "SVGGeometryElement"),
    ("polyline", "SVGPolylineElement", "SVGGeometryElement"),
    (
        "radialGradient",
        "SVGRadialGradientElement",
        "SVGGradientElement",
    ),
    ("rect", "SVGRectElement", "SVGGeometryElement"),
    ("script", "SVGScriptElement", "SVGElement"),
    ("set", "SVGSetElement", "SVGAnimationElement"),
    ("stop", "SVGStopElement", "SVGElement"),
    ("style", "SVGStyleElement", "SVGElement"),
    ("svg", "SVGSVGElement", "SVGGraphicsElement"),
    ("switch", "SVGSwitchElement", "SVGGraphicsElement"),
    ("symbol", "SVGSymbolElement", "SVGGraphicsElement"),
    ("text", "SVGTextElement", "SVGTextPositioningElement"),
    ("textPath", "SVGTextPathElement", "SVGTextContentElement"),
    ("title", "SVGTitleElement", "SVGElement"),
    ("tspan", "SVGTSpanElement", "SVGTextPositioningElement"),
    ("use", "SVGUseElement", "SVGGraphicsElement"),
    ("view", "SVGViewElement", "SVGElement"),
];

/// The elements whose interface is plain `HTMLElement`. Any other name without a hyphen and
/// without an interface of its own is an `HTMLUnknownElement`.
pub(super) fn is_plain(tag: &str) -> bool {
    tag.contains('-')
        || matches!(
            tag,
            "abbr"
                | "acronym"
                | "address"
                | "article"
                | "aside"
                | "b"
                | "basefont"
                | "bdi"
                | "bdo"
                | "big"
                | "center"
                | "cite"
                | "code"
                | "dd"
                | "dfn"
                | "dt"
                | "em"
                | "figcaption"
                | "figure"
                | "footer"
                | "header"
                | "hgroup"
                | "i"
                | "kbd"
                | "main"
                | "mark"
                | "nav"
                | "nobr"
                | "noembed"
                | "noframes"
                | "noscript"
                | "plaintext"
                | "rb"
                | "rp"
                | "rt"
                | "rtc"
                | "ruby"
                | "s"
                | "samp"
                | "search"
                | "section"
                | "selectedcontent"
                | "small"
                | "strike"
                | "strong"
                | "sub"
                | "summary"
                | "sup"
                | "tt"
                | "u"
                | "var"
                | "wbr"
        )
}

/// HTML "rules for parsing integers", then the bounds of the reflected type.
pub(super) fn integer(text: &str) -> Option<i32> {
    let s = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let sign = usize::from(s.starts_with(['-', '+']));
    let end = sign + s[sign..].bytes().take_while(u8::is_ascii_digit).count();
    s[..end].parse().ok()
}

/// HTML "rules for parsing non-negative integers": skip ASCII whitespace, an optional `+`, then
/// one or more ASCII digits, ignoring what follows; a leading `-` or no digit is an error. A value
/// past `i32::MAX` saturates, so the comparison with a reflected range still sees it as large.
fn non_negative(text: &str) -> Option<i32> {
    let s = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let s = s.strip_prefix('+').unwrap_or(s);
    let mut any = false;
    let mut n: i32 = 0;
    for byte in s.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        any = true;
        n = n.saturating_mul(10).saturating_add(i32::from(byte - b'0'));
    }
    any.then_some(n)
}

/// The element `this` of an interface whose elements are `tags` (any HTML element for `""`).
fn receiver(
    this: &JsValue,
    tags: &str,
) -> JsResult<(lode_dom::NodeId, std::rc::Rc<super::Shared>)> {
    let (id, shared) = this_element(this)?;
    let ok = read(&shared, id, |d| {
        d.element(id).is_some_and(|e| {
            e.namespace == Namespace::Html
                && (tags.is_empty() || tags.split(' ').any(|t| t == e.name))
        })
    })?;
    if !ok {
        return Err(illegal());
    }
    Ok((id, shared))
}

fn get(this: &JsValue, tags: &'static str, row: &Row) -> JsResult<JsValue> {
    let (id, shared) = receiver(this, tags)?;
    let value = read(&shared, id, |d| {
        d.element(id).and_then(|e| e.attr(row.1)).map(str::to_owned)
    })?;
    Ok(match row.2 {
        Bool => value.is_some().into(),
        Int(default) => value.and_then(|v| integer(&v)).unwrap_or(default).into(),
        Positive(default) => value
            .and_then(|v| integer(&v))
            .filter(|n| *n > 0)
            .unwrap_or(default)
            .into(),
        Range(min, max) => value
            .and_then(|v| non_negative(&v))
            .map_or(min, |n| n.clamp(min, max))
            .into(),
        Enum(words, missing, invalid) => {
            let word = value.map_or(missing, |v| {
                words
                    .iter()
                    .copied()
                    .find(|w| w.eq_ignore_ascii_case(&v))
                    .unwrap_or(invalid)
            });
            JsString::from(word).into()
        }
        Str => JsString::from(value.unwrap_or_default()).into(),
        Url => {
            // A form without an action submits to the document itself, and says so.
            let value = match value {
                // An empty URL is that of the document.
                Some(v) if !(v.is_empty() && row.1 == "action") => {
                    super::navigation::font_url(&shared, &v).map_or(v, String::from)
                }
                _ if row.1 == "action" => super::navigation::document_url(&shared)
                    .map(String::from)
                    .unwrap_or_default(),
                _ => String::new(),
            };
            JsString::from(value).into()
        }
    })
}

fn set(
    this: &JsValue,
    args: &[JsValue],
    tags: &'static str,
    row: &Row,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (id, shared) = receiver(this, tags)?;
    let value = args
        .first()
        .ok_or_else(|| type_error("1 argument required, but only 0 present."))?;
    let text = match row.2 {
        Bool if !value.to_boolean() => {
            shared.doc_mut()?.remove_attribute(id, row.1);
            return Ok(JsValue::undefined());
        }
        Bool => String::new(),
        Int(_) => value.to_i32(ctx)?.to_string(),
        Positive(default) => match value.to_u32(ctx)? {
            n @ 1..=0x7fff_ffff => n.to_string(),
            _ => default.to_string(),
        },
        Range(min, _) => match value.to_u32(ctx)? {
            n if n <= 0x7fff_ffff => n.to_string(),
            _ => min.to_string(),
        },
        _ => node::attribute_value(&shared, id, row.1, value, ctx)?,
    };
    // The conversion can run page code: look the element up again.
    let (id, shared) = receiver(this, tags)?;
    node::set_named_attribute(&shared, id, row.1, &text)?;
    Ok(JsValue::undefined())
}

/// Adds the table's attributes of the interface `name`, whose elements are `tags`.
pub(super) fn members(b: &mut Builder<'_>, name: &str, tags: &'static str) {
    for row in rows(name) {
        let getter = NativeFunction::from_copy_closure(move |this, _, _| get(this, tags, row));
        let setter = NativeFunction::from_copy_closure(move |this, args, ctx| {
            let result = set(this, args, tags, row, ctx);
            observer::after_mutation(ctx)?;
            result
        });
        let getter = half(b.context(), getter, "get", row.0);
        let setter = half(b.context(), setter, "set", row.0);
        b.accessor(
            JsString::from(row.0),
            Some(getter),
            Some(setter),
            Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
        );
    }
}
