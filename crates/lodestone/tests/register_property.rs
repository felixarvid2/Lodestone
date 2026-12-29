//! `CSS.registerProperty()` in script (CSS Properties and Values API 1 §4): descriptor
//! validation and hostile descriptors, the document's shared `@property` registry, computed
//! values, incremental restyles, transitions and the registration caps. Script tests run on a
//! thread with a 256 MiB stack.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str) -> (View, Vec<ViewEvent>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}} .b{{display:block;height:10px;width:var(--w);background:red}}</style>{html}"
        ),
        Url::parse("https://a.test/").unwrap(),
    );
    let events = settle(&mut v);
    (v, events)
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    v.pump(Instant::now());
    v.drain_events()
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn descriptor_errors_and_hostile_objects() {
    big_stack(|| {
        let (_, ev) = load(
            r#"<div class=b id=a></div><script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const out = [
  t(() => CSS.registerProperty()),
  t(() => CSS.registerProperty(null)),
  t(() => CSS.registerProperty(7)),
  t(() => CSS.registerProperty({inherits: true})),
  t(() => CSS.registerProperty({name: "--x"})),
  t(() => CSS.registerProperty({name: Symbol(), inherits: true})),
  t(() => CSS.registerProperty({name: "--x", syntax: Symbol(), inherits: true})),
  t(() => CSS.registerProperty({name: "--x", inherits: true, initialValue: Symbol()})),
  t(() => CSS.registerProperty({name: "x", inherits: true})),
  t(() => CSS.registerProperty({name: "--", inherits: true})),
  t(() => CSS.registerProperty({name: "--x", syntax: "<url>", inherits: true, initialValue: "none"})),
  // A missing initialValue is allowed for any syntax (CSS Properties and Values API 1 §4,
  // current draft): the initial value is the guaranteed-invalid value.
  t(() => CSS.registerProperty({name: "--noinit", syntax: "<color>", inherits: true})),
  t(() => CSS.registerProperty({name: "--badinit", syntax: "<color>", inherits: true, initialValue: "nope"})),
  t(() => CSS.registerProperty({name: "--relative", syntax: "<length>", inherits: true, initialValue: "1em"})),
  // The name is checked before the duplicate, and the duplicate before the syntax.
  t(() => CSS.registerProperty({name: "--x", syntax: "<color>", inherits: true, initialValue: "red"})),
  t(() => CSS.registerProperty({name: "--x", syntax: "<url>", inherits: true, initialValue: "none"})),
  // undefined initialValue is absent; null converts to the string "null".
  t(() => CSS.registerProperty({name: "--n", syntax: "*", inherits: true, initialValue: null})),
  t(() => CSS.registerProperty({name: "--n2", syntax: "<color>", inherits: true, initialValue: null})),
  t(() => CSS.registerProperty({name: "--m", syntax: "*", inherits: false})),
  t(() => CSS.registerProperty({name: "--m", syntax: "*", inherits: false})),
  // Descriptor caps.
  t(() => CSS.registerProperty({name: "--s" + "a".repeat(300), syntax: "*", inherits: true})),
  t(() => CSS.registerProperty({name: "--bigsyn", syntax: "<length> | ".repeat(30), inherits: true, initialValue: "1px"})),
  t(() => CSS.registerProperty({name: "--bigval", syntax: "*", inherits: true, initialValue: Array(1025).fill("a").join(" ")})),
];
let order = "";
try { CSS.registerProperty({get name(){ order += "n"; return "--t"; }, get syntax(){ order += "s"; throw new RangeError("stop"); }, get inherits(){ order += "i"; return true; }}); } catch (e) { order += e.name; }
let early = "";
try { CSS.registerProperty({get syntax(){ early += "s"; return "*"; }, get inherits(){ early += "i"; return true; }}); } catch (e) { early += e.name; }
const {proxy, revoke} = Proxy.revocable({}, {}); revoke();
const desc = {name: "--mut", syntax: "*", inherits: true};
Object.defineProperty(desc, "name", {get(){ delete desc.inherits; return "--mut"; }});
const staticOk = t(() => CSS.registerProperty.call(42, {name: "--called", syntax: "*", inherits: true}));
console.log(out.join(","));
console.log(order);
console.log(early);
console.log(t(() => CSS.registerProperty(proxy)), staticOk, t(() => CSS.registerProperty(desc)));
console.log(getComputedStyle(document.body).getPropertyValue("--n"));
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,SyntaxError,SyntaxError,SyntaxError,ok,SyntaxError,SyntaxError,ok,InvalidModificationError,ok,SyntaxError,ok,InvalidModificationError,SyntaxError,SyntaxError,SyntaxError",
                "nsRangeError",
                "TypeError",
                "TypeError ok TypeError",
                "null",
            ]
        );
    })
}

