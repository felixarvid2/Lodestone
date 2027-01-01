//! `GeometryUtils` (`getBoxQuads`, `convertQuadFromNode`, `convertRectFromNode`,
//! `convertPointFromNode`), CSSOM View 1 §11.1, through the public API.

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, ConsoleLevel, Engine, EngineConfig, LoadMode, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v
}

fn run(v: &mut View, src: &str) -> Vec<String> {
    assert!(v.evaluate_script(src), "scripting is on");
    v.drain_events()
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console {
                level: ConsoleLevel::Log,
                message,
            } => Some(message.clone()),
            ViewEvent::Console { message, .. } => panic!("console: {message}"),
            _ => None,
        })
        .collect()
}

fn one(v: &mut View, src: &str) -> String {
    let m = run(v, src);
    assert_eq!(m.len(), 1, "{m:?}");
    m[0].clone()
}

/// A small page-side assertion helper: true when every value holds, otherwise a message.
const CHECK: &str = r#"
function nearly(a, b) { return Math.abs(a - b) < 0.01; }
function checkQuad(a, b) {
  for (const k of ["p1"]) {}
  for (const k of ["x", "y"]) {
    if (!nearly(a.p1[k], b.p1[k]) || !nearly(a.p2[k], b.p2[k]) ||
        !nearly(a.p3[k], b.p3[k]) || !nearly(a.p4[k], b.p4[k])) return false;
  }
  return true;
}
function localBox(el, box) {
  const s = getComputedStyle(el);
  const px = v => { const n = parseFloat(v); return Number.isFinite(n) ? n : 0; };
  const w = el.offsetWidth, h = el.offsetHeight;
  const ml = px(s.marginLeft), mr = px(s.marginRight), mt = px(s.marginTop), mb = px(s.marginBottom);
  const bl = px(s.borderLeftWidth), br = px(s.borderRightWidth), bt = px(s.borderTopWidth), bb = px(s.borderBottomWidth);
  const pl = px(s.paddingLeft), pr = px(s.paddingRight), pt = px(s.paddingTop), pb = px(s.paddingBottom);
  if (box === "margin") return {x: -ml, y: -mt, width: w + ml + mr, height: h + mt + mb};
  if (box === "padding") return {x: bl, y: bt, width: w - bl - br, height: h - bt - bb};
  if (box === "content") return {x: bl + pl, y: bt + pt, width: w - bl - br - pl - pr, height: h - bt - bb - pt - pb};
  return {x: 0, y: 0, width: w, height: h};
}
function quadOf(r) {
  return new DOMQuad(new DOMPoint(r.x, r.y), new DOMPoint(r.x + r.width, r.y),
    new DOMPoint(r.x + r.width, r.y + r.height), new DOMPoint(r.x, r.y + r.height));
}
"#;

