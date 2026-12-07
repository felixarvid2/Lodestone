//! End to end: `background-clip: text` (the glyphs of the box and of its descendants cut the
//! background out), a `local` background of a scroll container (painted inside the border), the
//! seamless solid border ring, and a scaled repeating background image (no wrap-around blending),
//! through parse, layout and paint with the bundled faces.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 240,
            height: 160,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

/// Number of pure red pixels, and the bounding box of the non-white ones.
fn red_count(f: &Frame) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| px(f, x, y) == RED)
        .count()
}

/// Equal up to a rounding step per channel.
fn near(a: [u8; 4], b: [u8; 4]) {
    assert!(
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1),
        "{a:?} is not {b:?}"
    );
}

fn page(body: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .t{{width:200px;height:80px;color:transparent;font:bold 70px sans-serif;\
         background:red;background-clip:text}}</style>{body}"
    ))
}

#[test]
fn text_clip_paints_only_inside_the_glyphs() {
    let f = page("<div class=t>HI</div>");
    let n = red_count(&f);
    // Some pixels are fully inside a glyph, far fewer than the 200x80 box.
    assert!(n > 300, "glyph interiors are red: {n}");
    assert!(n < 200 * 80 / 2, "the rest of the box is not painted: {n}");
    // The corners of the box (outside any glyph) stay white, and so does the page below it.
    for (x, y) in [(0, 0), (199, 0), (199, 79), (100, 120)] {
        assert_eq!(px(&f, x, y), WHITE, "({x}, {y})");
    }
    // The glyphs themselves are transparent: nothing but the background shows, with no other
    // colour (anti-aliased edges are red blended with white).
    for y in 0..f.height {
        for x in 0..f.width {
            let [r, g, b, a] = px(&f, x, y);
            assert_eq!((r, a), (255, 255));
            assert_eq!(g, b);
        }
    }
}

#[test]
fn text_clip_includes_the_text_of_descendants() {
    let own = page("<div class=t>HI</div>");
    let nested = page("<div class=t><span>H</span><b>I</b></div>");
    assert_eq!(own, nested, "descendant inline text is part of the clip");
    let block = page("<div class=t><div style=\"height:80px\">HI</div></div>");
    assert_eq!(own, block, "descendant block text is part of the clip");
}

#[test]
fn text_clip_without_text_paints_nothing() {
    let f = page("<div class=t></div><div class=t style=\"font-size:0\">HI</div>");
    assert_eq!(red_count(&f), 0);
    assert!(f.rgba.chunks_exact(4).all(|p| p == WHITE));
}

#[test]
fn text_clip_applies_to_gradient_layers_and_per_layer() {
    // A gradient layer is clipped to the text; a second layer with `border-box` is not.
    let gradient = page("<div class=t style=\"background:linear-gradient(red,red) text\">HI</div>");
    assert_eq!(
        red_count(&gradient),
        red_count(&page("<div class=t>HI</div>"))
    );
    let two = page(
        "<div class=t style=\"background:linear-gradient(red,red) text,\
         linear-gradient(#00f,#00f) border-box\">HI</div>",
    );
    // The blue layer is below and covers the box; red text shows over it.
    assert_eq!(px(&two, 199, 79), [0, 0, 255, 255]);
    assert!(red_count(&two) > 300);
}

#[test]
fn text_clip_on_the_root_background_is_the_border_box() {
    // A background propagated to the canvas is not cut to text: `text` is `border-box` there.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:red;background-clip:text}</style>\
         <body>HI</body>",
    );
    assert_eq!(px(&f, 230, 150), RED);
}

#[test]
fn local_background_of_a_scroll_container_is_clipped_to_the_padding_box() {
    let html = |attachment: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}div{{width:100px;height:100px;overflow:hidden;\
             border:10px solid rgba(0,0,255,0.5);background-color:#f00;{attachment}}}</style>\
             <div></div>"
        )
    };
    // `scroll`: the colour runs under the translucent border (blue over red).
    let scroll = render(&html("background-attachment:scroll"));
    near(px(&scroll, 5, 60), [128, 0, 128, 255]);
    // `local` on a scroll container: the background paints in the scrollable area only.
    let local = render(&html("background-attachment:local"));
    near(px(&local, 5, 60), [128, 128, 255, 255]);
    assert_eq!(px(&local, 60, 60), RED);
    // Without a scrolling mechanism `local` behaves like `scroll`.
    let visible = render(
        &html("background-attachment:local;overflow:visible").replace("overflow:hidden;", ""),
    );
    near(px(&visible, 5, 60), [128, 0, 128, 255]);
}

#[test]
fn equal_solid_borders_have_no_seam_on_the_corner_diagonals() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}div{width:60px;height:60px;border:30px solid #00f;\
         background:#f80}</style><div></div>",
    );
    // The mitre of two sides of one colour runs along (i, i): no orange shows through.
    for i in 0..30 {
        assert_eq!(px(&f, i, i), [0, 0, 255, 255], "({i}, {i})");
        assert_eq!(px(&f, 119 - i, i), [0, 0, 255, 255], "({}, {i})", 119 - i);
    }
    assert_eq!(px(&f, 60, 60), [255, 136, 0, 255]);
}

#[test]
fn scaled_repeating_background_images_do_not_blend_the_opposite_edge() {
    // The tile edges of a 3x1 red/blue image stretched to 30x10 and repeated: the first and
    // last columns of each tile are pure colours (no wrap-around mix of blue into red).
    let png = lodestone_test_png();
    let f = render(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}div{{width:90px;height:20px;\
         background:url(data:image/png;base64,{png}) 0 0/30px 10px repeat}}</style><div></div>"
    ));
    assert_eq!(
        px(&f, 0, 2),
        [255, 0, 0, 255],
        "left edge of the first tile"
    );
    assert_eq!(
        px(&f, 30, 2),
        [255, 0, 0, 255],
        "left edge of the second tile"
    );
    assert_eq!(
        px(&f, 89, 2),
        [0, 0, 255, 255],
        "right edge of the last tile"
    );
}

/// A 3x1 PNG: red, white, blue, as base64.
fn lodestone_test_png() -> String {
    // Hand-assembled stored-deflate PNG (no compression, filter 0).
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn adler(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &d in data {
            a = (a + u32::from(d)) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let raw: Vec<u8> = [0, 255, 0, 0, 255, 255, 255, 0, 0, 255].to_vec();
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend((raw.len() as u16).to_le_bytes());
    z.extend((!(raw.len() as u16)).to_le_bytes());
    z.extend(&raw);
    z.extend(adler(&raw).to_be_bytes());
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend(3u32.to_be_bytes());
    ihdr.extend(1u32.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    base64(&png)
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}