#[test]
fn missing_initial_value_is_guaranteed_invalid_for_any_syntax() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<div class=b id=box></div>
            <div class=b id=fb style="width: var(--w, 30px)"></div>
            <div id=parent style="--w: 20px; --p: 25px"><div class=b id=child style="width: var(--p, 6px)"></div></div>
            <script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const syntaxes = ["*", "<length>", "<color>", "<percentage>", "<length-percentage>",
                  "<number>", "<integer>", "<angle>", "<custom-ident>", "auto | <length>",
                  "<length>+", "<color>#"];
const r = [];
for (let i = 0; i < syntaxes.length; i++)
  r.push(t(() => CSS.registerProperty({name: "--s" + i, syntax: syntaxes[i], inherits: i % 2 === 0})));
r.push(t(() => CSS.registerProperty({name: "--bad", syntax: "<url>", inherits: true})));
r.push(t(() => CSS.registerProperty({name: "bad", syntax: "<length>", inherits: true})));
console.log(r.join(","));
CSS.registerProperty({name: "--w", syntax: "<length>", inherits: false});
CSS.registerProperty({name: "--p", syntax: "<length>", inherits: true});
const cs = getComputedStyle(document.getElementById("box"));
const child = getComputedStyle(document.getElementById("child"));
console.log(JSON.stringify([cs.getPropertyValue("--w"), child.getPropertyValue("--w"), child.getPropertyValue("--p")]));
document.getElementById("box").style.setProperty("--w", "50px");
console.log(cs.getPropertyValue("--w"));
document.getElementById("box").style.setProperty("--w", "red");
console.log(JSON.stringify([cs.getPropertyValue("--w")]));
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "ok,ok,ok,ok,ok,ok,ok,ok,ok,ok,ok,ok,ok,SyntaxError",
                r#"["","","25px"]"#,
                "50px",
                r#"[""]"#,
            ]
        );
        let f = v.render();
        assert_eq!(px(&f, 150, 5), RED, "guaranteed-invalid width is auto");
        assert_eq!(px(&f, 25, 15), RED, "var() fallback is used");
        assert_eq!(px(&f, 35, 15), WHITE);
        assert_eq!(px(&f, 20, 25), RED, "the inheriting property inherits 25px");
        assert_eq!(px(&f, 35, 25), WHITE);
        // Rendering after script mutations needs a new frame.
        assert!(
            v.evaluate_script("document.getElementById('box').style.setProperty('--w','50px')")
        );
        let _ = settle(&mut v);
        let f = v.render();
        assert_eq!(px(&f, 40, 5), RED);
        assert_eq!(px(&f, 60, 5), WHITE);
        assert!(v.evaluate_script("document.getElementById('box').style.setProperty('--w','red')"));
        let _ = settle(&mut v);
        let f = v.render();
        assert_eq!(
            px(&f, 150, 5),
            RED,
            "invalid value returns to guaranteed-invalid"
        );
    })
}

#[test]
fn registrations_reach_cascade_paint_and_incremental_restyle() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<div class=b id=box></div>
            <div style="--w:150px"><div class=b id=inner></div></div><script>
CSS.registerProperty({name:"--w", syntax:"<length>", inherits:false, initialValue:"40px"});
console.log(getComputedStyle(document.getElementById("box")).getPropertyValue("--w"),
            getComputedStyle(document.getElementById("inner")).getPropertyValue("--w"));
