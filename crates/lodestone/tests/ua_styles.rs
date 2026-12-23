//! What a page looks like without styles of its own, and values that follow from the user agent
//! style sheet, against what Chromium answers for the same pages.

use lodestone::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

/// The console messages of `script` on a page with `html` in its body.
fn answers(html: &str, script: &str) -> Vec<String> {
    let html = format!("<!DOCTYPE html><body>{html}<script>{script}</script>");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v: View = engine.create_view(
                ViewConfig {
                    width: 400,
                    height: 300,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            v.load_html(&html, Url::parse("https://a.test/").unwrap());
            v.drain_events()
                .into_iter()
                .filter_map(|e| match e {
                    ViewEvent::Console { message, .. } => Some(message),
                    _ => None,
                })
                .collect()
        })
        .expect("spawn")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn elements_have_the_styles_of_the_html_standard() {
    let script = "for (const [t, p] of [['sub','verticalAlign'],['sup','fontSize'],\
        ['address','fontStyle'],['mark','backgroundColor'],['figure','margin'],\
        ['menu','paddingLeft'],['dir','display'],['fieldset','borderTopWidth'],\
        ['fieldset','paddingLeft'],['legend','paddingLeft'],['nobr','whiteSpace'],\
        ['listing','display'],['datalist','display'],['search','display'],['label','cursor'],\
        ['pre','fontSize'],['pre','marginTop'],['h1','marginTop'],['button','fontSize']]) {\
        const e = document.body.appendChild(document.createElement(t));\
        console.log(t + ' ' + p + ' ' + getComputedStyle(e)[p]); }";
    assert_eq!(
        answers("", script),
        [
            "sub verticalAlign sub",
            "sup fontSize 13.3333px",
            "address fontStyle italic",
            "mark backgroundColor rgb(255, 255, 0)",
            "figure margin 16px 40px",
            "menu paddingLeft 40px",
            "dir display block",
            "fieldset borderTopWidth 2px",
            "fieldset paddingLeft 12px",
            "legend paddingLeft 2px",
            "nobr whiteSpace nowrap",
            "listing display block",
            "datalist display none",
            "search display block",
            "label cursor default",
            "pre fontSize 13px",
            "pre marginTop 13px",
            "h1 marginTop 21.44px",
            "button fontSize 13.3333px",
        ]
    );
}

#[test]
fn monospace_alone_is_smaller_unless_the_size_is_a_length() {
    // The styles of nested elements, and the font size of the innermost.
    let cases = [
        ("font-family:monospace", "13px"),
        ("font-family:monospace,monospace", "16px"),
        ("font-family:Foo,monospace", "16px"),
        ("font-family:'monospace'", "16px"),
        ("font-family:monospace;font-size:1em", "13px"),
        ("font-family:monospace;font-size:1rem", "16px"),
        ("font-family:monospace;font-size:90%", "11.7px"),
        ("font-family:monospace;font-size:small", "12px"),
        ("font-family:monospace;font-size:x-large", "20px"),
        ("font-size:16px|font-family:monospace", "16px"),
        ("font-size:100%|font-family:monospace", "13px"),
        ("font-size:large|font-family:monospace", "16px"),
        ("font-size:2em|font-family:monospace", "26px"),
        ("font-family:monospace|font-family:serif", "16px"),
        ("font-family:monospace|font-size:1em", "13px"),
        (
            "font-family:monospace|font-family:serif;font-size:2em",
            "32px",
        ),
    ];
    let list: Vec<&str> = cases.iter().map(|(c, _)| *c).collect();
    let script = format!(
        "for (const c of {list:?}) {{ let p = document.body; for (const s of c.split('|')) {{\
         const e = document.createElement('div'); e.style = s; p.append(e); p = e; }}\
         console.log(getComputedStyle(p).fontSize); }}"
    );
    let got = answers("", &script);
    for ((case, want), got) in cases.iter().zip(&got) {
        assert_eq!(got, want, "{case}");
    }
    assert_eq!(got.len(), cases.len());
}

#[test]
fn font_family_is_serialized_as_a_whole() {
    let script = "for (const f of ['monospace, monospace', 'Foo, \"Times New Roman\", serif, Bar',\
        '\"monospace\"', '\"Arial\"', 'ui-monospace, SFMono-Regular']) {\
        document.body.style.fontFamily = f;\
        console.log(getComputedStyle(document.body).fontFamily); }";
    assert_eq!(
        answers("", script),
        [
            "monospace, monospace",
            "Foo, \"Times New Roman\", serif, Bar",
            "\"monospace\"",
            "Arial",
            "ui-monospace, SFMono-Regular",
        ]
    );
}

#[test]
fn safe_alignment_starts_at_the_start_without_room() {
    let html = "<style>.o{width:100px;height:24px}.o b{width:30px;height:10px;flex:none}\
        .w b{width:90px;height:40px}</style>";
    let script = "for (const d of ['flex', 'grid;grid-auto-flow:column']) for (const w of ['o', 'o w'])\
        for (const a of ['safe center', 'safe end', 'unsafe center']) {\
        const e = document.createElement('div'); e.className = w;\
        e.style = `display:${d};place-content:${a};place-items:${a}`; e.innerHTML = '<b></b><b></b>';\
        document.body.append(e); const p = e.getBoundingClientRect(),\
        r = e.firstChild.getBoundingClientRect(); console.log([r.x - p.x, r.y - p.y].join()); }";
    let once = ["20,7", "40,14", "20,7", "0,0", "0,0", "-40,-8"];
    assert_eq!(answers(html, script), [once, once].concat());
    let script = "console.log(['safe', 'center safe', 'safe baseline', 'safe stretch', \
        'safe center'].map(v => CSS.supports('align-items', v)).join())";
    assert_eq!(answers("", script), ["false,false,false,false,true"]);
}

#[test]
fn boxes_between_two_offsets_align_and_tables_fit() {
    let html = "<style>.w{position:relative;height:60px;width:300px}.w>*{position:absolute;\
        left:10px;right:20px}i{display:block;width:26px;height:18px}\
        table{border-spacing:0}td{padding:0}</style>";
    let script = "for (const [tag, s] of [['table',''],['table','margin:auto'],\
        ['table','top:0;bottom:0'],['div',''],['div','justify-self:center'],\
        ['div','justify-self:end'],['div','top:0;bottom:0;align-self:center'],\
        ['div','inset:0;place-self:center'],['div','width:400px;margin:0 auto']])\
        for (const d of ['ltr', 'rtl']) { const w = document.createElement('div');\
        w.className = 'w'; w.dir = d; const e = document.createElement(tag); e.style = s;\
        (tag == 'table' ? e.insertRow().insertCell() : e).innerHTML = '<i></i>'; w.append(e);\
        document.body.append(w); const p = w.getBoundingClientRect(), r = e.getBoundingClientRect();\
        console.log([r.x - p.x, r.y - p.y, r.width, r.height].join()); }";
    assert_eq!(
        answers(html, script),
        [
            "10,0,26,18",
            "254,0,26,18",
            "132,0,26,18",
            "132,0,26,18",
            "10,0,26,18",
            "254,0,26,18",
            "10,0,270,18",
            "10,0,270,18",
            "132,0,26,18",
            "132,0,26,18",
            "254,0,26,18",
            "10,0,26,18",
            "10,21,270,18",
            "10,21,270,18",
            "137,21,26,18",
            "137,21,26,18",
            "10,0,400,18",
            "-120,0,400,18",
        ]
    );
}

#[test]
fn the_leading_above_a_line_is_whole_pixels() {
    // The bottom edge of an empty inline-block is on the baseline.
    let script = "for (const [f, l] of [[12, 1.2], [13, 1.4], [16, 1.5], [16, '27.5px'], [18, 1.6]]) {\
        const p = document.createElement('p'); p.style = `margin:0;font:${f}px/${l} sans-serif`;\
        p.innerHTML = '<i style=\"display:inline-block;width:4px;height:4px\"></i>x';\
        document.body.append(p); const y = p.getBoundingClientRect().y;\
        console.log(Number.isInteger(p.firstChild.getBoundingClientRect().bottom - y));\
        p.remove(); }";
    assert_eq!(answers("", script), ["true"; 5]);
}
