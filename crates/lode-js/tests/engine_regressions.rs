//! What pages needed that Boa 0.22 got wrong or did in quadratic time (D20). The tests were written
//! for its patches and hold for the engine that replaced it (D21).

use lode_js::{EventLoop, JsContext, JsError, Limits, LoopLimits, Value};
use std::time::{Duration, Instant};

fn limits() -> Limits {
    Limits {
        deadline: Some(Duration::from_secs(60)),
        max_source_bytes: 8 << 20,
        ..Limits::default()
    }
}

/// `body` on a thread with the stack that script threads have.
fn on_big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("a thread")
        .join()
        .expect("the test body");
}

fn text(source: &str) -> String {
    match JsContext::new(limits()).eval(source) {
        Ok(Value::String(s)) => s,
        other => panic!("{source}: {other:?}"),
    }
}

fn syntax_error(source: &str) -> bool {
    matches!(
        JsContext::new(limits()).eval(source),
        Err(JsError::Syntax(_))
    )
}

#[test]
fn scopes_find_their_bindings_by_name() {
    on_big_stack(|| {
        // Past the size where a scope gets a table, with shadowing, closures and parameters.
        let vars: Vec<String> = (0..40).map(|i| format!("v{i}={i}")).collect();
        let lets: Vec<String> = (0..40).map(|i| format!("let l{i}={i};")).collect();
        let source = format!(
            "(function(p){{var {};{} function f(){{return v0+v39+l0+l39+p}} \
             {{let v39=1000; var inner=v39+v38;}} v39+=1; \
             return [f(),inner,v39,typeof missing,(()=>l20)()].join()}})(5)",
            vars.join(","),
            lets.concat()
        );
        assert_eq!(text(&source), "84,1038,40,undefined,20");
        // A constant in such a scope stays one, and a duplicate is still an error.
        assert_eq!(
            text(&format!(
                "(function(){{{} const c=1; try{{c=2}}catch(e){{return e.name+c}}}})()",
                lets.concat()
            )),
            "TypeError1"
        );
        assert!(syntax_error(&format!("{}let l3=1;", lets.concat())));
        assert_eq!(
            text(&format!(
                "(function(){{var {};return eval('var v7=70;v7+v8')+','+v7}})()",
                vars.join(",")
            )),
            "78,70"
        );
    });
}

#[test]
fn a_function_with_many_bindings_parses_in_linear_time() {
    on_big_stack(|| {
        let n = 20_000;
        let mut source = String::from("(function(){var a0=0;");
        for i in 1..n {
            source += &format!("function a{i}(){{return a{}}}", i - 1);
        }
        source += &format!("return String(a{}()===a{})}})()", n - 1, n - 2);
        let start = Instant::now();
        assert_eq!(text(&source), "true");
        // Upstream compares names 200 million times here; a second in an optimized build.
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{:?}",
            start.elapsed()
        );
    });
}

#[test]
fn function_declarations_and_vars_are_hoisted() {
    on_big_stack(|| {
        assert_eq!(
            text(
                "(function(){var r=[typeof f,typeof g,typeof v,f()]; var v=1; \
                 function f(){return 'first'} function f(){return h()} function* g(){} \
                 function h(){return 'last'} for(var i=0;i<2;i++){var w=i} \
                 return r.concat(w,i).join()})()"
            ),
            "function,function,undefined,last,1,2"
        );
        assert_eq!(
            text("var q=typeof late+typeof lateVar; function late(){} var lateVar=1; q"),
            "functionundefined"
        );
    });
}