</script>"#,
        );
        // inherits:false resets the child to the initial value.
        assert_eq!(messages(&ev), ["40px 40px"]);
        let f = v.render();
        assert_eq!(px(&f, 30, 5), RED);
        assert_eq!(px(&f, 50, 5), WHITE);
        assert_eq!(px(&f, 30, 15), RED, "the child keeps the initial 40px");
        assert_eq!(px(&f, 100, 15), WHITE);
        // The value set from script restyles the box incrementally.
        assert!(v.evaluate_script(
            "document.getElementById('box').style.setProperty('--w','90px');\
             console.log(getComputedStyle(document.getElementById('box')).getPropertyValue('--w'))"
        ));
        let ev = settle(&mut v);
        assert_eq!(messages(&ev), ["90px"]);
        let f = v.render();
        assert_eq!(px(&f, 80, 5), RED);
        assert_eq!(px(&f, 100, 5), WHITE);
        // An invalid value is invalid at computed-value time: the non-inheriting property
        // behaves as unset and takes its initial value.
        assert!(v.evaluate_script(
            "document.getElementById('box').style.setProperty('--w','red');\
             console.log(getComputedStyle(document.getElementById('box')).getPropertyValue('--w'))"
        ));
        let ev = settle(&mut v);
        assert_eq!(messages(&ev), ["40px"]);
        let f = v.render();
        assert_eq!(px(&f, 30, 5), RED);
        assert_eq!(px(&f, 50, 5), WHITE);
    })
}

#[test]
fn registrations_drive_var_getcomputedstyle_and_transitions() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<style>
            #a { transition: --w 1s linear; --w: 10px }
            #b { width: var(--w); height: 10px; background: red }
            #c { --w: 150px } .child { width: var(--w); height: 10px; background: blue }
            </style>
            <div id=a><div id=b></div></div>
            <div id=c><div class="child"></div></div>
            <script>
            CSS.registerProperty({name:"--w",syntax:"<length>",inherits:true,initialValue:"10px"});
            for (const k of ["run","start","end"]) document.addEventListener("transition"+k, e => console.log(k+e.propertyName));
            const c = document.querySelector(".child");
            console.log(getComputedStyle(c).getPropertyValue("--w"));
            </script>"#,
        );
        // The child of #c inherits its 150px.
        assert_eq!(messages(&ev), ["150px"]);
        let f = v.render();
        assert_eq!(px(&f, 5, 5), RED, "the initial 10px");
        assert_eq!(px(&f, 20, 5), WHITE);
        assert_eq!(px(&f, 5, 15), BLUE, "the child inherits 150px");
        assert_eq!(px(&f, 160, 15), WHITE);

        let t = Instant::now();
        v.pump(t);
        assert_eq!(
            v.mutate(|d| {
                let a = d.element_by_id("a").unwrap();
                d.set_attribute(a, "style", "--w:110px")
            }),
            Some(true)
        );
        v.pump(t);
        v.pump(t + ms(500));
        let f = v.render();
        assert_eq!(px(&f, 55, 5), RED, "halfway: about 60px");
        assert_eq!(px(&f, 65, 5), WHITE);
        v.pump(t + ms(1000));
        let f = v.render();
        assert_eq!(px(&f, 105, 5), RED);
        assert_eq!(px(&f, 115, 5), WHITE);
        assert_eq!(
            messages(&v.drain_events()),
            ["run--w", "start--w", "end--w"]
        );
    })
}

