//! The measurements behind `docs/design/JS_GATE.md`. Build and run with `--release`:
//!
//! ```text
//! cargo run --release -p lode-js --example gate -- startup
//! cargo run --release -p lode-js --example gate -- bench
//! cargo run --release -p lode-js --example gate -- mem native 100000
//! cargo run --release -p lode-js --example gate -- mem plain 100000
//! cargo run --release -p lode-js --example gate -- runaway <name>
//! ```
//!
//! The "element" class here is a throw-away benchmark fixture (a Rust arena of nodes and one
//! native class); it is not DOM support and nothing in the engine uses it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use boa_engine::class::{Class, ClassBuilder};
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Source, js_string,
};
use boa_gc::{Finalize, Trace};
use lode_js::{JsContext, Limits};

const FANOUT: u32 = 10;

/// The Rust-side node arena: parent, first child, next sibling and attributes per node.
struct Arena {
    parent: Vec<u32>,
    first: Vec<u32>,
    next: Vec<u32>,
    attrs: Vec<Vec<(String, String)>>,
}

const NONE: u32 = u32::MAX;

impl Arena {
    /// A complete tree with `FANOUT` children per node, children of `p` being `10p+1 ..= 10p+10`.
    fn new(n: u32) -> Self {
        let mut a = Arena {
            parent: vec![NONE; n as usize],
            first: vec![NONE; n as usize],
            next: vec![NONE; n as usize],
            attrs: vec![Vec::new(); n as usize],
        };
        for i in 1..n {
            a.parent[i as usize] = (i - 1) / FANOUT;
            if i % FANOUT == 1 {
                a.first[((i - 1) / FANOUT) as usize] = i;
            }
            if i % FANOUT != 0 && i + 1 < n {
                a.next[i as usize] = i + 1;
            }
        }
        a
    }
}

thread_local! {
    static ARENA: RefCell<Option<Rc<RefCell<Arena>>>> = const { RefCell::new(None) };
}

/// The native wrapper: a handle to the arena and a node index. No JS state.
#[derive(Trace, Finalize, JsData)]
struct El {
    #[unsafe_ignore_trace]
    arena: Rc<RefCell<Arena>>,
    id: u32,
}

impl El {
    fn this<R>(this: &JsValue, f: impl FnOnce(&El) -> R) -> JsResult<R> {
        let obj = this
            .as_object()
            .ok_or_else(|| JsNativeError::typ().with_message("not an Element"))?;
        let el = obj
            .downcast_ref::<El>()
            .ok_or_else(|| JsNativeError::typ().with_message("not an Element"))?;
        Ok(f(&el))
    }

    fn wrap(arena: &Rc<RefCell<Arena>>, id: u32, ctx: &mut Context) -> JsResult<JsValue> {
        if id == NONE {
            return Ok(JsValue::null());
        }
        Ok(El::from_data(
            El {
                arena: arena.clone(),
                id,
            },
            ctx,
        )?
        .into())
    }

    fn link(
        this: &JsValue,
        ctx: &mut Context,
        pick: fn(&Arena, usize) -> u32,
    ) -> JsResult<JsValue> {
        let (arena, to) = El::this(this, |e| {
            (e.arena.clone(), pick(&e.arena.borrow(), e.id as usize))
        })?;
        El::wrap(&arena, to, ctx)
    }
}

impl Class for El {
    const NAME: &'static str = "Element";

