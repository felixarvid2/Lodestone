//! The sizes and the look of form controls, against what Chromium answers for the same pages
//! with the bundled fonts.

use lodestone::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

fn with_view<R: Send + 'static>(html: &str, f: impl FnOnce(&mut View) -> R + Send + 'static) -> R {
    let html = format!("<!DOCTYPE html><style>body{{margin:0;font-family:Arial}}</style>{html}");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(
                ViewConfig {
                    width: 600,
                    height: 400,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            v.load_html(&html, Url::parse("https://a.test/").unwrap());
            f(&mut v)
        })
        .expect("spawn")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn answers(html: &str) -> Vec<String> {
    with_view(html, |v| {
        v.drain_events()
            .into_iter()
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect()
    })
}

/// The width and height of each control, and how far its top is below the top of its line, which
/// starts with an `x` in 16px Arial.
fn sizes(controls: &[&str]) -> Vec<String> {
    let lines: String = controls
        .iter()
        .map(|c| format!("<div>x{c}</div>"))
        .collect();
    answers(&format!(
        "{lines}<script>for (const d of document.querySelectorAll('div')) {{\
           const r = d.firstElementChild.getBoundingClientRect();\
           console.log([r.width, r.height, r.y - d.getBoundingClientRect().y]\
             .map(v => +v.toFixed(1)).join(' '));\
         }}</script>"
    ))
}

#[test]
fn controls_are_as_large_as_in_chromium_and_on_the_same_baseline() {
    let expected = [
        ("<input>", "185 21 0"),
        ("<input size=10>", "105 21 0"),
        ("<input style='padding:0;border:0'>", "177 15 2"),
        ("<textarea style='font:16px Arial'></textarea>", "207 42 0"),
        (
            "<textarea style='font:16px Arial' rows=4 cols=10></textarea>",
            "114 78 0",
        ),
        ("<select><option>abc</select>", "44 19 0"),
        ("<select></select>", "22 19 0"),
        ("<select><option>a<option>abcdefghijkl</select>", "93 19 0"),
        ("<select><optgroup label=G><option>abc</select>", "59 19 0"),
        (
            "<select style='line-height:40px'><option>abc</select>",
            "44 19 0",
        ),
        (
            "<select style='appearance:none'><option>abc</select>",
            "24 17 1",
        ),
        (
            "<select style='padding:5px 10px'><option>abc</select>",
            "64 29 0",
        ),
        ("<select size=3><option>abc</select>", "27.5 53 0"),
        ("<button>abc</button>", "37.5 21 0"),
        ("<button></button>", "16 6 11"),
        ("<input type=checkbox>", "13 13 3"),
        ("<input type=range>", "129 16 2"),
        ("<input type=color>", "50 27 0"),
        ("<input type=file>", "253 21 0"),
        ("<progress></progress>", "160 16 1.2"),
        ("<meter></meter>", "80 16 1.2"),
        (
            "<fieldset style='display:inline-block'><legend>Leg</legend>abc</fieldset>",
            "58.7 53.6 0",
        ),
    ];
    let controls: Vec<&str> = expected.iter().map(|e| e.0).collect();
    let got: Vec<_> = controls.iter().copied().zip(sizes(&controls)).collect();
    let expected: Vec<_> = expected.iter().map(|&(c, s)| (c, s.to_owned())).collect();
    assert_eq!(got, expected);
}

#[test]
fn a_check_box_has_generated_contents() {
    // Pages draw their own boxes and switches with `::before`, `::after` and `appearance: none`.
    let style = "<style>.n{appearance:none}.t::before{content:'abc'}\
                 .k::after{content:'';display:block;width:16px;height:16px}</style>";
    let expected = [
        (
            "<input type=checkbox style='padding:4px;border:1px solid'>",
            "13 13 3",
        ),
        (
            "<input type=checkbox style='width:auto;height:30px'>",
            "13 30 3",
        ),
        ("<input type=checkbox style='display:flex'>", "13 13 21"),
        ("<input type=checkbox style='zoom:2'>", "26 26 6"),
        ("<input type=checkbox class=n>", "0 0 11"),
        (
            "<input type=checkbox class=n style='width:20px;height:20px'>",
            "20 20 3",
        ),
        (
            "<input type=radio class=n style='padding:4px;border:1px solid'>",
            "10 10 4",
        ),
        ("<input type=checkbox class='n t'>", "21.5 15 3"),
        ("<input type=checkbox class='t'>", "13 13 3"),
        (
            "<input type=checkbox class='n t' style='display:inline-grid;height:40px;place-content:center'>",
            "21.5 40 3",
        ),
        (
            "<input type=radio class='n k' style='width:40px;height:20px'>",
            "40 20 3",
        ),
        (
            "<input type=radio class='n k' style='display:inline-grid;width:40px;height:20px;place-content:center'>",
            "40 20 3",
        ),
        (
            "<input type=checkbox class='n t' style='display:block'>",
            "21.5 15 21",
        ),
        (
            "<input type=checkbox class='n t' style='float:left'>",
            "21.5 15 3",
        ),
    ];
    let controls: Vec<&str> = expected.iter().map(|e| e.0).collect();
    let mut with_style = controls.clone();
    let first = format!("{}{style}", controls[0]);
    with_style[0] = &first;
    let got: Vec<_> = controls.iter().copied().zip(sizes(&with_style)).collect();
    let expected: Vec<_> = expected.iter().map(|&(c, s)| (c, s.to_owned())).collect();
    assert_eq!(got, expected);
}

#[test]
fn a_drawing_out_of_flow_fills_the_room_its_offsets_leave() {
    let image = "src=\"data:image/svg+xml,\
         <svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 96 92'/>\"";
    let boxes: String = [
        "left:50%;top:50%;max-width:400px",
        "left:50%;top:50%;max-width:200px;max-height:150px",
        "",
        "right:100px;margin:10px",
        "left:20px;right:100px",
    ]
    .iter()
    .map(|s| format!("<div class=c><img {image} style='position:absolute;{s}'></div>"))
    .collect();
    let got = answers(&format!(
        "<style>.c{{position:relative;width:560px;height:300px}}</style>{boxes}\
         <script>onload = () => document.querySelectorAll('img').forEach(i => {{\
           const r = i.getBoundingClientRect(), p = i.parentNode.getBoundingClientRect();\
           console.log([r.x - p.x, r.y - p.y, r.width, r.height].map(Math.round).join(' '));\
         }})</script>"
    ));
    let expected = [
        "280 150 280 268",
        "280 150 157 150",
        "0 0 560 537",
        "10 10 440 422",
        "20 0 440 422",
    ];
    assert_eq!(got, expected);
}

#[test]
fn the_padding_of_a_drop_down_is_not_seen_by_scripts() {
    let html = "<select><option>abc</select><script>const s = document.querySelector('select');\
        const c = getComputedStyle(s);\
        console.log(c.padding, c.borderRadius, c.backgroundColor, c.borderTopColor);\
        const w = s.offsetWidth; s.add(new Option('a much longer option'));\
        console.log(s.offsetWidth > w + 80);</script>";
    assert_eq!(
        answers(html),
        ["0px 0px rgb(239, 239, 239) rgb(118, 118, 118)", "true"]
    );
}

#[test]
fn a_legend_is_in_the_border_of_its_fieldset() {
    let html = "<fieldset style='margin:0;padding:10px'><legend>Leg</legend><p>abc</p></fieldset>\
        <fieldset style='margin:0;display:flex'><legend>Leg</legend><p style='margin:0'>a</p>\
        </fieldset>\
        <fieldset style='margin:0;padding:10px'><legend style='float:left'>Leg</legend></fieldset>\
        <script>for (const e of document.querySelectorAll('fieldset,legend,p')) {\
        const r = e.getBoundingClientRect(), f = e.closest('fieldset').getBoundingClientRect();\
        console.log(e.tagName, r.x, Math.round(r.y - f.y), Math.round(r.width), Math.round(r.height),\
        getComputedStyle(e).marginTop);}</script>";
    assert_eq!(
        answers(html),
        [
            "FIELDSET 0 0 600 90 0px",
            "LEGEND 12 0 31 18 0px",
            "P 12 44 576 18 16px",
            "FIELDSET 0 0 600 54 0px",
            "LEGEND 14 0 31 18 0px",
            "P 14 24 9 18 0px",
            "FIELDSET 0 0 600 42 0px",
            "LEGEND 12 12 31 18 0px",
        ]
    );
}

/// The colour at (`x`, `y`) of a page with `html`.
fn colors(html: &str, at: &'static [(u32, u32)]) -> Vec<[u8; 4]> {
    with_view(html, move |v| {
        let f = v.render();
        at.iter()
            .map(|&(x, y)| {
                let i = (y as usize * f.width as usize + x as usize) * 4;
                f.rgba[i..i + 4].try_into().unwrap()
            })
            .collect()
    })
}

const fn gray(v: u8) -> [u8; 4] {
    [v, v, v, 255]
}

#[test]
fn a_control_keeps_its_look_until_the_page_paints_it() {
    // The line at the top and what is right below it.
    const AT: &[(u32, u32)] = &[(20, 0), (20, 1), (20, 2)];
    let of = |css: &str| {
        colors(
            &format!("<button style='position:absolute;width:60px;height:40px;{css}'></button>"),
            AT,
        )
    };
    assert_eq!(of(""), [gray(118), gray(239), gray(239)]);
    assert_eq!(of("color:red"), [gray(118), gray(239), gray(239)]);
    // Two tones of black: 168 at the top and left.
    assert_eq!(of("background:white"), [gray(168), gray(168), gray(255)]);
    assert_eq!(of("appearance:none"), [gray(168), gray(168), gray(239)]);
    assert_eq!(of("border:0"), [gray(239); 3]);
    // The face of a drop-down is white, and its own background gray.
    let select = |css: &str| {
        colors(
            &format!("<select style='position:absolute;width:60px;height:40px;{css}'></select>"),
            AT,
        )
    };
    assert_eq!(select(""), [gray(118), gray(255), gray(255)]);
    assert_eq!(select("appearance:none"), [gray(118), gray(239), gray(239)]);
}

#[test]
fn borders_with_relief_have_two_tones() {
    let of = |style: &str| {
        colors(
            &format!("<div style='width:20px;height:20px;border:4px {style} #808080'></div>"),
            &[(14, 0), (14, 3), (14, 24), (14, 27)],
        )
    };
    let (dark, light) = (gray(44), gray(212));
    assert_eq!(of("inset"), [dark, dark, light, light]);
    assert_eq!(of("outset"), [light, light, dark, dark]);
    assert_eq!(of("groove"), [dark, light, dark, light]);
    assert_eq!(of("ridge"), [light, dark, light, dark]);
}

#[test]
fn the_border_of_a_fieldset_has_a_gap_behind_the_legend() {
    let html = "<fieldset style='margin:0;border:2px solid black;padding:10px'>\
        <legend style='height:20px;width:40px'></legend></fieldset>";
    let black = gray(0);
    // The line starts at the middle of the legend, at y 9 and 10, and the gap ends at x 56.
    assert_eq!(
        colors(
            html,
            &[
                (5, 8),
                (5, 9),
                (5, 10),
                (5, 11),
                (30, 9),
                (30, 10),
                (60, 10)
            ]
        ),
        [
            gray(255),
            black,
            black,
            gray(255),
            gray(255),
            gray(255),
            black
        ]
    );
}

#[test]
fn an_image_input_shows_its_image_and_sends_its_form() {
    let html = "<form action=/go><input name=q value=a>\
        <input type=image name=i width=30 height=20 id=b src=\"data:image/svg+xml,\
        <svg xmlns='http://www.w3.org/2000/svg' width='3' height='2'>\
        <rect width='3' height='2' fill='red'/></svg>\"></form>\
        <script>const b = document.querySelector('#b');\
        const r = b.getBoundingClientRect(); console.log(r.width, r.height);\
        document.forms[0].onsubmit = e => { e.preventDefault();\
          console.log(e.submitter === b, [...new FormData(e.target, b)].join(' ')); };\
        b.click();</script>";
    assert_eq!(answers(html), ["30 20", "true q,a i.x,0 i.y,0"]);
}

#[test]
fn a_drop_down_has_room_for_its_transformed_label() {
    let html = "<select id=a style='text-transform:uppercase'><option>this text</select>\
        <select id=b><option>THIS TEXT</select><select id=c><option>this text</select>\
        <script>const w = s => document.querySelector(s).offsetWidth;\
        console.log(w('#a') === w('#b'), w('#a') > w('#c'));</script>";
    assert_eq!(answers(html), ["true true"]);
}