#[test]
fn box_quads_cover_the_four_css_boxes_and_relative_to() {
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><div id=t style='position:absolute;left:40px;top:30px;\
             width:200px;height:160px;margin:11px 13px 17px 19px;border:2px solid;\
             border-width:2px 4px 6px 8px;padding:3px 5px 7px 9px;box-sizing:content-box'></div>\
             <div id=rel style='position:absolute;left:20px;top:15px;width:300px;height:220px'></div>\
             <div id=child style='position:absolute;left:50px;top:45px;width:80px;height:40px'></div>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                const t = document.getElementById('t'), rel = document.getElementById('rel'),
                    child = document.getElementById('child');
                const box = localBox(t, 'border');
                const rect = t.getBoundingClientRect();
                const ok = [];
                for (const kind of ['margin', 'border', 'padding', 'content']) {{
                    const q = t.getBoxQuads({{box: kind}})[0];
                    const b = q.getBounds();
                    const lb = localBox(t, kind);
                    ok.push(nearly(q.p1.x, rect.left + lb.x) && nearly(q.p1.y, rect.top + lb.y) &&
                        nearly(q.p3.x, rect.left + lb.x + lb.width) &&
                        nearly(q.p3.y, rect.top + lb.y + lb.height) &&
                        nearly(b.width, lb.width) && nearly(b.height, lb.height));
                }}
                ok.push(checkQuad(t.getBoxQuads()[0], t.getBoxQuads({{box: 'border'}})[0]));
                const cq = child.getBoxQuads({{relativeTo: rel}})[0];
                const cr = child.getBoundingClientRect(), rr = rel.getBoundingClientRect();
                ok.push(nearly(cq.p1.x, cr.left - rr.left) && nearly(cq.p1.y, cr.top - rr.top) &&
                    nearly(cq.p3.x, cr.right - rr.left) && nearly(cq.p3.y, cr.bottom - rr.top));
                ok.push(typeof Element.prototype.getBoxQuads === 'function' &&
                    typeof Element.prototype.convertQuadFromNode === 'function' &&
                    typeof Element.prototype.convertRectFromNode === 'function' &&
                    typeof Element.prototype.convertPointFromNode === 'function' &&
                    typeof Text.prototype.getBoxQuads === 'function' &&
                    typeof Document.prototype.getBoxQuads === 'function' &&
                    Element.prototype.getBoxQuads.length === 0 &&
                    Element.prototype.convertQuadFromNode.length === 2);
                console.log(ok.every(Boolean) ? 'ok' : ok.join());"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn convert_quad_rect_and_point_between_element_boxes() {
    big_stack(|| {
        let mut v = load(
            "<style>html,body{margin:0}#target{position:absolute;left:15px;top:20px;width:280px;\
             height:180px;margin:9px 13px 17px 21px;border:solid;border-width:4px 6px 8px 10px;\
             padding:3px 5px 7px 9px}#source{position:absolute;left:65px;top:50px;width:100px;\
             height:50px;margin:12px 16px 20px 24px;border:solid;border-width:2px 4px 6px 8px;\
             padding:3px 5px 7px 9px;transform:skewX(15deg) rotate(-8deg) translate(9px,4px);\
             transform-origin:25% 75%}</style>\
             <div id=target><div id=source></div></div>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                const source = document.getElementById('source'), target = document.getElementById('target');
                const boxes = ['margin', 'border', 'padding', 'content'];
                const ok = [];
                for (const fromBox of boxes) for (const toBox of boxes) {{
                    const size = localBox(source, fromBox);
                    const quad = quadOf({{x: 0, y: 0, width: size.width, height: size.height}});
                    const actual = target.convertQuadFromNode(quad, source, {{fromBox, toBox}});
                    const origin = localBox(target, toBox);
                    const expected = source.getBoxQuads({{box: fromBox, relativeTo: target}})[0];
                    const moved = new DOMQuad(...['p1','p2','p3','p4'].map(k =>
                        new DOMPoint(expected[k].x - origin.x, expected[k].y - origin.y)));
                    ok.push(checkQuad(actual, moved));
                    const rectResult = target.convertRectFromNode(
                        new DOMRect(0, 0, size.width, size.height), source, {{fromBox, toBox}});
                    ok.push(checkQuad(rectResult, moved));
                    const p = target.convertPointFromNode({{x: 0, y: 0}}, source, {{fromBox, toBox}});
                    ok.push(nearly(p.x, moved.p1.x) && nearly(p.y, moved.p1.y));
                }}
                const border = localBox(source, 'border');
                const q = quadOf(border);
                const docQ = document.convertQuadFromNode(q, source);
                ok.push(checkQuad(docQ, source.getBoxQuads()[0]));
                const targetQ = target.convertQuadFromNode(q, source);
                const round = source.convertQuadFromNode(targetQ, target);
                ok.push(checkQuad(round, q));
                const p = target.convertPointFromNode({{x: 10, y: 20}}, source);
                const back = source.convertPointFromNode(p, target);
                ok.push(nearly(back.x, 10) && nearly(back.y, 20));
                const docP = document.convertPointFromNode({{x: 0, y: 0}}, source);
                ok.push(nearly(docP.x, source.getBoxQuads()[0].p1.x) &&
                    nearly(docP.y, source.getBoxQuads()[0].p1.y));
                console.log(ok.every(Boolean) ? 'ok' : ok.join());"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn transformed_quads_preserve_corners_and_round_trip() {
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><div id=a style='position:absolute;left:50px;top:60px;width:90px;\
             height:40px;transform:rotate(30deg) scale(1.2,0.8);transform-origin:10px 20px'></div>\
             <div id=b style='position:absolute;left:180px;top:30px;width:80px;height:60px;\
             transform:translate(12px,8px) rotate(-20deg)'></div>\
             <div id=z style='position:absolute;left:20px;top:210px;width:100px;height:50px;\
             transform:scale(0)'></div>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                const a = document.getElementById('a'), b = document.getElementById('b'),
                    z = document.getElementById('z');
                const q = a.getBoxQuads()[0], bounds = q.getBounds(), rect = a.getBoundingClientRect();
                const zq = z.getBoxQuads()[0], zb = zq.getBounds(), zr = z.getBoundingClientRect();
                const ok = [
                    !nearly(q.p1.y, q.p2.y),
                    !nearly(q.p2.x, q.p3.x),
                    nearly(bounds.left, rect.left) && nearly(bounds.top, rect.top) &&
                        nearly(bounds.width, rect.width) && nearly(bounds.height, rect.height),
                    nearly(zb.left, zr.left) && nearly(zb.top, zr.top) &&
                        nearly(zb.width, 0) && nearly(zb.height, 0) &&
                        nearly(zq.p1.x, zq.p3.x) && nearly(zq.p1.y, zq.p3.y)
                ];
                const local = a.getBoxQuads({{relativeTo: a}})[0];
                const back = document.convertQuadFromNode(local, a);
                ok.push(checkQuad(back, q));
                const toB = a.getBoxQuads({{relativeTo: b}})[0];
                const converted = b.convertQuadFromNode(a.getBoxQuads({{relativeTo: a}})[0], a);
                ok.push(checkQuad(toB, converted));
                const p = document.convertPointFromNode(local.p1, a);
                ok.push(nearly(p.x, q.p1.x) && nearly(p.y, q.p1.y));
                console.log(ok.every(Boolean) ? 'ok' : ok.join());"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn text_document_and_inline_svg_quads() {
    big_stack(|| {
        let mut v = load(
            "<style>html,body{margin:0}#tc{position:absolute;left:30px;top:25px;width:95px;\
             font:20px/1.2 monospace;border:4px solid}</style>\
             <div id=tc>GeometryUtils text fragments wrap here.</div>\
             <svg width=200 height=100><rect id=r x=10 y=20 width=50 height=30 \
             transform='rotate(15 35 35)' fill=lime></rect></svg>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                const tc = document.getElementById('tc'), text = tc.firstChild;
                const range = document.createRange();
                range.selectNodeContents(text);
                const quads = text.getBoxQuads(), rects = range.getClientRects();
                const ok = [quads.length > 1, quads.length === rects.length];
                for (let i = 0; i < quads.length; ++i) {{
                    const b = quads[i].getBounds(), r = rects[i];
                    ok.push(nearly(b.left, r.left) && nearly(b.top, r.top) &&
                        nearly(b.width, r.width) && nearly(b.height, r.height));
                }}
                const local = text.getBoxQuads({{relativeTo: text}})[0].p1;
                const converted = document.convertPointFromNode(local, text);
                ok.push(nearly(converted.x, quads[0].p1.x) && nearly(converted.y, quads[0].p1.y));
                const doc = document.getBoxQuads()[0];
                ok.push(nearly(doc.p1.x, 0) && nearly(doc.p1.y, 0) &&
                    nearly(doc.getBounds().width, document.documentElement.clientWidth) &&
                    nearly(doc.getBounds().height, document.documentElement.clientHeight));
                const r = document.getElementById('r');
                const rb = r.getBoxQuads()[0].getBounds(), rr = r.getBoundingClientRect();
                ok.push(nearly(rb.left, rr.left) && nearly(rb.top, rr.top) &&
                    nearly(rb.width, rr.width) && nearly(rb.height, rr.height));
                const rl = r.getBoxQuads({{relativeTo: r}})[0];
                ok.push(checkQuad(document.convertQuadFromNode(rl, r), r.getBoxQuads()[0]));
                console.log(ok.every(Boolean) ? 'ok' : ok.join());"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn inline_fragments_and_box_edges() {
    big_stack(|| {
        let mut v = load(
            "<style>html,body{margin:0}#c{position:absolute;left:20px;top:20px;width:115px;\
             font:18px/2 sans-serif}#i{margin:7px 11px;border:solid;border-width:3px 5px;\
             padding:2px 4px}</style><div id=c><span id=i>inline content wraps here</span></div>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                const el = document.getElementById('i');
                const style = getComputedStyle(el), rects = el.getClientRects();
                const ok = [rects.length > 1];
                const bl = parseFloat(style.borderLeftWidth), bt = parseFloat(style.borderTopWidth);
                const br = parseFloat(style.borderRightWidth), bb = parseFloat(style.borderBottomWidth);
                const pl = parseFloat(style.paddingLeft), pt = parseFloat(style.paddingTop);
                const pr = parseFloat(style.paddingRight), pb = parseFloat(style.paddingBottom);
                const ml = parseFloat(style.marginLeft), mt = parseFloat(style.marginTop);
                const mr = parseFloat(style.marginRight), mb = parseFloat(style.marginBottom);
                for (const box of ['margin', 'border', 'padding', 'content']) {{
                    const quads = el.getBoxQuads({{box}});
                    ok.push(quads.length === rects.length);
                    for (let i = 0; i < quads.length && i < rects.length; ++i) {{
                        const r = rects[i], b = quads[i].getBounds();
                        let left = 0, top = 0, right = 0, bottom = 0;
                        if (box === 'margin') {{
                            left = i === 0 ? -ml : 0; top = -mt;
                            right = i === quads.length - 1 ? mr : 0; bottom = mb;
                        }} else if (box === 'padding' || box === 'content') {{
                            left = i === 0 ? bl : 0; top = bt;
                            right = i === quads.length - 1 ? -br : 0; bottom = -bb;
                            if (box === 'content') {{
                                const l2 = i === 0 ? pl : 0, r2 = i === quads.length - 1 ? -pr : 0;
                                left += l2; right += r2; top += pt; bottom -= pb;
                            }}
                        }}
                        ok.push(nearly(b.left, r.left + left) && nearly(b.top, r.top + top) &&
                            nearly(b.width, r.width + right - left) &&
                            nearly(b.height, r.height + bottom - top));
                    }}
                }}
                console.log(ok.every(Boolean) ? 'ok' : ok.join());"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn hidden_nodes_and_argument_errors() {
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><div id=src style='width:40px;height:20px'></div>\
             <div id=hidden style='display:none;width:10px;height:10px'></div>",
        );
        let out = one(
            &mut v,
            "const src = document.getElementById('src'), hidden = document.getElementById('hidden');
             const fail = f => { try { f(); return 'none' } catch (e) { return e.name } };
             const empty = hidden.getBoxQuads().length === 0;
             const fromHidden = fail(() => src.convertPointFromNode({x:0,y:0}, hidden));
             const toHidden = fail(() => hidden.convertPointFromNode({x:0,y:0}, src));
             const badBox = fail(() => src.getBoxQuads({box:'nope'}));
             const nullRel = fail(() => src.getBoxQuads({relativeTo:null}));
             const nullFrom = fail(() => src.convertPointFromNode({x:0,y:0}, null));
             const noArgs = fail(() => src.convertQuadFromNode());
             const badRect = fail(() => src.convertRectFromNode({x:0,y:0,width:1,height:1}, src));
             console.log([empty, fromHidden, toHidden, badBox, nullRel, nullFrom, noArgs, badRect].join());",
        );
        assert_eq!(
            out,
            "true,NotFoundError,NotFoundError,TypeError,TypeError,TypeError,TypeError,TypeError"
        );
    });
}

#[test]
fn same_origin_iframe_quads_and_conversion() {
    big_stack(|| {
        let frame = "<style>html,body{margin:0}#inner{position:absolute;left:35px;top:28px;\
            width:80px;height:45px;border:4px solid;padding:6px;transform:rotate(14deg);\
            transform-origin:10px 15px}</style><div id=inner></div>";
        let html = format!(
            "<!doctype html><style>html,body{{margin:0}}iframe{{position:absolute;left:60px;\
             top:60px;width:260px;height:170px;border:8px solid;transform:rotate(9deg);\
             transform-origin:left top}}</style><iframe id=f srcdoc=\"{}\"></iframe>",
            frame.replace('"', "&quot;")
        );
        let mock = std::sync::Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/",
            200,
            &[("Content-Type", "text/html")],
            html.as_bytes(),
        );
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            ViewConfig {
                width: 400,
                height: 300,
                scale_factor: 1.0,
            },
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.set_load_mode(LoadMode::Deferred);
        v.load_url("https://a.test/");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            v.pump(std::time::Instant::now());
            let events = v.drain_events();
            if events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            {
                v.pump(std::time::Instant::now());
                v.drain_events();
                break;
            }
            assert!(std::time::Instant::now() < deadline, "still loading");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                try {{
                const f = document.getElementById('f');
                const inner = f.contentDocument ? f.contentDocument.getElementById('inner') : null;
                const ok = [];
                if (!inner) {{ console.log('no frame ' + f.contentDocument); }} else {{
                    const q = inner.getBoxQuads()[0], bounds = q.getBounds();
                    const rect = inner.getBoundingClientRect();
                    ok.push(nearly(bounds.left, rect.left) && nearly(bounds.top, rect.top) &&
                        nearly(bounds.width, rect.width) && nearly(bounds.height, rect.height));
                    const local = inner.getBoxQuads({{relativeTo: inner}})[0];
                    const converted = document.convertQuadFromNode(local, inner);
                    const relative = inner.getBoxQuads({{relativeTo: document}})[0];
                    ok.push(checkQuad(converted, relative));
                    const before = relative.p1.x;
                    f.style.left = '100px';
                    const moved = inner.getBoxQuads({{relativeTo: document}})[0];
                    ok.push(nearly(moved.p1.x - before, 40) && nearly(moved.p1.y, relative.p1.y));
                    console.log(ok.every(Boolean) ? 'ok' : ok.join());
                }}
                }} catch (e) {{ console.log('err ' + e.name + ' ' + e.message); }}"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn pseudo_elements_expose_generated_boxes_and_conversions() {
    big_stack(|| {
        let mut v = load(
            "<style>html,body{margin:0}#host{position:absolute;left:120px;top:80px;\
             width:100px;height:40px;transform:rotate(10deg);transform-origin:10px 20px}\
             #host::before{content:'';display:inline-block;width:48px;height:18px;\
             margin:4px 6px 8px 10px;border:2px solid;padding:3px 5px;background:blue}\
             #host::after{content:'after';position:absolute;left:-20px;top:-12px;\
             padding:2px 6px;background:red}\
             #bare{position:absolute;left:10px;top:10px;width:20px;height:10px}\
             #gone::before{content:'';display:none}\
             #gone{position:absolute;left:300px;top:20px;width:30px;height:15px}</style>\
             <div id=host></div><div id=bare></div><div id=gone></div>",
        );
        let out = one(
            &mut v,
            &format!(
                "{CHECK}
                try {{
                const host = document.getElementById('host'), bare = document.getElementById('bare'),
                    gone = document.getElementById('gone');
                const before = host.pseudo('::before'), after = host.pseudo('::after');
                const ok = [
                    typeof Element.prototype.pseudo === 'function' && Element.prototype.pseudo.length === 1,
                    typeof CSSPseudoElement === 'function' && CSSPseudoElement.prototype.pseudo.length === 1,
                    before instanceof CSSPseudoElement && after instanceof CSSPseudoElement,
                    before.element === host && before.parent === host && before.type === '::before',
                    before.selectorText === '::before' && after.type === '::after',
                    host.pseudo('::before') === before && host.pseudo(':before') === before &&
                        host.pseudo('::BEFORE') === before,
                    host.pseudo('::after') === after && before !== after,
                    bare.pseudo('::before') !== before && before.pseudo('::before') === null,
                    host.pseudo('::marker') === null && host.pseudo('hover') === null &&
                        host.pseudo('') === null,
                    Object.prototype.toString.call(before) === '[object CSSPseudoElement]'
                ];
                const sizes = {{
                    border: [0, 0, 62, 28], margin: [-10, -4, 78, 40],
                    padding: [2, 2, 58, 24], content: [7, 5, 48, 18]
                }};
                for (const kind in sizes) {{
                    const q = before.getBoxQuads({{box: kind, relativeTo: before}})[0];
                    const b = q.getBounds(), e = sizes[kind];
                    ok.push(nearly(b.left, e[0]) && nearly(b.top, e[1]) &&
                        nearly(b.width, e[2]) && nearly(b.height, e[3]));
                }}
                // Viewport coordinates keep the host's rotation; local conversion round-trips.
                const docQ = before.getBoxQuads()[0];
                ok.push(!nearly(docQ.p1.y, docQ.p2.y));
                const localQ = before.getBoxQuads({{relativeTo: before}})[0];
                ok.push(checkQuad(document.convertQuadFromNode(localQ, before), docQ));
                const p = document.convertPointFromNode(localQ.p1, before);
                ok.push(nearly(p.x, docQ.p1.x) && nearly(p.y, docQ.p1.y));
                const back = before.convertQuadFromNode(docQ, document);
                ok.push(checkQuad(back, localQ));
                const hostInPseudo = host.getBoxQuads({{relativeTo: before}})[0];
                const convertedHost = before.convertQuadFromNode(
                    host.getBoxQuads({{relativeTo: host}})[0], host);
                ok.push(checkQuad(hostInPseudo, convertedHost));
                const hostPoint = before.convertPointFromNode({{x: 0, y: 0}}, host);
                ok.push(nearly(hostPoint.x, hostInPseudo.p1.x) &&
                    nearly(hostPoint.y, hostInPseudo.p1.y));
                // The out-of-flow ::after box is placed against the host's padding box.
                const afterLocal = after.getBoxQuads({{relativeTo: after}})[0];
                ok.push(nearly(afterLocal.getBounds().left, 0) &&
                    nearly(afterLocal.getBounds().top, 0) &&
                    afterLocal.getBounds().width > 0 && afterLocal.getBounds().height > 0);
                const afterInHost = after.getBoxQuads({{relativeTo: host}})[0];
                ok.push(nearly(afterInHost.p1.x, -20) && nearly(afterInHost.p1.y, -12));
                // A pseudo-element without a box returns no quads and cannot convert.
                const none = bare.pseudo('::before'), hidden = gone.pseudo('::before');
                ok.push(none.getBoxQuads().length === 0 && hidden.getBoxQuads().length === 0);
                const fail = f => {{ try {{ f(); return 'none' }} catch (e) {{ return e.name }} }};
                ok.push(fail(() => document.body.convertPointFromNode({{x: 0, y: 0}}, none)) ===
                    'NotFoundError');
                ok.push(fail(() => none.convertPointFromNode({{x: 0, y: 0}}, host)) ===
                    'NotFoundError');
                console.log(ok.every(Boolean) ? 'ok' : ok.join());
                }} catch (e) {{ console.log('err ' + e.name + ' ' + e.message); }}"
            ),
        );
        assert_eq!(out, "ok");
    });
}

#[test]
fn pseudo_element_arguments_and_identity_are_bounded() {
    big_stack(|| {
        let mut v = load("<body style='margin:0'><div id=h style='width:20px;height:10px'></div>");
        let long = "x".repeat(4000);
        let out = one(
            &mut v,
            &format!(
                "const h = document.getElementById('h');
                 const fail = f => {{ try {{ return String(f()) }} catch (e) {{ return e.name }} }};
                 const same = h.pseudo('::before') === h.pseudo('::before');
                 const missing = fail(() => h.pseudo());
                 const nullArg = fail(() => h.pseudo(null));
                 const obj = fail(() => h.pseudo({{toString: () => '::after'}}).type);
                 const long = fail(() => h.pseudo('{long}'));
                 const pseudoMissing = fail(() => h.pseudo('::before').pseudo());
                 const ctor = fail(() => new CSSPseudoElement());
                 let called = false;
                 const coerced = h.pseudo({{toString() {{ called = true; return '::before' }}}});
                 const sideEffect = called && coerced.type === '::before';
                 console.log([same, missing, nullArg, obj, long, pseudoMissing, ctor, sideEffect].join());"
            ),
        );
        assert_eq!(
            out,
            "true,TypeError,null,::after,null,TypeError,TypeError,true"
        );
    });
}