    fn data_constructor(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<Self> {
        Err(JsNativeError::typ()
            .with_message("Illegal constructor")
            .into())
    }

    fn init(class: &mut ClassBuilder<'_>) -> JsResult<()> {
        let realm = class.context().realm().clone();
        let getter = |f: fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>| {
            NativeFunction::from_fn_ptr(f).to_js_function(&realm)
        };
        class.accessor(
            js_string!("id"),
            Some(getter(|this, _, _| El::this(this, |e| JsValue::from(e.id)))),
            None,
            Attribute::all(),
        );
        class.accessor(
            js_string!("parentNode"),
            Some(getter(|this, _, c| El::link(this, c, |a, i| a.parent[i]))),
            None,
            Attribute::all(),
        );
        class.accessor(
            js_string!("firstChild"),
            Some(getter(|this, _, c| El::link(this, c, |a, i| a.first[i]))),
            None,
            Attribute::all(),
        );
        class.accessor(
            js_string!("nextSibling"),
            Some(getter(|this, _, c| El::link(this, c, |a, i| a.next[i]))),
            None,
            Attribute::all(),
        );
        class.method(
            js_string!("getAttribute"),
            1,
            NativeFunction::from_fn_ptr(|this, args, ctx| {
                let name = args
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_string(ctx)?
                    .to_std_string_escaped();
                El::this(this, |e| {
                    e.arena.borrow().attrs[e.id as usize]
                        .iter()
                        .find(|(k, _)| *k == name)
                        .map_or(JsValue::null(), |(_, v)| JsString::from(v.as_str()).into())
                })
            }),
        );
        class.method(
            js_string!("setAttribute"),
            2,
            NativeFunction::from_fn_ptr(|this, args, ctx| {
                let name = args
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_string(ctx)?
                    .to_std_string_escaped();
                let value = args
                    .get(1)
                    .cloned()
                    .unwrap_or_default()
                    .to_string(ctx)?
                    .to_std_string_escaped();
                El::this(this, |e| {
                    let mut a = e.arena.borrow_mut();
                    let attrs = &mut a.attrs[e.id as usize];
                    match attrs.iter_mut().find(|(k, _)| *k == name) {
                        Some(slot) => slot.1 = value,
                        None => attrs.push((name, value)),
                    }
                    JsValue::undefined()
                })
            }),
        );
        Ok(())
    }
}

/// The plain-JS baseline: the same tree and API as objects of a JS class.
const BASELINE: &str = r#"
var N = __N__;
class PEl {
  constructor(i) { this.id = i; this.a = {}; }
  get parentNode() { return this.id === 0 ? null : P[Math.floor((this.id - 1) / 10)]; }
  get firstChild() { var c = this.id * 10 + 1; return c < N ? P[c] : null; }
  get nextSibling() { var i = this.id; return (i % 10 !== 0 && i + 1 < N) ? P[i + 1] : null; }
  getAttribute(n) { var v = this.a[n]; return v === undefined ? null : v; }
  setAttribute(n, v) { this.a[n] = String(v); }
}
var P = [];
function pnode(i) { return P[i]; }
"#;

/// Shared bench scripts; `node(i)` is the native or baseline accessor, `__R__` rounds.
const SCRIPTS: &str = r#"
function create(n) { var out = []; for (var i = 0; i < n; i++) out.push(node(i)); return out.length; }
function attrs(rounds) {
  var s = 0;
  for (var r = 0; r < rounds; r++) for (var i = 0; i < N; i++) {
    var e = node(i);
    e.setAttribute('class', 'c' + (i % 7));
    s += e.getAttribute('class').length;
  }
  return s;
}
function walk(rounds) {
  var total = 0;
  for (var r = 0; r < rounds; r++) {
    var root = node(0), n = root, count = 0;
    for (;;) {
      count++;
      var f = n.firstChild;
      if (f) { n = f; continue; }
      while (n.id !== 0 && !n.nextSibling) n = n.parentNode;
      if (n.id === 0) break;
      n = n.nextSibling;
    }
    total += count;
  }
  return total;
}
"#;

fn unlimited(ctx: &mut Context) {
    let rt = ctx.runtime_limits_mut();
    rt.set_loop_iteration_limit(u64::MAX);
    rt.set_recursion_limit(1000);
}

fn setup_native(n: u32) -> Context<'static> {
    let mut ctx = Context::default();
    unlimited(&mut ctx);
    ctx.register_global_class::<El>().unwrap();
    let arena = Rc::new(RefCell::new(Arena::new(n)));
    ARENA.with(|a| *a.borrow_mut() = Some(arena));
    ctx.register_global_property(
        js_string!("node"),
        NativeFunction::from_fn_ptr(|_, args, ctx| {
            let i = args.first().cloned().unwrap_or_default().to_u32(ctx)?;
            let arena = ARENA.with(|a| a.borrow().clone()).unwrap();
            El::wrap(&arena, i, ctx)
        })
        .to_js_function(ctx.realm()),
        Attribute::all(),
    )
    .unwrap();
    ctx.eval(Source::from_bytes(&format!("var N = {n};")))
        .unwrap();
    ctx.eval(Source::from_bytes(SCRIPTS)).unwrap();
    ctx
}

fn setup_plain(n: u32, populate: bool) -> Context<'static> {
    let mut ctx = Context::default();
    unlimited(&mut ctx);
    ctx.eval(Source::from_bytes(
        &BASELINE.replace("__N__", &n.to_string()),
    ))
    .unwrap();
    if populate {
        ctx.eval(Source::from_bytes(
            "for (var i = 0; i < N; i++) P.push(new PEl(i));",
        ))
        .unwrap();
    }
    ctx.eval(Source::from_bytes("function node(i) { return P[i]; }"))
        .unwrap();
    ctx.eval(Source::from_bytes(SCRIPTS)).unwrap();
    ctx
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn time_script(ctx: &mut Context, src: &str, runs: usize) -> Duration {
    median(
        (0..runs)
            .map(|_| {
                let t = Instant::now();
                ctx.eval(Source::from_bytes(src)).unwrap();
                t.elapsed()
            })
            .collect(),
    )
}

