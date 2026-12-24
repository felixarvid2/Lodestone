//! CSS Nesting 1 `CSSNestedDeclarations` in CSSOM through the page: script reads, edits and
//! inserts declarations after nested rules, and the restyled page reflects them.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

fn said(html: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: 400,
        height: 300,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn script_reads_edits_and_inserts_nested_declarations() {
    let said = said(
        "<!DOCTYPE html><style>\
         #p { color: rgb(1, 2, 3); & span { color: rgb(4, 5, 6) } color: rgb(7, 8, 9); }\
         </style><p id=p>a<span id=s>b</span></p><script>\
         const r=document.querySelector('style').sheet.cssRules[0];\
         const d=r.cssRules[1];\
         console.log(r.cssRules.length);\
         console.log(d instanceof CSSNestedDeclarations, d.cssText, d.parentRule===r, \
           d.parentStyleSheet===document.querySelector('style').sheet);\
         console.log(r.cssRules[0].selectorText, r.cssRules[0].cssText);\
         console.log(r.cssText);\
         console.log(getComputedStyle(document.getElementById('p')).color, \
           getComputedStyle(document.getElementById('s')).color);\
         d.style.color='rgb(10, 11, 12)';\
         console.log(getComputedStyle(document.getElementById('p')).color, d.cssText);\
         r.insertRule('color: rgb(13, 14, 15);', 2);\
         console.log(r.cssRules.length, getComputedStyle(document.getElementById('p')).color);\
         r.deleteRule(2);\
         console.log(r.cssRules.length, r.cssRules[0].selectorText);\
         </script>",
    );
    assert_eq!(said.len(), 8, "{said:?}");
    assert_eq!(said[0], "2");
    assert_eq!(said[1], "true color: rgb(7, 8, 9); true true");
    assert_eq!(said[2], "& span & span { color: rgb(4, 5, 6); }");
    assert_eq!(
        said[3],
        "#p {\n  color: rgb(1, 2, 3);\n  & span { color: rgb(4, 5, 6); }\n  color: rgb(7, 8, 9);\n}"
    );
    assert_eq!(said[4], "rgb(7, 8, 9) rgb(4, 5, 6)");
    assert_eq!(said[5], "rgb(10, 11, 12) color: rgb(10, 11, 12);");
    assert_eq!(said[6], "3 rgb(13, 14, 15)");
    assert_eq!(said[7], "2 & span");
}

#[test]
fn nested_declarations_in_group_rules_and_robustness() {
    let said = said(
        "<!DOCTYPE html><style>\
         #p { @media screen { color: rgb(2, 3, 4); & b { color: rgb(5, 6, 7) } color: rgb(8, 9, 10); } }\
         </style><p id=p>a<b id=b>b</b></p><script>\
         const r=document.querySelector('style').sheet.cssRules[0];\
         const m=r.cssRules[0];\
         console.log(m.cssRules.length, m.cssRules[0] instanceof CSSNestedDeclarations, \
           m.cssRules[0].cssText, m.cssRules[2].cssText);\
         console.log(m.cssRules[1].selectorText);\
         console.log(getComputedStyle(document.getElementById('p')).color, \
           getComputedStyle(document.getElementById('b')).color);\
         m.cssRules[2].style.color='rgb(20, 21, 22)';\
         console.log(getComputedStyle(document.getElementById('p')).color);\
         </script>",
    );
    assert_eq!(
        said,
        [
            "3 true color: rgb(2, 3, 4); color: rgb(8, 9, 10);",
            "& b",
            "rgb(8, 9, 10) rgb(5, 6, 7)",
            "rgb(20, 21, 22)"
        ]
    );
}
