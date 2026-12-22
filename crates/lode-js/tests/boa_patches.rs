//! The patches in `third_party/boa` (see its README): each keeps the language's behaviour, and
//! those against quadratic work finish on inputs that upstream needs minutes for.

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