#[test]
fn duplicates_with_stylesheets_and_registration_caps() {
    big_stack(|| {
        let mut css = String::from(
            "@property --dup {syntax:'<length>';inherits:false;initial-value:5px}\
             @property --other {syntax:'*';inherits:true}",
        );
        for i in 0..253 {
            css.push_str(&format!(
                "@property --sheet{i} {{syntax:'<length>';inherits:true;initial-value:1px}}"
            ));
        }
        let (_v, ev) = load(&format!(
            r#"<style>{css}</style><div class=b id=box></div><script>
const t = f => {{ try {{ f(); return "ok"; }} catch (e) {{ return e.name; }} }};
const r = [
  t(() => CSS.registerProperty({{name:"--dup", syntax:"<url>", inherits:true, initialValue:"none"}})),
  t(() => CSS.registerProperty({{name:"--other", syntax:"*", inherits:true}})),
  t(() => CSS.registerProperty({{name:"--script", syntax:"<length>", inherits:true, initialValue:"60px"}})),
  t(() => CSS.registerProperty({{name:"--script", syntax:"<color>", inherits:true, initialValue:"red"}})),
  t(() => CSS.registerProperty({{name:"--cap1", syntax:"*", inherits:true}})),
  t(() => CSS.registerProperty({{name:"--cap2", syntax:"*", inherits:true}})),
];
console.log(r.join(","));
console.log(getComputedStyle(document.getElementById("box")).getPropertyValue("--script"));
</script>"#
        ));
        // 2 stylesheet rules + 253 = 255 registrations; --script fills the 256th.
        assert_eq!(
            messages(&ev),
            [
                "InvalidModificationError,InvalidModificationError,ok,InvalidModificationError,QuotaExceededError,QuotaExceededError",
                "60px",
            ]
        );
    })
}

#[test]
fn registration_source_size_cap() {
    big_stack(|| {
        let (_v, ev) = load(
            r#"<script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const r = [];
for (const k of ["a","b","c","d","e"])
  r.push(t(() => CSS.registerProperty({name:"--"+k, syntax:"*", inherits:true, initialValue:k.repeat(60000)})));
console.log(r.join(","));
</script>"#,
        );
        // The source cap is 262144 bytes: four 60000-byte rules fit, the fifth does not.
        assert_eq!(messages(&ev), ["ok,ok,ok,ok,QuotaExceededError"]);
    })
}

#[test]
fn register_property_accepts_math_functions() {
    big_stack(|| {
        let (_, ev) = load(
            r#"<div class=b id=box></div><script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const cs = el => getComputedStyle(el);
CSS.registerProperty({name:"--p", syntax:"<percentage>", inherits:false, initialValue:"calc(10% + 5%)"});
CSS.registerProperty({name:"--lp", syntax:"<length-percentage>", inherits:false, initialValue:"calc(50% + 10px)"});
CSS.registerProperty({name:"--a", syntax:"<angle>", inherits:false, initialValue:"calc(0.5turn + 10deg)"});
CSS.registerProperty({name:"--i", syntax:"<integer>", inherits:false, initialValue:"calc(2.5)"});
const box = document.getElementById("box");
console.log(cs(box).getPropertyValue("--p"), cs(box).getPropertyValue("--lp"),
            cs(box).getPropertyValue("--a"), cs(box).getPropertyValue("--i"));
box.style.setProperty("--p", "calc(25% * 2)");
console.log(cs(box).getPropertyValue("--p"));
console.log([
  t(() => CSS.registerProperty({name:"--bad", syntax:"<percentage>", inherits:true, initialValue:"calc(10% + 1px)"})),
  t(() => CSS.registerProperty({name:"--bad2", syntax:"<percentage>", inherits:true, initialValue:"calc(1 + 2)"})),
  t(() => CSS.registerProperty({name:"--bad3", syntax:"<length-percentage>", inherits:true, initialValue:"calc(50% + 1em)"})),
  t(() => CSS.registerProperty({name:"--bad4", syntax:"<integer>", inherits:true, initialValue:"calc(1em / 1px)"})),
  t(() => CSS.registerProperty({name:"--bad5", syntax:"<angle>", inherits:true, initialValue:"calc(10deg + 1px)"})),
].join(","));
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "15% calc(50% + 10px) 190deg 3",
                "50%",
                "SyntaxError,SyntaxError,SyntaxError,SyntaxError,SyntaxError",
            ]
        );
    })
}

