//! How wide and tall form controls are without a size of their own, and where a button's content
//! goes. The numbers are Chromium's.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// `"width height"` of the elements of `body` with the class `q`, rounded; the
/// controls have 20px lines, and `field` stands for 20 columns and a bit for a wide character.
fn sizes(body: &str) -> Vec<String> {
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;font:16px/20px monospace}}
        input,textarea,select,button{{font:inherit;padding:0;border:0}}i{{display:block;width:10px;height:10px}}
        .w{{width:300px}}.f{{display:flex;width:100px}}</style>{body}<script>
        const ch = document.createElement('p'); ch.style.cssText = 'width:20ch;position:absolute';
        document.body.append(ch);
        const field = Math.round(ch.getBoundingClientRect().width);
        for (const e of document.querySelectorAll('.q')) {{
          const r = e.getBoundingClientRect(), w = Math.round(r.width);
          console.log((w >= field && w < field + 30 ? 'field' : w) + ' ' + Math.round(r.height));
        }}</script>"
    );
    // Page scripts need the stack of the shell's main thread.
    let run = move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        v.pump(std::time::Instant::now());
        let events = v.drain_events().into_iter();
        events
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect()
    };
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn an_auto_width_of_a_text_field_is_its_size() {
    let out = sizes(
        "<div class=w><input class=q><input class=q style='width:auto'><input class=q style='display:block'>
        <input class=q style='float:left'><textarea class=q style='width:auto;height:auto'></textarea>
        <textarea class=q rows=3 style='display:block;width:50px'></textarea></div>
        <div style='width:100px'><input class=q style='max-width:100%'></div>",
    );
    assert_eq!(
        out,
        [
            "field 20", "field 20", "field 20", "field 20", "field 40", "50 60", "100 20"
        ]
    );
}

#[test]
fn a_text_field_stretches_where_other_boxes_do() {
    let out = sizes(
        "<div class=w style='display:flex;flex-direction:column'><input class=q><input class=q style='align-self:start'></div>
        <div class=w style='display:grid'><textarea class=q></textarea></div>
        <div style='position:relative;width:300px'><input class=q style='position:absolute;left:0;right:0'></div>",
    );
    assert_eq!(out, ["300 20", "field 20", "300 40", "300 20"]);
}

#[test]
fn a_text_field_keeps_its_size_in_a_narrow_line_unless_its_width_is_a_percentage() {
    let out = sizes(
        "<div class=f><input class=q><input class=q style='min-width:0'></div>
        <div class=f><input class=q style='width:100%'><button class=q style='width:60px;flex:none'>a</button></div>
        <div style='display:grid;width:100px;grid-template-columns:1fr'><input class=q></div>",
    );
    assert_eq!(out, ["field 20", "0 20", "40 20", "60 20", "field 20"]);
}

#[test]
fn a_block_level_button_is_as_wide_as_its_content() {
    let out = sizes(
        "<div class=w><button class=q style='display:block'><i></i></button>
        <button class=q style='display:flex'><i></i></button>
        <button class=q style='display:block;width:100%'><i></i></button>
        <button class=q style='display:block;min-width:50px'><i></i></button></div>
        <div class=w style='display:grid'><button class=q><i></i></button></div>",
    );
    assert_eq!(out, ["10 10", "10 10", "300 10", "50 10", "300 10"]);
}

#[test]
fn a_button_centres_its_content() {
    let engine = Engine::new(EngineConfig::default());
    for style in [
        "height:50px",
        "min-height:50px",
        "display:block;height:50px",
        "min-height:50px;float:left",
    ] {
        let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
        let html = format!(
            "<!DOCTYPE html><body style='margin:0'><button style='border:0;padding:0;background:none;{style}'>
             <i style='display:block;width:10px;height:10px;background:red'></i></button>"
        );
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        let f = v.render();
        let red: Vec<u32> = (0..f.height)
            .filter(|y| {
                let at = (y * f.width + 5) as usize * 4;
                f.rgba[at..at + 3] == [255, 0, 0]
            })
            .collect();
        assert_eq!((red.first(), red.len()), (Some(&20), 10), "{style}");
    }
}