#[test]
fn a_cover_initializer_is_an_error_wherever_it_ends_up() {
    on_big_stack(|| {
        for bad in [
            "({a=1})",
            "(function(){({a=1})})",
            "(function(){return function(){return {a=1}}})",
            "var f=()=>({a=1})",
            "var f=()=>()=>({a=1})",
            "var f=async()=>({a=1})",
            "var f=()=>{({a=1})}",
            "(function(){return ()=>[{a=1}]})",
            "f(()=>({a=1}))",
            "({m(){return {a=1}}})",
            "class C{m(){return {a=1}}}",
            "class C{static{({a=1})}}",
            "function f(x=()=>({a=1})){}",
        ] {
            assert!(syntax_error(bad), "{bad}");
        }
        assert_eq!(
            text(
                "var a,b;({a=1}={}); var f=({b=2})=>b, g=()=>({b=3}={}), h=async({b=4})=>b; g(); \
                 [a,f({}),b].join()"
            ),
            "1,2,3"
        );
    });
}

#[test]
fn parenthesized_expressions_keep_their_value_and_errors() {
    on_big_stack(|| {
        assert_eq!(text("(((1,2),'a')+((('b'))))"), "ab");
        assert_eq!(text("((x,y)=>x+y)('a','b')"), "ab");
        for bad in ["()", "(1,)", "(...a)", "(1,...a)"] {
            assert!(syntax_error(bad), "{bad}");
        }
        // Each level used to copy what is inside it.
        let deep = format!("{}'x'{}", "(".repeat(100), ")".repeat(100));
        assert_eq!(text(&deep), "x");
    });
}

#[test]
fn identifiers_take_ascii_and_unicode_names() {
    on_big_stack(|| {
        assert_eq!(
            text("var $_a9='1', å='2', \\u0061b='3', x\u{200c}y='4'; $_a9+å+ab+x\u{200c}y"),
            "1234"
        );
        for bad in ["var 1a", "var a#b", "var a\u{7f}", "var \u{200c}a"] {
            assert!(syntax_error(bad), "{bad}");
        }
    });
}

#[test]
fn sticky_expressions_match_only_at_last_index() {
    on_big_stack(|| {
        let run = |body: &str| text(&format!("(function(){{{body}}})()"));
        assert_eq!(
            run(
                "var r=/b(c)?/y, o=[]; for (var i=0;i<4;i++) { r.lastIndex=i; \
                 var m=r.exec('abcb'); o.push(m?m.length+':'+m.index+m[0]+m[1]+r.lastIndex:'-'+r.lastIndex) } \
                 return o.join()"
            ),
            "-0,2:1bcc3,-0,2:3bundefined4"
        );
        // At the end of the string, empty matches, alternatives, groups and back references.
        assert_eq!(
            run(
                "var r=/$|x/y; r.lastIndex=3; var a=r.test('abc')+','+r.lastIndex; \
                 r.lastIndex=1; return a+','+r.test('abc')+','+r.lastIndex"
            ),
            "true,3,false,0"
        );
        assert_eq!(
            run(
                "var r=/(a|b)\\1/y; r.lastIndex=1; var x=r.test('xaab'); r.lastIndex=2; \
                 return x+','+r.test('xaab')"
            ),
            "true,false"
        );
        assert_eq!(
            run("var m=/(?<k>b)|z/y; m.lastIndex=1; m=m.exec('ab'); \
                 return m.length+m.groups.k+Object.keys(m.groups).length"),
            "2b1"
        );
        // `\1` without a group is an octal escape, and stays one.
        assert_eq!(run("return String(/\\1/y.test('\\x01'))"), "true");
        assert_eq!(
            run("var r=/\u{1f600}/uy; r.lastIndex=1; return r.test('a\u{1f600}')+','+r.lastIndex"),
            "true,3"
        );
        assert_eq!(
            run("var r=/b/gy; return 'bbab'.replace(r,'x')+'|'+'bbab'.match(r).length"),
            "xxab|2"
        );
    });
}