#[test]
fn url_syntax_component_in_script() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<div class=b id=box></div>
            <div id=parent style="--u: url(parent.png)"><div id=child></div></div>
            <script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const cs = el => getComputedStyle(document.getElementById(el));
const r = [];
r.push(t(() => CSS.registerProperty({name:"--u", syntax:"<url>", inherits:false, initialValue:"url(pic.png)"})));
r.push(t(() => CSS.registerProperty({name:"--abs", syntax:"<url>", inherits:false, initialValue:"url('https://cdn.test/a.png')"})));
r.push(t(() => CSS.registerProperty({name:"--list", syntax:"<url>+", inherits:false, initialValue:"url(a.png) url(b.png)"})));
r.push(t(() => CSS.registerProperty({name:"--bad", syntax:"<url>", inherits:false, initialValue:"none"})));
r.push(t(() => CSS.registerProperty({name:"--none", syntax:"none | <url>", inherits:false, initialValue:"none"})));
console.log(r.join(","));
const el = document.getElementById("box");
const box = getComputedStyle(el);
console.log(box.getPropertyValue("--u"), box.getPropertyValue("--abs"),
            box.getPropertyValue("--list"), box.getPropertyValue("--none"));
el.style.setProperty("--u", "url(../img/b.png)");
console.log(box.getPropertyValue("--u"));
el.style.setProperty("--u", "url('https://cdn.test/c.png')");
console.log(box.getPropertyValue("--u"));
el.style.setProperty("--u", "red");
console.log(box.getPropertyValue("--u"));
el.style.setProperty("--u", "url(a b)");
console.log(box.getPropertyValue("--u"));
el.style.setProperty("--u", "url(\"https://cdn.test/d.png\")");
el.style.setProperty("--abs", "var(--u)");
console.log(box.getPropertyValue("--abs"));
console.log(cs("parent").getPropertyValue("--u"), cs("child").getPropertyValue("--u"));
// A tainted attribute that produces a URL is invalid at computed-value time.
el.setAttribute("data-u", "url(https://evil.test/x.png)");
el.style.setProperty("--abs", "attr(data-u type(*))");
console.log(box.getPropertyValue("--abs"));
// Relative URLs from a style attribute stay as written without a base-aware sheet parse.
console.log(cs("parent").getPropertyValue("--u"));
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "ok,ok,ok,SyntaxError,ok",
                r#"url("https://a.test/pic.png") url("https://cdn.test/a.png") url("https://a.test/a.png") url("https://a.test/b.png") none"#,
                r#"url("../img/b.png")"#,
                r#"url("https://cdn.test/c.png")"#,
                r#"url("https://a.test/pic.png")"#,
                r#"url("https://a.test/pic.png")"#,
                r#"url("https://cdn.test/d.png")"#,
                r#"url("parent.png") url("https://a.test/pic.png")"#,
                r#"url("https://cdn.test/a.png")"#,
                r#"url("parent.png")"#,
            ]
        );
        let _ = v.render();
    })
}

#[test]
fn string_time_and_resolution_syntax_in_script() {
    big_stack(|| {
        let (_, ev) = load(
            r#"<div class=b id=box></div><script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const el = document.getElementById("box");
const cs = getComputedStyle(el);
const r = [];
r.push(t(() => CSS.registerProperty({name:"--s", syntax:"<string>", inherits:false, initialValue:'"a b"'})));
r.push(t(() => CSS.registerProperty({name:"--t", syntax:"<time>", inherits:false, initialValue:"500ms"})));
r.push(t(() => CSS.registerProperty({name:"--r", syntax:"<resolution>", inherits:false, initialValue:"96dpi"})));
r.push(t(() => CSS.registerProperty({name:"--bad-t", syntax:"<time>", inherits:false, initialValue:"1em"})));
r.push(t(() => CSS.registerProperty({name:"--bad-r", syntax:"<resolution>", inherits:false, initialValue:"2px"})));
console.log(r.join(","));
console.log(cs.getPropertyValue("--s"), cs.getPropertyValue("--t"), cs.getPropertyValue("--r"));
el.style.setProperty("--s", "'x y'");
el.style.setProperty("--t", "calc(1s + 250ms)");
el.style.setProperty("--r", "1x");
console.log(cs.getPropertyValue("--s"), cs.getPropertyValue("--t"), cs.getPropertyValue("--r"));
el.style.setProperty("--t", "2px");
el.style.setProperty("--r", "1deg");
console.log(cs.getPropertyValue("--t"), cs.getPropertyValue("--r"));
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "ok,ok,ok,SyntaxError,SyntaxError",
                "\"a b\" 0.5s 1dppx",
                "\"x y\" 1.25s 1dppx",
                "0.5s 1dppx",
            ]
        );
    })
}

