//! Grammar-aware generators and a byte mutator.

use crate::rng::Rng;

const TAGS: &[&str] = &[
    "html",
    "head",
    "body",
    "div",
    "span",
    "p",
    "a",
    "b",
    "i",
    "em",
    "strong",
    "u",
    "s",
    "code",
    "pre",
    "h1",
    "h2",
    "h3",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "table",
    "caption",
    "colgroup",
    "col",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "select",
    "option",
    "optgroup",
    "form",
    "input",
    "button",
    "textarea",
    "label",
    "br",
    "hr",
    "img",
    "center",
    "font",
    "nobr",
    "big",
    "small",
    "tt",
    "blockquote",
    "section",
    "article",
    "svg",
    "math",
    "template",
    "frameset",
    "noscript",
    "title",
    "base",
    "link",
    "meta",
    "script",
    "style",
    "iframe",
    "xmp",
    "plaintext",
    "noembed",
    "noframes",
    "unknown-el",
    "x",
    "slot",
];
const VOID: &[&str] = &["br", "hr", "img", "input", "col", "meta", "link", "base"];
const RAW: &[&str] = &["script", "style", "textarea", "title", "xmp", "iframe"];
const ATTRS: &[&str] = &[
    "class", "id", "style", "href", "src", "title", "lang", "dir", "hidden", "colspan", "rowspan",
    "span", "name", "value", "type", "onclick", "data-x", "xmlns", "width", "height", "align",
    "start", "reversed",
];
const ENTITIES: &[&str] = &[
    "&amp;",
    "&lt;",
    "&gt;",
    "&quot;",
    "&nbsp;",
    "&copy;",
    "&#65;",
    "&#x1F600;",
    "&#0;",
    "&#xD800;",
    "&#x110000;",
    "&#99999999999;",
    "&bogus;",
    "&amp",
    "&",
    "&#",
    "&#x",
    "&notit;",
    "&AElig;",
    "&ouml",
];
const WORDS: &[&str] = &[
    "hello",
    "world",
    "lorem",
    "ipsum",
    "dolor",
    "a",
    "Zażółć",
    "日本語",
    "😀",
    "x",
    "  ",
    "\n",
    "\t",
    "supercalifragilisticexpialidocious",
    "super\u{ad}cali\u{ad}fragi\u{ad}listic",
];

fn gen_text(rng: &mut Rng, out: &mut String) {
    for _ in 0..1 + rng.below(4) {
        if rng.chance(20) {
            out.push_str(rng.pick(ENTITIES));
        } else {
            out.push_str(rng.pick(WORDS));
        }
        out.push(' ');
    }
}

fn gen_attrs(rng: &mut Rng, out: &mut String) {
    for _ in 0..rng.below(4) {
        let name = rng.pick(ATTRS);
        out.push(' ');
        out.push_str(name);
        if rng.chance(80) {
            let q = *rng.pick(&["\"", "'", ""]);
            out.push('=');
            out.push_str(q);
            if *name == "style" {
                out.push_str(&declarations_str(rng, 3));
            } else if rng.chance(30) {
                out.push_str(rng.pick(ENTITIES));
            } else {
                out.push_str(rng.pick(&[
                    "a",
                    "b c",
                    "x y z",
                    "1",
                    "-5",
                    "2147483647",
                    "-2147483648",
                    "99999999999999999999",
                    "1e30",
                    "a",
                    "I",
                    "#frag",
                    "http://e.com/?a=1&b=2",
                ]));
            }
            if rng.chance(95) {
                out.push_str(q);
            }
        }
    }
    if rng.chance(3) {
        out.push_str(" / ");
    }
}

/// A processing instruction: valid targets, invalid targets and data that may
/// close the instruction early. Sometimes left unterminated.
fn gen_pi(rng: &mut Rng, out: &mut String) {
    out.push_str("<?");
    out.push_str(rng.pick(&["target", "_a-b1", "XML", "xml-stylesheet", "a!b", "?", ""]));
    if rng.chance(80) {
        out.push(' ');
        if rng.chance(40) {
            out.push_str(rng.pick(&["x", "a?b", "a??", "?>", "data ", "??>", "\0"]));
        } else {
            gen_text(rng, out);
        }
    }
    if rng.chance(80) {
        out.push_str("?>");
    }
}

/// A deep run of nested boxes sharing one style (overflow clipping, opacity layers, rounded
/// borders, relative offsets, list markers, inline-blocks), then a leaf. Left unclosed
/// sometimes so the depth limits are what ends it.
fn gen_nested(rng: &mut Rng, out: &mut String) {
    let style = *rng.pick(&[
        "overflow:hidden;opacity:.5",
        "overflow:hidden;border-radius:1e30px",
        "overflow:hidden;border-radius:30px 5% / 1e9px 2px;border:3px solid blue;padding:1px",
        "overflow:clip;border-radius:50%;border:1px dotted red;opacity:.99",
        "border:9px double red;border-radius:1e30px 3px;overflow:scroll",
        "border:2px dashed red dotted blue;border-radius:50%;overflow:auto;width:1e9px;height:40px",
        "position:relative;top:1e30px;left:-1e30px",
        "opacity:0.99;border-radius:50%;border:2px solid red;padding:1px",
        "box-shadow:1e30px 5px 1e9px 1e30px red,inset 0 0 99px -9px blue;border-radius:30px",
        "text-shadow:1e30px 5px 1e9px red,-1e30px 0 99px blue,0 0 3px;text-decoration:underline",
        "display:inline-block;width:50%;vertical-align:middle",
        "display:list-item;list-style-type:upper-alpha",
        "display:list-item;list-style-type:hebrew;counter-increment:list-item 2147483647",
        "--x:var(--x);margin:var(--x)",
        "width:calc(100% - 1px);height:calc(1px/0)",
        "float:left;overflow:hidden;position:relative;opacity:.3",
        "float:left;clear:left;height:1e30px",
        "float:right;float:left;clear:both;width:50%",
        "clear:left;margin:1e30px;padding:1e9px",
        "clear:both;margin-top:-1e30px;height:1e9px",
        "float:left;width:1e30px;clear:right;float:none",
        "clear:left;overflow:hidden;columns:2;height:20px",
        "float:right;width:1e30px;height:1e30px;margin:1e9px;padding:1e9px",
        "display:flex;flex:1 1 0%;align-items:baseline;margin:auto",
        "display:flex;flex-direction:column;flex-grow:1e9;min-height:1e7px",
        "display:inline-flex;flex-direction:row-reverse;justify-content:space-around",
        "display:table;border-spacing:1e30px 5px;width:1e30px;border:3px solid red",
        "display:table-cell;width:50%;padding:1e9px;height:1e30px",
        "display:inline-table;border-spacing:3px;position:relative;top:1e30px",
        "display:table-row;height:1e30px;opacity:.5",
        "display:table-row-group;overflow:hidden;position:absolute",
        "display:table-caption;width:1e30px",
        "display:flex;flex-wrap:wrap;gap:1e30px 5%;align-content:space-evenly;height:1e7px",
        "display:inline-flex;flex-flow:column wrap-reverse;row-gap:3px;column-gap:1e9px;max-height:50px",
        "display:flex;flex-wrap:wrap;order:-2147483648;flex:1 0 1e9px;align-content:center",
        "visibility:collapse;display:flex;flex-grow:1e9;height:1e30px",
        "visibility:collapse;display:flex;flex-wrap:wrap;order:-5;margin:1e9px;width:50%",
        "visibility:visible;display:inline-flex;flex:1 1 0%;min-height:1e7px",
        "display:grid;grid-template-columns:repeat(2147483647,1fr);gap:1e30px;width:1e30px",
        "display:inline-grid;grid-template-columns:minmax(1e30px,1fr) auto min-content;grid-template-rows:repeat(99999999999,1px 2px)",
        "display:grid;grid-template-columns:50% 1fr;justify-items:center;align-items:end;height:1e7px",
        "display:grid;grid-column:99999999999 / span 99999999;grid-row:-99999999999;grid-auto-rows:1e30px",
        "display:grid;grid-template-columns:repeat(3,minmax(0,1fr));grid-auto-columns:auto;grid-auto-flow:row;gap:5%",
        "grid-column:span 1000;grid-row:2 / -2;justify-self:end;align-self:stretch;order:-5",
        "display:grid;grid-template-columns:repeat(auto-fill,1px);grid-template-rows:repeat(auto-fit,minmax(0.001px,1fr));height:1e7px;gap:0;justify-content:space-evenly",
        "display:grid;grid-template-columns:repeat(auto-fill,minmax(10px,1fr));grid-auto-flow:column dense;gap:1e30px 1px;align-content:space-around;height:300px",
        "display:grid;grid-template-columns:20px repeat(auto-fit,5%) 1e9px;column-gap:50%;justify-content:center;width:1e9px",
        "display:grid;grid-auto-flow:row dense;grid-template-columns:repeat(7,1fr);grid-auto-rows:3px;justify-content:end;align-content:center",
        "display:grid;grid-template-areas:'a a b' 'c . b' 'c d d';grid-template-columns:[x] 1fr [y] 2fr [z];justify-content:stretch",
        "display:grid;grid-template-areas:'a' 'b' 'a'",
        "display:grid;grid:'a b' 1fr 'a c' 2fr / auto-flow 3px;position:relative;grid-row-gap:20%;height:1e7px",
        "display:grid;grid:auto-flow dense 1e9px / repeat(3,1fr);grid-gap:1e30px 50%;position:relative",
        "grid-area:a / b / c / d;justify-self:end",
        "grid-area:main;order:3",
        "grid-column:span x 99999 / x -99999;grid-row:y 2 / span z 7",
        "grid-column:99999 foo / span 1000 bar;grid-row:foo",
        "grid-row:span a 1000 / b;grid-column:-9999 a",
        "transform:rotate(1deg) scale(1.01);overflow:hidden",
        "transform:matrix(1e30,0,0,1e-30,1e30,0);transform-origin:1e30px -1e30px",
        "transform:skew(89.9deg) translate(50%,-1e9px);opacity:.5",
        "filter:blur(1e9px) drop-shadow(red 1e9px -1e9px 1e9px) brightness(1e30)",
        "filter:blur(3px) grayscale(1) hue-rotate(1e30deg);overflow:hidden;opacity:.5",
        "aspect-ratio:1e30/1e-30;width:1e30px;padding:1e9px;box-sizing:border-box",
        "display:inline-block;aspect-ratio:auto 1e-30/1e30;height:1e30px;max-width:5px",
        "aspect-ratio:2;width:50%;min-height:1e30px;max-height:0",
        "width:min-content;max-width:max-content;padding:1e9px;box-sizing:border-box",
        "display:inline-block;width:fit-content(1e30px);min-width:max-content",
        "display:flex;width:fit-content;min-width:min-content;max-width:fit-content(-1%)",
        "clip-path:circle(1e30px at -1e30px 1e30%);opacity:.5;transform:rotate(3deg)",
        "clip-path:polygon(evenodd,0 0,1e30px 5px,-1e30% 1e9px,50% 50%) padding-box;filter:blur(2px)",
        "clip-path:inset(-1e9px 1e9% round 1e30px / 5px) content-box;overflow:hidden",
        "mask-image:linear-gradient(#000,transparent),radial-gradient(#fff,#000);mask-composite:subtract,intersect;opacity:.5",
        "mask:linear-gradient(to right,#000,transparent) 1e30px -1e30px / 1e-9px 1e30px repeat space content-box no-clip exclude luminance",
        "width:1e9px;height:1e9px;mask-image:linear-gradient(#000,#000);mask-size:1px 1px;mask-repeat:round;mask-clip:no-clip",
        "mask-image:url(a.svg#m),none;mask:conic-gradient(#000,#fff) intersect,repeating-linear-gradient(#000 0 1px,#0000 1px 2px) alpha;transform:rotate(7deg)",
        "content:linear-gradient(to right,red 1e30px,blue);width:20px;height:20px",
        "content:radial-gradient(circle at 1e30px -1e30px,red,blue);width:20px;height:20px",
        "content:conic-gradient(from 1e30deg,rgb(255 0 0 / .5),blue);width:20px;height:20px",
        "column-count:99999999999;column-width:1e-9px;column-gap:1e30px;column-rule:1e9px dashed red",
        "columns:3 10px;column-fill:auto;height:20px;column-rule:5px double blue;column-gap:0",
        "columns:1e30px;column-gap:50%;column-rule-style:dotted;width:1e30px;padding:1e9px",
        "column-count:1000;column-width:0.001px;height:1px;column-fill:auto;overflow:hidden",
        "display:inline-block;columns:5;column-gap:normal;max-height:30px;border:3px solid red",
        "columns:2;column-rule:3px solid;float:left;transform:rotate(1deg);display:list-item",
        "display:flex;columns:auto 4;column-gap:1e9px;column-rule:thick groove #0f0",
    ]);
    let tag = *rng.pick(&["div", "span", "li", "ol", "ul", "p", "b", "blockquote", "a"]);
    let depth = *rng.pick(&[3u32, 40, 150, 300, 600]);
    for _ in 0..depth {
        out.push('<');
        out.push_str(tag);
        if tag == "ol" && rng.chance(50) {
            out.push_str(" start=");
            out.push_str(rng.pick(&["-2147483648", "2147483647", "99999999999", "0", "-1"]));
        }
        out.push_str(" style=\"");
        out.push_str(style);
        out.push_str("\">");
    }
    gen_text(rng, out);
    if rng.chance(70) {
        for _ in 0..depth {
            out.push_str("</");
            out.push_str(tag);
            out.push('>');
        }
    }
}

