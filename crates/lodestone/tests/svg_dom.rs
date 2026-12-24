//! The SVG DOM in a page with layout. `pages/svg_dom.js` prints one line per check, and
//! `pages/svg_dom.expected` is what Chromium prints for the same page and script, apart from the
//! lines named in [`DIFFERENCES`].

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

const PAGE: &str = include_str!("pages/svg_dom.html");
const CHECKS: &str = include_str!("pages/svg_dom.js");
const EXPECTED: &str = include_str!("pages/svg_dom.expected");

/// Where Lodestone answers differently, on purpose or as a known limit.
const DIFFERENCES: &[(&str, &str)] = &[
    // A change to an item that the attribute replaced does not rewrite the attribute.
    ("attrchange", r#"[0,1,3,1,2,3,"translate(1)"]"#),
    // A number is read from the attribute, which holds six digits.
    (
        "num",
        r#"["0.333333",0.33333298563957214,0,"TypeError",1,"2",0.5]"#,
    ),
    // Setting `href` writes the `xlink:href` that the element has.
    (
        "href",
        r#"["x","y","x","z",null,"w","",0,"","","",true,2,true]"#,
    ),
];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// The console lines of `script` in a view of `page`.
fn run(page: &str, script: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(page, Url::parse("https://a.test/").unwrap());
    view.drain_events();
    assert!(view.evaluate_script(script));
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn a_page_sees_what_chromium_sees() {
    big_stack(|| {
        let lines = run(PAGE, CHECKS);
        let expected = EXPECTED.lines().map(|line| {
            let name = line.split(" = ").next().unwrap_or_default();
            DIFFERENCES
                .iter()
                .find(|(of, _)| *of == name)
                .map_or_else(|| line.to_owned(), |(of, value)| format!("{of} = {value}"))
        });
        let expected: Vec<String> = expected.collect();
        let mut wrong = Vec::new();
        for i in 0..expected.len().max(lines.len()) {
            let (want, got) = (expected.get(i), lines.get(i));
            if want != got {
                wrong.push(format!("want {want:?}\n got {got:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    });
}

/// Built-ins that the page replaces, before the first use installs the binding, are neither
/// called by it nor shown its objects.
#[test]
fn a_page_cannot_reach_the_binding_through_prototypes() {
    const SCRIPT: &str = r#"
const seen = [];
const trap = name => function () { seen.push(name); throw new Error(name) };
const n = t => document.createElementNS('http://www.w3.org/2000/svg', t);
const g = n('g'), poly = n('polyline'), rect = n('rect'), svg = document.querySelector('svg');
g.setAttribute('transform', 'translate(1 2) scale(3)');
poly.setAttribute('points', '1 2 3 4');
rect.setAttribute('width', '2in');
const apply = Reflect.apply, push = Array.prototype.push, create = Object.create;
Function.prototype.call = trap('call');
Function.prototype.apply = trap('apply');
WeakMap.prototype.get = trap('get');
WeakMap.prototype.set = trap('set');
Array.prototype.push = trap('push');
Array.prototype[Symbol.iterator] = trap('iterator');
Object.defineProperty(Array.prototype, '0', { set: trap('index'), configurable: true });
RegExp.prototype.exec = trap('exec');
Number.prototype.toPrecision = trap('toPrecision');
Math.fround = trap('fround');
Element.prototype.getAttribute = trap('getAttribute');
Element.prototype.setAttribute = trap('setAttribute');
Element.prototype.getBoundingClientRect = trap('rect');
window.getComputedStyle = trap('computed');
Object.create = trap('create');
Object.prototype.d = 1;
Object.defineProperty(Object.prototype, 'o', { set: trap('o'), get: trap('o get'), configurable: true });
const list = g.transform.baseVal;
const item = list.getItem(1);
item.setScale(4, 5);
poly.points.getItem(0).x = 7;
const p = svg.createSVGPoint();
p.x = 10;
const q = p.matrixTransform(svg.getScreenCTM().inverse());
const attr = (e, a) => e.attributes.getNamedItem(a).value;
rect.width.baseVal.value = 96;
console.log([attr(g, 'transform'), attr(poly, 'points'), attr(rect, 'width'), list.consolidate().matrix.a,
    q.x, seen.join()].join('|'));
"#;
    big_stack(|| {
        let page = "<!DOCTYPE html><style>body{margin:0}</style><svg width=100 height=100 viewBox='0 0 50 50'></svg>";
        let lines = run(page, SCRIPT);
        assert_eq!(lines, ["translate(1 2) scale(4 5)|7 2 3 4|1in|4|5|"]);
    });
}