#[test]
fn transform_syntax_components_in_script() {
    big_stack(|| {
        let (_, ev) = load(
            r#"<div class=b id=box></div><script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const el = document.getElementById("box");
const cs = getComputedStyle(el);
el.style.fontSize = "10px";
const r = [];
r.push(t(() => CSS.registerProperty({name:"--tl", syntax:"<transform-list>", inherits:false, initialValue:"translate(10px) rotate(45deg)"})));
r.push(t(() => CSS.registerProperty({name:"--tf", syntax:"<transform-function>", inherits:false, initialValue:"scaleX(2)"})));
r.push(t(() => CSS.registerProperty({name:"--none", syntax:"none | <transform-list>", inherits:false, initialValue:"none"})));
r.push(t(() => CSS.registerProperty({name:"--bad1", syntax:"<transform-list>", inherits:false, initialValue:"none"})));
r.push(t(() => CSS.registerProperty({name:"--bad2", syntax:"<transform-function>", inherits:false, initialValue:"translate(1em)"})));
r.push(t(() => CSS.registerProperty({name:"--bad3", syntax:"<transform-function>", inherits:false, initialValue:"scale(2) rotate(1deg)"})));
r.push(t(() => CSS.registerProperty({name:"--bad4", syntax:"<transform-list>", inherits:false, initialValue:"bogus(1)"})));
console.log(r.join(","));
console.log(cs.getPropertyValue("--tl"), "|", cs.getPropertyValue("--tf"), "|", cs.getPropertyValue("--none"));
el.style.setProperty("--tl", "translate(1em, 2px) rotate(0.5turn)");
el.style.setProperty("--tf", "scaleY(3)");
console.log(cs.getPropertyValue("--tl"), "|", cs.getPropertyValue("--tf"));
el.style.setProperty("--tl", "none");
el.style.setProperty("--tf", "scale(2) rotate(1deg)");
console.log(cs.getPropertyValue("--tl"), "|", cs.getPropertyValue("--tf"));
el.style.setProperty("--tl", "translate(10px, 20px) rotate(0deg)");
el.style.setProperty("transform", "var(--tl)");
console.log(cs.transform);
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "ok,ok,ok,SyntaxError,SyntaxError,SyntaxError,SyntaxError",
                "translate(10px, 0px) rotate(45deg) | scale(2, 1) | none",
                "translate(10px, 2px) rotate(180deg) | scale(1, 3)",
                "translate(10px, 0px) rotate(45deg) | scale(2, 1)",
                "matrix(1, 0, 0, 1, 10, 20)",
            ]
        );
    })
}