/// A table with hostile geometry: row and column counts around the layout caps (cells are
/// empty, so the document stays small), spacing, widths and heights at the extremes, stray
/// cells and rows outside groups, captions and header / footer groups in any order.
fn gen_table(rng: &mut Rng, out: &mut String) {
    let style = *rng.pick(&[
        "border-spacing:1e30px",
        "border-spacing:3px 0",
        "width:1px;border-spacing:2px",
        "width:1e30px;height:1e30px",
        "display:inline-table;width:50%",
        "border:5px solid red;padding:1e9px",
        "position:absolute;width:calc(100% - 1px)",
        "height:100px;table-layout:fixed;border-collapse:collapse",
        "border-collapse:collapse;border:1e30px solid red;width:1e30px",
        "border-collapse:collapse;border:5px double red;caption-side:bottom;height:1e30px",
        "border-collapse:collapse;border-spacing:1e30px;border-style:hidden dotted dashed",
        "caption-side:bottom;empty-cells:hide;height:300px",
        "table-layout:fixed;width:300px",
        "table-layout:fixed;width:1e30px;border-spacing:1e30px",
        "table-layout:fixed;width:50%;border-collapse:collapse",
        "table-layout:fixed;width:auto",
        "table-layout:fixed;width:-5px;border:1e9px solid red",
        "width:100px;background:red",
    ]);
    let cell = *rng.pick(&[
        "",
        " style=\"width:1e30px\"",
        " style=\"width:50%;padding:1e9px\"",
        " style=\"width:-30%\"",
        " style=\"width:1e30%\"",
        " style=\"width:40%;background:blue\"",
        " style=\"width:calc(50% + 10px)\"",
        " colspan=3 style=\"width:70%\"",
        " style=\"height:1e30px;border:1px solid\"",
        " style=\"display:block\"",
        " colspan=1000 rowspan=70000",
        " colspan=99999999999999999999 rowspan=0",
        " colspan=-1 rowspan=abc",
        " colspan=+3 rowspan=2x",
        " rowspan=0 style=\"vertical-align:bottom;border:3px hidden\"",
        " colspan=2 style=\"vertical-align:baseline;border:1e9px solid blue;padding:1e9px\"",
        " style=\"vertical-align:middle;border-left:2px dashed red;empty-cells:hide\"",
        " style=\"position:absolute;left:1px\"",
        " colspan=3 rowspan=3 style=\"visibility:collapse\"",
    ]);
    // Collapsed rows, row groups and columns (`visibility: collapse`).
    let row_style = *rng.pick(&[
        "",
        "",
        " style=\"visibility:collapse\"",
        " style=\"visibility:collapse;height:1e30px\"",
        " style=\"visibility:visible\"",
    ]);
    let group_style = *rng.pick(&["", "", " style=\"visibility:collapse\""]);
    let cols = *rng.pick(&[1u32, 4, 30, 1100]);
    // Keep the document small: many columns only with one row per group.
    let rows = if cols > 30 {
        1
    } else {
        *rng.pick(&[1u32, 3, 20])
    };
    out.push_str("<table style=\"");
    out.push_str(style);
    out.push_str("\">");
    if rng.chance(40) {
        out.push_str("<caption>c</caption>");
    }
    if rng.chance(60) {
        let cols = *rng.pick(&[
            "<col span=99999999999999999999 style=\"width:1e30px\">",
            "<col span=1000 style=\"width:10%\"><col span=0 style=\"width:-20%\">",
            "<colgroup span=3 style=\"width:30%;background:red\"></colgroup>",
            "<colgroup style=\"background:green;border:3px solid blue\"><col style=\"width:25%\">\
             <col span=2 style=\"width:60%;background:blue\"></colgroup>",
            "<col style=\"width:1e30%\"><col style=\"width:calc(1px + 5%)\">",
            "<colgroup><col span=1000><col span=1000></colgroup><col span=abc>",
            "<col style=\"border:1e9px solid red;background:red;visibility:collapse\">",
            "<colgroup style=\"visibility:collapse\"><col style=\"visibility:visible\"><col span=2></colgroup>",
            "<col span=3 style=\"visibility:collapse;width:40%\"><col>",
        ]);
        out.push_str(cols);
    }
    for part in ["tfoot", "thead", "tbody", ""] {
        if !part.is_empty() && rng.chance(40) {
            continue;
        }
        if !part.is_empty() {
            out.push('<');
            out.push_str(part);
            out.push_str(group_style);
            out.push('>');
        }
        for _ in 0..rows {
            out.push_str("<tr");
            out.push_str(row_style);
            out.push('>');
            for c in 0..cols {
                out.push_str("<td");
                out.push_str(cell);
                out.push('>');
                if c % 7 == 0 {
                    gen_text(rng, out);
                }
            }
            if rng.chance(50) {
                out.push_str("</tr>");
            }
        }
        if !part.is_empty() && rng.chance(60) {
            out.push_str("</");
            out.push_str(part);
            out.push('>');
        }
    }
    if rng.chance(70) {
        out.push_str("</table>");
    }
}

/// A random HTML document, roughly up to `max_len` bytes.
pub fn html(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let mut s = String::new();
    if rng.chance(50) {
        s.push_str(rng.pick(&[
            "<!DOCTYPE html>",
            "<!doctype html>",
            "<!DOCTYPE>",
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.01//EN\" \"x\">",
            "<!DOCTYPE html SYSTEM",
        ]));
    }
    let mut stack: Vec<&str> = Vec::new();
    while s.len() < max_len {
        match rng.below(100) {
            0..=34 => {
                let t = *rng.pick(TAGS);
                s.push('<');
                s.push_str(t);
                gen_attrs(rng, &mut s);
                s.push('>');
                if RAW.contains(&t) && rng.chance(80) {
                    let body = if t == "style" {
                        String::from_utf8_lossy(&css(rng, 200)).into_owned()
                    } else {
                        let mut b = String::new();
                        gen_text(rng, &mut b);
                        if rng.chance(20) {
                            b.push_str("</sc");
                        }
                        b
                    };
                    s.push_str(&body);
                    if rng.chance(85) {
                        s.push_str("</");
                        s.push_str(t);
                        s.push('>');
                    }
                } else if !VOID.contains(&t) {
                    stack.push(t);
                }
            }
            35..=54 => {
                // Mostly a correct close; sometimes misnested or stray.
                let t = if !stack.is_empty() && rng.chance(70) {
                    stack.pop().unwrap_or("div")
                } else {
                    *rng.pick(TAGS)
                };
                s.push_str("</");
                s.push_str(t);
                if rng.chance(5) {
                    gen_attrs(rng, &mut s);
                }
                s.push('>');
            }
            55..=84 => gen_text(rng, &mut s),
            85..=90 => {
                s.push_str("<!--");
                s.push_str(rng.pick(&["c", "-", "--", "> x", "x --!", "<!--"]));
                if rng.chance(80) {
                    s.push_str("-->");
                }
            }
            91..=93 => {
                if rng.chance(40) {
                    gen_pi(rng, &mut s);
                } else {
                    s.push_str(rng.pick(&[
                        "<![CDATA[x]]>",
                        "<!",
                        "<",
                        "</",
                        "<>",
                        "</>",
                        "<a",
                        "<a b='",
                    ]));
                }
            }
            94..=95 => gen_nested(rng, &mut s),
            96..=97 => gen_table(rng, &mut s),
            _ => s.push(*rng.pick(&['\0', '\r', '\u{FFFD}', '<', '>', '&', '"', '\u{0B}'])),
        }
    }
    if rng.chance(15) {
        s = with_shadow_roots(rng, &s, 30);
    }
    s.into_bytes()
}

const SELECTORS: &[&str] = &[
    "p",
    "div",
    "*",
    ".a",
    "#id",
    "a:hover",
    "p:first-child",
    ":root",
    "div > p",
    "div p",
    "div + p",
    "div ~ p",
    "[href]",
    "[type=text]",
    "[a~=b]",
    "[a|=b]",
    "[a^=b]",
    "[a$=b]",
    "[a*=b]",
    "p::before",
    "*::first-letter",
    "div::first-letter",
    "p::first-line",
    "*::first-line",
    "div:first-line",
    "li::first-line",
    "p::first-line span",
    "p::first-line:hover",
    "p::first-line::first-letter",
    ":is(p::first-line)",
    "li::marker",
    "::marker",
    "li:nth-child(2n+1)",
    "p:not(.a)",
    ":not(:not(:not(:is(a, :where(b, .c)))))",
    ":host",
    ":host(:is(div, .a):not(#b)) > p",
    ":host-context(div p) *",
    "div ::slotted(p:nth-child(2))",
    "::slotted(*)::before",
    ":host(::slotted(p))",
    "div::part(p q)",
    "*::part(p)::after",
    ":is(:is(:is(:is(div, p), span), a), li) > :not(.x) ~ b + i",
    "div > div > div > div > div > div > div > div",
    "li:nth-child(odd):not(:first-child)",
    "p:nth-child(-n+3)",
    "p:nth-last-child(2n)",
    "p:first-of-type:last-child",
    ":is(.a .b, ul > li)",
    ":not(div p)",
    "a:where(nav > *)",
    ":dir(rtl) p:dir(ltr)",
    ":dir(",
    ":is(:is(:is(a b) c + d) e ~ f)",
    ":is(a >, > b, :hover, c d)",
    ":has(p)",
    ":has(> p)",
    ":has(+ p, ~ q)",
    "div:has(> ul li.active)",
    "a:not(:has(> b))",
    ":is(a, b):has(c d)",
    ":has(:has(a))",
    ":has(a::before)",
    ":has()",
    ":has(>)",
    ":has(> > a)",
    ":has(a,",
    ":not()",
    ":is()",
    ":not(,)",
    ":is(a,,b)",
    ":is(a, b)",
    ":where(p)",
    "a:visited",
    "html body",
    "ul li li li",
    "p, div, span",
    "::selection",
    ":",
    "[",
    ">",
    ".",
    "#",
    "p >",
    ", p",
    "p:nth-child(",
    "@",
    "&",
    "\\31 23",
    "a\\:b",
    "*|*",
    "ns|p",
    "svg|p",
    "|p",
    "|*",
    "*|p",
    "svg|*",
    "x|E",
    "x||p",
    "x|",
    "|",
    "*|",
    "x|p:is(ns|q)",
    "|p:not(.a)",
    "x|*:has(> y|p)",
    "[ns|a]",
    "[*|a]",
    "[|a]",
    "[ns|a=b]",
    "[ns|a=\"b\" i]",
    "[*|a^=b]",
    "[|a~=b]",
    "[ns|a|=b]",
    "[ns|*]",
    "[*|*]",
    "[|*]",
    "[ns|a|b]",
    "[ns||a]",
    "[* |a]",
    "[ns| a]",
    "[ns|a=",
    "[ns|a",
    "[ns|a=b x]",
    "[ns|a i]",
];
const PROPS: &[&str] = &[
    "background",
    "background-color",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-color",
    "border-style",
    "border-width",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "color",
    "display",
    "border-spacing",
    "aspect-ratio",
    "clip-path",
    "clip",
    "mask",
    "mask-image",
    "mask-mode",
    "mask-repeat",
    "mask-position",
    "mask-size",
    "mask-origin",
    "mask-clip",
    "mask-composite",
    "border-collapse",
    "visibility",
    "table-layout",
    "caption-side",
    "empty-cells",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "height",
    "width",
    "line-height",
    "margin",
    "margin-top",
    "margin-left",
    "padding",
    "padding-bottom",
    "text-align",
    "white-space",
    "float",
    "clear",
    "position",
    "z-index",
    "overflow",
    "--custom",
    "--x",
    "--y",
    "unknown-prop",
    "border-radius",
    "box-shadow",
    "text-shadow",
    "border-top-left-radius",
    "border-bottom-right-radius",
    "border-start-start-radius",
    "border-start-end-radius",
    "border-end-start-radius",
    "border-end-end-radius",
    "overflow-inline",
    "overflow-block",
    "opacity",
    "overflow",
    "overflow-x",
    "position",
    "top",
    "left",
    "right",
    "bottom",
    "list-style",
    "list-style-type",
    "list-style-image",
    "content",
    "counter-reset",
    "counter-increment",
    "font",
    "min-width",
    "max-width",
    "min-height",
    "max-height",
    "text-indent",
    "text-transform",
    "letter-spacing",
    "word-spacing",
    "tab-size",
    "hyphens",
    "font-variant",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-position",
    "font-variant-emoji",
    "text-underline-offset",
    "text-underline-position",
    "text-emphasis",
    "text-emphasis-style",
    "text-emphasis-color",
    "text-emphasis-position",
    "text-decoration-style",
    "text-decoration-thickness",
    "text-decoration-skip-ink",
    "text-box-trim",
    "text-box-edge",
    "line-fit-edge",
    "white-space-collapse",
    "white-space-trim",
    "text-box",
    "hanging-punctuation",
    "vertical-align",
    "flex",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "align-content",
    "order",
    "gap",
    "row-gap",
    "column-gap",
    "column-count",
    "column-width",
    "columns",
    "column-rule",
    "column-rule-width",
    "column-rule-style",
    "column-rule-color",
    "row-rule-width",
    "row-rule-style",
    "row-rule-color",
    "rule-width",
    "rule-style",
    "rule-color",
    "column-fill",
    "column-span",
    "justify-content",
    "align-items",
    "align-self",
    "grid-template-columns",
    "grid-template-rows",
    "grid-auto-columns",
    "grid-auto-rows",
    "grid-auto-flow",
    "grid-lanes-direction",
    "fit-tolerance",
    "grid-template-areas",
    "grid-template",
    "grid",
    "grid-gap",
    "grid-row-gap",
    "grid-column-gap",
    "grid-area",
    "grid-column",
    "grid-row",
    "grid-column-start",
    "grid-row-end",
    "justify-items",
    "justify-self",
    "transform",
    "translate",
    "rotate",
    "scale",
    "transform-origin",
    "filter",
    "border-image",
    "border-image-source",
    "border-image-slice",
    "border-image-width",
    "border-image-outset",
    "border-image-repeat",
    "accent-color",
    "caret-color",
    "appearance",
    "anchor-name",
    "position-anchor",
    "anchor-scope",
    "text-overflow",
    "fill",
    "stroke",
    "fill-opacity",
    "stroke-opacity",
    "fill-rule",
    "clip-rule",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "text-anchor",
    "stop-color",
    "stop-opacity",
    "vector-effect",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "y",
    "d",
];
const VALUES: &[&str] = &[
    "balance",
    "linear-gradient(#000,transparent)",
    "linear-gradient(to right,#fff 50%,#0000 50%),none",
    "radial-gradient(#000,#fff) luminance",
    "url(a.png)",
    "image-set(url(a.png) 1x, \"b.png\" 2x type(\"image/png\"))",
    "image-set(url(a.png) 1e30x, url(b.png) -1x type(image/avif))",
    "-webkit-image-set(url(a.png) 1x, url(b.png) 192dpi)",
    "image-set(image-set(url(a.png) 1x) 1x)",
    "image-set(url(a.png) type(\"image/png\") 2x)",
    "image-set(",
    "no-clip",
    "content-box no-clip",
    "intersect",
    "exclude, subtract, add",
    "luminance, alpha, match-source",
    "url(#a) currentColor",
    "1, 2px 3%,1e30",
    "non-scaling-stroke",
    "linear-gradient(#000,#000) 10px 20px / 5px no-repeat intersect",
    "99999999999",
    "3 100px",
    "2px dashed red",
    "repeat(2, 1px), 2px",
    "repeat(auto, red, blue)",
    "repeat(99999999999, 1px)",
    "red",
    "#fff",
    "#12345678",
    "#f",
    "rgb(1,2,3)",
    "rgba(255 0 0 / 50%)",
    "hsl(120, 50%, 50%)",
    "hwb(120 0% 0% / 50%)",
    "lab(50% 40 -20)",
    "lch(50% 80 none)",
    "oklab(0.6 0.1 -0.1 / none)",
    "oklch(62.8% 0.2577 29.23deg)",
    "color-mix(in srgb, red 30%, blue)",
    "color-mix(in oklch longer hue, hwb(0 0% 0%), 10% lab(1e308 1e308 1e308))",
    "color-mix(in srgb, color-mix(in lab, red, blue), currentcolor)",
    "color(srgb 1 0 0)",
    "oklch(from red l c h)",
    "transparent",
    "currentcolor",
    "inherit",
    "initial",
    "unset",
    "0",
    "-1px",
    "1e3px",
    "10em",
    "2.5rem",
    "50%",
    "auto",
    "manual",
    "under",
    "wavy",
    "from-font",
    "none",
    "button",
    "menulist-button",
    "block",
    "inline",
    "inline-block",
    "list-item",
    "table",
    "inline-table",
    "table-cell",
    "table-row",
    "table-row-group",
    "table-header-group",
    "table-caption",
    "collapse",
    "separate",
    "min-content",
    "max-content",
    "fit-content",
    "fit-content(10px)",
    "bottom",
    "show",
    "hide",
    "middle",
    "3px double hidden",
    "2px 3px",
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "grid-lanes",
    "inline-grid-lanes",
    "1fr",
    "minmax(1px, 1fr)",
    "repeat(3, 1fr)",
    "repeat(99999999999, 1px)",
    "subgrid",
    "subgrid [x] [x] repeat(auto-fill, [x])",
    "subgrid [] repeat(2, [y]) [x]",
    "span 2",
    "span 99999999",
    "10000",
    "99999999999",
    "1 / -1",
    "auto / span 3",
    "center",
    "column-reverse",
    "wrap",
    "wrap-reverse",
    "column wrap-reverse",
    "normal 1e30px",
    "-2147483648",
    "space-evenly",
    "baseline",
    "1 1 0%",
    "1e30 1e30 1e30px",
    "left",
    "justify",
    "bold",
    "900",
    "italic",
    "oblique 10deg",
    "serif",
    "monospace",
    "'Arial', sans-serif",
    "nowrap",
    "pre",
    "pre-wrap",
    "solid",
    "dashed",
    "1px solid red",
    "2px dotted #00f",
    "1px 2px 3px 4px",
    "1px 2px 3px 4px 5px",
    "calc(1px + 2em)",
    "var(--x)",
    "url(x.png)",
    "999999999999999999999999px",
    "-999999999999999999999999",
    "1e999",
    "1e-999",
    "NaN",
    "infinity",
    "0.0000000000000001px",
    "10000000px",
    "red !important",
    "!important",
    "\\72 ed",
    "\"unterminated",
    "url(",
    "(((",
    ")))",
    "{}",
    "[",
    ";;",
    "1px/2px",
    "x-large",
    "larger",
    "120%",
    "1.5",
    "0 auto",
    "inherit !important",
    "calc(1px/0)",
    "calc(0px/0)",
    "calc(1e30px * 1e30)",
    "calc(100% - 2em)",
    "calc(calc(calc(calc(1px + 2px) * 2) + 3px) - 1px)",
    "calc((((((((((1px))))))))))",
    "rotate(45deg) translate(10px, 5%) scale(1.5)",
    "10px 5% 1em",
    "1 -1 0 45deg",
    "50% 2 1e30",
    "matrix(1,0,0,1,1e30,1e-30)",
    "skewX(90deg)",
    "scale(0)",
    "translate3d(1px,2px,3px)",
    "left top 1px",
    "calc(1px +)",
    "calc(",
    "calc()",
    "min(1px, 2em, 50%)",
    "max(10px, calc(1px + 1em))",
    "clamp(1px, 5%, 10px)",
    "clamp(1px)",
    "min()",
    "var(--x)",
    "var(--x, 5px)",
    "var(--x, var(--y, var(--x)))",
    "var(--y, calc(var(--x) * 2))",
    "var(",
    "var(--)",
    "var(x)",
    "var(--x,)",
    "var(--x) var(--y) var(--x)",
    "10px var(--x)",
    "1e30px",
    "-1e30px",
    "1e308px",
    "50% 50% 50% 50% / 1e30px",
    "1e30px / 5px",
    "9999px",
    "relative",
    "absolute",
    "fixed",
    "sticky",
    "hidden",
    "scroll",
    "clip",
    "visible",
    "ellipsis",
    "\"...\"",
    "\"\"",
    "\"a\\A b\" \"c\\D d\"",
    "clip ellipsis",
    "\"x\" clip",
    "decimal",
    "lower-roman",
    "upper-alpha",
    "lower-greek",
    "counter(c, hebrew) '.' counters(c, '-', my-style)",
    "c 2147483647",
    "armenian",
    "hebrew",
    "cjk-decimal",
    "hiragana",
    "'str'",
    "my-style",
    "none inside",
    "disc square",
    "inside",
    "0.5",
    "-3",
    "2",
    "1e30",
    "bold 12px/1.5 serif",
    "italic small-caps 700 1e30px/1e30 'x', serif",
    "caption",
    "small-caption",
    "message-box",
    "bold caption",
    "caption 12px",
    "uppercase",
    "small-caps",
    "all-small-caps",
    "petite-caps",
    "normal small-caps",
    "capitalize",
    "1em",
    "-1e30px",
    "5em 1e30px",
    "linear-gradient(red, blue) 30 / 10px / 5px round stretch",
    "conic-gradient(red, blue) 1 fill / 1px / 0 repeat",
    "repeating-radial-gradient(red, blue 3px) 50% 10% 1e9 0 / 1e9 auto 10% 1px / 1e30px round space",
    "url(a.png) 30",
    "linear-gradient(red, blue) 10 / / 5px",
    "linear-gradient(red, blue) fill 10 fill",
    "30 / 10px / 5px / 1px",
    "10 20 30 40 50",
    "1 fill",
    "fill 25%",
    "round space",
    "stretch repeat round",
    "1 / auto 2 10% 3px",
    "// 5px",
    "0 0 0 0",
    "calc(1px + 1%) calc(2px)",
    "linear-gradient(to right, red 50%, blue 50%) 0.5 fill / 2 / 0.5 space round",
    "--a, --b",
    "--a",
    "all",
    "anchor-size(--a width)",
    "anchor-size(--a width, 10px)",
    "anchor-size(--a)",
    "anchor-size()",
];

