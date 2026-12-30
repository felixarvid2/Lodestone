use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let d = lode_html::parse_document(
                "<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>",
            )
            .document;
            let mut c = JsContext::new(Limits::default());
            c.attach_document(Rc::new(RefCell::new(d))).unwrap();
            let prelude = "const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
            assert_eq!(c.eval(&format!("{prelude}\n{src}\ntrue")), Ok(Value::Bool(true)));
            assert_eq!(c.eval("globalThis.asyncResult ?? true"), Ok(Value::Bool(true)));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn clock_pauses_and_seeks() {
    check(
        r###"
        const S = "http://www.w3.org/2000/svg";
        const svg = d.createElementNS(S, "svg");
        m.append(svg);
        ok(svg.animationsPaused() === false, "initially running");
        svg.pauseAnimations();
        ok(svg.animationsPaused() === true, "paused");
        svg.setCurrentTime(1.5);
        ok(svg.getCurrentTime() === 1.5, "seek");
        svg.setCurrentTime(-3);
        ok(svg.getCurrentTime() === 0, "negative clamps to zero");
        throws("TypeError", () => svg.setCurrentTime(NaN));
        throws("TypeError", () => svg.setCurrentTime(Infinity));
        svg.unpauseAnimations();
        ok(svg.animationsPaused() === false, "unpaused");
    "###,
    );
}

#[test]
fn animate_and_set_drive_anim_val() {
    check(
        r###"
        const S = "http://www.w3.org/2000/svg";
        const svg = d.createElementNS(S, "svg"), r = d.createElementNS(S, "rect");
        r.setAttribute("width", "10");
        const an = d.createElementNS(S, "animate");
        an.setAttribute("attributeName", "width");
        an.setAttribute("dur", "2s");
        an.setAttribute("values", "10;20");
        an.setAttribute("fill", "freeze");
        r.append(an);
        svg.append(r);
        m.append(svg);
        const base = r.width.baseVal, anim = r.width.animVal;
        svg.pauseAnimations();
        svg.setCurrentTime(0);
        ok(anim.value === 10, "start");
        ok(base.value === 10 && r.getAttribute("width") === "10", "base stays");
        svg.setCurrentTime(0.5);
        ok(Math.abs(anim.value - 12.5) < 1e-4, "quarter");
        svg.setCurrentTime(1.5);
        ok(Math.abs(anim.value - 17.5) < 1e-4, "three quarters");
        svg.setCurrentTime(3);
        ok(anim.value === 20, "frozen after the end");

        // A set element holds its value while active.
        const r2 = d.createElementNS(S, "rect");
        r2.setAttribute("x", "1");
        const s = d.createElementNS(S, "set");
        s.setAttribute("attributeName", "x");
        s.setAttribute("to", "30");
        r2.append(s);
        svg.append(r2);
        const x = r2.x.animVal;
        svg.setCurrentTime(0);
        ok(x.value === 30, "set active");
        ok(r2.x.baseVal.value === 1, "set does not change base");

        // Without freeze the base value returns after the end.
        const r3 = d.createElementNS(S, "rect");
        r3.setAttribute("width", "10");
        const bn = d.createElementNS(S, "animate");
        bn.setAttribute("attributeName", "width");
        bn.setAttribute("dur", "1s");
        bn.setAttribute("from", "0");
        bn.setAttribute("to", "10");
        r3.append(bn);
        svg.append(r3);
        const w = r3.width.animVal;
        svg.setCurrentTime(0.5);
        ok(Math.abs(w.value - 5) < 1e-4, "from-to");
        svg.setCurrentTime(1.5);
        ok(w.value === 10, "falls back to base after remove");
    "###,
    );
}