#[test]
fn split_with_an_expression_is_linear_and_right() {
    on_big_stack(|| {
        assert_eq!(
            text(
                "JSON.stringify(['a1b22c'.split(/\\d+/),'a1b'.split(/(\\d)/),''.split(/a/),''.split(/(?:)/),\
                 'abc'.split(/(?:)/),'abc'.split(/$/),'a,b,c'.split(/,/,2),'\u{e5}-\u{2603}-'.split(/-/)])"
            ),
            "[[\"a\",\"b\",\"c\"],[\"a\",\"1\",\"b\"],[\"\"],[],[\"a\",\"b\",\"c\"],[\"abc\"],[\"a\",\"b\"],[\"\u{e5}\",\"\u{2603}\",\"\"]]"
        );
        let start = Instant::now();
        assert_eq!(
            text("var s='x'.repeat(60000)+';'+'y'.repeat(60000); s.split(/;|\\n/).length+''"),
            "2"
        );
        assert_eq!(
            text(
                "var s='ab '.repeat(30000), n=0, r=/b/g; while(r.exec(s)) n++; \
                 n+','+s.replace(/ /g,'').length"
            ),
            "30000,60000"
        );
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{:?}",
            start.elapsed()
        );
    });
}

#[test]
fn literals_share_a_compiled_pattern_but_not_their_state() {
    on_big_stack(|| {
        assert_eq!(
            text(
                "function f(){return /a/g} var x=f(), y=f(); x.test('aa'); x.p=1; \
                 [x===y,x.lastIndex,y.lastIndex,y.p,/a/i.test('A'),/a/.test('A'),x.source,x.flags].join()"
            ),
            "false,1,0,,true,false,a,g"
        );
        // More patterns than are remembered, and one that is wrong every time.
        assert_eq!(
            text(
                "var n=0,e=0; for(var i=0;i<600;i++){ if(new RegExp('^'+i+'$').test(''+i)) n++; \
                 try{new RegExp('(')}catch(x){e++} } n+','+e"
            ),
            "600,600"
        );
    });
}

#[test]
fn buffers_are_transferred_within_the_size_limit() {
    on_big_stack(|| {
        assert_eq!(
            text(
                "const a = new Uint8Array([1, 2, 3]).buffer, b = a.transfer(), c = b.transfer(5); \
                 [a.detached, a.byteLength, b.detached, c.detached, [...new Uint8Array(c)]].join()"
            ),
            "true,0,true,false,1,2,3,0,0"
        );
        assert_eq!(
            text(
                "const r = new ArrayBuffer(2, { maxByteLength: 8 }); \
                 const s = r.transfer(4), t = s.transferToFixedLength(); \
                 [s.resizable, s.byteLength, t.resizable, t.byteLength].join()"
            ),
            "true,0,false,4"
        );
        // Past the limit, and what a length that cannot be allocated would do: the buffer stays.
        assert_eq!(
            text(
                "const d = new ArrayBuffer(8), out = []; \
                 for (const n of [2 ** 40, 2 ** 53 - 1]) \
                     try { d.transfer(n) } catch (e) { out.push(e.name) } \
                 try { d.transfer(-1) } catch (e) { out.push(e.name) } \
                 out.push(d.byteLength, d.detached); d.transfer(); \
                 try { d.transfer() } catch (e) { out.push(e.name) } out.join()"
            ),
            "RangeError,RangeError,RangeError,8,false,TypeError"
        );
    });
}

#[test]
fn from_async_and_is_error_are_there() {
    on_big_stack(|| {
        let mut l = EventLoop::new(limits(), LoopLimits::default());
        l.queue_script(
            "var got = []; Array.fromAsync((async function* () { yield 1; yield 2 })()) \
             .then(a => got.push(...a)); \
             Array.fromAsync([Promise.resolve(3), 4], x => x * 2).then(a => got.push(...a));",
        )
        .unwrap();
        l.run_until_idle();
        assert!(
            matches!(l.js_mut().eval("got.sort().join()"), Ok(Value::String(s)) if s == "1,2,6,8")
        );
        assert_eq!(
            text(
                "[Error.isError(new TypeError), Error.isError({ __proto__: Error.prototype })].join()"
            ),
            "true,false"
        );
    });
}

