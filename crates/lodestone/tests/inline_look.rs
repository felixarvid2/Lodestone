//! What an inline element without a box of its own shows: images, rounded corners, shadows, masks
//! and clip paths on each of its fragments. And the styles script may set under a Content
//! Security Policy that blocks `style` attributes.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html>{html}"),
        Url::parse("https://a.test/").unwrap(),
    );
    v
}

fn answers(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [255, 0, 0];
const LIME: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A page with 20px high lines, whose text has no ink, and `s` as the style of its `<a>`.
fn page(s: &str, content: &str) -> String {
    format!(
        "<style>body{{margin:0;font:16px/20px sans-serif;color:transparent}}a{{{s}}}</style>\
         {content}"
    )
}

#[test]
fn an_image_and_rounded_corners_on_an_inline_element() {
    let dot = "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='6' \
               height='6'><rect width='6' height='6' fill='red'/></svg>\")";
    let mut v = view(&page(
        &format!("padding-right:20px;background:{dot} right center no-repeat"),
        "<a id=a>ab</a><script>const r=a.getBoundingClientRect();\
         console.log(r.right, r.top + r.height / 2)</script>",
    ));
    let f = v.render();
    let at: Vec<f32> = answers(&mut v)[0]
        .split(' ')
        .map(|n| n.parse().unwrap())
        .collect();
    let (right, middle) = (at[0] as u32, at[1] as u32);
    assert_eq!(px(&f, right - 3, middle), RED);
    assert_eq!(px(&f, right - 12, middle), WHITE);

    let mut v = view(&page(
        "padding:0 8px;border-radius:8px;background:#0f0",
        "<a>ab</a>",
    ));
    let f = v.render();
    assert_eq!(px(&f, 0, 1), WHITE, "a round corner");
    assert_eq!(px(&f, 1, 10), LIME);
}

#[test]
fn a_mask_and_a_clip_path_cut_an_inline_box() {
    // As icons after links are made: the box has a color and the mask its shape.
    let half = "linear-gradient(90deg,#000 50%,transparent 50%)";
    let mut v = view(&page(
        &format!("padding:0 20px;background:#00f;mask-image:{half}"),
        "<a></a>",
    ));
    let f = v.render();
    assert_eq!([px(&f, 10, 10), px(&f, 30, 10)], [BLUE, WHITE]);
    let mut v = view(&page(
        "padding:0 20px;background:#00f;clip-path:inset(0 0 0 50%)",
        "<a></a>",
    ));
    let f = v.render();
    assert_eq!([px(&f, 10, 10), px(&f, 30, 10)], [WHITE, BLUE]);
}

#[test]
fn a_box_cut_over_lines_shows_its_parts_or_repeats_itself() {
    // Two lines of the same width: left of the middle is on the first one.
    let two = "<a>aaaa<br>aaaa</a>";
    let fill = "background:linear-gradient(90deg,red 50%,#0f0 50%);border-radius:9px;";
    let mut v = view(&page(fill, two));
    let f = v.render();
    let right = (0..200)
        .rfind(|&x| px(&f, x, 10) != WHITE)
        .expect("the first line");
    assert_eq!([px(&f, 3, 10), px(&f, right - 2, 10)], [RED, RED]);
    assert_eq!([px(&f, 3, 30), px(&f, right - 2, 30)], [LIME, LIME]);
    // The corners are round at the start of the first line and the end of the last one.
    assert_eq!([px(&f, 0, 1), px(&f, right - 1, 2)], [WHITE, RED]);
    assert_eq!([px(&f, 0, 22), px(&f, right, 22)], [LIME, WHITE]);

    let mut v = view(&page(&format!("{fill}box-decoration-break:clone"), two));
    let f = v.render();
    for y in [10, 30] {
        assert_eq!([px(&f, 3, y), px(&f, right - 2, y)], [RED, LIME], "{y}");
    }
    assert_eq!([px(&f, 0, 22), px(&f, right, 2)], [WHITE, WHITE]);
}

#[test]
fn a_changed_color_shows_in_a_rounded_inline_box() {
    let mut v = view(&page(
        "padding:0 8px;border-radius:4px;background:#0f0",
        "<a id=a>ab</a><script>setTimeout(() => a.style.backgroundColor = 'blue', 0)</script>",
    ));
    assert_eq!(px(&v.render(), 3, 10), LIME);
    std::thread::sleep(std::time::Duration::from_millis(5));
    v.pump(std::time::Instant::now());
    assert_eq!(px(&v.render(), 3, 10), BLUE);
}

#[test]
fn a_policy_blocks_style_attributes_but_not_the_style_object() {
    let mut v = view(
        "<meta http-equiv=Content-Security-Policy content=\"style-src 'self'\"><div id=r></div>\
         <script>const add = f => { const e = document.createElement('i'); f(e); r.append(e) };\
         add(e => { e.style.cssText = ''; e.style['display'] = 'none' });\
         add(e => { e.style.cssText = 'display:none' });\
         add(e => { e.setAttribute('style', 'display:none') });\
         r.append(r.firstChild.cloneNode(true));\
         r.insertAdjacentHTML('beforeend', '<i style=\"display:none\"></i>');\
         add(e => { e.setAttribute('style', 'display:none'); e.style.display = 'none' });\
         console.log([...r.children].map(e => getComputedStyle(e).display).join());\
         </script>",
    );
    assert_eq!(answers(&mut v), ["none,none,inline,none,inline,none"]);
}

#[test]
fn a_change_of_one_property_does_not_let_blocked_ones_in() {
    let mut v = view(
        "<meta http-equiv=Content-Security-Policy content=\"style-src 'self'\">\
         <i id=a style='position:fixed;top:0'></i>\
         <script>console.log(a.style.length, a.style.position === '', a.hasAttribute('style'));\
         a.style.left = '1px'; const s = getComputedStyle(a);\
         console.log(s.position, s.left, a.getAttribute('style'));</script>",
    );
    assert_eq!(answers(&mut v), ["0 true true", "static 1px left: 1px;"]);
}