fn declarations_str(rng: &mut Rng, n: u32) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(n + 1) {
        s.push_str(rng.pick(PROPS));
        if rng.chance(95) {
            s.push_str(rng.pick(&[":", " : ", ":"]));
        }
        s.push_str(rng.pick(VALUES));
        if rng.chance(90) {
            s.push(';');
        }
    }
    if rng.chance(5) {
        s.push_str(rng.pick(&["}", "{", "/*", "\\", "\"", "'x"]));
    }
    s
}

/// A random declaration list (the content of a `style` attribute).
pub fn declarations(rng: &mut Rng, n: u32) -> Vec<u8> {
    declarations_str(rng, n).into_bytes()
}

/// A random stylesheet, roughly up to `max_len` bytes.
pub fn css(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let mut s = String::new();
    while s.len() < max_len {
        match rng.below(100) {
            0..=69 => {
                s.push_str(rng.pick(SELECTORS));
                if rng.chance(30) {
                    s.push(' ');
                    s.push_str(rng.pick(SELECTORS));
                }
                s.push_str(" { ");
                s.push_str(&declarations_str(rng, 5));
                if rng.chance(95) {
                    s.push_str(" }");
                }
                s.push('\n');
            }
            70..=79 => {
                s.push_str(rng.pick(&[
                    "@media screen { p { color: red } }",
                    "@media (min-width: 10px) and (max-width: 1e30px) { div { opacity: .5 } }",
                    "@media not all and (min-width: 1px), print { p { color: red } }",
                    "@media (min-width: calc(1px + 1px)) { p { color: red } }",
                    "@media (min-width: 0) { @media (max-width: 1e9px) { p { margin: 0 } } }",
                    "@media screen and (min-width: 1e30px) { * { overflow: hidden } }",
                    ":root { --x: 1px; --y: var(--x) var(--x); --z: var(--z) }",
                    "div { --x: var(--y); --y: var(--x) }",
                    "* { --a: var(--b); --b: var(--c); --c: var(--a, 1px); margin: var(--a) }",
                    "@media (min-width: 100px) {",
                    "@import url(x.css);",
                    "@charset \"utf-8\";",
                    "@font-face { font-family: x; src: url(y) }",
                    "@font-face { font-family: x; src: url(y); size-adjust: 50% }",
                    "@font-face { font-family: x; src: url(y); size-adjust: -1% }",
                    "@font-face { font-family: x; src: url(y); size-adjust: 1e30% }",
                    "@keyframes k { from { top: 0 } to { top: 1px } }",
                    "@supports (display: grid) { div { display: grid } }",
                    "@namespace svg url(http://www.w3.org/2000/svg);",
                    "@namespace x \"urn:x\";",
                    "@namespace \"\";",
                    "@namespace x url() {}",
                    "@namespace x;",
                    "@namespace",
                    "@namespace url(",
                    "@supports selector(svg|rect) { * { color: red } }",
                    "@supports selector([|a], [*|a], [x|a]) { * { color: red } }",
                    "@page { margin: 1in }",
                    "@counter-style c { system: cyclic; symbols: 'a' 'b'; suffix: ') ' }",
                    "@counter-style c { system: additive; additive-symbols: 1e30 x, 1 y; pad: 99999 z }",
                    "@counter-style c { system: extends d } @counter-style d { system: extends c }",
                    "@counter-style c { system: fixed -2147483648; symbols: a b c; range: infinite -5 }",
                    "@counter-style decimal { system: cyclic; symbols: x }",
                    "@counter-style c { system: numeric; symbols: url(x) a; negative: '-' '-' '-' }",
                    "@counter-style c { system: symbolic; symbols: '' ; fallback: c; range: 0 infinite }",
                    "@counter-style",
                    "@counter-style c {",
                    "@unknown foo bar;",
                    "@",
                    "@media",
                ]));
                s.push('\n');
            }
            80..=89 => s.push_str(rng.pick(&[
                "/* c */", "/*", "<!--", "-->", "\\", "\"", "'", "}", "{", ")", "]", "(", "[", ";",
                "\u{0}", "\\\n",
            ])),
            _ => {
                // Deep or unbalanced nesting and long runs.
                let ch = *rng.pick(&["(", "[", "{", ")", "}", "]", "a", "1"]);
                for _ in 0..rng.below(300) {
                    s.push_str(ch);
                }
            }
        }
    }
    s.into_bytes()
}

/// Applies a few random byte-level edits (flip, insert, delete, splice, repeat).
pub fn mutate(rng: &mut Rng, seed: &[u8], max_len: usize) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + rng.below(8) {
        if v.is_empty() {
            v.push(rng.next_u32() as u8);
            continue;
        }
        let i = rng.below(v.len() as u32) as usize;
        match rng.below(7) {
            0 => v[i] ^= 1 << rng.below(8),
            1 => v[i] = rng.next_u32() as u8,
            2 => v.insert(i, *rng.pick(b"<>&\"'/;:{}()[]\\!-=#% \n\0")),
            3 => {
                v.remove(i);
            }
            4 => {
                let end = (i + rng.below(64) as usize).min(v.len());
                v.drain(i..end);
            }
            5 => {
                let end = (i + 1 + rng.below(64) as usize).min(v.len());
                let chunk = v[i..end].to_vec();
                let at = rng.below(v.len() as u32 + 1) as usize;
                v.splice(at..at, chunk);
            }
            _ => {
                let end = (i + 1 + rng.below(16) as usize).min(v.len());
                let chunk = v[i..end].to_vec();
                for _ in 0..rng.below(200) {
                    if v.len() >= max_len {
                        break;
                    }
                    v.splice(i..i, chunk.iter().copied());
                }
            }
        }
    }
    v.truncate(max_len);
    v
}

