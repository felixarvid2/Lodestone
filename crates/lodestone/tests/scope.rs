//! End to end: `@scope` (CSS Cascade 6 §2.5) through the HTML parser, the cascade, layout and
//! paint, checked on painted pixels.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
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

const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}")
}

#[test]
fn donut_scope_paints_only_between_root_and_limit() {
    // Each bar is 20px high: the first is in scope (lime), the one inside the limit is not
    // (red from the default rule), and the one after the limit is in scope again.
    let f = render(&page(
        ".bar{height:20px;background:red} \
         @scope (.card) to (.slot){ .bar{background:lime} }",
        "<div class=card><div class=bar></div>\
         <div class=slot><div class=bar></div></div>\
         <div class=bar></div></div>\
         <div class=bar></div>",
    ));
    assert_eq!(px(&f, 10, 10), LIME, "inside the scope");
    assert_eq!(px(&f, 10, 30), RED, "inside the limit");
    assert_eq!(px(&f, 10, 50), LIME, "after the limit");
    assert_eq!(px(&f, 10, 70), RED, "outside the scope");
}

#[test]
fn nearer_scope_wins_over_document_order() {
    let f = render(&page(
        ".bar{height:20px} \
         @scope (.inner){ .bar{background:lime} } \
         @scope (.outer){ .bar{background:blue} }",
        "<div class=outer><div class=bar></div>\
         <div class=inner><div class=bar></div></div></div>",
    ));
    assert_eq!(px(&f, 10, 10), BLUE, "only the outer scope applies");
    assert_eq!(px(&f, 10, 30), LIME, "the inner scope is nearer");
}

#[test]
fn prelude_less_scope_and_scope_pseudo_class() {
    // The style element sits in .box: the rules apply to .box and below only.
    let f = render(&page(
        ".bar{height:20px;background:red}",
        "<div class=box style='padding-top:20px'><style>\
         @scope { :scope{background:blue} .bar{background:lime} }</style>\
         <div class=bar></div></div>\
         <div class=bar></div>",
    ));
    assert_eq!(px(&f, 10, 10), BLUE, ":scope is the style element's parent");
    assert_eq!(px(&f, 10, 30), LIME, "descendant of the root");
    assert_eq!(px(&f, 10, 50), RED, "outside the root");
}

#[test]
fn cssom_reads_and_edits_a_scope_rule() {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        "<!DOCTYPE html><style>@scope (.card) to (.slot) { p { color: rgb(1, 2, 3) } }</style>\
         <div class=card><p></p></div>",
        Url::parse("https://example.test/").unwrap(),
    );
    assert!(view.evaluate_script(
        "const r=document.styleSheets[0].cssRules[0];\
         console.log(r instanceof CSSScopeRule, r instanceof CSSGroupingRule, r.start, r.end,\
           r.cssRules.length, r.cssRules[0].selectorText);\
         r.insertRule('.x { color: rgb(4, 5, 6) }', 1);\
         console.log(r.cssRules.length, r.cssRules[1].selectorText);\
         console.log(r.cssText);"
    ));
    let log: Vec<String> = view
        .drain_events()
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[0], "true true .card .slot 1 p");
    assert_eq!(log[1], "2 .x");
    assert!(
        log[2].starts_with("@scope (.card) to (.slot) {"),
        "{}",
        log[2]
    );
    assert!(log[2].contains("p { color: rgb(1, 2, 3)"), "{}", log[2]);
    assert!(log[2].contains(".x { color: rgb(4, 5, 6)"), "{}", log[2]);
}

#[test]
fn nested_scope_inside_style_rule_paints_only_in_scope() {
    let f = render(&page(
        ".bar{height:20px;background:red} \
         .a { @scope (.b) { .bar{background:lime} } }",
        "<div class=a><div class=b><div class=bar></div></div>         <div class=bar></div></div>         <div class=b><div class=bar></div></div>",
    ));
    assert_eq!(px(&f, 10, 10), LIME, "inside the scoped root under .a");
    assert_eq!(px(&f, 10, 30), RED, "under .a but outside .b");
    assert_eq!(px(&f, 10, 50), RED, ".b outside .a");
}

#[test]
fn cssom_reads_and_edits_a_scope_rule_nested_in_a_style_rule() {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        "<!DOCTYPE html><style>.a { @scope (.b) to (.lim) { p { color: rgb(1, 2, 3) } } }</style>\
         <div class=a><div class=b><p></p></div></div>",
        Url::parse("https://example.test/").unwrap(),
    );
    assert!(view.evaluate_script(
        "const s=document.styleSheets[0].cssRules[0];\
         const r=s.cssRules[0];\
         console.log(s instanceof CSSStyleRule, r instanceof CSSScopeRule, r.start, r.end,\
           r.cssRules.length, r.cssRules[0].selectorText);\
         r.insertRule('.x { color: rgb(4, 5, 6) }', 1);\
         console.log(r.cssRules.length, r.cssRules[1].selectorText);\
         console.log(r.cssText);\
         let bad=false; try { s.insertRule('@scope () { p {} }', 1) } catch(e) { bad=e.name==='SyntaxError' }\
         console.log(bad, s.cssRules.length);"
    ));
    let log: Vec<String> = view
        .drain_events()
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(log.len(), 4, "{log:?}");
    assert_eq!(log[0], "true true .b .lim 1 & p");
    assert_eq!(log[1], "2 & .x");
    assert!(log[2].starts_with("@scope (.b) to (.lim) {"), "{}", log[2]);
    assert!(log[2].contains("p { color: rgb(1, 2, 3)"), "{}", log[2]);
    assert!(log[2].contains(".x { color: rgb(4, 5, 6)"), "{}", log[2]);
    assert_eq!(log[3], "true 1");
}