#[test]
fn image_syntax_component_in_script() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<div class=b id=box></div><script>
const t = f => { try { f(); return "ok"; } catch (e) { return e.name; } };
const el = document.getElementById("box");
const cs = getComputedStyle(el);
el.style.fontSize = "10px";
const r = [];
r.push(t(() => CSS.registerProperty({name:"--img", syntax:"<image>", inherits:false, initialValue:"linear-gradient(to right, red, blue)"})));
r.push(t(() => CSS.registerProperty({name:"--u", syntax:"<image>", inherits:false, initialValue:"url(pic.png)"})));
r.push(t(() => CSS.registerProperty({name:"--set", syntax:"<image>", inherits:false, initialValue:'image-set("a.png" 2x, url(b.png) 96dpi)'})));
r.push(t(() => CSS.registerProperty({name:"--none", syntax:"none | <image>", inherits:false, initialValue:"none"})));
r.push(t(() => CSS.registerProperty({name:"--bad1", syntax:"<image>", inherits:false, initialValue:"none"})));
r.push(t(() => CSS.registerProperty({name:"--bad2", syntax:"<image>", inherits:false, initialValue:"linear-gradient(red 1em, blue)"})));
r.push(t(() => CSS.registerProperty({name:"--bad3", syntax:"<image>", inherits:false, initialValue:"image(url(a.png))"})));
r.push(t(() => CSS.registerProperty({name:"--bad4", syntax:"<image>", inherits:false, initialValue:"paint(x)"})));
r.push(t(() => CSS.registerProperty({name:"--list", syntax:"<image>#", inherits:false, initialValue:"url(a.png),url(b.png)"})));
console.log(r.join(","));
console.log(cs.getPropertyValue("--img"));
console.log(cs.getPropertyValue("--u"), cs.getPropertyValue("--set"), cs.getPropertyValue("--none"), cs.getPropertyValue("--list"));
el.style.setProperty("--img", "radial-gradient(circle closest-side at 1em 20px, currentcolor, blue)");
el.style.setProperty("--u", "url(../img/b.png)");
el.style.setProperty("--set", "image-set(url(c.png) 2x, url(d.png) 1x)");
console.log(cs.getPropertyValue("--img"));
console.log(cs.getPropertyValue("--u"), cs.getPropertyValue("--set"));
el.style.setProperty("--img", "none");
el.style.setProperty("--u", "cross-fade(url(a), url(b), 50%)");
console.log(cs.getPropertyValue("--img"), cs.getPropertyValue("--u"));
el.setAttribute("data-u", "url(https://evil.test/x.png)");
el.style.setProperty("--u", "attr(data-u type(*))");
console.log(cs.getPropertyValue("--u"));
el.setAttribute("data-g", "linear-gradient(90deg, red 50%, blue 50%)");
el.style.setProperty("--img", "attr(data-g type(*))");
console.log(cs.getPropertyValue("--img"));
el.style.setProperty("background-image", "var(--img)");
console.log(cs.backgroundImage);
</script>"#,
        );
        assert_eq!(
            messages(&ev),
            [
                "ok,ok,ok,ok,SyntaxError,SyntaxError,SyntaxError,SyntaxError,ok",
                "linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255))",
                r#"url("https://a.test/pic.png") image-set(url("https://a.test/a.png") 2x, url("https://a.test/b.png") 1x) none url("https://a.test/a.png"), url("https://a.test/b.png")"#,
                "radial-gradient(circle closest-side at 10px 20px, currentcolor, rgb(0, 0, 255))",
                r#"url("../img/b.png") image-set(url("c.png") 2x, url("d.png") 1x)"#,
                r#"linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255)) url("https://a.test/pic.png")"#,
                r#"url("https://a.test/pic.png")"#,
                "linear-gradient(90deg, rgb(255, 0, 0) 50%, rgb(0, 0, 255) 50%)",
                "linear-gradient(90deg, rgb(255, 0, 0) 50%, rgb(0, 0, 255) 50%)",
            ]
        );
        let _ = settle(&mut v);
        let f = v.render();
        assert_eq!(
            px(&f, 50, 5),
            RED,
            "the image gradient paints its left half"
        );
        assert_eq!(
            px(&f, 150, 5),
            BLUE,
            "the image gradient paints its right half"
        );
    })
}