/// A WOFF2 file: a header and directory over a random table set (the glyf/loca and hmtx
/// transforms, null tables, arbitrary tags, hostile versions and lengths), with the table data
/// in Brotli uncompressed meta-blocks. Half the time the transformed `glyf` is well formed
/// (consistent stream sizes), so the reconstruction code runs on random streams.
pub fn woff2(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    fn base128(mut v: u32) -> Vec<u8> {
        let mut g = vec![(v & 0x7F) as u8];
        v >>= 7;
        while v > 0 {
            g.push((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
        g.reverse();
        g
    }
    // (known tag index, tag)
    const TAGS: [(u8, &[u8; 4]); 7] = [
        (0, b"cmap"),
        (1, b"head"),
        (2, b"hhea"),
        (3, b"hmtx"),
        (4, b"maxp"),
        (10, b"glyf"),
        (11, b"loca"),
    ];
    let mut dir = Vec::new();
    let mut stream = Vec::new();
    let mut count = 0u16;
    let data =
        |rng: &mut Rng, n: usize| -> Vec<u8> { (0..n).map(|_| rng.next_u32() as u8).collect() };
    for &(idx, tag) in &TAGS {
        if rng.chance(25) {
            continue;
        }
        count += 1;
        let size = rng.below(120) as usize;
        let transformed = (tag == b"glyf" || tag == b"loca") && rng.chance(80);
        let version: u8 = match (tag, transformed) {
            (b"glyf" | b"loca", true) => 0,
            (b"glyf" | b"loca", false) => 3,
            (b"hmtx", _) if rng.chance(60) => 1,
            _ if rng.chance(5) => rng.below(4) as u8,
            _ => 0,
        };
        let is_transformed = matches!((tag, version), (b"glyf" | b"loca", 0) | (b"hmtx", 1));
        dir.push(idx | version << 6);
        dir.extend(base128(size as u32));
        if is_transformed {
            let body = if tag == b"glyf" && rng.chance(50) {
                // A well formed transform header over random streams.
                let n = rng.below(6) as usize;
                let sizes: Vec<usize> = (0..7).map(|_| rng.below(24) as usize).collect();
                let mut t = vec![0, 0, 0, 0];
                t.extend_from_slice(&(n as u16).to_be_bytes());
                t.extend_from_slice(&(rng.below(2) as u16).to_be_bytes());
                for s in &sizes {
                    t.extend_from_slice(&(*s as u32).to_be_bytes());
                }
                for s in &sizes {
                    t.extend(data(rng, *s));
                }
                t
            } else if tag == b"loca" && rng.chance(90) {
                Vec::new()
            } else {
                let n = rng.below(80) as usize;
                data(rng, n)
            };
            dir.extend(base128(body.len() as u32));
            stream.extend(body);
        } else {
            let n = if rng.chance(90) {
                size
            } else {
                rng.below(120) as usize
            };
            stream.extend(data(rng, n));
        }
    }
    let mut chunks = Vec::new();
    for (i, c) in stream.chunks(65536).enumerate() {
        let hdr: u32 = (((c.len() - 1) as u32) << (if i == 0 { 4 } else { 3 }))
            | (1 << (if i == 0 { 20 } else { 19 }));
        chunks.extend_from_slice(&hdr.to_le_bytes()[..3]);
        chunks.extend_from_slice(c);
    }
    chunks.push(if stream.is_empty() { 0b110 } else { 0b11 });
    let mut out = Vec::new();
    out.extend_from_slice(b"wOF2\0\x01\0\0\0\0\0\0");
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(chunks.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.extend_from_slice(&[0; 20]);
    out.extend(dir);
    out.extend(chunks);
    let len = out.len() as u32;
    out[8..12].copy_from_slice(&len.to_be_bytes());
    out.truncate(max_len.max(64));
    out
}

// ---------------------------------------------------------------------------------------------
// Networking targets (M3.12). The byte layouts are those read in `net.rs` (see `wire`).
// ---------------------------------------------------------------------------------------------

use crate::wire::Writer;

const CONTENT_TYPES: &[&str] = &[
    "text/html",
    "text/html; charset=utf-8",
    "TEXT/HTML",
    " text/html ",
    "text/plain",
    "text/plain;charset=iso-8859-1",
    "text/css",
    "text/css; charset=utf-8",
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/svg+xml",
    "application/xhtml+xml",
    "application/octet-stream",
    "application/javascript",
    "application/pdf",
    "application/unknown",
    "unknown/unknown",
    "*/*",
    "",
    " ",
    "text",
    "text/",
    "/html",
    "text/html/x",
    "text /html",
    "text/ht ml",
    "text/html,text/plain",
    "\u{a0}text/html",
    "text/html\u{a0}",
    "text/\u{e9}",
    ";text/html",
    "text/html;",
    "\"text/html\"",
    "font/woff2",
];

const SNIFF_BODIES: &[&[u8]] = &[
    b"<!DOCTYPE html><title>x</title>",
    b"  \n\t<HTML>",
    b"<html ",
    b"<script>alert(1)</script>",
    b"<!-- c -->",
    b"<a href=x>",
    b"<ab>",
    b"\x89PNG\r\n\x1a\n",
    b"\xff\xd8\xff\xe0",
    b"GIF89a",
    b"GIF87a",
    b"RIFF\0\0\0\0WEBPVP8 ",
    b"RIFF\0\0\0\0WEBP",
    b"BM",
    b"\xef\xbb\xbf<html>",
    b"\xfe\xff",
    b"\xff\xfe",
    b"plain text\n",
    b"\x00\x01\x02",
    b"a\x0bb",
    b"",
];

const REDIRECT_URLS: &[&str] = &[
    "http://a.test/",
    "https://a.test/p",
    "https://a.test/p/q?x=1#frag",
    "http://localhost:8080/x",
    "http://127.0.0.1/",
    "http://[::1]/",
    "https://b.test:8443/y",
    "http://a.test:25/",
    "https://u:pw@a.test/z",
    "http://a.test/%00",
    "file:///etc/passwd",
    "data:text/html,hi",
    "about:blank",
    "ftp://a.test/",
    "javascript:alert(1)",
];

const ODD_LOCATIONS: &[&str] = &[
    "/x",
    "../y",
    "?q",
    "#f",
    "//a.test/z",
    "//b.test:25/",
    "//localhost/",
    "file:///etc/hosts",
    "file://host/share",
    "javascript:alert(1)",
    "data:text/html,<script>1</script>",
    "ftp://a.test/",
    "blob:https://a.test/u",
    "about:blank",
    "http://",
    "https://",
    "http://a.test:99999/",
    "http://a.test:25/",
    "http://[::1",
    "https://u:p@c.test/",
    " \t/padded \r\n",
    "/a\r\nSet-Cookie: x=1",
    "\u{e9}t\u{e9}",
    "%",
    ".",
    "..",
    "http:/a.test/",
    "https:a",
    "",
];

fn pick_str<'a>(rng: &mut Rng, items: &[&'a str]) -> &'a str {
    items[rng.below(items.len() as u32) as usize]
}

fn noise(rng: &mut Rng, max: u32) -> Vec<u8> {
    let n = rng.below(max + 1);
    (0..n).map(|_| rng.next_u32() as u8).collect()
}

/// A `Content-Type` value: a known type with case, whitespace and parameter noise, or junk.
fn content_type(rng: &mut Rng) -> String {
    let mut s = pick_str(rng, CONTENT_TYPES).to_string();
    if rng.chance(25) {
        s.push_str(pick_str(
            rng,
            &["; charset=utf-8", " ; q=1", ";;", "; a=\"b;c\""],
        ));
    }
    if rng.chance(10) {
        s = s.to_ascii_uppercase();
    }
    if rng.chance(10) {
        s.insert(0, *rng.pick(&[' ', '\t', '\n', '\r', '\u{0}', '\u{85}']));
    }
    if rng.chance(8) {
        s = String::from_utf8_lossy(&noise(rng, 24)).into_owned();
    }
    s
}

/// `sniff` input: flags, a `Content-Type`, then a body that starts with a signature (or HTML
/// after whitespace, or past the sniffed window) followed by noise.
pub fn sniff(rng: &mut Rng) -> Vec<u8> {
    let mut w = Writer::default();
    let has_ct = rng.chance(85);
    w.u8(u8::from(rng.chance(30)) | (u8::from(has_ct) << 1));
    if has_ct {
        w.string(&content_type(rng));
    }
    let mut body = Vec::new();
    if rng.chance(30) {
        body.extend(std::iter::repeat_n(b' ', rng.below(1600) as usize));
    }
    body.extend_from_slice(SNIFF_BODIES[rng.below(SNIFF_BODIES.len() as u32) as usize]);
    if rng.chance(50) {
        body.extend(noise(rng, 64));
    }
    w.raw(&body);
    w.0
}

/// `http_headers` input: a limit, flags, up to 8 headers (Content-Length with odd numbers,
/// Content-Type, X-Content-Type-Options, repeats, CR/LF and non-ASCII values) and a body.
pub fn http_headers(rng: &mut Rng) -> Vec<u8> {
    let mut w = Writer::default();
    w.u8(rng.below(6) as u8);
    w.u8(if rng.chance(85) {
        0
    } else {
        rng.below(4) as u8
    });
    let n = rng.below(9) as u8;
    w.u8(n);
    for _ in 0..n {
        let name = pick_str(
            rng,
            &[
                "Content-Length",
                "content-length",
                "Content-Type",
                "X-Content-Type-Options",
                "x-content-type-options",
                "Location",
                "Content-Encoding",
                "X\u{e9}",
                "",
                "bad name",
            ],
        );
        let value = match name.to_ascii_lowercase().as_str() {
            "content-length" => pick_str(
                rng,
                &[
                    "0",
                    "5",
                    "100",
                    "101",
                    "4096",
                    "4097",
                    " 7 ",
                    "-1",
                    "+3",
                    "1e3",
                    "0x10",
                    "18446744073709551615",
                    "18446744073709551616",
                    "99999999999999999999999",
                    "5, 5",
                    "",
                    "abc",
                ],
            )
            .to_string(),
            "x-content-type-options" => pick_str(
                rng,
                &[
                    "nosniff",
                    "NoSniff",
                    " nosniff ",
                    "nosniff, x",
                    "x, nosniff",
                    "no-sniff",
                    "",
                ],
            )
            .to_string(),
            "content-type" => content_type(rng),
            _ => String::from_utf8_lossy(&noise(rng, 40)).into_owned(),
        };
        w.string(name);
        w.string(&value);
    }
    let max = if rng.chance(20) { 5000 } else { 130 };
    let body = noise(rng, max);
    w.raw(&body);
    w.0
}

/// A URL for the policy targets: a seed URL with a few bytes changed, or one assembled from
/// scheme, userinfo, host, port and path pieces.
fn url_text(rng: &mut Rng) -> String {
    if rng.chance(15) {
        let mut b = pick_str(rng, REDIRECT_URLS).as_bytes().to_vec();
        for _ in 0..rng.below(4) {
            if b.is_empty() {
                break;
            }
            let i = rng.below(b.len() as u32) as usize;
            b[i] = rng.next_u32() as u8;
        }
        return String::from_utf8_lossy(&b).into_owned();
    }
    let scheme = pick_str(
        rng,
        &[
            "http",
            "https",
            "https",
            "file",
            "data",
            "about",
            "ftp",
            "javascript",
            "blob",
            "ws",
            "HTTP",
        ],
    );
    let sep = if matches!(scheme, "data" | "about" | "javascript") {
        ":"
    } else {
        "://"
    };
    let userinfo = if rng.chance(15) { "u:p@" } else { "" };
    let host = pick_str(
        rng,
        &[
            "a.test",
            "b.test",
            "localhost",
            "127.0.0.1",
            "[::1]",
            "x.localhost",
            "a.test.",
            "0x7f.1",
            "xn--a-9ga.test",
            "\u{e9}.test",
            "",
        ],
    );
    let port = pick_str(
        rng,
        &[
            "", "", "", ":80", ":443", ":25", ":8080", ":0", ":6667", ":65535", ":65536",
        ],
    );
    let path = pick_str(
        rng,
        &[
            "",
            "/",
            "/p",
            "/p/q?x=1",
            "/a#frag",
            "/%2e%2e/x",
            "text/html,hi",
            "blank",
        ],
    );
    format!("{scheme}{sep}{userinfo}{host}{port}{path}")
}

/// `url_policy` input: destination, initiator kind, a document URL, a target URL and a
/// relative reference.
pub fn url_policy(rng: &mut Rng) -> Vec<u8> {
    let mut w = Writer::default();
    w.u8(rng.below(4) as u8);
    w.u8(if rng.chance(75) { 1 } else { 0 });
    w.string(&url_text(rng));
    // Sometimes the target is empty, so the relative reference is resolved instead.
    if rng.chance(70) {
        w.string(&url_text(rng));
    } else {
        w.string("");
    }
    w.string(pick_str(rng, ODD_LOCATIONS));
    w.0
}

/// `redirects` input: see `fuzz_redirects`. Most `Location` values name another entry of the
/// same input, so chains and loops are common.
pub fn redirects(rng: &mut Rng) -> Vec<u8> {
    let mut w = Writer::default();
    w.u8(if rng.chance(80) { 1 } else { 0 });
    w.u8(rng.below(4) as u8);
    w.u8(match rng.below(4) {
        0 => rng.below(3) as u8,
        1 => 20,
        _ => rng.below(26) as u8,
    });
    w.u8(if rng.chance(70) {
        0
    } else {
        rng.below(8) as u8
    });
    w.string(pick_str(
        rng,
        &[
            "https://a.test/p",
            "http://a.test/",
            "file:///tmp/doc.html",
            "http://localhost/",
        ],
    ));
    let entries = 1 + rng.below(8) as usize;
    // The target reads `1 + (byte % 8)` entries.
    w.u8((entries - 1) as u8);
    // Request mode (no-cors, cors, same-origin) and credentials mode.
    w.u8(rng.below(3) as u8);
    w.u8(rng.below(3) as u8);
    let pool: Vec<String> = (0..entries)
        .map(|i| {
            if rng.chance(75) {
                let host = pick_str(rng, &["a.test", "b.test", "localhost"]);
                let scheme = pick_str(rng, &["http", "https", "https"]);
                format!("{scheme}://{host}/{i}")
            } else {
                pick_str(rng, REDIRECT_URLS).to_string()
            }
        })
        .collect();
    for url in &pool {
        w.string(url);
        w.u8(rng.below(12) as u8);
        w.u8(if rng.chance(90) { 1 } else { 0 });
        let location = match rng.below(10) {
            0..=5 => pool[rng.below(entries as u32) as usize].clone(),
            6 => pick_str(rng, ODD_LOCATIONS).to_string(),
            7 => pick_str(rng, REDIRECT_URLS).to_string(),
            8 => {
                // Huge: a long path, query or run of dot segments.
                let unit = pick_str(rng, &["a", "../", "%41", "/./", "?"]);
                format!("/{}", unit.repeat(rng.below(20_000) as usize + 300))
            }
            _ => String::from_utf8_lossy(&noise(rng, 60)).into_owned(),
        };
        w.string(&location);
        // The CORS headers of the response: a kind and an `Access-Control-Allow-Origin` value.
        w.u8(rng.below(6) as u8);
        w.string(pick_str(
            rng,
            &[
                "https://a.test",
                "http://a.test",
                "null",
                "",
                "https://a.test, https://b.test",
            ],
        ));
    }
    w.0
}

const CSP_TOKENS: &[&str] = &[
    "default-src",
    "img-src",
    "font-src",
    "style-src",
    "style-src-elem",
    "style-src-attr",
    "script-src",
    "upgrade-insecure-requests",
    "'none'",
    "'self'",
    "'unsafe-inline'",
    "'nonce-abc'",
    "'nonce-'",
    "'sha256-AAAA'",
    "'strict-dynamic'",
    "*",
    "https:",
    "data:",
    "http:",
    "https://a.test",
    "http://*.b.test:*",
    "*.b.test",
    "b.test:8080/p/",
    "https://a.test/dir/file.png",
    "%41%zz",
    "[::1]",
    ";",
    ";",
    ",",
    "\u{e9}",
];

fn csp_text(rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(40) {
        s.push_str(pick_str(rng, CSP_TOKENS));
        s.push(if rng.chance(85) { ' ' } else { '\t' });
    }
    s
}

/// `csp` input: a header value, a meta value, a document URL, a target URL, a nonce and a
/// destination, built from policy tokens.
pub fn csp(rng: &mut Rng) -> Vec<u8> {
    let mut w = Writer::default();
    w.string(&csp_text(rng));
    w.string(&csp_text(rng));
    w.string(&url_text(rng));
    w.string(&url_text(rng));
    w.string(pick_str(rng, &["abc", "", "ABC", "a b"]));
    w.u8(rng.below(4) as u8);
    w.0
}

/// The style sheet of [`relayout_doc`] documents: a class per property that the incremental
/// layout has to notice (text transforms, `white-space`, floats, `display: contents`, generated
/// content, `attr()` in generated content, opacity, inline formatting, first-letter and
/// first-line styles, `lang` attribute selectors), plus geometry that moves blocks around (margins, widths,
/// positioning).
pub const RELAYOUT_CSS: &str = "
body { margin: 2px; line-height: 1.3; font-size: 14px }
p { margin: 1.1px 0 -0.4px }
section, article { margin: 2px 1px; padding: 1.5px }
li { margin: 0.5px 0 }
.up { text-transform: uppercase } .cap { text-transform: capitalize }
.low { text-transform: lowercase } .fw { text-transform: full-width }
.pre { white-space: pre } .pw { white-space: pre-wrap } .nw { white-space: nowrap }
.pl { white-space: pre-line } .bs { white-space: break-spaces }
.fl { float: left; width: 31px } .fr { float: right; width: 22% } .clr { clear: both }
.dc { display: contents } .ib { display: inline-block; width: 41px } .il { display: inline }
.blk { display: block } .none { display: none } .li { display: list-item }
.op { opacity: .5 } .op0 { opacity: 0 }
[title]::after { content: attr(title) } li[title]::marker { content: attr(title) \". \" }
p[title]::before { content: url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAkAAAAOCAIAAABy9qH/AAAAE0lEQVR42mP4z8CACzGMytFNDgCcMn2DEzXo9QAAAABJRU5ErkJggg==) \" \" attr(title) }
.bef::before { content: \"B \" } .aft::after { content: \" A\" }
.q::before { content: open-quote } .q::after { content: close-quote }
.cnt { counter-increment: n } .cnt::before { content: counter(n) \". \" }
.at::after { content: \" \" attr(title) } .atc::before { content: attr(class) \" \" }
.atl::after { content: \"/\" attr(lang) } .atm::marker { content: attr(title) \") \" }
.big { font-size: 19px } .sm { font-size: 11.5px } .ls { letter-spacing: 1.5px }
.ws { word-spacing: 3.25px } .ti { text-indent: 7.5px } .ctr { text-align: center }
.jus { text-align: justify } .rtl { direction: rtl } .hy { hyphens: none }
.pad { padding: 2.5px 1px } .w { width: 60% } .nar { width: 47px } .mb { margin-bottom: 6.5px }
.abs { position: absolute; top: 3px; left: 5px } .rel { position: relative; top: 1.5px }
.flt::first-letter { font-size: 150%; float: left }
.ul { text-decoration: underline } .sh { text-shadow: 1px 1px red }
[lang|=tr] { word-spacing: 2px } [lang|=de] .up { letter-spacing: 1px } [lang|=el] { color: navy }
[title] { margin-left: 1.5px }
p:first-child { margin-top: 3px } li:nth-child(2n) { letter-spacing: 1px }
span:last-child { font-weight: bold } :only-child { word-spacing: 1px }
p:nth-last-of-type(2) { text-transform: uppercase } [data-k=b] { white-space: pre }
#a { width: 70% } li:first-of-type::marker { content: \"* \" }
.fx { display: flex; gap: 1.5px } .fxc { display: flex; flex-direction: column }
.gr { display: grid; grid-template-columns: 1fr 23px } .tb { display: table }
.trw { display: table-row } .tc { display: table-cell } .cr { counter-reset: n 2 }
.mc { column-count: 2 } .ovh { overflow: hidden; height: 13px } .vh { visibility: hidden }
.olp { list-style: upper-roman inside } .mx { margin: 0 auto; width: 70px } .lh { line-height: 2 }
.ell { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
.fix { position: fixed; bottom: 2px; right: 3px } .stk { position: sticky; top: 1px }
.bdr { border: solid; border-width: 1.5px 3px } .ba { word-break: break-all }
.va { vertical-align: super } .sc { font-variant: small-caps }
.lin { list-style-position: inside } .lsd { list-style-type: decimal-leading-zero }
.lsn { list-style-type: none } .lsq { list-style: square }
.bfc { display: flow-root } .ovc { overflow: hidden } .fl2 { float: left; width: 23px; height: 9px }
.cs::after { content: \" \" counters(n, \".\") } .cn::before { content: counter(n, upper-roman) \" \" }
.qq { quotes: \"<\" \">\" \"{\" \"}\" } .qq::before { content: open-quote attr(title) }
.qq::after { content: close-quote } .nq::before { content: no-open-quote \"~\" }
.nq::after { content: no-close-quote }
.hn::before { counter-increment: n; content: counter(n) \". \" }
.hr::before { counter-reset: m 3; counter-increment: m 2; content: counter(m) \"~\" }
.hr::after { content: \" \" counters(m, \"/\") } .hs::after { counter-set: n 9; content: \" #\" counter(n) }
.oce { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; height: 30px }
.ocl { overflow: clip; text-overflow: ellipsis } .oca { overflow: auto; height: 20px }
.ocs { overflow: scroll; max-height: 25px } .ocx { overflow-x: auto }
.mk::marker { content: counter(list-item) \") \" } .lr { counter-reset: list-item 4 }
";

/// Rules that put classes, ids and attributes left of descendant, child and sibling
/// combinators, so that an edit restyles the subtree or the following siblings: added to some
/// [`relayout_doc`] documents only, so that in the others a class edit restyles the element
/// alone and its children only through what they inherit.
pub const RELAYOUT_COMBINATOR_CSS: &str = "
.up + p { padding-left: 2px } .nw ~ span { font-size: 12px } .ib ~ p { display: inline }
p:nth-child(odd of .cap) { text-indent: 4px } [data-k] p { font-size: 12.5px }
[title=tt] + p { width: 80% } #b + * { margin-top: 4px } #a > p { text-align: center }
:not(.up) > b { text-transform: capitalize } :is(.cap, .low) em { white-space: nowrap }
[dir=rtl] p { text-align: end }
";

/// `transition` declarations with short durations and delays (some negative) on the common
/// elements and on generated boxes (`::before`, `::after`, `::marker`), for the properties the
/// classes of [`RELAYOUT_CSS`] change (and a class that takes a `::before` away), and
/// `@starting-style` rules (top level, nested, in `@media`) that inserted, shown and first-styled
/// elements and boxes transition from, and `display` (of elements and of generated boxes) and
/// `content-visibility` transitions with `allow-discrete`: added to some [`relayout_doc`]
/// documents only.
pub const RELAYOUT_TRANSITION_CSS: &str = "
p, li, section, article, span, em, b, div { transition: width 40ms linear, margin-bottom 30ms \
10ms, padding 25ms ease-in, letter-spacing 35ms -10ms steps(3), word-spacing 30ms, text-indent \
20ms cubic-bezier(.2, 1.6, .8, -.5), opacity 45ms, top 25ms, border-width 20ms, color 30ms, \
visibility 30ms, margin-left 15ms }
.op0 { transition: opacity 50ms -20ms }
.bef::before, .aft::after, .q::before, .cnt::before, li::marker { transition: letter-spacing \
30ms, color 25ms linear, word-spacing 20ms 5ms, font-size 30ms -5ms, padding-left 20ms }
.ls::before, .ls::after { letter-spacing: 2.5px } .up::before { color: red; padding-left: 3px }
.ws::after { word-spacing: 4px } .big::marker { font-size: 22px } .low::before { content: none }
@starting-style { p, li, div { opacity: .3; margin-bottom: 7px } .bef::before, li::marker { \
color: blue; letter-spacing: 3px } }
span { @starting-style { letter-spacing: 3px; padding: 2px } }
.none { transition: display 30ms allow-discrete, opacity 25ms }
li.low::marker { display:none; transition: display 30ms allow-discrete, color 25ms }
.bef.op0::before, .aft.op0::after { display: none; opacity: 0; transition: display 30ms \
allow-discrete, opacity 25ms }
.ovh { content-visibility: hidden; transition: content-visibility 30ms allow-discrete, width 40ms }
@media (min-width: 1px) { @starting-style { section, article { width: 10px; text-indent: 4px } } }
";

/// `@keyframes` rules, and the elements they animate: what the frames of an animation change
/// without a cascade, among it what the styles of generated boxes and of descendants come from.
/// Added to some [`relayout_doc`] documents only, a few at a time.
pub const RELAYOUT_ANIMATIONS: [&str; 16] = [
    "@keyframes a1 { from { display: inline } to { display: block } } span { animation: a1 60ms 20ms both }",
    "@keyframes a2 { from { display: block } to { display: list-item } } li::marker { color: red } li, p { display: block; animation: a2 50ms infinite alternate }",
    "@keyframes a3 { 30% { display: none } } div { animation: a3 90ms 10ms backwards }",
    "@keyframes a4 { to { font-size: 21px } } p, li { animation: a4 80ms linear 2 } em { width: 2em; line-height: 1.5em }",
    "@keyframes a5 { to { math-depth: 3 } } section, p { font-size: math; animation: a5 70ms both }",
    "@keyframes a6 { to { color: red; direction: rtl } } div { animation: a6 60ms infinite } b { border: 1px solid; margin-left: inherit }",
    "@keyframes a7 { to { --x: 9px } } p { animation: a7 60ms infinite } span { padding-left: var(--x, 1px) }",
    "@property --n { syntax: '<length>'; inherits: true; initial-value: 0px } @keyframes a8 { to { --n: 9px } } div { animation: a8 90ms } em { margin-left: var(--n) }",
    "@keyframes a9 { to { opacity: .2; transform: scale(2) } } span, li { animation: a9 80ms linear infinite } b { opacity: inherit }",
    "@keyframes b1 { to { letter-spacing: 4px; color: blue } } .bef::before, li::marker { animation: b1 60ms infinite }",
    "@keyframes b2 { to { float: left; position: relative; top: 3px } } em, b { animation: b2 60ms infinite alternate }",
    "@keyframes b3 { to { width: 50%; margin-left: 4px } } p { width: 90% !important; animation: b3 60ms infinite }",
    "@keyframes b4 { from { margin-top: 2px } } @keyframes b5 { to { margin-top: 5px; padding: 1px } } div { animation: b4 50ms infinite, b5 70ms 10ms both; animation-composition: add, accumulate }",
    "@keyframes b6 { to { container-type: inline-size; writing-mode: vertical-rl } } section { animation: b6 60ms both }",
    "div::first-letter, p::first-letter { font-size: 2em } p::first-line { color: green }",
    "@keyframes b7 { to { list-style-type: upper-roman; list-style-position: inside; white-space: pre; visibility: hidden } } li { animation: b7 60ms infinite }",
];

/// `transition: all` on every element and generated box: added to some [`relayout_doc`]
/// documents only (and to some documents of the restyle target).
pub const TRANSITION_ALL_CSS: &str =
    "*, *::before, *::after, *::marker { transition: all 30ms 5ms linear }";

/// Rules with `:has()` on tagged anchors, which the incremental restyle handles by restyling the
/// anchors above a change: added to some [`relayout_doc`] documents only.
pub const RELAYOUT_HAS_CSS: &str = "
section:has(> .up) { width: 80% } div:has(.nw) { padding: 3px } ul:has(li.cnt) { margin: 4px }
";

/// The classes [`RELAYOUT_CSS`] defines.
pub const RELAYOUT_CLASSES: &[&str] = &[
    "up", "cap", "low", "fw", "pre", "pw", "nw", "pl", "bs", "fl", "fr", "clr", "dc", "ib", "il",
    "blk", "none", "li", "op", "op0", "bef", "aft", "q", "cnt", "big", "sm", "ls", "ws", "ti",
    "ctr", "jus", "rtl", "hy", "pad", "w", "nar", "mb", "abs", "rel", "flt", "fln", "ul", "sh",
    "at", "atc", "atl", "atm", "fx", "fxc", "gr", "tb", "trw", "tc", "cr", "mc", "ovh", "vh",
    "olp", "mx", "lh", "ell", "fix", "stk", "bdr", "ba", "va", "sc", "lin", "lsd", "lsn", "lsq",
    "bfc", "ovc", "cs", "cn", "qq", "nq", "hn", "hr", "hs", "oce", "ocl", "oca", "ocs", "ocx",
    "mk", "lr",
];

/// Words for [`relayout_text`]: case mappings that depend on the language or change the length
/// (`ß`, the dotted and dotless i, ligatures), collapsible and preserved white space, soft
/// hyphens, right-to-left and combining text.
const RELAYOUT_WORDS: &[&str] = &[
    "hello",
    "world",
    "a",
    "lorem ipsum dolor",
    "straße",
    "istanbul ılık İi",
    "ﬁne ﬂow",
    "  two  spaces ",
    "line\nbreak",
    "\ttab",
    "super\u{ad}cali\u{ad}fragi\u{ad}listic",
    "supercalifragilisticexpialidocious",
    "שלום 12",
    "A\u{301}e\u{301}",
    "日本語",
    "x-y-z",
    "\u{a0}nbsp\u{a0}",
];

/// Greek with the tonos, which `text-transform: uppercase` drops in `lang=el` text only.
const GREEK_WORDS: &[&str] = &["άλφα ώρα", "Ήλιος ποτέ", "ΐ ϊ ό"];

/// A short text for [`relayout_doc`]; `greek` allows Greek with the tonos.
pub fn relayout_text(rng: &mut Rng, greek: bool) -> String {
    let mut s = String::new();
    for i in 0..1 + rng.below(3) {
        if i > 0 {
            s.push(' ');
        }
        if greek && rng.chance(25) {
            s.push_str(rng.pick(GREEK_WORDS));
        } else {
            s.push_str(rng.pick(RELAYOUT_WORDS));
        }
    }
    s
}

/// One or two classes of [`RELAYOUT_CLASSES`], or none.
pub fn relayout_class(rng: &mut Rng) -> String {
    match rng.below(5) {
        0 => String::new(),
        1 => format!(
            "{} {}",
            rng.pick(RELAYOUT_CLASSES),
            rng.pick(RELAYOUT_CLASSES)
        ),
        _ => (*rng.pick(RELAYOUT_CLASSES)).to_owned(),
    }
}

fn relayout_open(rng: &mut Rng, out: &mut String, tag: &str, langs: &[&str]) {
    out.push('<');
    out.push_str(tag);
    if rng.chance(55) {
        out.push_str(" class=\"");
        out.push_str(&relayout_class(rng));
        out.push('"');
    }
    if rng.chance(15) {
        out.push_str(" lang=");
        out.push_str(rng.pick(langs));
    }
    if rng.chance(8) {
        out.push_str(" title=t");
    }
    if rng.chance(5) {
        out.push_str(rng.pick(&[" id=a", " id=b", " data-k=a", " data-k=b"]));
    }
    if rng.chance(5) {
        out.push_str(rng.pick(&[" dir=auto", " dir=rtl", " dir=ltr"]));
    }
    out.push('>');
}

/// A document for differential layout tests: the [`RELAYOUT_CSS`] sheet and a body of a few
/// blocks, mostly plain text paragraphs (the blocks the layout cache reuses) between nested
/// sections, inline formatting, floats, lists, `display: contents` wrappers and generated
/// content. At most about 60 elements. `langs` are the `lang` values to use; `greek` allows
/// Greek text with the tonos (see [`relayout_text`]).
pub fn relayout_doc(rng: &mut Rng, langs: &[&str], greek: bool) -> String {
    let mut s = String::from("<!DOCTYPE html><style>");
    s.push_str(RELAYOUT_CSS);
    // An element with `::first-line` styles turns the incremental restyle off for the whole
    // document: only in some, so that most edits take the incremental paths.
    if rng.chance(15) {
        s.push_str(".fln::first-line { letter-spacing: 2px }");
    }
    if rng.chance(25) {
        s.push_str(RELAYOUT_HAS_CSS);
    }
    if rng.chance(20) {
        s.push_str("p:empty, li:empty { padding-top: 3px } div:has(> :empty) { color: teal }");
    }
    if rng.chance(50) {
        s.push_str(RELAYOUT_COMBINATOR_CSS);
    }
    // CSS transitions with durations of a few frames: edits start, retarget, reverse and cancel
    // them, and the frames between edits show the animated values.
    match rng.below(10) {
        0..=2 => s.push_str(RELAYOUT_TRANSITION_CSS),
        3 => s.push_str(TRANSITION_ALL_CSS),
        _ => {}
    }
    if rng.chance(15) {
        for _ in 0..1 + rng.below(3) {
            s.push_str(rng.pick(&RELAYOUT_ANIMATIONS));
        }
    }
    s.push_str("</style><body");
    if rng.chance(30) {
        s.push_str(" lang=");
        s.push_str(rng.pick(langs));
    }
    s.push('>');
    for _ in 0..2 + rng.below(6) {
        relayout_block(rng, &mut s, langs, greek, 2);
    }
    if rng.chance(20) {
        s = with_shadow_roots(rng, &s, 40);
    }
    if rng.chance(25) {
        s.push_str("<style>");
        for _ in 0..1 + rng.below(4) {
            s.push_str(rng.pick(&RELAYOUT_DEPENDENT_RULES));
        }
        s.push_str("</style>");
    }
    s
}

/// Rules for the restyle target that look at more than an element and its ancestors: `:has()`
/// around the classes and ids its edits use, and the states of form controls.
pub const RESTYLE_DEPENDENT_RULES: [&str; 32] = [
    ":has(.a) { color: red }",
    ".a { --s: on } .b { --s: off } @container style(--s: on) { div { top: 7px } .c::before { content: 'c' } }",
    "@property --t { syntax: '<number>'; inherits: false; initial-value: 0 } .b { --t: 1; container-name: s } #a { container-name: s } @container s style(--t: 1) { div, .c { left: 9px } }",
    "body:has(.b) .a { width: 3px }",
    ".a:has(+ .b, ~ #a) > * { margin: 1px }",
    "div:has(> .c:first-child) + * { padding: 2px }",
    ":not(:has(*)) { height: 4px }",
    "#a:has(:is(.b .c)) { opacity: 0.4 }",
    ":nth-child(odd of :has(div)) { top: 5px }",
    ".b:has(:hover) div { left: 6px }",
    ".a:focus-within .b, :focus + div { left: 7px } :target div, div:active .a { top: 2px }",
    ":host(:has(.a)) { color: lime }",
    ":dir(rtl) > * { color: tan } .a:dir(ltr) + div { top: 1px }",
    ".b:has(:dir(rtl)) { left: 1px }",
    "::slotted(:has(.a)) { color: navy }",
    "input:checked + * { color: blue }",
    "form:has(:checked) div { width: 8px }",
    ":indeterminate { height: 9px }",
    ":default { margin: 8px }",
    "form:invalid, fieldset:valid { padding: 7px }",
    ":user-invalid { color: pink }",
    "div:has(input:required:invalid) ~ * { height: 5px }",
    ":placeholder-shown + * { right: 1px } :placeholder-shown ~ * div { right: 2px }",
    ":has(:placeholder-shown) > * { bottom: 3px }",
    ":required + * { right: 3px } :optional ~ * div { bottom: 4px }",
    "div:has(> :required) > * { right: 5px } div:has(:optional) { bottom: 6px }",
    ".a:has(:is(div:first-child p, .b + div .c)) { right: 7px } p:has(:not(:last-child > *)) { bottom: 8px }",
    ":has(:disabled) > .a { width: 4px }",
    ".b { opacity: inherit; background-color: inherit } .a { opacity: .5 }",
    "div > div { transform: inherit } .b { transform: scale(2) }",
    ".c { background: var(--none, inherit) } .a { background: lime }",
    ":root { --x: 3px } .a { --y: 1px } div { margin: var(--x) var(--y) }",
];

/// Rules whose effect on one element depends on others far from it or on the layout: query
/// containers and their units, `:has()` in every position and form states.
const RELAYOUT_DEPENDENT_RULES: [&str; 20] = [
    "section, .pad { container-type: inline-size } @container (width > 60px) { p { margin-left: 2px } }",
    "div { container-type: inline-size; container-name: a } @container a (width < 40px) { li { height: 6px } }",
    ".w { container: b / size; height: 30px } @container b (height > 20px) { em { font-size: 20px } }",
    ".bfc { container-type: inline-size } p { padding-left: 3cqw } @container (width > 2em) { b { display: block } }",
    "article { container-type: inline-size; font-size: 9px } @container (width > 8em) { span { letter-spacing: 1px } }",
    ".up { --s: on } .pad { --s: off } @container style(--s: on) { p { margin-left: 3px } b { color: red } }",
    "@property --t { syntax: '<number>'; inherits: false; initial-value: 0 } .big, .op { --t: 1 } section { container-name: s } @container s style(--t: 1) { p { height: 9px } }",
    ":has(> .big) { padding-top: 1px }",
    "div:has(.up) p { text-indent: 3px }",
    ".pad:has(li) + * { margin-top: 5px }",
    "p:has(+ p) { font-size: 12px }",
    "body:has(.none) em { font-size: 15px }",
    ":not(:has(span)) > b { padding: 1px }",
    "li:has(~ .low) { height: 8px }",
    "section:has(p:first-child) > :nth-child(2) { width: 44px }",
    ":is(div, ul):has([data-k] > :empty) { border: 1px solid }",
    ":has([title=tt]) ~ p em { font-size: 9px }",
    "td:has(b, em) { padding: 3px }",
    ".op { background: red } p, b { opacity: inherit; background-color: inherit }",
    "@keyframes k { to { opacity: inherit; transform: inherit } } span { animation: k 40ms } .up { transform: scale(2) }",
];

/// `html` with a declarative shadow root in some (`percent`) of its `div` and `section` elements,
/// each with slots, a sheet of its own and at times another one inside.
pub fn with_shadow_roots(rng: &mut Rng, html: &str, percent: u32) -> String {
    let mut out = String::with_capacity(html.len() * 2);
    let mut rest = html;
    while let Some(i) = rest
        .find("<div")
        .into_iter()
        .chain(rest.find("<section"))
        .min()
    {
        let Some(end) = rest[i..].find('>').map(|e| i + e + 1) else {
            break;
        };
        out.push_str(&rest[..end]);
        rest = &rest[end..];
        if rng.chance(percent) {
            shadow_root(rng, &mut out, 0);
        }
    }
    out.push_str(rest);
    out
}

fn shadow_root(rng: &mut Rng, s: &mut String, depth: u32) {
    s.push_str(rng.pick(&[
        "<template shadowrootmode=open>",
        "<template shadowrootmode=closed shadowrootclonable>",
    ]));
    s.push_str("<style>");
    for _ in 0..rng.below(4) {
        s.push_str(rng.pick(&[
            ":host { padding: 3px; color: green }",
            ":host(div) p { margin: 5px } :host > div { display: flex }",
            ":host-context(section) { font-size: 13px !important }",
            "::slotted(*) { margin-left: 4px; letter-spacing: 1px }",
            "::slotted(p), ::slotted(div)::before { content: 'x'; padding: 2px }",
            "div::slotted(p) { display: none } slot { font-weight: bold }",
            "div::part(p) { border: 1px solid; line-height: 2 } p { position: relative }",
            "@layer b, a; @layer a { p { width: 50% !important } } @layer b { p { width: 9px } }",
            ":host(:has(p)) { display: grid; grid-template-columns: 1fr 2fr }",
            "@scope (div) to (p) { :scope > * { opacity: .5 } } slot { display: block }",
        ]));
    }
    s.push_str("</style>");
    for _ in 0..1 + rng.below(4) {
        match rng.below(7) {
            0 => s.push_str("<p part=p>part <b>of</b> a tree</p>"),
            1 => s.push_str("<slot>fallback</slot>"),
            2 => s.push_str("text <slot name=a><p>none</p></slot>"),
            3 => s.push_str("<div exportparts=p><p><slot></slot></p></div>"),
            4 if depth < 2 => {
                s.push_str("<div exportparts='p, p: q'>");
                shadow_root(rng, s, depth + 1);
                s.push_str("<slot></slot><p slot=a>slotted on</p></div>");
            }
            5 => s.push_str("<div><p part='p q'>x</p>between<slot></slot></div>"),
            _ => s.push_str("<section>loose <i>text</i></section>"),
        }
    }
    s.push_str("</template>");
}

/// In a `mixed` container, sometimes, inline content between its blocks (which box generation
/// wraps in an anonymous block): text, and an inline element, with generated content at times.
fn relayout_mixed_run(rng: &mut Rng, s: &mut String, langs: &[&str], greek: bool, mixed: bool) {
    if !mixed || !rng.chance(50) {
        return;
    }
    s.push_str(&relayout_text(rng, greek));
    if rng.chance(50) {
        s.push(' ');
        let tag = *rng.pick(&["span", "em", "b"]);
        if rng.chance(30) {
            // `::before` or `::after` strings from the sheet.
            s.push('<');
            s.push_str(tag);
            s.push_str(rng.pick(&[
                " class=bef>",
                " class=aft>",
                " class=\"bef aft\">",
                " class=q>",
                " class=cn>",
                " class=\"qq cs\" title=x>",
                " class=nq>",
                " class=hn>",
                " class=hr>",
            ]));
        } else {
            relayout_open(rng, s, tag, langs);
        }
        s.push_str(&relayout_text(rng, greek));
        s.push_str("</");
        s.push_str(tag);
        s.push_str("> ");
    }
}

fn relayout_block(rng: &mut Rng, s: &mut String, langs: &[&str], greek: bool, depth: u32) {
    match rng.below(if depth == 0 { 4 } else { 12 }) {
        // Plain text paragraphs, the common case and what the cache reuses.
        0..=2 => {
            if rng.chance(15) {
                // Generated text that reads counters, quotes and attributes (box generation
                // keeps such blocks and computes their text again).
                s.push_str(rng.pick(&[
                    "<p class=cnt>",
                    "<p class=\"q cn\">",
                    "<p class=qq title=w>",
                    "<p class=\"cs nq\">",
                    "<p class=\"cnt at\" title=v>",
                    "<p class=hn>",
                    "<p class=\"hn hs\">",
                    "<p class=\"hr cn\">",
                    "<p class=\"hn q\">",
                ]));
                s.push_str(&relayout_text(rng, greek));
                if rng.chance(40) {
                    let (open, close) = *rng.pick(&[
                        (" <q>", "</q> "),
                        (" <em class=q>", "</em> "),
                        (" <span class=cn>", "</span>"),
                        (" <b class=qq title=z>", "</b> "),
                        (" <i class=hn>", "</i> "),
                        (" <span class=hs>", "</span> "),
                    ]);
                    s.push_str(open);
                    s.push_str(&relayout_text(rng, greek));
                    s.push_str(close);
                }
            } else {
                relayout_open(rng, s, "p", langs);
                s.push_str(&relayout_text(rng, greek));
            }
            s.push_str("</p>");
        }
        3 => {
            // Inline formatting.
            relayout_open(rng, s, "p", langs);
            s.push_str(&relayout_text(rng, greek));
            for _ in 0..1 + rng.below(2) {
                s.push(' ');
                let tag = *rng.pick(&["span", "b", "em", "span"]);
                relayout_open(rng, s, tag, langs);
                s.push_str(&relayout_text(rng, greek));
                if rng.chance(25) {
                    // A line break inside the inline element.
                    relayout_open(rng, s, "br", langs);
                    s.push_str(&relayout_text(rng, greek));
                }
                s.push_str("</");
                s.push_str(tag);
                s.push_str("> ");
                if rng.chance(30) {
                    // A line break between inline elements, with a class (`clr` among them).
                    relayout_open(rng, s, "br", langs);
                }
                s.push_str(&relayout_text(rng, greek));
                if rng.chance(30) {
                    // Atomic inlines: an image of a known size (never loaded) and an
                    // `inline-block` of text.
                    s.push(' ');
                    if rng.chance(50) {
                        s.push_str(rng.pick(&[
                            "<img width=12 height=9>",
                            "<img width=30 height=14 class=va>",
                            "<img width=7 height=21 class=op>",
                        ]));
                    } else {
                        let (open, close) = *rng.pick(&[
                            ("<span class=ib>", "</span>"),
                            ("<b class=\"ib bdr\">", "</b>"),
                            ("<span class=\"ib pad\">", "</span>"),
                            ("<em style=\"display:inline-block\">", "</em>"),
                        ]);
                        s.push_str(open);
                        s.push_str(&relayout_text(rng, greek));
                        s.push_str(close);
                    }
                    s.push_str(&relayout_text(rng, greek));
                }
            }
            s.push_str("</p>");
        }
        4..=5 => {
            let tag = *rng.pick(&["section", "div", "article", "div"]);
            relayout_open(rng, s, tag, langs);
            // Some containers mix inline content with their blocks (the others are what the
            // layout cache reuses whole).
            let mixed = rng.chance(25);
            for _ in 0..1 + rng.below(4) {
                relayout_mixed_run(rng, s, langs, greek, mixed);
                relayout_block(rng, s, langs, greek, depth - 1);
            }
            relayout_mixed_run(rng, s, langs, greek, mixed);
            s.push_str("</");
            s.push_str(tag);
            s.push('>');
        }
        6 => {
            // A float and the text that flows around it.
            let (open, close) = *rng.pick(&[
                ("<div class=fl>", "</div>"),
                ("<div class=fr>", "</div>"),
                ("<span class=fl>", "</span>"),
            ]);
            s.push_str(open);
            s.push_str(&relayout_text(rng, greek));
            s.push_str(close);
            relayout_open(rng, s, "p", langs);
            s.push_str(&relayout_text(rng, greek));
            s.push_str("</p>");
        }
        7 => {
            // A list, or a block formatting context with floats inside.
            if rng.chance(50) {
                relayout_list(rng, s, langs, greek);
            } else {
                relayout_bfc(rng, s, langs, greek, depth);
            }
        }
        9 => {
            // A flex or grid container, or a multi-column one, of blocks.
            s.push_str(rng.pick(&[
                "<div class=fx>",
                "<div class=\"fx fxc\">",
                "<div class=gr>",
                "<div class=mc>",
            ]));
            for _ in 0..1 + rng.below(3) {
                relayout_block(rng, s, langs, greek, depth - 1);
            }
            s.push_str("</div>");
        }
        10 => {
            // A table of text cells.
            s.push_str("<table>");
            for _ in 0..1 + rng.below(2) {
                s.push_str("<tr>");
                for _ in 0..1 + rng.below(3) {
                    relayout_open(rng, s, "td", langs);
                    s.push_str(&relayout_text(rng, greek));
                    s.push_str("</td>");
                }
                s.push_str("</tr>");
            }
            s.push_str("</table>");
        }
        11 => {
            // A numbered list, and a positioned box with an inline-block in its text.
            relayout_list(rng, s, langs, greek);
            s.push_str("<section class=rel><div class=abs>");
            s.push_str(&relayout_text(rng, greek));
            s.push_str("</div><p>");
            s.push_str(&relayout_text(rng, greek));
            s.push_str(" <span class=ib>");
            s.push_str(&relayout_text(rng, greek));
            s.push_str("</span></p></section>");
        }
        _ => {
            // A `display: contents` wrapper or generated content around plain paragraphs.
            s.push_str(rng.pick(&[
                "<div class=dc>",
                "<div class=bef>",
                "<div class=\"aft q\" title=t>",
                "<div class=cr>",
                "<section class=\"cr q\">",
                // A container's own `::before` and `::after` of `attr()`, `counter()` and
                // `counters()`.
                "<div class=\"cs atc\">",
                "<section class=cn title=s>",
                "<div class=\"bef at\" title=\" \">",
            ]));
            for _ in 0..1 + rng.below(3) {
                relayout_block(rng, s, langs, greek, depth - 1);
            }
            s.push_str("</div>");
        }
    }
}

/// A `ul` or `ol` of up to six items (markers outside or inside, of several counter styles
/// through classes, `::marker` content, `start`, `reversed` and `value`), or a `div` or
/// `section` of loose items that count on in an earlier counter, each of text, sometimes with
/// an inline element or a paragraph.
fn relayout_list(rng: &mut Rng, s: &mut String, langs: &[&str], greek: bool) {
    // A `div` of list items resets no counter: its items count on in the counter of an earlier
    // loose list (or a `lr` reset), so an item inserted or removed before it renumbers it.
    let tag = *rng.pick(&["ul", "ol", "ol", "div", "section"]);
    if tag == "ol" && rng.chance(20) {
        s.push_str(rng.pick(&["<ol start=3>", "<ol reversed>", "<ol class=lr>"]));
    } else {
        relayout_open(rng, s, tag, langs);
    }
    for _ in 0..1 + rng.below(6) {
        if rng.chance(30) {
            s.push_str(rng.pick(&[
                "<li class=lin>",
                "<li class=lsd>",
                "<li class=\"lin lsq\">",
                "<li class=lsn>",
                "<li class=mk>",
                "<li class=\"mk lin\">",
                "<li value=7>",
                "<li class=lin value=2>",
            ]));
        } else {
            relayout_open(rng, s, "li", langs);
        }
        s.push_str(&relayout_text(rng, greek));
        match rng.below(4) {
            0 => {
                s.push_str(" <em>");
                s.push_str(&relayout_text(rng, greek));
                s.push_str("</em>");
            }
            1 if rng.chance(50) => {
                s.push_str("<p>");
                s.push_str(&relayout_text(rng, greek));
                s.push_str("</p>");
            }
            _ => {}
        }
        s.push_str("</li>");
    }
    s.push_str("</");
    s.push_str(tag);
    s.push('>');
}

/// A block formatting context (`flow-root` or `overflow: hidden`) holding floats and
/// paragraphs that wrap around them, sometimes in a nested block.
fn relayout_bfc(rng: &mut Rng, s: &mut String, langs: &[&str], greek: bool, depth: u32) {
    let (open, close) = *rng.pick(&[
        ("<div class=bfc>", "</div>"),
        ("<div class=ovc>", "</div>"),
        ("<section class=bfc>", "</section>"),
        ("<div class=\"bfc pad\">", "</div>"),
        // Clipping containers: `hidden` (a formatting context; its text cut off with an
        // ellipsis), `clip` (neither, so its floats reach the content after it), and `auto`,
        // `scroll` and `overflow-x: auto` (which the user scrolls).
        ("<div class=oce>", "</div>"),
        ("<div class=\"ocl pad\">", "</div>"),
        ("<section class=oca>", "</section>"),
        ("<div class=ocs>", "</div>"),
        ("<div class=\"ocx pad\">", "</div>"),
    ]);
    s.push_str(open);
    if rng.chance(30) {
        // Loose text before the blocks (an anonymous block, which takes the clipping
        // container's `text-overflow`).
        s.push_str(&relayout_text(rng, greek));
    }
    for _ in 0..1 + rng.below(3) {
        match rng.below(4) {
            0 => {
                let (open, close) = *rng.pick(&[
                    ("<div class=fl2>", "</div>"),
                    ("<span class=fl>", "</span>"),
                    ("<div class=fr>", "</div>"),
                    // Shrink-to-fit width.
                    ("<div style=\"float:right\">", "</div>"),
                    ("<b style=\"float:left;clear:left\">", "</b>"),
                ]);
                s.push_str(open);
                s.push_str(&relayout_text(rng, greek));
                s.push_str(close);
            }
            1 if depth > 0 => relayout_block(rng, s, langs, greek, depth - 1),
            _ => {
                relayout_open(rng, s, "p", langs);
                s.push_str(&relayout_text(rng, greek));
                s.push_str("</p>");
            }
        }
    }
    s.push_str(close);
}

// ---- frame documents ----

/// Escapes `text` for a double-quoted attribute value: `&` first, then `"`. A nested `srcdoc`
/// is escaped once per level, so the parser of each level gets back the text it was given.
pub fn attr_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

/// `text` as a single-quoted JavaScript string literal that can sit in an inline `<script>`:
/// quotes, backslashes and line breaks escaped, and `<` as `\x3c`, so that no `</script>`
/// can end the element early.
fn js_str(text: &str) -> String {
    let mut s = String::from("'");
    for c in text.chars() {
        match c {
            '\'' => s.push_str("\\'"),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            '<' => s.push_str("\\x3c"),
            '\u{2028}' => s.push_str("\\u2028"),
            '\u{2029}' => s.push_str("\\u2029"),
            c => s.push(c),
        }
    }
    s.push('\'');
    s
}

/// The `style` values frame scripts set and the iframe-level edits choose from.
pub const FRAME_STYLES: &[&str] = &[
    "",
    "width:31px;transition:all 35ms",
    "opacity:.2;transition:opacity 40ms linear",
    "margin-top:6px;letter-spacing:1px;transition:margin-top 30ms,letter-spacing 20ms 10ms",
    "color:rgb(0,0,255);transition:color 30ms",
    "background:rgb(255,0,0)",
    "display:none",
    "display:inline-block;padding:2px;border:1px solid",
    "display:flex",
    "float:left;width:20px",
    "position:absolute;right:0",
    "white-space:pre",
    "font-size:13px",
    "width:50%",
    "overflow:auto;height:12px",
    "column-count:2",
];

/// Rules of the frame sheets beyond [`RELAYOUT_CSS`]: media queries on the frame's own
/// viewport (which iframe size edits flip), hover, and a background whose change is paint only.
const FRAME_EXTRA_CSS: &[&str] = &[
    "@media (min-width: 120px) { p { letter-spacing: 1px } .up { color: green } }",
    "@media (max-width: 90px) { body { font-size: 11px } section { display: none } }",
    "@media (min-height: 100px) { li { margin-bottom: 3px } }",
    "p:hover, span:hover { color: red; padding-left: 2px } div:hover { background: yellow }",
    ".bg { background: rgb(0,128,0) } .bg.op { background: rgb(0,0,128) }",
    "body { background: white } html.dark body { background: rgb(40,40,40); color: white }",
    "iframe { border: 1px solid; width: 60px; height: 40px } .wide iframe { width: 90px }",
];

/// Classes frame scripts set: those of [`RELAYOUT_CSS`] and the extra frame rules.
fn frame_class(rng: &mut Rng) -> String {
    if rng.chance(15) {
        return (*rng.pick(&["bg", "bg op", "wide", "wide bg"])).to_owned();
    }
    relayout_class(rng)
}

/// One statement of a frame script, on the element `x` (any element of the frame's body, or
/// `null`): class, style, attribute and text edits, insertions, moves and removals, edits of
/// the frame's own `<style>` text and of a nested iframe. Each statement is wrapped in a
/// `try` so that one that throws (a move into its own subtree) does not end the others.
fn frame_statement(rng: &mut Rng, depth: u32) -> String {
    let x = format!("var x=P({});", rng.below(64));
    let body = match rng.below(14) {
        0 | 1 => format!("x.className={};", js_str(&frame_class(rng))),
        2 => format!(
            "x.classList.toggle({});",
            js_str(rng.pick(RELAYOUT_CLASSES))
        ),
        3 | 4 => format!("x.style.cssText={};", js_str(rng.pick(FRAME_STYLES))),
        5 => "if(x!==document.body)x.remove();".to_owned(),
        6 => {
            let tag = *rng.pick(&["p", "span", "div", "li", "section"]);
            let html = format!(
                "<{tag} class=\"{}\">{}</{tag}>",
                frame_class(rng),
                relayout_text(rng, false)
            );
            let at = *rng.pick(&["beforeend", "afterbegin", "afterend", "beforebegin"]);
            format!("x.insertAdjacentHTML('{at}',{});", js_str(&html))
        }
        7 => format!(
            "if(x.firstChild&&x.firstChild.nodeType===3)x.firstChild.data={};else x.textContent={};",
            js_str(&relayout_text(rng, false)),
            js_str(&relayout_text(rng, false))
        ),
        8 => {
            let (attr, value) = *rng.pick(&[
                ("title", "t"),
                ("title", "a longer title"),
                ("id", "a"),
                ("id", "b"),
                ("data-k", "b"),
                ("lang", "tr"),
                ("dir", "rtl"),
                ("hidden", ""),
            ]);
            if rng.chance(30) {
                format!("x.removeAttribute('{attr}');")
            } else {
                format!("x.setAttribute('{attr}','{value}');")
            }
        }
        9 => format!(
            "var y=P({});if(y&&y!==x)y.insertBefore(x,y.firstChild);",
            rng.below(64)
        ),
        10 => {
            // The frame's own sheets: a rule appended to the `<style>` or a new `<style>`.
            let rule = *rng.pick(&[
                "p { margin-left: 3px }",
                ".up { letter-spacing: 2px }",
                "body { font-size: 15px }",
                "li { color: purple }",
                "* { transition: all 20ms }",
            ]);
            if rng.chance(50) {
                format!(
                    "var s=document.querySelector('style');if(s)s.textContent+={};",
                    js_str(rule)
                )
            } else {
                format!(
                    "var s=document.createElement('style');s.textContent={};document.head.appendChild(s);",
                    js_str(rule)
                )
            }
        }
        11 => format!(
            "document.documentElement.className={};",
            js_str(rng.pick(&["", "dark", "up", "dark cap"]))
        ),
        12 => {
            // The nested iframe, as its parent's script sees it: size, `srcdoc`, removal.
            let edit = match rng.below(4) {
                0 => format!(
                    "f.style.width='{}px';f.style.height='{}px';",
                    20 + rng.below(140),
                    20 + rng.below(100)
                ),
                1 if depth < 2 => {
                    format!("f.srcdoc={};", js_str(&frame_doc(rng, depth + 1, false)))
                }
                2 => "f.style.display=f.style.display?'':'none';".to_owned(),
                _ => "f.remove();".to_owned(),
            };
            format!("var f=document.querySelector('iframe');if(f){{{edit}}}")
        }
        _ => {
            if depth < 2 && rng.chance(30) {
                let doc = attr_escape(&frame_doc(rng, depth + 1, false));
                format!(
                    "x.insertAdjacentHTML('beforeend',{});",
                    js_str(&format!("<iframe srcdoc=\"{doc}\"></iframe>"))
                )
            } else {
                format!(
                    "x.appendChild(document.createTextNode({}));",
                    js_str(&relayout_text(rng, false))
                )
            }
        }
    };
    format!("try{{{x}{body}}}catch(e){{}}")
}

/// A frame script: helpers, then a few batches of [`frame_statement`]s, each run at once, by a
/// timer, an interval that stops itself, an animation frame or a `message` from the page.
fn frame_script(rng: &mut Rng, depth: u32) -> String {
    let mut s = String::from(
        "<script>function P(i){var b=document.body;if(!b)return null;\
         var l=b.getElementsByTagName('*');return l.length?l[i%l.length]:b}",
    );
    for _ in 0..1 + rng.below(4) {
        let mut batch = String::new();
        for _ in 0..1 + rng.below(4) {
            batch.push_str(&frame_statement(rng, depth));
        }
        match rng.below(6) {
            0 => s.push_str(&batch),
            1 | 2 => s.push_str(&format!(
                "setTimeout(function(){{{batch}}},{});",
                rng.below(80)
            )),
            3 => s.push_str(&format!(
                "(function(){{var n=0,h=setInterval(function(){{if(++n>{})clearInterval(h);{batch}}},{});}})();",
                1 + rng.below(3),
                5 + rng.below(30)
            )),
            4 => s.push_str(&format!("requestAnimationFrame(function(){{{batch}}});")),
            _ => s.push_str(&format!(
                "addEventListener('message',function(){{{batch}}});"
            )),
        }
    }
    s.push_str("</script>");
    s
}

/// A small frame document at `depth` (1 for a frame of the page, at most 2): its own sheet
/// (some of [`RELAYOUT_CSS`], transitions, media queries on its viewport), a few blocks, at
/// depth 1 sometimes a nested `srcdoc` iframe, and with `scripting` sometimes a frame script
/// that edits the frame's own document.
pub fn frame_doc(rng: &mut Rng, depth: u32, scripting: bool) -> String {
    let mut s = String::from("<!DOCTYPE html><style>");
    s.push_str(RELAYOUT_CSS);
    match rng.below(6) {
        0 | 1 => s.push_str(RELAYOUT_TRANSITION_CSS),
        2 => s.push_str(TRANSITION_ALL_CSS),
        _ => {}
    }
    if rng.chance(30) {
        s.push_str(RELAYOUT_COMBINATOR_CSS);
    }
    for _ in 0..rng.below(4) {
        s.push_str(rng.pick(FRAME_EXTRA_CSS));
    }
    s.push_str("</style><body");
    if rng.chance(30) {
        s.push_str(&format!(" class=\"{}\"", frame_class(rng)));
    }
    s.push('>');
    let langs: &[&str] = &["en", "tr", "de", ""];
    for _ in 0..1 + rng.below(3) {
        relayout_block(rng, &mut s, langs, false, 1);
        if depth < 2 && rng.chance(20) {
            s.push_str(&frame_iframe(rng, depth + 1, scripting));
        }
    }
    if scripting && rng.chance(60) {
        s.push_str(&frame_script(rng, depth));
    }
    s
}

/// An `<iframe srcdoc>` element holding a [`frame_doc`] at `depth`, with a size, sometimes a
/// border, `display` or `sandbox` attribute.
pub fn frame_iframe(rng: &mut Rng, depth: u32, scripting: bool) -> String {
    let mut s = String::from("<iframe");
    if rng.chance(70) {
        s.push_str(&format!(
            " style=\"width:{}px;height:{}px{}\"",
            30 + rng.below(200),
            20 + rng.below(120),
            rng.pick(&["", ";border:0", ";display:block", ";border:3px solid"])
        ));
    }
    if rng.chance(25) {
        s.push_str(rng.pick(&[
            " sandbox",
            " sandbox=allow-scripts",
            " sandbox=\"allow-scripts allow-same-origin\"",
            " sandbox=allow-same-origin",
        ]));
    }
    s.push_str(" srcdoc=\"");
    s.push_str(&attr_escape(&frame_doc(rng, depth, scripting)));
    s.push_str("\"></iframe>");
    s
}

/// A page for the frames target: some paragraphs and one to three `srcdoc` iframes (see
/// [`frame_iframe`]); with `scripting`, sometimes a page script that posts messages to the
/// frames, which their `message` listeners answer with edits.
pub fn frames_page(rng: &mut Rng, scripting: bool) -> String {
    let mut s = String::from(
        "<!DOCTYPE html><style>body{margin:2px} p{margin:1px} .row iframe{display:inline-block}</style>",
    );
    for _ in 0..1 + rng.below(3) {
        if rng.chance(40) {
            s.push_str("<p>");
            s.push_str(&relayout_text(rng, false));
            s.push_str("</p>");
        }
        if rng.chance(25) {
            s.push_str("<div class=row>");
            s.push_str(&frame_iframe(rng, 1, scripting));
            s.push_str("</div>");
        } else {
            s.push_str(&frame_iframe(rng, 1, scripting));
        }
    }
    if scripting && rng.chance(50) {
        s.push_str(&format!(
            "<script>var n=0,h=setInterval(function(){{var f=document.getElementsByTagName('iframe');\
             for(var i=0;i<f.length;i++)if(f[i].contentWindow)f[i].contentWindow.postMessage('m','*');\
             if(++n>{})clearInterval(h);}},{});</script>",
            1 + rng.below(3),
            10 + rng.below(40)
        ));
    }
    s
}

/// Valid wire messages and bare metadata for the IPC decoder.
/// A byte that steers the target, then a server's frames or its answer to the handshake.
pub fn websocket(rng: &mut Rng) -> Vec<u8> {
    let mut out = vec![rng.next_u32() as u8];
    if rng.below(4) == 0 {
        let mut head = String::from("HTTP/1.1 101 Switching Protocols\r\n");
        const LINES: [&str; 12] = [
            "Upgrade: websocket",
            "Connection: keep-alive, Upgrade",
            "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=",
            "Sec-WebSocket-Protocol: chat",
            "Sec-WebSocket-Protocol: v2",
            "Sec-WebSocket-Extensions: permessage-deflate",
            "Sec-WebSocket-Extensions:",
            "Set-Cookie: a=b; HttpOnly",
            "Sec-WebSocket-Accept: x",
            "X:\u{e9}",
            "no colon",
            "",
        ];
        for (i, line) in LINES.iter().enumerate() {
            // Mostly what a server must say, now and then something else.
            if rng.below(8) < if i < 3 { 7 } else { 1 } {
                head.push_str(line);
                head.push_str("\r\n");
            }
        }
        head.push_str("\r\n");
        out.extend(head.into_bytes());
        return out;
    }
    for _ in 0..1 + rng.below(6) {
        let opcode = [0, 1, 1, 2, 8, 9, 10, 3][rng.below(8) as usize];
        let last = if rng.below(4) == 0 { 0 } else { 0x80 };
        let odd = if rng.below(16) == 0 { 0x40 } else { 0 };
        let mut payload = match rng.below(4) {
            0 => Vec::new(),
            1 => "text Å🌍".as_bytes().to_vec(),
            2 => vec![b'a'; rng.below(300) as usize],
            _ => (0..rng.below(20)).map(|_| rng.next_u32() as u8).collect(),
        };
        if opcode == 8 && rng.below(4) != 0 {
            payload.truncate(120);
            let code: u16 = [1000, 1001, 1005, 3000, 4999, 5000][rng.below(6) as usize];
            payload.splice(0..0, code.to_be_bytes());
        }
        out.push(opcode | last | odd);
        match payload.len() {
            n if rng.below(32) == 0 => {
                // A length that the bytes do not keep.
                out.push(127);
                out.extend((n as u64).wrapping_mul(u64::MAX / 3).to_be_bytes());
            }
            n @ 0..=125 => out.push(n as u8),
            n => {
                out.push(126);
                out.extend((n as u16).to_be_bytes());
            }
        }
        out.extend(payload);
    }
    if rng.below(4) == 0 {
        out.truncate(1 + rng.below(out.len() as u32) as usize);
    }
    out
}

/// One of the socket steps of the pipe, with its payload.
fn socket(rng: &mut Rng) -> (lode_ipc::Socket, Vec<u8>) {
    use lode_ipc::Socket;
    let act = match rng.below(9) {
        0 => Socket::Open {
            url: "wss://site.test/live".into(),
            protocols: vec!["chat".into(); rng.below(33) as usize],
            cookie: (rng.below(2) == 0).then(|| "a=b".into()),
        },
        1 => return (Socket::Text, "text Å🌍".as_bytes().to_vec()),
        2 => return (Socket::Binary, vec![0xff; rng.below(40) as usize]),
        3 => Socket::Close {
            code: (rng.below(2) == 0).then_some(1000),
            reason: "r".repeat(rng.below(124) as usize),
        },
        4 => Socket::Read(rng.next_u32()),
        5 => Socket::Drop,
        6 => Socket::Opened {
            protocol: "chat".into(),
            cookies: vec!["a=b; HttpOnly".into(); rng.below(3) as usize],
        },
        7 => Socket::Sent(rng.next_u32()),
        _ => Socket::failed(),
    };
    (act, vec![])
}

pub fn ipc(rng: &mut Rng) -> Vec<u8> {
    use lode_ipc::{Kind, Message, Size, send};
    let size = Size {
        width: 2,
        height: 2,
        scale: 1.,
    };
    let shown = rng.below(4) != 0;
    let surface = lode_ipc::Surface {
        id: 1,
        pointer: rng.below(2) == 0,
        inert: rng.below(2) == 0,
        shown,
        linear: match rng.below(4) {
            0 => [0., 1., -1., 0.],
            1 => [2., 0.5, -1., 0.25],
            2 => [-1., 0., 0., 1.],
            _ => [1., 0., 0., 1.],
        },
        x: rng.below(2_000_001) as i32 - 1_000_000,
        y: 1,
        size: if shown {
            size
        } else {
            Size {
                width: 1,
                height: 1,
                ..size
            }
        },
        url: "https://child.example/".into(),
        names_owner: rng.below(2) == 0,
        foreign: rng.below(2) == 0,
        post: (rng.below(2) == 0).then(|| "text/plain".into()),
        name: (rng.below(2) == 0).then(|| "\"".repeat(rng.below(2049) as usize)),
        sandbox: Some("allow-scripts".into()),
        scrolls: true,
    };
    let page = "https://site.test/a?b".to_string();
    let (message, body) = match rng.below(30) {
        28 | 29 => {
            let (act, body) = socket(rng);
            (Message::Socket { id: 1, act }, body)
        }
        22 => {
            let content = lode_ipc::Content {
                text: "line Å\n".repeat(rng.below(40) as usize),
                controls: vec![
                    lode_ipc::Control {
                        role: "link".into(),
                        link: Some(page),
                        point: (rng.below(2) == 0).then_some((1.5, 2.)),
                        ..Default::default()
                    };
                    rng.below(5) as usize
                ],
                ..Default::default()
            };
            (Message::Content, content.to_bytes())
        }
        23 => (
            Message::Read {
                whole: rng.below(2) == 0,
            },
            vec![],
        ),
        24 if rng.below(2) == 0 => (Message::Reveal(rng.below(1000) as u16), vec![]),
        24 => (Message::Point(Some((1., -2.5))), vec![]),
        25 => (Message::Cookies { url: page }, vec![]),
        26 => (
            Message::SetCookie {
                url: page,
                value: "a=b; Path=/; Max-Age=9".repeat(rng.below(9) as usize),
            },
            vec![],
        ),
        27 => (
            Message::CookieList(vec![
                lode_ipc::Cookie {
                    name: "n".into(),
                    value: "v".into(),
                    domain: None,
                    path: "/".into(),
                    secure: rng.below(2) == 0,
                    expires: Some(1),
                    same_site: 'L',
                };
                rng.below(6) as usize
            ]),
            vec![],
        ),
        20 => (Message::Copy, vec![]),
        21 => (
            Message::Paste,
            "text Å🌍".repeat(rng.below(40) as usize).into_bytes(),
        ),
        18 => (
            Message::Find(lode_ipc::Find::Select(1 + rng.below(1000) as u16)),
            vec![],
        ),
        19 => (Message::Zoom((1 + rng.below(20)) as f32 * 0.25), vec![]),
        9 if rng.below(2) == 0 => {
            // Bare metadata also exercises omitted optional fields.
            return br#"{"Update":{"quiet":true,"zoom":1,"title":"","events":"","pending":false,"url":"https://owner.example/"}}"#.to_vec();
        }
        17 => (
            Message::Find(lode_ipc::Find::Set {
                query: "Lodestone".repeat(rng.below(29) as usize),
                case_sensitive: rng.below(2) == 0,
                whole_word: rng.below(2) == 0,
                ignore_accents: rng.below(2) == 0,
            }),
            vec![],
        ),
        16 => (Message::FitReading, vec![]),
        14 => (Message::QueryCapture, vec![]),
        15 => (Message::Captured(rng.below(2) == 0), vec![]),
        8 => (Message::Advance(rng.below(2) == 0), vec![]),
        9 => (Message::SetFocus(Some(1)), vec![]),
        10 => (Message::QueryFocus, vec![]),
        11 => (
            Message::Focused {
                id: None,
                exit: true,
            },
            vec![],
        ),
        12 => (
            Message::Open {
                zoom: 1.,
                url: "https://owner.example/".into(),
                referrer: (rng.below(2) == 0).then(|| "https://other.test/".into()),
                size: surface.size,
                local: false,
                remote: false,
                container: Some(surface),
                ancestors: vec!["https://top.example".into(); rng.below(4) as usize],
                scripts: true,
                full: false,
                events: false,
                window: false,
            },
            vec![],
        ),
        13 if rng.below(3) == 0 => (Message::FontSet(vec![3, 4]), b"abcde12".to_vec()),
        13 if rng.below(2) == 0 => (Message::FontsReceived, vec![]),
        13 if rng.below(2) == 0 => {
            return br#"{"Update":{"zoom":1,"title":"","events":"","pending":false,
                "download":["https://owner.example/file","data.txt"],"url":"https://owner.example/"}}"#.to_vec();
        }
        13 if rng.below(2) == 0 => {
            return br#"{"Update":{"zoom":1,"title":"","events":"","pending":false,"leave":
                {"url":"https://other.test/","named":true,"link":false,"replaces":true,
                "top":true,"post":"text/plain"},"url":"https://owner.example/"}}"#
                .to_vec();
        }
        13 if rng.below(2) == 0 => (
            Message::Move {
                id: 2,
                origin: "https://other.test".into(),
            },
            vec![],
        ),
        13 if rng.below(3) == 0 => (Message::Moved(true), vec![]),
        13 if rng.below(3) == 0 => (Message::TakeForm(2), vec![]),
        13 if rng.below(3) == 0 => (Message::Form, b"a=1".to_vec()),
        13 => (Message::Survey, vec![]),
        4 => (Message::Surfaces(vec![surface]), vec![]),
        5 => (
            Message::Exchange {
                id: 2,
                loaded: true,
            },
            br#"{"root":["ref",0],"nodes":[{"properties":[["a",1]]}]}"#.to_vec(),
        ),
        6 => (Message::Mask(1), vec![]),
        0 => (Message::Frame(size), vec![0; 16]),
        1 => (
            Message::Fetched {
                id: 3,
                response: Some((200, vec![("x".into(), "y".into())])),
            },
            vec![1],
        ),
        2 => (
            Message::Fetch {
                id: 2,
                url: "https://site.test".into(),
                kind: Kind::Connect,
                method: lode_ipc::Method::Post,
                headers: vec![("x-a".into(), "b".repeat(rng.below(99) as usize))],
                content_type: Some("text/plain".into()),
                referrer: (rng.below(2) == 0).then(|| "https://site.test/a".into()),
                credentials: rng.below(2) == 0,
                discreet: rng.below(2) == 0,
                cookie: (rng.below(2) == 0).then(|| "a=b".into()),
                from: (rng.below(2) == 0).then(|| "https://other.test/".into()),
                posted: (rng.below(2) == 0).then(|| "https://other.test/".into()),
            },
            vec![7; rng.below(64) as usize],
        ),
        3 => (Message::Resize(size), vec![]),
        _ => (Message::Tick, vec![]),
    };
    let mut bytes = Vec::new();
    send(&mut bytes, &message, &body).unwrap();
    if rng.below(2) == 0 {
        bytes.drain(..12);
    }
    bytes
}
