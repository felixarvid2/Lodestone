//! End to end: the legacy SVG 1.1 baseline aliases `text-before-edge` and `text-after-edge`
//! parse, compute to their canonical CSS keywords and lay out like `text-top` and `text-bottom`.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 160,
            height: 80,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html>{html}"),
        Url::parse("https://example.test/").unwrap(),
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

#[test]
fn aliases_compute_to_their_canonical_keywords() {
    let mut v = view(
        "<style>#a{alignment-baseline:text-before-edge;dominant-baseline:text-after-edge}\
         #b{alignment-baseline:text-after-edge;dominant-baseline:text-before-edge}</style>\
         <div id=a></div><div id=b></div><script>\
         const g=(id,p)=>getComputedStyle(document.getElementById(id)).getPropertyValue(p);\
         console.log(g('a','alignment-baseline'),g('a','dominant-baseline'),\
                     g('b','alignment-baseline'),g('b','dominant-baseline'),\
                     CSS.supports('alignment-baseline','text-before-edge'),\
                     CSS.supports('dominant-baseline','text-after-edge'))</script>",
    );
    assert_eq!(
        answers(&mut v),
        ["text-top text-bottom text-bottom text-top true true"]
    );
}

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 120,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

/// A 60px blue box followed by a 20px red box in a 16px paragraph, with `extra` CSS.
fn page(extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;font-size:16px}}p{{margin:0}}\
         span{{display:inline-block;width:20px}}#a{{height:60px;background:#00f}}\
         #b{{height:20px;background:#f00}} {extra}</style>\
         <p><span id=a></span><span id=b></span></p>"
    )
}

fn same_frame(a: &Frame, b: &Frame) -> bool {
    a.width == b.width && a.height == b.height && a.rgba == b.rgba
}

#[test]
fn aliases_paint_like_their_canonical_keyword() {
    for (alias, canonical) in [
        (
            "#b{alignment-baseline:text-before-edge}",
            "#b{alignment-baseline:text-top}",
        ),
        (
            "#b{alignment-baseline:text-after-edge}",
            "#b{alignment-baseline:text-bottom}",
        ),
        (
            "p{dominant-baseline:text-before-edge}",
            "p{dominant-baseline:text-top}",
        ),
        (
            "p{dominant-baseline:text-after-edge}",
            "p{dominant-baseline:text-bottom}",
        ),
    ] {
        let got = render(&page(alias));
        let want = render(&page(canonical));
        assert!(same_frame(&got, &want), "{alias} != {canonical}");
    }
    // The aliases are not ignored: they move the red box relative to the initial baseline.
    let plain = render(&page(""));
    let aliased = render(&page("#b{alignment-baseline:text-before-edge}"));
    assert!(!same_frame(&plain, &aliased));
}