#[test]
fn registered_property_animations_interpolate_lists_colours_and_compose() {
    big_stack(|| {
        let (mut v, ev) = load(
            r#"<div id="target"></div>
            <div id="container"><div id="child" style="margin-left: var(--my-length)"></div></div>
            <script>
const target = document.getElementById("target");
const out = [];
function anim(syntax, initial, keyframes, opts, expected) {
  const name = "--p" + out.length;
  CSS.registerProperty({name, syntax, inherits: false, initialValue: initial});
  const kf = {};
  kf[name] = keyframes;
  const a = target.animate(kf, {
    composite: (opts && opts.composite) || "replace",
    iterationComposite: (opts && opts.iterationComposite) || "replace",
    iterations: 3,
    duration: 1000
  });
  a.pause();
  a.currentTime = 2500;
  const got = getComputedStyle(target).getPropertyValue(name);
  out.push(got === expected ? "ok" : (got + " != " + expected));
  a.cancel();
}
anim("<angle>#", "0deg", ["100deg, 150deg", "200deg, 250deg"], null, "150deg, 200deg");
anim("<angle>#", "50deg, 100deg", ["150deg, 200deg", "250deg, 300deg"], {composite: "add"}, "250deg, 350deg");
anim("<angle>#", "0deg, 0deg", ["0deg, 50deg", "100deg, 100deg"], {iterationComposite: "accumulate"}, "250deg, 275deg");
anim("<angle>#", "10deg, 20deg", "30deg", null, "30deg");
anim("<color>#", "black", ["rgb(100, 100, 100), rgb(150, 150, 150)", "rgb(200, 200, 200), rgb(250, 250, 250)"], null, "rgb(150, 150, 150), rgb(200, 200, 200)");
anim("<color>#", "rgb(100, 100, 100), rgb(150, 150, 150)", ["rgb(25, 25, 25), rgb(50, 50, 50)", "rgb(75, 75, 75), rgb(100, 100, 100)"], {composite: "add"}, "rgb(150, 150, 150), rgb(225, 225, 225)");
anim("<color>#", "black", ["rgb(0, 0, 0), rgb(0, 0, 0)", "rgb(50, 50, 50), rgb(100, 100, 100)"], {iterationComposite: "accumulate"}, "rgb(125, 125, 125), rgb(250, 250, 250)");
anim("<length>+", "50px 100px", ["150px 200px", "250px 300px"], {composite: "add"}, "250px 350px");
anim("<resolution>+", "50dppx 100dppx", ["150dppx 200dppx", "250dppx 300dppx"], {composite: "add"}, "250dppx 350dppx");
anim("<length-percentage>#", "50px, 100%", ["150%, 200px", "250%, 300px"], {composite: "add"}, "calc(200% + 50px), calc(100% + 250px)");
anim("<length-percentage>#", "0px, 0px", ["0px, 50%", "100%, 100px"], {iterationComposite: "accumulate"}, "250%, calc(25% + 250px)");
anim("<length-percentage>#", "10px, 20%", "30px", null, "30px");
anim("<color>", "rgb(100, 100, 100)", "rgb(150, 150, 150)", {composite: "add"}, "rgb(175, 175, 175)");
anim("<image>", 'url("https://a.test/from")', 'url("https://a.test/to")', null, 'url("https://a.test/to")');
anim("<url>", 'url("https://a.test/from")', 'url("https://a.test/to")', null, 'url("https://a.test/to")');
anim("<transform-list>", "translateX(100px) scale(2)", ["translateX(200px) scale(3)", "translateX(300px) scale(4)"], {composite: "add"}, "translate(100px, 0px) scale(2, 2) translate(250px, 0px) scale(3.5, 3.5)");
anim("<transform-list>", "translateX(100px) scale(2)", ["translateX(0px) scale(3)", "translateX(100px) scale(4)"], {iterationComposite: "accumulate"}, "translate(250px, 0px) scale(9.5, 9.5)");

CSS.registerProperty({name: "--my-length", syntax: "<length>", inherits: true, initialValue: "0px"});
const container = document.getElementById("container");
const inherited = container.animate({"--my-length": "100px"}, {duration: 1000});
inherited.pause();
inherited.currentTime = 250;
out.push(getComputedStyle(document.getElementById("child")).marginLeft);
console.log(out.join("|"));
</script>"#,
        );
        let mut log = messages(&ev);
        if log.is_empty() {
            v.pump(Instant::now() + ms(20));
            log = messages(&v.drain_events());
        }
        assert_eq!(
            log,
            ["ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|25px"]
        );
    });
}