#[test]
fn the_legacy_regexp_properties_describe_the_last_match() {
    on_big_stack(|| {
        assert_eq!(
            text("[RegExp.$1, RegExp.lastMatch, RegExp.input].join('|')"),
            "||"
        );
        assert_eq!(
            text(
                "/(b+)(x)?(c)/.test('aabbcd'); \
                 [RegExp.$1, RegExp.$2, RegExp.$3, RegExp.$9, RegExp.lastMatch, RegExp['$&'], RegExp.lastParen, \
                  RegExp.leftContext, RegExp[\"$'\"], RegExp.input, RegExp.$_].join('|')"
            ),
            "bb||c||bbc|bbc|c|aa|d|aabbcd|aabbcd"
        );
        // The built-ins written in JavaScript leave them alone.
        assert_eq!(
            text(
                "/(b)/.exec('abc'); new Intl.Collator('de-DE-u-co-phonebk'); new Blob(['x'], { type: 'a/b' }); \
                 new URLPattern({ pathname: '/:x' }); \
                 [RegExp.$1, RegExp.input, RegExp.rightContext].join()"
            ),
            "b,abc,c"
        );
        // A failed match changes nothing; String methods and other scripts count too.
        assert_eq!(
            text(
                "/(b)/.exec('b'); /(z)/.test('y'); const one = RegExp.$1; \
                 'x1y22'.replace(/(\\d+)/g, '-'); [one, RegExp.$1, RegExp.lastMatch].join()"
            ),
            "b,22,22"
        );
        assert_eq!(
            text(
                "/(\u{e5})/.test('\u{1f600}\u{e5}!'); RegExp.input = 7; \
                 [RegExp.$1, RegExp.input, RegExp.rightContext, (/!/.test('!'), RegExp.input)].join()"
            ),
            "\u{e5},7,!,!"
        );
        assert_eq!(
            text(
                "class R extends RegExp {}; let e; try { R.$1 } catch (x) { e = x.name } \
                 const d = Object.getOwnPropertyDescriptor(RegExp, '$1'); [e, d.enumerable, d.configurable, d.set].join()"
            ),
            "TypeError,false,true,"
        );
    });
}

#[test]
fn capture_stack_trace_gives_an_own_stack() {
    on_big_stack(|| {
        assert_eq!(
            text(
                "function Mine(m) { this.message = m; Error.captureStackTrace(this, Mine) } \
                 Mine.prototype = Object.create(Error.prototype, { name: { value: 'Mine' } }); \
                 function deep() { return new Mine('no') } const e = deep(), lines = e.stack.split('\\n'); \
                 const d = Object.getOwnPropertyDescriptor(e, 'stack'), o = {}; Error.captureStackTrace(o); \
                 let bad; try { Error.captureStackTrace(1) } catch (x) { bad = x.name } \
                 [lines[0], lines.length > 2 && lines.some(l => l.includes('deep')), d.enumerable, d.writable, \
                  o.stack.startsWith('Error\\n'), bad, typeof Error.stackTraceLimit].join()"
            ),
            "Mine: no,true,false,true,true,TypeError,number"
        );
    });
}

