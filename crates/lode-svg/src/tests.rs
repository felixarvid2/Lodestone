use super::*;
fn image(s: &str) -> DecodedImage {
    decode(s.as_bytes(), &ImageLimits::DEFAULT).unwrap()
}
fn px(i: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
    let start = ((i.width() * y + x) * 4) as usize;
    i.rgba()[start..start + 4].try_into().unwrap()
}
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn intrinsic_viewbox_meet_and_stretch() {
    let i = image(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40px" height="20" viewBox="1 1 4 4">
    <rect x="1" y="1" width="100%" height="100%" fill="red"/></svg>"#,
    );
    assert_eq!((i.width(), i.height()), (40, 20));
    assert_eq!(px(&i, 5, 10), [0; 4]);
    assert_eq!(px(&i, 15, 12), RED);
    let i = image(
        r#"<svg viewBox="0 0 2 3" width="20"><rect width="100%" height="100%" fill="blue"/></svg>"#,
    );
    assert_eq!((i.width(), i.height()), (20, 30));
    assert_eq!(px(&i, 15, 25), BLUE);
    let i = image(
        r#"<svg width="30" height="10" viewBox="0 0 1 1" preserveAspectRatio="none">
        <circle cx=".5" cy=".5" r=".5" fill="red"/></svg>"#,
    );
    assert_eq!(px(&i, 4, 5), RED);
}
/// Without the variables of a page a `var()` in an image is its fallback, or what the image says.
#[test]
fn variables_of_an_image() {
    for (attributes, inside, expected) in [
        ("", r#"fill="var(--a, blue)""#, BLUE),
        ("", r#"fill="var(--a, var(--b,rgb(0, 0, 255)))""#, BLUE),
        ("", r#"fill="var( --a )""#, RED),
        (
            r#"style="--a:var(--b);--b:blue""#,
            r#"style="fill:var(--a,red)""#,
            BLUE,
        ),
        (r#"style="--a:var(--a)""#, r#"fill="var(--a, blue)""#, BLUE),
        ("", r#"fill="blue" opacity="var(--a)""#, BLUE),
    ] {
        let i = image(&format!(
            r#"<svg width="4" height="4" fill="red" {attributes}><path d="M0 0h4v4h-4z" {inside}/></svg>"#
        ));
        assert_eq!(px(&i, 1, 1), expected, "{attributes} {inside}");
    }
}
/// The natural sizes are those of `<img>` in Chromium.
#[test]
fn an_image_says_what_it_knows_of_its_size() {
    let view = r#"viewBox="0 0 20 10""#;
    for (attrs, pixels, expected) in [
        ("", (300, 150), (None, None, None)),
        (view, (300, 150), (None, None, Some(2.0))),
        (r#"viewBox="0 0 10 20""#, (75, 150), (None, None, Some(0.5))),
        (
            r#"width="40" height="30""#,
            (40, 30),
            (Some(40.0), Some(30.0), Some(4.0 / 3.0)),
        ),
        (r#"width="40""#, (40, 150), (Some(40.0), None, None)),
        (
            &format!(r#"height="30" {view}"#),
            (60, 30),
            (None, Some(30.0), Some(2.0)),
        ),
        (
            &format!(r#"width="100%" height="100%" {view}"#),
            (300, 150),
            (None, None, Some(2.0)),
        ),
        (
            r#"width="0" height="30""#,
            (1, 30),
            (Some(0.0), Some(30.0), None),
        ),
        (r#"viewBox="0 0 0 10""#, (300, 150), (None, None, None)),
        (
            r#"width="4em" height="8" viewBox="0 0 20px 10""#,
            (64, 8),
            (Some(64.0), Some(8.0), Some(8.0)),
        ),
        (
            &format!(r#"style="width:50px;height:20px" {view}"#),
            (300, 150),
            (None, None, Some(2.0)),
        ),
        (
            &format!(r#"{view} preserveAspectRatio="none""#),
            (300, 150),
            (None, None, Some(2.0)),
        ),
        (
            r#"width="20.6" height="10.3""#,
            (21, 10),
            (Some(20.6), Some(10.3), Some(2.0)),
        ),
    ] {
        let i = image(&format!("<svg {attrs}><rect width='9' height='9'/></svg>"));
        let n = i.natural_size();
        assert_eq!((i.width(), i.height()), pixels, "{attrs}");
        assert_eq!((n.width, n.height), (expected.0, expected.1), "{attrs}");
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(
            n.ratio
                .zip(expected.2)
                .map_or(n.ratio == expected.2, |(a, b)| near(a, b)),
            "{attrs}"
        );
    }
}

#[test]
fn an_image_is_drawn_again_for_each_size() {
    let content = "<rect x='10' width='10' height='10' fill='red'/>";
    let at = |attrs: &str, size: (f32, f32), scale: f32| {
        let i = image(&format!("<svg {attrs}>{content}</svg>"));
        assert!(i.is_drawing());
        i.drawn_at(size, (size.0 * scale, size.1 * scale)).unwrap()
    };
    // A sharp edge at half the width, at one and at three pixels to the px.
    let i = at("viewBox='0 0 20 10'", (200.0, 100.0), 1.0);
    assert_eq!((i.width(), i.height()), (200, 100));
    assert_eq!((px(&i, 99, 50), px(&i, 100, 50)), ([0; 4], RED));
    let i = at("viewBox='0 0 20 10'", (20.0, 10.0), 3.0);
    assert_eq!((px(&i, 29, 15), px(&i, 30, 15)), ([0; 4], RED));
    // In other proportions the viewBox keeps its own, also in an image with a size.
    for attrs in [
        "viewBox='0 0 20 10'",
        "width='40' height='90' viewBox='0 0 20 10'",
    ] {
        let i = at(attrs, (40.0, 40.0), 1.0);
        assert_eq!(
            [px(&i, 30, 9), px(&i, 30, 10), px(&i, 30, 30)],
            [[0; 4], RED, [0; 4]]
        );
    }
    // Without one the content of the natural size is stretched.
    let i = at("width='20' height='10'", (40.0, 40.0), 1.0);
    assert_eq!(
        [px(&i, 19, 20), px(&i, 20, 1), px(&i, 20, 39)],
        [[0; 4], RED, RED]
    );
    // Without any size nothing is.
    let i = at("", (40.0, 40.0), 1.0);
    assert_eq!(
        [px(&i, 19, 9), px(&i, 20, 9), px(&i, 19, 10)],
        [RED, [0; 4], [0; 4]]
    );
    assert_eq!(
        px(&at("viewBox='0 0 0 9'", (40.0, 40.0), 1.0), 15, 5),
        [0; 4]
    );
}

#[test]
fn a_doctype_that_declares_nothing_is_skipped() {
    let svg = "<svg width='4' height='4'><rect width='4' height='4' fill='red'/></svg>";
    for before in [
        "<!DOCTYPE svg>",
        "<?xml version='1.0'?>\n<!-- <!DOCTYPE x> > -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n",
        "<!DOCTYPE svg SYSTEM 'a>b'>",
        "<!DOCTYPE svg []>",
        "<!DOCTYPE svg [<!ENTITY a 'b'>\n<!-- ]> --><!ATTLIST svg a CDATA '>'> ] >",
    ] {
        assert_eq!(px(&image(&format!("{before}{svg}")), 2, 2), RED, "{before}");
    }
    for before in [
        "<!DOCTYPE svg [<!ENTITY a 'b'>",
        "<!DOCTYPE svg [%a;]>",
        "<!DOCTYPE svg SYSTEM 'a>",
        "<!DOCTYPE svg",
        "<!-- <!DOCTYPE svg>",
        "<!DOCTYPE svg><!DOCTYPE svg>",
    ] {
        let s = format!("{before}{svg}");
        assert!(
            decode(s.as_bytes(), &ImageLimits::DEFAULT).is_err(),
            "{before}"
        );
    }
}

/// Drawing programs declare the namespaces they use as entities.
#[test]
fn entities_of_plain_text_are_put_in() {
    let doctype = r#"<?xml version="1.0"?>
        <!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/x.dtd" [
            <!ENTITY ns_svg "http://www.w3.org/2000/svg">
            <!ENTITY side '4'><!ENTITY side "9">
            <!ENTITY markup "<rect/>"><!ENTITY nested "&side;"><!ENTITY file SYSTEM "a.txt">
        ]>"#;
    let svg = |s: &str| {
        format!("{doctype}<svg xmlns='&ns_svg;' width='&side;' height='4'>{s}</svg>").into_bytes()
    };
    let good = svg(
        "<!-- &side; --><style><![CDATA[rect{fill:red}]]></style><rect width='&side;' height='4'/>",
    );
    let i = decode(&good, &ImageLimits::DEFAULT).unwrap();
    assert_eq!((i.width(), i.height()), (4, 4));
    assert_eq!(px(&i, 3, 3), RED);
    for bad in ["&markup;", "&nested;", "&file;", "&other;"] {
        assert!(decode(&svg(bad), &ImageLimits::DEFAULT).is_err(), "{bad}");
    }
    // What comes out is no longer than a file may be.
    let long = format!("<!DOCTYPE svg [<!ENTITY a '{}'>]>", "a".repeat(1000));
    let many = |n| {
        format!(
            "{long}<svg width='4' height='4'><desc>{}</desc></svg>",
            "&a;".repeat(n)
        )
    };
    assert!(decode(many(4000).as_bytes(), &ImageLimits::DEFAULT).is_ok());
    assert!(decode(many(5000).as_bytes(), &ImageLimits::DEFAULT).is_err());
}

#[test]
fn a_large_drawing_is_shown() {
    let mut s = String::from("<svg width='100' height='100'>");
    for i in 0..10_000 {
        s += &format!(
            "<path class='some-longer-name' d='M{} {}h1v1h-1z' fill='#f00'/>",
            i % 100,
            i / 100
        );
    }
    s += &format!("<desc>{}</desc></svg>", "x".repeat(2 << 20));
    let i = image(&s);
    assert_eq!((px(&i, 0, 0), px(&i, 99, 99)), (RED, RED));
}

#[test]
fn style_symbol_transform_and_clip() {
    let i = image(
        r##"<svg width="32" height="32" viewBox="0 0 32 32"><style>rect{fill:green}.a{fill:red}#b{fill:blue}</style>
    <defs><symbol id="sym" viewBox="0 0 4 4"><rect width="4" height="4" class="a"/></symbol>
    <clipPath id="hole"><circle cx="8" cy="8" r="6"/></clipPath></defs>
    <g transform="translate(2 2)" clip-path="url(#hole)"><use width="16" height="16" href="#sym"/></g>
    <rect x="24" width="8" height="32" fill="red" id="b"/><rect x="24" width="8" height="8" style="fill:red"/>
    </svg>"##,
    );
    assert_eq!(px(&i, 10, 10), RED);
    assert_eq!(px(&i, 2, 2), [0; 4]);
    assert_eq!(px(&i, 28, 21), BLUE);
    assert_eq!(px(&i, 28, 3), RED);
}
/// A group, what a `<use>` shows and a picture turn about the middle of what is in them.
#[test]
fn the_box_of_a_group_is_that_of_its_content() {
    const TURN: &str = "transform-box:fill-box;transform-origin:center;transform:rotate(90deg)";
    // 40x20 at (50, 30) becomes 20x40 at (60, 20).
    let bar = "<rect x='50' y='30' width='40' height='20' fill='red'/>";
    for content in [
        format!("<g style='{TURN}'>{bar}</g>"),
        format!(
            "<g style='{TURN}'><g transform='translate(5 0)'><g transform='translate(-5 0)'>{bar}</g></g></g>"
        ),
        format!(
            "<g style='{TURN}'><rect x='50' y='30' width='20' height='20' fill='red'/><rect x='70' y='30' width='20' height='20' fill='red'/></g>"
        ),
        format!(
            "<defs><rect id='r' x='50' y='30' width='40' height='20' fill='red'/></defs><use href='#r' style='{TURN}'/>"
        ),
    ] {
        let i = image(&format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='120' height='80'>{content}</svg>"
        ));
        for (x, y, red) in [
            (62, 22, true),
            (78, 58, true),
            (52, 40, false),
            (88, 40, false),
        ] {
            let got = px(&i, x, y);
            assert_eq!(
                got[3] == 255 && got[0] == 255,
                red,
                "{x} {y} {got:?} {content}"
            );
        }
    }
    // Each level asks for its box, which asks for those within: the budget ends it.
    let deep = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='120' height='80'>{}{bar}{}</svg>",
        format!("<g style='{TURN}'>").repeat(40),
        "</g>".repeat(40)
    );
    assert!(decode(deep.as_bytes(), &ImageLimits::DEFAULT).is_err());
}

#[test]
fn paths_arcs_holes_and_dashed_strokes() {
    let i = image(
        r#"<svg width="50" height="32" viewBox="0 0 50 32">
        <path d="M2 14a12 12 0 1 1 24 0A12 12 0 1 1 2 14zM10 10h8v8H10V10z" fill="red" fill-rule="evenodd"/>
        <line x1="30" x2="50" y1="8" y2="8" stroke="blue" stroke-width="4" stroke-dasharray="5 5"/>
        <path d="M30 20Q30 16 34 20T38 20C40 20 40 22 42 20S44 16 46 20V28H30Z" fill="blue"/>
        </svg>"#,
    );
    assert_eq!(px(&i, 14, 14), [0; 4]);
    assert_eq!(px(&i, 5, 14), RED);
    assert_eq!(px(&i, 32, 8), BLUE);
    assert_eq!(px(&i, 37, 8), [0; 4]);
    assert_eq!(px(&i, 34, 25), BLUE);
}
#[test]
fn gradients_and_group_opacity() {
    let i = image(
        r##"<svg width="60" height="20" viewBox="0 0 60 20"><defs>
    <linearGradient id="l"><stop offset="0" stop-color="red"/><stop offset="100%" style="stop-color:blue"/></linearGradient>
    <radialGradient id="r" href="#l"/></defs>
    <rect width="20" height="20" fill="url(#l)"/>
    <ellipse cx="30" cy="10" rx="10" ry="10" fill="url(#r)"/>
    <g fill="red" opacity=".5"><polygon points="40,0 60,0 60,20 40,20"/>
      <polyline points="40,0 60,0 60,20 40,20"/></g></svg>"##,
    );
    assert!(px(&i, 1, 10)[0] > 200 && px(&i, 18, 10)[2] > 200);
    assert!(px(&i, 30, 10)[0] > 200 && px(&i, 38, 10)[2] > 200);
    assert!((127..=128).contains(&px(&i, 48, 14)[3]));
}
#[test]
fn bundled_text_and_tspan_draw_ink() {
    let i = image(
        r#"<svg viewBox="0 0 100 32"><text x="2" y="24" font-size="24" fill="red">A<tspan x="53" fill="blue">B</tspan></text></svg>"#,
    );
    assert!(i.rgba().chunks_exact(4).any(|p| p == RED));
    assert!(i.rgba().chunks_exact(4).any(|p| p == BLUE));
}
#[test]
fn inert_content_and_internal_only_references() {
    let i = image(
        r#"<svg viewBox="0 0 10 10" onload="throw 1"><script>throw 1</script>
        <style>@import url(https://other.invalid/file);</style><image href="https://other.invalid/x"/>
        <foreignObject><rect width="10" height="10"/></foreignObject>
        <use href="other.svg#r"/><defs><rect id="r" width="10" height="10"/></defs></svg>"#,
    );
    assert!(i.rgba().iter().all(|&b| b == 0));
}
#[test]
fn malformed_recursive_and_over_budget_documents_are_bounded() {
    for s in [
        "<not-svg/>",
        "<svg>",
        r##"<svg><use id="x" href="#x"/></svg>"##,
        r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///missing">]><svg>&x;</svg>"#,
    ] {
        assert!(decode(s.as_bytes(), &ImageLimits::DEFAULT).is_err(), "{s}");
    }
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(60), "</g>".repeat(60));
    assert!(decode(deep.as_bytes(), &ImageLimits::DEFAULT).is_err());
    for d in ["M1 1 z5", "M30 2 a1e- 1", "é", "L2 2", "M+ 2", "M0,0X0,1"] {
        assert!(path::parse(d, &mut 10).is_none());
    }
}

/// What layers take is given back: only as much as is in use at a time counts.
#[test]
fn many_translucent_layers_are_no_more_than_one() {
    let shape = "<g opacity='.5'><path d='M0 0h9v9H0z' fill='#f00'/></g>".repeat(40);
    let both = "<path d='M20 0h9v9h-9z' fill='#f00' stroke='#f00' opacity='.5'/>".repeat(12);
    let clip = "<clipPath id='c'><path d='M0 0h1000v1000H0z'/></clipPath>";
    let i = image(&format!(
        "<svg width='1000' height='1000'>{clip}<g clip-path='url(#c)'>{shape}{both}</g></svg>"
    ));
    assert!(px(&i, 4, 4)[3] >= 254);
    assert!(px(&i, 24, 4)[3] >= 254);
}

/// The opacity of one shape is that of its paint, without a layer.
#[test]
fn opacity_of_a_shape_with_one_paint_counts_once() {
    for (paint, x) in [
        ("fill='red' fill-opacity='.5'", 15),
        (
            "fill='none' stroke='red' stroke-width='8' stroke-opacity='.5'",
            5,
        ),
    ] {
        let i = image(&format!(
            "<svg width='30' height='30'><rect x='5' y='5' width='20' height='20' {paint} \
             opacity='.5'/><rect width='2' height='2' fill='red'/></svg>"
        ));
        let a = px(&i, x, 15)[3];
        assert!((63..=65).contains(&a), "{paint}: {a}");
        assert_eq!(px(&i, 0, 0), RED);
    }
}

mod filters {
    use super::{image, px};
    use lode_image::DecodedImage;

    fn filtered(attrs: &str, filter: &str, shape: &str) -> DecodedImage {
        image(&format!(
            "<svg width='100' height='100' xmlns='http://www.w3.org/2000/svg'><filter id='f' \
             {attrs}>{filter}</filter><g filter='url(#f)'>{shape}</g></svg>"
        ))
    }
    const BOX: &str = "<rect x='30' y='30' width='40' height='40' fill='#f00'/>";
    const RED: [u8; 4] = [255, 0, 0, 255];
    const NONE: [u8; 4] = [0; 4];

    #[test]
    fn a_blur_spreads_within_the_region() {
        let i = filtered("", "<feGaussianBlur stdDeviation='3'/>", BOX);
        assert_eq!(px(&i, 50, 50), RED);
        let edge = px(&i, 30, 50)[3];
        assert!((120..=155).contains(&edge), "{edge}");
        assert!(px(&i, 27, 50)[3] > 20);
        // The region ends a tenth of the box beyond it.
        assert_eq!(px(&i, 25, 50), NONE);
        let i = filtered(
            "x='-1' width='3'",
            "<feGaussianBlur stdDeviation='3 0'/>",
            BOX,
        );
        assert!(px(&i, 25, 50)[3] > 0);
        assert_eq!(px(&i, 50, 29), NONE);
    }

    /// The chain that design programs write for a shadow.
    #[test]
    fn results_are_found_by_name() {
        let i = filtered(
            "x='0' y='0' width='100' height='100' filterUnits='userSpaceOnUse' \
             color-interpolation-filters='sRGB'",
            "<feFlood flood-opacity='0' result='B'/>\
             <feColorMatrix in='SourceAlpha' values='0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 127 0' \
             result='hard'/><feOffset dx='10' dy='10'/>\
             <feComposite in2='hard' operator='out'/>\
             <feColorMatrix values='0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 0 0 1 0'/>\
             <feBlend in2='B' result='e'/><feBlend in='SourceGraphic' in2='e'/>",
            BOX,
        );
        assert_eq!(px(&i, 50, 50), RED);
        assert_eq!(px(&i, 75, 75), [0, 0, 255, 255]);
        assert_eq!(px(&i, 35, 75), NONE);
    }

    #[test]
    fn primitives_give_what_they_should() {
        let flood = "<feFlood flood-color='#0f0' x='10' y='10' width='10' height='10'/>";
        for (filter, at, expected) in [
            (flood, (15, 15), [0, 255, 0, 255]),
            (flood, (25, 25), NONE),
            ("<feOffset dx='5'/>", (32, 50), NONE),
            ("<feOffset dx='5'/>", (72, 50), RED),
            ("<feOffset in='SourceAlpha'/>", (50, 50), [0, 0, 0, 255]),
            ("<feOffset in='BackgroundImage'/>", (50, 50), NONE),
            (
                "<feMorphology operator='dilate' radius='3'/>",
                (28, 50),
                RED,
            ),
            (
                "<feMorphology operator='dilate' radius='3'/>",
                (26, 50),
                NONE,
            ),
            ("<feMorphology radius='3'/>", (32, 50), NONE),
            ("<feMorphology radius='3'/>", (34, 50), RED),
            ("<feColorMatrix type='saturate' values='1'/>", (50, 50), RED),
            (
                "<feColorMatrix type='luminanceToAlpha' color-interpolation-filters='sRGB'/>",
                (50, 50),
                [0, 0, 0, 54],
            ),
            (
                "<feComponentTransfer><feFuncR type='table' tableValues='1 0'/>\
                 <feFuncG type='linear' intercept='1'/></feComponentTransfer>",
                (50, 50),
                [0, 255, 0, 255],
            ),
            (
                "<feOffset dx='20' result='o'/><feComposite in='SourceGraphic' in2='o' \
                 operator='in'/>",
                (40, 50),
                NONE,
            ),
            (
                "<feOffset dx='20' result='o'/><feMerge><feMergeNode in='o'/>\
                 <feMergeNode in='SourceGraphic'/></feMerge>",
                (85, 50),
                RED,
            ),
            (
                "<feOffset dx='20' result='o'/><feComposite in='SourceGraphic' in2='o' \
                 operator='arithmetic' k2='1' k3='-1'/>",
                (40, 50),
                RED,
            ),
            (
                "<feDropShadow dx='20' dy='0' stdDeviation='0' flood-color='#00f'/>",
                (85, 50),
                [0, 0, 255, 255],
            ),
        ] {
            let i = filtered("x='-1' y='-1' width='3' height='3'", filter, BOX);
            assert_eq!(px(&i, at.0, at.1), expected, "{filter} {at:?}");
        }
    }

    #[test]
    fn a_filter_that_cannot_be_applied_leaves_the_drawing() {
        let long = "<feOffset dx='1'/>".repeat(40);
        for filter in ["<feTurbulence baseFrequency='.1'/>", &long] {
            assert_eq!(px(&filtered("", filter, BOX), 50, 50), RED, "{filter}");
        }
        // One without primitives shows nothing.
        assert_eq!(px(&filtered("", "", BOX), 50, 50), NONE);
        // Much more than there is to spend.
        let s = "<svg width='2000' height='2000'><filter id='f' x='-9' width='99'>\
                 <feMorphology radius='60'/><feGaussianBlur stdDeviation='90'/></filter>\
                 <rect width='2000' height='2000' fill='#f00' filter='url(#f)'/></svg>";
        assert_eq!(px(&image(s), 5, 5), RED);
    }

    /// What is beyond the edge of the image counts for a blur at it.
    #[test]
    fn a_blur_at_the_edge_is_not_paler() {
        let i = filtered(
            "x='-1' y='-1' width='3' height='3'",
            "<feGaussianBlur stdDeviation='5'/>",
            "<rect x='-50' y='-50' width='200' height='200' fill='#f00'/>",
        );
        assert_eq!(px(&i, 0, 0), RED);
        assert_eq!(px(&i, 99, 99), RED);
    }
}

#[test]
fn zero_viewbox_does_not_paint_into_a_nonempty_viewport() {
    for size in ["8 0", "0 8"] {
        let i = image(&format!(
            r#"<svg width="8" height="8" viewBox="0 0 {size}"><rect width="100%" height="100%"/></svg>"#
        ));
        assert!(i.rgba().iter().all(|b| *b == 0));
    }
}

#[test]
fn inherited_paint_order_applies_before_fill() {
    for (order, expected) in [
        ("stroke", RED),
        ("markers stroke fill", RED),
        ("stroke stroke", RED),
        ("normal", BLUE),
        ("fill stroke", BLUE),
    ] {
        let i = image(&format!(
            r#"<svg width="30" height="30"><g paint-order="stroke"><rect style="paint-order:{order}" x="5" y="5" width="20" height="20" fill="red" stroke="blue" stroke-width="8"/></g></svg>"#
        ));
        assert_eq!(px(&i, 6, 12), expected, "{order}");
        assert_eq!(px(&i, 3, 12), BLUE);
    }
}

mod snapshot {
    //! `inline::painted_source` and `draw`: an `<svg>` of a document with its computed styles.
    use super::super::inline::{painted_source, uncovered_rules};
    use super::{BLUE, RED, px};
    use lode_css::{Origin, StyledDocument, compute_styles, parse_stylesheet};
    use lode_dom::{Document, NodeId};
    use lode_image::ImageLimits;

    fn page(body: &str, css: &str) -> (Document, StyledDocument) {
        let doc = lode_html::parse(&format!("<!DOCTYPE html>{body}"));
        let sheet = parse_stylesheet(css, Origin::Author);
        let styled = compute_styles(&doc, &[&sheet]);
        (doc, styled)
    }

    fn find(doc: &Document, id: &str) -> Option<NodeId> {
        let has = |n: &NodeId| doc.element(*n).is_some_and(|e| e.attr("id") == Some(id));
        doc.descendants(doc.root()).find(has)
    }

    fn source(body: &str, css: &str, budget: &mut usize) -> Option<String> {
        let (doc, styled) = page(body, css);
        let id = find(&doc, "x").unwrap();
        painted_source(&doc, &styled, id, budget, "", |i| find(&doc, i), &|_| None)
    }

    #[test]
    fn smil_animated_attributes_reach_the_snapshot() {
        let body = "<svg id=x width='10' height='10'>\
            <polygon id=s points='0,0 4,0 4,4 0,4' fill='red'>\
            <animate attributeName='points' dur='2s' calcMode='discrete' \
             values='0,0 4,0 4,4 0,4;0,0 8,0 8,8 0,8'/></polygon>\
            <circle id=c cx='1' cy='1' r='1'><animate attributeName='r' dur='2s' values='1;3' \
             fill='freeze'/></circle>\
            <rect id=b width='2' height='2'><animate attributeName='fill' dur='2s' \
             values='red;blue' fill='freeze'/></rect></svg>";
        let mut doc = lode_html::parse(&format!("<!DOCTYPE html>{body}"));
        let s = find(&doc, "s").unwrap();
        let c = find(&doc, "c").unwrap();
        let b = find(&doc, "b").unwrap();
        let mut budget = 100_000;
        let xml = crate::inline::source(&doc, s, true, &mut budget).unwrap();
        assert!(xml.contains("points=\"0,0 4,0 4,4 0,4\""), "{xml}");
        doc.set_smil_time(1.5);
        let mut budget = 100_000;
        let xml = crate::inline::source(&doc, s, true, &mut budget).unwrap();
        assert!(xml.contains("points=\"0,0 8,0 8,8 0,8\""), "{xml}");
        // Geometry and presentation values from the cascade.
        let sheet = parse_stylesheet("", Origin::Author);
        let styled = compute_styles(&doc, &[&sheet]);
        let xml = painted_source(
            &doc,
            &styled,
            c,
            &mut budget,
            "",
            |i| find(&doc, i),
            &|_| None,
        )
        .unwrap();
        assert!(xml.contains(" r=\"2.5\""), "{xml}");
        let xml = painted_source(
            &doc,
            &styled,
            b,
            &mut budget,
            "",
            |i| find(&doc, i),
            &|_| None,
        )
        .unwrap();
        assert!(xml.contains("fill:#4000bf"), "{xml}");
        let xml = painted_source(
            &doc,
            &styled,
            s,
            &mut budget,
            "",
            |i| find(&doc, i),
            &|_| None,
        )
        .unwrap();
        assert!(xml.contains("points=\"0,0 8,0 8,8 0,8\""), "{xml}");
        assert!(xml.contains("fill:#ff0000"), "{xml}");
    }

    #[test]
    fn a_reference_comes_along_once_and_a_missing_one_does_not() {
        let body = "<svg><g id=a><use href='#b'/></g><path id=b /></svg>
            <svg id=x><use href='#a'/><use href='#a'/><use href='#none'/><path id=own /><use href='#own'/></svg>";
        let s = source(body, "", &mut 100_000).unwrap();
        for id in ["a", "b", "own"] {
            assert_eq!(s.matches(&format!(" id=\"{id}\"")).count(), 1, "{id}: {s}");
        }
        assert!(s.ends_with("</defs></svg>"), "{s}");
        // Two that refer to each other end.
        let body = "<svg id=y><use id=z href='#x'/></svg><svg id=x><use href='#y'/></svg>";
        assert!(source(body, "", &mut 100_000).is_some());
    }

    #[test]
    fn the_budget_is_spent_and_kept() {
        let mut budget = 100_000;
        let s = source("<svg id=x><path/></svg>", "", &mut budget).unwrap();
        assert_eq!(budget, 100_000 - s.len());
        let mut budget = 20;
        assert!(source("<svg id=x><path/></svg>", "", &mut budget).is_none());
    }

    #[test]
    fn the_document_cannot_write_computed_values() {
        let body = "<svg id=x lode-computed='fill:red'><path lode-computed='fill:red'/></svg>";
        let s = source(body, "", &mut 100_000).unwrap();
        assert!(!s.contains("red"), "{s}");
        let css = "path { fill: url('#a;stroke:red') blue; font-family: 'x;stroke:red' }";
        let s = source("<svg id=x><path/></svg>", css, &mut 100_000).unwrap();
        assert!(!s.contains("red"), "{s}");
    }

    #[test]
    fn it_is_drawn_at_the_size_and_scale_asked_for() {
        let body = "<svg id=x viewBox='0 0 2 1'><path d='M0 0h1v1h-1z'/><path class=b d='M1 0h1v1h-1z'/></svg>";
        let s = source(body, "svg { fill: red } .b { fill: blue }", &mut 100_000).unwrap();
        let mut work = u64::MAX;
        let i = super::super::draw(
            &s,
            (20.0, 10.0),
            2.0,
            &ImageLimits::DEFAULT,
            &mut work,
            &|_| None,
        )
        .unwrap();
        assert_eq!((i.width(), i.height()), (40, 20));
        assert_eq!((px(&i, 19, 10), px(&i, 20, 10)), (RED, BLUE));
        assert!(work < u64::MAX);
        let none = super::super::draw(
            &s,
            (20.0, 10.0),
            2.0,
            &ImageLimits::DEFAULT,
            &mut 0,
            &|_| None,
        );
        assert!(none.is_err());
    }

    /// A symbol has the custom properties of the `<use>` that shows it.
    #[test]
    fn a_symbol_is_drawn_with_the_variables_of_its_use() {
        let body = "<svg style='--a:yellow'><symbol id=s viewBox='0 0 1 1'>
                <path d='M0 0h1v1h-1z' fill='var(--a,rgb(0,0,255))'/></symbol></svg>
            <svg id=x viewBox='0 0 3 1'>
                <use href='#s' width=1 height=1 style='--a:red'/>
                <use href='#s' width=1 height=1 x=1 />
                <use href='#s' width=1 height=1 x=2 class=b /></svg>";
        let css = ".b { --a: var(--c); --c: #f00 }";
        let s = source(body, css, &mut 100_000).unwrap();
        let mut work = u64::MAX;
        let limits = ImageLimits::DEFAULT;
        let i = super::super::draw(&s, (3.0, 1.0), 1.0, &limits, &mut work, &|_| None).unwrap();
        assert_eq!([0, 1, 2].map(|x| px(&i, x, 0)), [RED, BLUE, RED], "{s}");
        // Elsewhere the computed values hold, and no custom property goes along.
        let s = source(
            "<svg id=x style='--a:red'><path fill='var(--a)'/></svg>",
            "",
            &mut 100_000,
        );
        assert!(s.unwrap().contains("fill:#ff0000"));
    }

    #[test]
    fn only_rules_without_a_computed_value_reach_the_drawing() {
        let css = ".a{fill:red}.b{clip-path:url(#c)}.d{mask:url(#m);fill:red}.e{color:red}";
        assert_eq!(
            uncovered_rules(css),
            ".b{clip-path:url(#c)}.d{mask:url(#m);fill:red}"
        );
    }
}

#[test]
fn important_declarations_win_over_the_others() {
    let i = image(
        "<svg width='4' height='1' fill='none'>
        <style>*{fill:red!important;} .b{fill:blue !IMPORTANT} .c{fill:blue}</style>
        <path d='M0 0h1v1h-1z' fill='black'/><path class='b' d='M1 0h1v1h-1z' style='fill:red'/>
        <path class='c' d='M2 0h1v1h-1z' style='fill:blue'/>
        <path d='M3 0h1v1h-1z' style='fill:blue! important'/></svg>",
    );
    assert_eq!([0, 1, 2, 3].map(|x| px(&i, x, 0)), [RED, BLUE, RED, BLUE]);
}

/// The columns with ink in the rows `y`, from the first to the last one.
fn ink(i: &DecodedImage, y: std::ops::Range<u32>) -> Option<(u32, u32)> {
    let mut xs = (0..i.width()).filter(|&x| y.clone().any(|y| px(i, x, y)[3] > 64));
    let first = xs.next()?;
    Some((first, xs.last().unwrap_or(first)))
}
#[test]
fn an_anchor_moves_a_whole_chunk_and_white_space_collapses() {
    let draw = |text: &str| {
        image(&format!(
            r#"<svg width="200" height="60" font-size="20">{text}</svg>"#
        ))
    };
    let one = draw(r#"<text x="100" y="20" text-anchor="middle">abc def</text>"#);
    let spans = draw(
        "<text x=\"100\" y=\"20\" text-anchor=\"middle\">\n  ab<tspan>c </tspan>\n  <tspan>d</tspan>ef  </text>",
    );
    assert_eq!(ink(&one, 0..30), ink(&spans, 0..30));
    // A new position starts a new chunk.
    let two = draw(
        r#"<text x="100" y="20" text-anchor="end">ab<tspan x="100" dy="30">ab</tspan></text>"#,
    );
    assert!(ink(&two, 0..30).is_some());
    assert_eq!(ink(&two, 0..30), ink(&two, 30..60));
    // Every character can have its own.
    let each = draw(r#"<text x="10 60 110" y="20">lll</text>"#);
    let at: Vec<u32> = (0..200).filter(|&x| px(&each, x, 10)[3] > 128).collect();
    assert!(at.iter().any(|x| (60..66).contains(x)) && at.iter().any(|x| (110..116).contains(x)));
}
#[test]
fn text_is_in_the_first_font_there_is() {
    let draw = |family: &str| {
        image(&format!(
            r#"<svg width="200" height="60" font-size="20"><text y="20"{family}>abc</text></svg>"#
        ))
        .rgba()
        .to_vec()
    };
    let sans = draw(r#" font-family="sans-serif""#);
    let serif = draw(r#" font-family="serif""#);
    assert!(sans != serif);
    // The initial font is a serif one, as in browsers.
    assert!(draw("") == serif);
    assert!(draw(r#" font-family="Missing""#) == serif);
    assert!(draw(r#" font-family="Missing, 'Arial', serif""#) == sans);
    assert!(draw(r#" font-family="Missing , sans-serif, 'Times New Roman'""#) == sans);
}
#[test]
fn a_dominant_baseline_moves_the_text() {
    let top = |attr: &str| {
        let i = image(&format!(
            r#"<svg width="60" height="80" font-family="Missing, Arial"><text y="40" font-size="40" {attr}>H</text></svg>"#
        ));
        (0..80).find(|&y| ink(&i, y..y + 1).is_some())
    };
    assert_eq!(top(""), Some(12));
    assert_eq!(top(r#"dominant-baseline="central""#), Some(26));
    assert_eq!(top(r#"dominant-baseline="hanging""#), Some(41));
}

/// Red, green over blue, orange: 4 by 2 px.
const FOUR: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAYAAAB/qH1jAAAAGklEQVR4nGP4z8DwH4QZGqAYyv//fykDGAMA+bYQPbjgOZoAAAAASUVORK5CYII=";
const GREEN: [u8; 4] = [0, 128, 0, 255];
const ORANGE: [u8; 4] = [255, 165, 0, 255];

#[test]
fn a_file_shows_the_pictures_it_carries() {
    // Chromium's pixels: meet, slice, none with an opacity, the natural size, in a clip.
    let i = image(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
        width="200" height="60"><clipPath id="c"><rect x="170" width="10" height="40"/></clipPath>
        <image xlink:href="{FOUR}" width="40" height="40"/>
        <image href="{FOUR}" x="50" width="40" height="40" preserveAspectRatio="xMinYMin slice"/>
        <image href="{FOUR}" x="100" width="40" height="40" preserveAspectRatio="none" opacity=".5"/>
        <image href="{FOUR}" y="50"/>
        <g clip-path="url(#c)"><image href="{FOUR}" x="150" width="40" height="40"/></g></svg>"##
    ));
    assert_eq!([px(&i, 5, 5), px(&i, 5, 35)], [[0; 4]; 2]);
    assert_eq!([px(&i, 5, 12), px(&i, 35, 12)], [RED, GREEN]);
    assert_eq!([px(&i, 5, 27), px(&i, 35, 27)], [BLUE, ORANGE]);
    assert_eq!(
        [px(&i, 55, 5), px(&i, 70, 5), px(&i, 70, 35)],
        [RED, RED, BLUE]
    );
    assert_eq!([px(&i, 49, 5), px(&i, 90, 5)], [[0; 4]; 2]);
    assert_eq!(px(&i, 105, 3), [128, 0, 0, 128]);
    assert_eq!(
        [px(&i, 0, 50), px(&i, 3, 51), px(&i, 4, 50)],
        [RED, ORANGE, [0; 4]]
    );
    assert_eq!(
        [px(&i, 165, 12), px(&i, 175, 12), px(&i, 185, 12)],
        [[0; 4], GREEN, [0; 4]]
    );
}

#[test]
fn a_picture_that_is_not_in_the_file_shows_nothing() {
    let svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>";
    for link in [
        "q.png",
        "https://a.test/q.png",
        "file:///q.png",
        "data:image/png;base64,AAAA",
        "data:",
        "",
        svg,
    ] {
        let link = link.replace('<', "&lt;");
        let i = image(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><image href="{link}"
            width="20" height="10"/><rect width="10" height="10" fill="red"/></svg>"#
        ));
        assert_eq!([px(&i, 5, 5), px(&i, 15, 5)], [RED, [0; 4]], "{link}");
    }
}

/// Thin lines stay when a picture is shown much smaller: every pixel is an average.
#[test]
fn a_picture_shown_smaller_is_averaged() {
    let i = image(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><image href="{FOUR}"
        width="1" height="1" preserveAspectRatio="none"/></svg>"#
    ));
    assert_eq!(px(&i, 0, 0), [128, 73, 64, 255]);
}

#[test]
fn selectors_with_combinators_and_several_classes() {
    let i = image(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="1"><style>
        /* a comment */ #a .x{fill:red} .x{fill:blue} g > .y.z{fill:red} #b>.x{fill:red}
        svg g rect.w{fill:blue} rect.w{fill:red} .y{fill:blue}</style>
        <g id="a"><g><rect class="x" width="1" height="1"/></g></g>
        <rect class="x" x="1" width="1" height="1"/>
        <g><rect class="z y" x="2" width="1" height="1"/><rect class="y" x="3" width="1" height="1"/>
        <rect class="w" x="4" width="1" height="1"/></g>
        <g id="b"><g><rect class="x" x="5" width="1" height="1"/></g></g></svg>"#,
    );
    let row: Vec<_> = (0..6).map(|x| px(&i, x, 0)).collect();
    assert_eq!(row, [RED, BLUE, RED, BLUE, BLUE, BLUE]);
}

#[test]
fn a_clip_costs_no_more_than_the_part_it_shows() {
    // A canvas of 4 million px, with 200 clipped shapes of 100.
    let mut s = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="4000"><clipPath id="c">
        <rect x="2" width="8" height="10"/></clipPath>"#,
    );
    for i in 0..200 {
        s.push_str(&format!(
            r#"<g clip-path="url(#c)" transform="translate(20 {})" opacity=".5"><rect width="20" height="20" fill="red"/></g>"#,
            i * 20
        ));
    }
    s.push_str(r#"<g clip-path="url(#c)" transform="translate(-50 0)"><rect width="9" height="9"/></g></svg>"#);
    let i = image(&s);
    for y in [5, 3985] {
        let at = |x| px(&i, x, y);
        assert_eq!(at(21), [0; 4]);
        assert_eq!(at(25), [128, 0, 0, 128]);
        assert_eq!(at(31), [0; 4]);
    }
    assert_eq!(px(&i, 25, 15), [0; 4]);
}

#[test]
fn a_large_file_has_a_smaller_raster_and_its_own_size() {
    let i =
        image(r#"<svg width="100000" height="1"><rect width="1e6" height="9" fill="red"/></svg>"#);
    assert_eq!((i.width(), i.height()), (4096, 1));
    assert_eq!(i.natural_size().width, Some(100000.0));
    assert_eq!(px(&i, 4000, 0)[0], px(&i, 4000, 0)[3]);
    // Half of it is red, also when it is drawn for a box.
    let s = r#"<svg width="600" height="6000"><rect width="600" height="3000" fill="red"/></svg>"#;
    let i = image(s);
    assert_eq!((i.width(), i.height()), (409, 4096));
    assert_eq!((px(&i, 200, 2000), px(&i, 200, 2100)), (RED, [0; 4]));
    let drawn = i.drawn_at((600., 6000.), (60., 600.)).unwrap();
    assert_eq!((px(&drawn, 20, 290), px(&drawn, 20, 310)), (RED, [0; 4]));
    let limits = ImageLimits {
        max_pixels: 100,
        ..ImageLimits::DEFAULT
    };
    let i = decode(b"<svg viewBox='0 0 6 6' width='60'/>", &limits).unwrap();
    assert!(i.width() * i.height() <= 100 && i.width() >= 9);
}

/// What is drawn on a layer is in the part that the layer knows of, however wide, pointed and
/// turned it is: a layer that is given back checks that it is clear.
#[test]
fn layers_know_where_they_are_drawn_on() {
    let mut seed = 5u32;
    let mut dice = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) % n
    };
    let mut drawn = 0;
    for _ in 0..400 {
        let mut shapes = String::new();
        for _ in 0..1 + dice(2) {
            let at = |dice: &mut dyn FnMut(u32) -> u32| dice(40) as i32 - 20;
            let (a, b, c) = (at(&mut dice), at(&mut dice), at(&mut dice));
            let shape = match dice(5) {
                0 => format!("<path d='M{a},{b} L{c},{a} L{b},{c}' "),
                1 => format!("<path d='M{a},{b} L{c},{b} L{a},{}' ", b + 3),
                2 => format!("<path d='M{a},{b} C{c},{a} {b},{c} {c},{c}z' "),
                3 => format!("<rect x='{a}' y='{b}' width='{}' height='9' ", 1 + dice(60)),
                _ => format!("<line x1='{a}' y1='{b}' x2='{c}' y2='{a}' "),
            };
            let join = ["miter", "round", "bevel"][dice(3) as usize];
            let cap = ["butt", "square", "round"][dice(3) as usize];
            shapes += &format!(
                "{shape} fill='{}' stroke='#00f' stroke-width='{}' stroke-linejoin='{join}' \
                 stroke-linecap='{cap}' stroke-miterlimit='{}' transform='rotate({}) skewX({}) \
                 scale({},1)' vector-effect='{}'/>",
                ["red", "none", "url(#p)"][dice(3) as usize],
                [0, 1, 7, 20][dice(4) as usize],
                [1, 4, 30][dice(3) as usize],
                dice(90),
                dice(50),
                [1, 3][dice(2) as usize],
                ["none", "non-scaling-stroke"][dice(2) as usize],
            );
        }
        let with = [
            "opacity='.5'",
            "clip-path='url(#all)'",
            "clip-path='url(#some)'",
            "mask='url(#m)'",
            "filter='url(#f)'",
            "mask='url(#m)' clip-path='url(#some)' opacity='.7'",
        ];
        let (outer, inner) = (with[dice(6) as usize], with[dice(6) as usize]);
        let xml = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='-150 -150 300 300' width='300' height='300'>\
             <clipPath id='all'><rect x='-150' y='-150' width='300' height='300'/></clipPath>\
             <clipPath id='some'><circle r='99'/></clipPath>\
             <mask id='m'><path d='M-99,-99 L99,-50 L-50,99z' fill='#fff' stroke='#888'/></mask>\
             <filter id='f'><feOffset dx='4' dy='3'/></filter>\
             <pattern id='p' width='9' height='9' patternUnits='userSpaceOnUse'>\
             <rect width='5' height='5' opacity='.5'/><circle r='3'/></pattern>\
             <g {outer}>{shapes}<g {inner}>{shapes}</g></g></svg>"
        );
        let image = decode(xml.as_bytes(), &ImageLimits::default());
        drawn += usize::from(image.is_ok_and(|i| i.rgba().iter().any(|&b| b != 0)));
    }
    assert!(drawn > 200, "{drawn}");
}

/// A clip that has the whole drawing in it changes nothing, whichever way it is written.
#[test]
fn a_clip_around_everything_leaves_all() {
    let draw = |clip: &str| {
        let xml = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'>\
             <clipPath id='c'>{clip}</clipPath><g clip-path='url(#c)'>\
             <circle cx='20' cy='20' r='19.5' fill='red'/></g></svg>"
        );
        let image = decode(xml.as_bytes(), &ImageLimits::default()).unwrap();
        image.rgba().to_vec()
    };
    let whole = draw("<circle cx='20' cy='20' r='99'/>");
    for clip in [
        "<rect width='40' height='40'/>",
        "<path d='M0,0 L40,0 L40,40 L0,40z'/>",
        "<path d='M0,0 L0,40 L40,40 L40,0 L0,0'/>",
        "<rect x='-5' y='-9' width='30' height='30' transform='scale(2)'/>",
        "<circle r='1'/><rect width='40' height='40'/>",
    ] {
        assert!(draw(clip) == whole, "{clip}");
    }
    for clip in [
        "<rect width='40' height='39'/>",
        "<rect width='40' height='40' transform='rotate(9)'/>",
        "<path d='M0,0 L40,40 L40,0 L0,40z'/>",
        "<path d='M0,0 L40,0 L40,40z'/>",
    ] {
        assert!(draw(clip) != whole, "{clip}");
    }
}

/// Whether each point is painted in a 40 px image with `content` in it.
fn painted<const N: usize>(content: &str, points: [(u32, u32); N]) -> [bool; N] {
    let i = image(&format!("<svg width='40' height='40'>{content}</svg>"));
    points.map(|(x, y)| px(&i, x, y)[3] > 127)
}

#[test]
fn a_clip_path_can_be_a_shape_of_css() {
    let at = [(12, 12), (20, 20), (28, 28), (28, 12)];
    let rect = |clip: &str| {
        format!("<rect x='10' y='10' width='20' height='20' style='clip-path:{clip}'/>")
    };
    // From the corner of the box of the element, not that of the viewport.
    for (clip, shown) in [
        ("path(\"M0 0h10v10h-10z\")", [true, false, false, false]),
        ("polygon(0 0,100% 0,100% 110%)", [true; 4]),
        (
            "polygon(evenodd, 0 0, 100% 0, 0 100%)",
            [true, false, false, false],
        ),
        ("circle(25%)", [false, true, false, false]),
        ("circle(5px at right top)", [false, false, false, true]),
        ("ellipse(12px 6px at 50% 100%)", [false, false, true, false]),
        ("inset(0 0 50% 50%)", [false, false, false, true]),
        ("inset(0 0 60%) view-box", [true, false, false, true]),
        ("circle(0)", [false; 4]),
        ("fill-box", [true; 4]),
        // Not a value: as `none`.
        ("path(\"M0 0h10v10h-10z)", [true; 4]),
        ("polygon(0 0, 1)", [true; 4]),
        ("circle(1px 2px)", [true; 4]),
        ("star(5)", [true; 4]),
        ("url(#missing)", [true; 4]),
    ] {
        assert_eq!(painted(&rect(clip), at), shown, "{clip}");
    }
}

#[test]
fn the_shape_of_a_group_clips_all_in_it_with_its_fill_rule() {
    let group = |clip: &str| {
        format!(
            "<g opacity='.9' style='clip-path:{clip}'><rect width='20' height='40'/>\
             <rect x='20' width='20' height='40'/></g>"
        )
    };
    let ring = "\"M0 0h40v40h-40zM10 10h20v20h-20z\"";
    let at = [(5, 5), (20, 20), (35, 35)];
    let rule = |r: &str| painted(&group(&format!("path({r}{ring})")), at);
    assert_eq!(rule("evenodd, "), [true, false, true]);
    assert_eq!(rule(""), [true; 3]);
    // The box with the stroke is the default.
    let stroked = |clip: &str| {
        let s = "stroke='red' stroke-width='10'";
        let r = format!("<rect x='10' y='10' width='20' height='20' {s} clip-path='{clip}'/>");
        painted(&r, [(7, 7), (17, 17)])
    };
    assert_eq!(stroked("inset(0 20px 20px 0)"), [true, false]);
    assert_eq!(stroked("inset(0 10px 10px 0) fill-box"), [false, true]);
    let of_group = |clip: &str| {
        let r = "<rect x='10' y='10' width='20' height='20' stroke='red' stroke-width='10'/>";
        painted(
            &format!("<g clip-path='{clip}'>{r}</g>"),
            [(7, 7), (17, 17)],
        )
    };
    assert_eq!(of_group("inset(0 20px 20px 0)"), [true, false]);
    assert_eq!(of_group("inset(0 10px 10px 0) fill-box"), [false, true]);
    // Without a stroke the two are the same.
    let r = "<rect x='10' y='10' width='20' height='20' stroke-width='10' \
             clip-path='inset(0 10px 10px 0)'/>";
    assert_eq!(
        painted(r, [(7, 7), (17, 17), (22, 22)]),
        [false, true, false]
    );
}