#[test]
fn a_generated_box_is_placed_by_the_inline_element_around_it() {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    v.load_html(
        "<!DOCTYPE html><style>body{margin:0;font:16px/20px monospace}p{margin:0 0 0 40px}a{position:relative}
         a::before{content:'';position:absolute;left:-30px;top:0;width:10px;height:10px;background:red}</style>
         <div style='position:relative;padding-top:30px'><p><a>x</a></p></div>",
        Url::parse("https://a.test/").unwrap(),
    );
    let f = v.render();
    let red = |x: u32, y: u32| {
        let at = (y * f.width + x) as usize * 4;
        f.rgba[at..at + 3] == [255, 0, 0]
    };
    assert!(red(15, 36), "beside the link");
    assert!(!red(5, 5), "not at the corner of the positioned block");
}

/// A control is a block or an atomic inline whatever part of a table or list item its style says
/// (a search field with `display: table-cell` and a width of 100% fills its line).
#[test]
fn controls_are_no_table_parts() {
    let got = sizes(
        "<style>.q{height:20px}</style><div class=w><input class=q style='display:table-cell;width:100%'></div>
        <div class=w><button class=q style='display:table-row;width:50%'></button></div>
        <div class=w>x<select class=q style='display:table-column;width:50%'></select>y</div>
        <div class=w>x<textarea class=q style='display:table;width:50%'></textarea>y</div>
        <script>const o=[];for(const t of ['input','button','textarea','select','meter','progress','img','fieldset','div'])
        {const e=document.createElement(t);document.body.append(e);const r=[];
        for(const d of ['inline','inline-table','table','table-cell','table-caption','list-item','flex','inline-flex','contents'])
        {e.style.display=d;const c=getComputedStyle(e).display;if(c!==d)r.push(c)}o.push(t+' '+r)}
        console.log(o.join('\\n'))</script>",
    );
    let control = "inline-block,inline-block,block,inline-block,inline-block,block";
    let computed: Vec<String> = ["input", "button", "textarea", "select", "meter", "progress"]
        .iter()
        .map(|t| format!("{t} {control}{}", if *t == "button" { "" } else { ",none" }))
        .chain(["img none", "fieldset ", "div "].map(String::from))
        .collect();
    assert_eq!(got[0], computed.join("\n"));
    assert_eq!(got[1..], ["300 20", "150 20", "150 20", "150 20"]);
}

/// A button without text is one line tall, but not a character wide.
#[test]
fn a_button_without_text_keeps_its_height() {
    let got = sizes(
        "<input class=q type=submit value=''><input class=q type=button>
        <button class=q></button><input class=q type=reset value='' style='white-space:normal'>",
    );
    assert_eq!(got, ["0 20", "0 20", "0 0", "0 20"]);
}

/// A field with a percentage width asks its container for nothing, but a button, a check box or a
/// field that only has a percentage `max-width` does.
#[test]
fn a_percentage_width_takes_away_the_minimum_of_fields_but_not_of_buttons() {
    let got = sizes(
        "<style>ul{display:flex;width:min-content;margin:0;padding:0;list-style:none}
        li{height:20px}.q{height:20px;box-sizing:border-box}</style>
        <ul><li class=q><button style='width:100%'><i></i></button></ul>
        <ul><li class=q><button style='max-width:50%'><i></i></button></ul>
        <ul><li class=q><button style='width:30px;max-width:100%'><i></i></button></ul>
        <ul><li class=q><input type=checkbox style='width:100%;margin:0'></ul>
        <ul><li class=q><input type=submit value='' style='width:100%;padding:0 4px'></ul>
        <ul><li class=q><input type=submit value='' style='padding:0 4px'></ul>
        <ul><li class=q><input style='width:100%'></ul>
        <ul><li class=q><input style='max-width:100%'></ul>
        <ul><li class=q><textarea style='width:100%'></textarea></ul>",
    );
    assert_eq!(
        got,
        [
            "10 20", "10 20", "30 20", "13 20", "8 20", "8 20", "0 20", "field 20", "0 20"
        ]
    );
}