#[test]
fn freeze_at_fractional_repeats_and_repeat_dur() {
    check(
        r###"
        const S = "http://www.w3.org/2000/svg";
        const svg = d.createElementNS(S, "svg");
        const r = d.createElementNS(S, "rect");
        const an = d.createElementNS(S, "animate");
        an.setAttribute("attributeName", "width");
        an.setAttribute("dur", "2s");
        an.setAttribute("repeatCount", "1.5");
        an.setAttribute("values", "0;10");
        an.setAttribute("fill", "freeze");
        r.append(an);
        svg.append(r);
        const r2 = d.createElementNS(S, "rect");
        const rn = d.createElementNS(S, "animate");
        rn.setAttribute("attributeName", "width");
        rn.setAttribute("dur", "2s");
        rn.setAttribute("repeatCount", "indefinite");
        rn.setAttribute("repeatDur", "3s");
        rn.setAttribute("values", "0;10");
        rn.setAttribute("fill", "freeze");
        r2.append(rn);
        svg.append(r2);
        m.append(svg);
        svg.pauseAnimations();
        svg.setCurrentTime(5);
        ok(Math.abs(r.width.animVal.value - 5) < 1e-4, "fractional repeatCount freezes mid-way");
        ok(Math.abs(r2.width.animVal.value - 5) < 1e-4, "repeatDur freezes at the cut");
    "###,
    );
}

#[test]
fn discrete_repeats_and_animated_points() {
    check(
        r###"
        const S = "http://www.w3.org/2000/svg";
        const svg = d.createElementNS(S, "svg");
        const r = d.createElementNS(S, "rect");
        r.setAttribute("width", "0");
        const an = d.createElementNS(S, "animate");
        an.setAttribute("attributeName", "width");
        an.setAttribute("dur", "3s");
        an.setAttribute("calcMode", "discrete");
        an.setAttribute("values", "1;2;3");
        an.setAttribute("repeatCount", "2");
        an.setAttribute("fill", "freeze");
        r.append(an);
        svg.append(r);
        const p = d.createElementNS(S, "polyline");
        p.setAttribute("points", "0 0 1 1");
        const pa = d.createElementNS(S, "animate");
        pa.setAttribute("attributeName", "points");
        pa.setAttribute("dur", "2s");
        pa.setAttribute("calcMode", "discrete");
        pa.setAttribute("values", "0 0 1 1;5 5 6 6");
        p.append(pa);
        svg.append(p);
        m.append(svg);
        svg.pauseAnimations();
        const w = r.width.animVal;
        const pts = p.animatedPoints;
        for (const [t, want] of [[0, 1], [1, 2], [2, 3], [3, 1], [4.5, 2]]) {
            svg.setCurrentTime(t);
            ok(w.value === want, "discrete " + t);
        }
        svg.setCurrentTime(0.5);
        ok(pts[0].x === 0 && p.points[0].x === 0, "points start");
        svg.setCurrentTime(1.5);
        ok(pts[0].x === 5 && pts[1].y === 6, "animated points");
        ok(p.points[0].x === 0, "base points stay");
        svg.setCurrentTime(7);
        ok(w.value === 3, "freeze after repeats");
    "###,
    );
}

#[test]
fn scalar_animated_values_and_href_animations() {
    check(
        r###"
        const S = "http://www.w3.org/2000/svg";
        const svg = d.createElementNS(S, "svg");
        const r = d.createElementNS(S, "rect");
        r.setAttribute("id", "target");
        r.setAttribute("width", "1");
        const an = d.createElementNS(S, "animate");
        an.setAttribute("href", "#target");
        an.setAttribute("attributeName", "width");
        an.setAttribute("dur", "1s");
        an.setAttribute("from", "2");
        an.setAttribute("to", "4");
        an.setAttribute("fill", "freeze");
        svg.append(r);
        svg.append(an);
        const stop = d.createElementNS(S, "stop");
        stop.setAttribute("offset", "0");
        const sa = d.createElementNS(S, "animate");
        sa.setAttribute("attributeName", "offset");
        sa.setAttribute("dur", "2s");
        sa.setAttribute("from", "0");
        sa.setAttribute("to", "1");
        sa.setAttribute("fill", "freeze");
        stop.append(sa);
        svg.append(stop);
        m.append(svg);
        svg.pauseAnimations();
        svg.setCurrentTime(0.5);
        ok(Math.abs(r.width.animVal.value - 3) < 1e-4, "href animate");
        ok(r.width.baseVal.value === 1, "href base stays");
        ok(Math.abs(stop.offset.animVal - 0.25) < 1e-6, "scalar animVal");
        ok(stop.offset.baseVal === 0, "scalar baseVal");
        stop.setAttribute("offset", "0.5");
        svg.setCurrentTime(1.5);
        ok(Math.abs(stop.offset.baseVal - 0.5) < 1e-6, "updated base");
        ok(Math.abs(stop.offset.animVal - 0.75) < 1e-6, "updated anim");
    "###,
    );
}