#[test]
fn call_and_apply_are_tail_calls_that_keep_their_meaning() {
    on_big_stack(|| {
        assert_eq!(
            text(
                r#""use strict";
                const show = function (...a) { return [String(this), ...a].join() }, out = [];
                out.push(show.call(), show.call(1), show.call(1, 2, 3), show.apply(), show.apply(1),
                    show.apply(1, null), show.apply(1, [2, 3], 4), show.apply(1, { length: 2, 1: 'b' }));
                out.push(show.call.call(show, 5, 6), show.apply.call(show, 5, [6, 7]), show.call.apply(show, [8, 9]));
                out.push(Function.prototype.call.bind(show)(1, 2), [1, 2].map(show.call, show).length);
                const p = new Proxy(show, { apply: (t, self, a) => 'trap' + self + a });
                out.push(p.call(1, 2), Math.max.apply(null, [1, 7, 3]), Reflect.apply(show.call, show, [1, 2]));
                const fail = f => { try { f(); return 'none' } catch (e) { return e.name } };
                out.push(fail(() => show.call.call(1)), fail(() => show.apply(1, 2)), fail(() => show.apply.call({}, 1)),
                    fail(() => show.apply(1, { get length() { throw new RangeError() } })),
                    fail(() => (class {}).call({})), fail(() => (() => { throw new URIError() }).call()));
                // What failed left nothing behind on the stack.
                const f = function () { try { null.x } catch { return show.apply(this, arguments) } };
                out.push(f.call(3, 4), [...function* () { yield* arguments }.call(0, 1, 2)].join('+'));
                out.join(' ')"#
            ),
            "undefined 1 1,2,3 undefined 1 1 1,2,3 1,,b 5,6 5,6,7 8,9 1,2 2 trap12 7 1,2 \
             TypeError TypeError TypeError RangeError TypeError URIError 3,4 1+2"
        );
    });
}

#[test]
fn script_recursion_costs_no_native_stack() {
    // A small stack: 8000 calls that each took some of it would not fit.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            for f in [
                "function f(n) { return n ? 1 + f(n - 1) : 0 }",
                "function f(n) { return n ? 1 + f.call(null, n - 1) : 0 }",
                "function f(n) { return n ? 1 + f.apply(null, [n - 1]) : 0 }",
                "function g(n) { return n ? 1 + f(n - 1) : 0 } const f = g.bind(null)",
            ] {
                assert_eq!(text(&format!("{f}; String(f(8000))")), "8000", "{f}");
            }
        })
        .expect("a thread")
        .join()
        .expect("the test body");
}

#[test]
fn recursion_through_native_code_stops_before_the_native_stack_ends() {
    // The stack of a worker, the smallest that scripts run on.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            for f in [
                "const f = () => [1].forEach(f)",
                "const f = () => [1, 2].sort(f)",
                "const f = () => 'a'.replace(/a/, f)",
                "const f = () => new Set([1]).forEach(f)",
                "const f = () => `${{ toString: f }}`",
                "const o = { get x() { return this.x } }, f = () => o.x",
                "const f = () => { for (const x of { [Symbol.iterator]: f }); }",
                "const g = function* () { g().next() }, f = () => g().next()",
                "const g = function* () { yield* g() }, f = () => [...g()]",
                "const g = async () => { await g() }, f = g",
                "const g = async function* () { g().next() }, f = () => g().next()",
                "const f = () => eval('f()')",
                "const f = () => (0, eval)('f()'); globalThis.f = f",
                "const f = () => new Function('f()')(); globalThis.f = f",
                "const f = () => JSON.parse('[1]', f)",
                "const f = () => JSON.stringify({ toJSON: f })",
                "const f = () => Reflect.apply(f, null, [])",
                "const f = () => Reflect.construct(function () { f() }, [])",
                "const p = new Proxy({}, { get: (t, k, r) => r[k] }), f = () => p.x",
                "const f = () => Array.from([1], f)",
                "class A { static x = 1; y = new A() } const f = () => new A()",
                "const f = () => ({}) instanceof { [Symbol.hasInstance]: f }",
                "let a = [() => 1, null, []]; for (let i = 0; i < 1e5; i++) a = [Reflect.apply, null, a]; \
                 const f = () => Reflect.apply(...a)",
            ] {
                // A `RangeError` that the page can catch, as in browsers (a `SyntaxError` when the
                // parser of `eval` or `JSON.parse` meets the end first). `async` functions and
                // `Reflect.apply` of itself keep it in a promise or run on the heap.
                let got = JsContext::new(limits()).eval(&format!(
                    "{f}; let r = 'done'; try {{ f() }} catch (e) {{ r = e.name }} r"
                ));
                assert!(
                    matches!(&got, Ok(Value::String(s))
                        if ["RangeError", "SyntaxError", "done"].contains(&s.as_str())),
                    "{f}: {got:?}"
                );
            }
        })
        .expect("a thread")
        .join()
        .expect("the test body");
}