fn rss_kib() -> u64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    s.split_whitespace()
        .nth(1)
        .and_then(|p| p.parse::<u64>().ok())
        .unwrap_or(0)
        * 4
}

fn startup() {
    let runs = 200;
    let t = |label: &str, f: &mut dyn FnMut()| {
        let mut v = Vec::new();
        for _ in 0..runs {
            let s = Instant::now();
            f();
            v.push(s.elapsed());
        }
        let min = *v.iter().min().unwrap();
        println!(
            "{label}: median {:?}, min {:?} ({runs} runs)",
            median(v),
            min
        );
    };
    t("Context::default()", &mut || {
        drop(std::hint::black_box(Context::default()))
    });
    t("JsContext::new(Limits::default())", &mut || {
        drop(std::hint::black_box(JsContext::new(Limits::default())))
    });
    t("JsContext::new + eval(\"1+1\")", &mut || {
        let mut c = JsContext::new(Limits::default());
        std::hint::black_box(c.eval("1+1").unwrap());
    });
    t("Context + register Element class", &mut || {
        let mut c = Context::default();
        c.register_global_class::<El>().unwrap();
        std::hint::black_box(c);
    });
    let before = rss_kib();
    let keep: Vec<_> = (0..20).map(|_| Context::default()).collect();
    println!(
        "RSS per empty context: ~{} KiB (20 contexts, /proc/self/statm)",
        (rss_kib() - before) / 20
    );
    drop(keep);
}

fn bench() {
    let n = 10_000u32;
    let rounds = 10;
    let runs = 5;
    println!("N = {n} nodes (fan-out {FANOUT}), {rounds} rounds, median of {runs} runs");
    let mut nat = setup_native(n);
    let mut pl = setup_plain(n, false);
    let ops = [
        (
            "create N wrappers/objects",
            format!("create({n})"),
            u64::from(n),
        ),
        (
            "set+get attribute (N x rounds, wrapper per call)",
            format!("attrs({rounds})"),
            u64::from(n) * rounds,
        ),
        (
            "walk tree via firstChild/nextSibling/parentNode (rounds passes)",
            format!("walk({rounds})"),
            u64::from(n) * rounds,
        ),
    ];
    for (label, call, count) in &ops {
        // The plain baseline needs its objects first.
        if label.starts_with("create") {
            let t_nat = time_script(&mut nat, call, runs);
            let t_pl = time_script(
                &mut pl,
                &format!("P.length = 0; for (var i = 0; i < {n}; i++) P.push(new PEl(i));"),
                runs,
            );
            report(label, t_nat, t_pl, *count);
            pl.eval(Source::from_bytes(
                "P.length = 0; for (var i = 0; i < N; i++) P.push(new PEl(i));",
            ))
            .unwrap();
        } else {
            let t_nat = time_script(&mut nat, call, runs);
            let t_pl = time_script(&mut pl, call, runs);
            report(label, t_nat, t_pl, *count);
        }
    }
    // Native method calls on pre-made wrappers (no wrapper creation in the loop).
    nat.eval(Source::from_bytes(
        "var W = []; for (var i = 0; i < N; i++) W.push(node(i));",
    ))
    .unwrap();
    let call = "(function(){var s=0; for (var r=0;r<10;r++) for (var i=0;i<N;i++){var e=W[i]; e.setAttribute('class','c'+(i%7)); s+=e.getAttribute('class').length;} return s;})()";
    let t_nat = time_script(&mut nat, call, runs);
    pl.eval(Source::from_bytes("var W = P;")).unwrap();
    let t_pl = time_script(&mut pl, call, runs);
    report(
        "set+get attribute on pre-made wrappers (no creation)",
        t_nat,
        t_pl,
        u64::from(n) * rounds,
    );
}

fn report(label: &str, native: Duration, plain: Duration, count: u64) {
    let per = |d: Duration| d.as_nanos() as f64 / count as f64;
    println!(
        "{label}\n    native {:>9.2} ms ({:>7.0} ns/op)   plain JS {:>9.2} ms ({:>7.0} ns/op)   native/plain {:.2}x",
        native.as_secs_f64() * 1e3,
        per(native),
        plain.as_secs_f64() * 1e3,
        per(plain),
        native.as_secs_f64() / plain.as_secs_f64()
    );
}