#[test]
fn using_is_a_name_unless_a_declaration_follows() {
    on_big_stack(|| {
        for (source, expected) in [
            (
                "var using; using = function (p) { return p + 1 }; using(1) + ''",
                "2",
            ),
            ("let using = 6; using / 2 + '/' + using", "3/6"),
            ("var using = [1, 2]; using [1] = 5; using.join()", "1,5"),
            ("function using(using) { return using } using('a')", "a"),
            (
                "const o = { using: 'b' }, { using } = o; ({ using }).using",
                "b",
            ),
            ("(using => using)('c')", "c"),
            ("using: for (;;) { break using } 'd'", "d"),
            ("var using = 'e', x\nusing\nx = 'f'\nusing + x", "ef"),
            ("var using = 1; if (using) { using = 'g' } using", "g"),
            ("var using = 'h'; using in { h: 1 } ? using : ''", "h"),
            ("class using {} typeof using", "function"),
            // A declaration still is one. (Boa does not call `Symbol.dispose` yet.)
            ("var using = 'i'; { using a = null; } using", "i"),
            (
                "try { eval('using a;') } catch (e) { e.name }",
                "SyntaxError",
            ),
            (
                "try { eval('switch (0) { case 0: using a = null }') } catch (e) { e.name }",
                "SyntaxError",
            ),
            ("switch (0) { default: { using a = null; } } 'k'", "k"),
        ] {
            assert_eq!(text(source), expected, "{source}");
        }
    });
}

#[test]
fn nested_arrow_functions_share_the_this_of_their_method() {
    on_big_stack(|| {
        for source in [
            "const o = { m() { return (() => (() => this)())() } }; o.m() === o",
            "const o = { m() { return (() => { return (() => { return (() => this)() })() })() } }; o.m() === o",
            "class A { m() { return (e => ((a, b) => e(this))())(x => x) } } const a = new A; a.m() === a",
            "function F() { this.get = () => () => () => this } const f = new F; f.get()()() === f",
            "function f() { return (() => () => this)()() } f.call(o = {}) === o; var o",
            "'use strict'; function f() { return (() => () => this)()() } f() === undefined",
            "class A { x = (() => () => this)()() } const a = new A; a.x === a",
            "class A { static x = (() => () => this)()() } A.x === A",
            "class A { static { A.y = (() => () => this)()() } } A.y === A",
            "class B {} class A extends B { constructor() { const f = () => () => this; super(); this.f = f } }
             const a = new A; a.f()() === a",
            "const o = { m(x = (() => () => this)()()) { return x } }; o.m() === o",
            "const o = { m() { return (() => function () { return (() => () => this)()() })()} };
             const p = { q: o.m() }; p.q() === p",
            "const o = { m() { { let a = 1; return (() => { { let b = 2; return () => this } })()() } } }; o.m() === o",
            "const o = { *m() { yield (() => () => this)()() } }; o.m().next().value === o",
            "var got; const o = { async m() { return (() => async () => { got = this })()() } }; o.m(); got === o",
            "(() => () => this)()() === globalThis",
        ] {
            let value = JsContext::new(limits()).eval(source);
            assert!(matches!(value, Ok(Value::Bool(true))), "{source}: {value:?}");
        }
    });
}

/// Discord's main script has such a pattern; QuickJS stops at 254 groups.
#[test]
fn a_regular_expression_may_have_hundreds_of_groups() {
    assert_eq!(
        text(
            "const m = new RegExp('(a)'.repeat(400) + '(b)\\\\401').exec('a'.repeat(400) + 'bb'); \
             [m.length, m[400], m[401]].join()"
        ),
        "402,a,b"
    );
}