fn mem(kind: &str, n: u32) {
    let rss0_process = rss_kib();
    let mut ctx = if kind == "native" {
        setup_native(n)
    } else {
        setup_plain(n, false)
    };
    let setup = rss_kib();
    let script = if kind == "native" {
        "var K = []; for (var i = 0; i < N; i++) K.push(node(i)); K.length"
    } else {
        "var K = []; for (var i = 0; i < N; i++) K.push(new PEl(i)); K.length"
    };
    ctx.eval(Source::from_bytes(script)).unwrap();
    ctx.collect_garbage();
    let after = rss_kib();
    let per = (after - setup) as f64 * 1024.0 / f64::from(n);
    println!(
        "{kind}: N = {n}; RSS process start {rss0_process} KiB, after context+class+arena {setup} KiB, after N retained wrappers {after} KiB => {per:.0} bytes per wrapper (RSS delta / N, array slot included)"
    );
    if kind == "native" {
        // The Rust side of the node itself, for scale.
        println!(
            "    Rust arena per node: 3 x u32 + one empty Vec ({} bytes), counted in 'context+class+arena'",
            3 * 4 + std::mem::size_of::<Vec<(String, String)>>()
        );
    }
    // Drop the references and collect: how much comes back?
    ctx.eval(Source::from_bytes("K = null;")).unwrap();
    ctx.collect_garbage();
    println!(
        "    after K = null and a forced collection: RSS {} KiB (allocator may keep freed pages)",
        rss_kib()
    );
    let reuse = rss_kib();
    ctx.eval(Source::from_bytes(script)).unwrap();
    println!(
        "    creating the same N wrappers again: RSS {} KiB (+{} KiB; ~0 means the freed memory was reused)",
        rss_kib(),
        rss_kib().saturating_sub(reuse)
    );
}

fn runaway(name: &str) {
    let name = name.to_string();
    let (src, limits): (String, Limits) = match name.as_str() {
        "while-default" => ("while (true) {}".into(), Limits::default()),
        "while-deadline-only" => (
            "while (true) {}".into(),
            Limits { loop_iteration_limit: u64::MAX, ..Limits::default() },
        ),
        "recursion" => ("function f() { return f() + 1; } f()".into(), Limits::default()),
        "recursion-native-callback" => ("function f() { return [1].map(f); } f()".into(), Limits::default()),
        "string-doubling-default" => ("var s = 'abcdefgh'; while (true) { s += s; }".into(), Limits::default()),
        "string-doubling-low-loop-limit" => (
            "var s = 'abcdefgh'; while (true) { s += s; }".into(),
            Limits { loop_iteration_limit: 24, ..Limits::default() },
        ),
        "array-push-default" => ("var a = []; while (true) { a.push(a.length); }".into(), Limits::default()),
        "array-fill-huge" => ("new Array(4294967295).fill(0).length".into(), Limits::default()),
        "string-repeat-huge" => ("'a'.repeat(536870000).length".into(), Limits::default()),
        "native-sort-huge" => (
            "new Array(3000000).fill(0).map(function (x, i) { return (i * 7919) % 1000003; }).sort(function (x, y) { return x - y; }).length".into(),
            Limits { loop_iteration_limit: u64::MAX, deadline: Some(Duration::from_millis(200)), ..Limits::default() },
        ),
        "regex-backtracking" => (
            "/(a+)+$/.test('a'.repeat(40) + 'b')".into(),
            Limits { deadline: Some(Duration::from_millis(200)), ..Limits::default() },
        ),
        "nested-parens" => (format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000)), Limits::default()),
        "nested-parens-unguarded" => (
            format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000)),
            Limits { max_nesting: usize::MAX, ..Limits::default() },
        ),
        "ternary-chain-unguarded" => (
            format!("{}1", "1?1:".repeat(100_000)),
            Limits::default(),
        ),
        other => panic!("unknown runaway case {other}"),
    };
    // The runtime a phase-7 host would give a script thread: 64 MiB (reserved, not committed).
    let h = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let mut c = JsContext::new(limits);
            let t = Instant::now();
            let r = c.eval(&src);
            let r = match r {
                Ok(v) => format!("Ok({v:?})"),
                Err(e) => format!("Err({e})"),
            };
            println!("{name}: {r} after {:?}, RSS {} KiB", t.elapsed(), rss_kib());
        })
        .unwrap();
    h.join().unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("startup") => startup(),
        Some("bench") => bench(),
        Some("mem") => mem(&args[1], args[2].parse().unwrap()),
        Some("runaway") => runaway(&args[1]),
        _ => eprintln!("usage: gate startup | bench | mem native|plain N | runaway NAME"),
    }
}
