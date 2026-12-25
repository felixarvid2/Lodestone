//! The JavaScript interface of `WebAssembly`. What code computes is tested in `lode-wasm`.
use std::time::Duration;

use lode_js::{EventLoop, JsContext, JsError, Limits, LoopLimits, Value};

/// `source` with every `wat(…)` replaced by a `Uint8Array` of the module in the parentheses.
fn with_modules(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("wat(") {
        out.push_str(&rest[..at]);
        let text = &rest[at + 3..];
        let mut depth = 0;
        let end = text
            .bytes()
            .position(|b| {
                depth += i32::from(b == b'(') - i32::from(b == b')');
                depth == 0
            })
            .expect("a closing parenthesis");
        let module = format!("(module {})", &text[1..end]);
        let buffer = wast::parser::ParseBuffer::new(&module).unwrap();
        let bytes = wast::parser::parse::<wast::Wat>(&buffer)
            .and_then(|mut wat| wat.encode())
            .unwrap_or_else(|e| panic!("{module}: {e}"));
        out.push_str(&format!("new Uint8Array({bytes:?})"));
        rest = &text[end + 1..];
    }
    out + rest
}

const HELPERS: &str = "var error = f => { try { f(); return 'nothing' } catch (e) { return e.name } };
    var run = (bytes, imports) => new WebAssembly.Instance(new WebAssembly.Module(bytes), imports).exports;";

fn context() -> JsContext {
    let mut js = JsContext::new(Limits {
        loop_iteration_limit: 1 << 40,
        deadline: Some(Duration::from_secs(60)),
        ..Limits::default()
    });
    js.eval(HELPERS).unwrap();
    js
}

#[track_caller]
fn check(source: &str, expected: &str) {
    let source = with_modules(&format!("String((() => {{ {source} }})())"));
    assert_eq!(
        context().eval(&source),
        Ok(Value::String(expected.into())),
        "{source}"
    );
}

/// The same, for a source that logs and may wait.
#[track_caller]
fn check_later(source: &str, expected: &str) {
    let mut l = EventLoop::new(Limits::default(), LoopLimits::default());
    l.js_mut().eval(HELPERS).unwrap();
    l.queue_script(with_modules(&format!("var log = []; {source}")))
        .unwrap();
    for report in l.run_until_idle() {
        report.result.unwrap();
    }
    assert_eq!(
        l.js_mut().eval("[log.shift(), ...log.sort()].join()"),
        Ok(Value::String(expected.into()))
    );
}

#[test]
fn numbers_convert_as_the_types_say() {
    check(
        r#"const e = run(wat(
            (func (export "i") (param i32) (result i32) local.get 0)
            (func (export "l") (param i64) (result i64) local.get 0)
            (func (export "f") (param f32) (result f32) local.get 0)
            (func (export "d") (param f64) (result f64) local.get 0)
            (func (export "two") (param i32 i64) (result i64 i32) local.get 1 local.get 0)
            (func (export "none"))));
        return [e.i(4294967295.7), e.i('0x10'), e.i(), e.l(2n ** 63n), e.l(-1n), e.l('7'), e.l(true),
            error(() => e.l(1)), error(() => e.i(1n)), e.f(0.1), e.d(0.1), e.d(), e.none(),
            e.two(3, 4n).map(v => typeof v + v)].join(' ')"#,
        "-1 16 0 -9223372036854775808 -1 7 1 TypeError TypeError 0.10000000149011612 0.1 NaN  bigint4,number3",
    );
}

#[test]
fn exported_functions_are_one_object_each_named_by_their_index() {
    check(
        r#"const e = run(wat(
            (import "m" "f" (func $f (param i32) (result i32)))
            (func $g (param i32 i32))
            (table (export "t") funcref (elem $f $g))
            (export "f" (func $f)) (export "again" (func $f)) (export "g" (func $g))),
            {m: {f: x => x * 2}});
        const other = run(wat((import "m" "g" (func $g (param i32 i32))) (export "g" (func $g))), {m: e});
        return [e.f === e.again, e.t.get(0) === e.f, e.t.get(1) === e.g, other.g === e.g, e.f.name, e.g.name,
            e.f.length, e.g.length, e.f(21), 'prototype' in e.f, error(() => new e.f(1)), Object.isFrozen(e),
            Object.getPrototypeOf(e), Object.keys(e).join('+')].join(' ')"#,
        "true true true true 0 1 1 2 42 false TypeError true  t+f+again+g",
    );
}

#[test]
fn a_memory_and_its_buffer_are_the_same_bytes() {
    check(
        r#"let seen = [], e;
        e = run(wat(
            (import "m" "look" (func $look))
            (memory (export "mem") 1 3)
            (data (i32.const 2) "abc")
            (func (export "write") (param i32 i32)
                local.get 0 local.get 1 i32.store8 call $look
                local.get 0 local.get 0 i32.load8_u i32.const 1 i32.add i32.store8)
            (func (export "grow") (result i32) i32.const 1 memory.grow)),
            {m: {look() { const b = new Uint8Array(e.mem.buffer); seen.push(b[9]); b[9] = 70; }}});
        const buffer = e.mem.buffer, bytes = new Uint8Array(buffer);
        seen.push(String.fromCharCode(...bytes.subarray(2, 5)), buffer === e.mem.buffer);
        e.write(9, 5);
        seen.push(bytes[9], buffer === e.mem.buffer, buffer.byteLength);
        seen.push(e.grow(), buffer.byteLength, bytes.length, e.mem.buffer.byteLength, new Uint8Array(e.mem.buffer)[9]);
        const second = e.mem.buffer;
        seen.push(e.mem.grow(1), second.byteLength, e.mem.buffer.byteLength, error(() => e.mem.grow(1)));
        const third = e.mem.buffer;
        seen.push(e.mem.grow(0), third.byteLength, third === e.mem.buffer);
        seen.push(error(() => e.mem.buffer.transfer()), error(() => structuredClone(e.mem.buffer, {transfer: [e.mem.buffer]})));
        return seen.join(' ')"#,
        "abc true 5 71 true 65536 1 0 0 131072 71 2 0 196608 RangeError 3 0 false TypeError TypeError",
    );
}

#[test]
fn a_memory_that_grows_while_a_view_is_open() {
    check(
        r#"let e, views = [];
        e = run(wat(
            (import "m" "f" (func $f)) (memory (export "mem") 1)
            (func (export "go") (result i32)
                (i32.store (i32.const 0) (i32.const 1)) (call $f)
                (drop (memory.grow (i32.const 1)))
                (i32.store (i32.const 65536) (i32.const 7)) (call $f)
                (i32.load (i32.const 65540)))),
            {m: {f() { const v = new Int32Array(e.mem.buffer); views.push(v); if (v.length > 16384) v[16385] = 9; }}});
        return [e.go(), views[0].length, views[1].length, views[1][16384]].join(' ')"#,
        "9 0 32768 7",
    );
}

#[test]
fn tables_and_globals() {
    check(
        r#"const t = new WebAssembly.Table({element: 'anyfunc', initial: 2, maximum: 4}), out = [];
        const e = run(wat((func (export "f") (result i32) i32.const 5)
            (global (export "c") i32 (i32.const 3)) (global (export "v") (mut i64) (i64.const 4))));
        out.push(t.length, t.get(0), t.set(0, e.f), t.get(0) === e.f, error(() => t.get(2)), error(() => t.set(0, () => 1)),
            t.grow(2, e.f), t.length, t.get(3)(), error(() => t.grow(1)));
        const x = new WebAssembly.Table({element: 'externref', initial: 1}, 'hello'), key = {};
        x.set(0, x.get(0) + '!');
        out.push(x.get(0), x.grow(1, key), x.get(1) === key, new WebAssembly.Table({element: 'externref', initial: 1}).get(0));
        out.push(e.c.value, error(() => { e.c.value = 1 }), e.v.value, (e.v.value = 9n, e.v.valueOf()), error(() => { e.v.value = 1 }));
        const g = new WebAssembly.Global({value: 'f64', mutable: true}, 1.5);
        g.value += 1;
        out.push(g.value, new WebAssembly.Global({value: 'i64'}).value, new WebAssembly.Global({value: 'externref'}, 'z').value,
            error(() => new WebAssembly.Global({value: 'int'})), String(g));
        return out.map(String).join(' ')"#,
        "2 null undefined true RangeError TypeError 2 4 5 RangeError hello! 1 true undefined 3 TypeError 4 9 TypeError 2.5 0 z TypeError [object WebAssembly.Global]",
    );
}

#[test]
fn references_come_back_as_they_went_in() {
    check(
        r#"const kept = [];
        const e = run(wat(
            (import "m" "make" (func $make (result externref)))
            (table $t 4 externref) (global $g (mut externref) (ref.null extern))
            (func (export "keep") (param i32 externref) local.get 0 local.get 1 table.set $t)
            (func (export "kept") (param i32) (result externref) local.get 0 table.get $t)
            (func (export "swap") (param externref) (result externref) global.get $g local.get 0 global.set $g)
            (func (export "churn") (param i32)
                (loop (drop (call $make)) (br_if 0 (local.tee 0 (i32.sub (local.get 0) (i32.const 1))))))),
            {m: {make: () => ({})}});
        const object = {}, symbol = Symbol();
        e.keep(0, object); e.keep(1, undefined); e.keep(2, symbol);
        e.swap('first');
        e.churn(3000);
        for (let i = 0; i < 3000; i++) e.swap(e.swap(i));
        e.swap(null);
        return [e.kept(0) === object, e.kept(1), e.kept(2) === symbol, e.kept(3), e.swap(object), e.swap() === object].map(String).join(' ')"#,
        "true undefined true null null true",
    );
}

#[test]
fn errors_name_their_class_and_what_a_page_throws_passes_through() {
    check(
        r#"const own = {}, out = [];
        const e = run(wat(
            (import "m" "f" (func $f)) (memory 1) (type $t (func)) (table 1 funcref)
            (func (export "div") (result i32) i32.const 1 i32.const 0 i32.div_s)
            (func (export "load") (result i32) i32.const -1 i32.load)
            (func (export "none") i32.const 0 call_indirect (type $t))
            (func (export "stop") unreachable)
            (func (export "call") call $f)
            (func $deep (export "deep") call $deep)), {m: {f() { throw own }}});
        for (const name of ['div', 'load', 'none', 'stop', 'deep'])
            try { e[name]() } catch (x) { out.push(x.name, x instanceof WebAssembly.RuntimeError, x instanceof Error) }
        try { e.call() } catch (x) { out.push(x === own) }
        const {CompileError, LinkError} = WebAssembly, c = new CompileError('m', {cause: 1});
        out.push(c.message, c.cause, Object.prototype.toString.call(c), String(c), LinkError.name, LinkError.length, CompileError('x') instanceof CompileError);
        return out.join(' ')"#,
        "RuntimeError true true RuntimeError true true RuntimeError true true RuntimeError true true RangeError false true true m 1 [object Error] CompileError: m LinkError 1 true",
    );
}

#[test]
fn imports_are_checked() {
    check(
        r#"const f = wat((import "m" "f" (func))), g = wat((import "m" "g" (global i32))),
            l = wat((import "m" "l" (global i64))), v = wat((import "m" "v" (global (mut i32)))),
            m = wat((import "m" "m" (memory 2))), t = wat((import "m" "t" (table 1 funcref)));
        const pages = initial => new WebAssembly.Memory({initial});
        const table = initial => new WebAssembly.Table({element: 'anyfunc', initial});
        const link = (bytes, m) => error(() => run(bytes, m));
        return [link(f), link(f, 1), link(f, {}), link(f, {m: 1}), link(f, {m: {}}), link(f, {m: {f() {}}}),
            link(g, {m: {g: 1n}}), link(g, {m: {g: 1.5}}), link(l, {m: {l: 1}}), link(l, {m: {l: 1n}}), link(v, {m: {v: 1}}),
            link(v, {m: {v: new WebAssembly.Global({value: 'i32'})}}), link(v, {m: {v: new WebAssembly.Global({value: 'i32', mutable: true})}}),
            link(m, {m: {m: pages(1)}}), link(m, {m: {m: pages(2)}}), link(m, {m: {m: {}}}), link(t, {m: {t: table(0)}}), link(t, {m: {t: table(1)}}),
        ].join(' ')"#,
        "TypeError TypeError TypeError TypeError LinkError nothing LinkError nothing LinkError nothing LinkError LinkError nothing LinkError nothing LinkError LinkError nothing",
    );
}

#[test]
fn modules_describe_themselves() {
    check(
        r#"const bytes = wat(
            (import "a" "b" (func)) (import "a" "c" (memory 1)) (global (export "g") i32 (i32.const 0)) (table (export "t") 1 funcref)
            (@custom "notes" "hi") (@custom "notes" "yo"));
        const m = new WebAssembly.Module(bytes), {Module} = WebAssembly;
        const text = b => String.fromCharCode(...new Uint8Array(b));
        return [JSON.stringify(Module.imports(m)), JSON.stringify(Module.exports(m)), Module.customSections(m, 'notes').map(text),
            Module.customSections(m, 'other').length, error(() => Module.customSections(m)), error(() => Module.exports({})),
            WebAssembly.validate(bytes), WebAssembly.validate(bytes.buffer), WebAssembly.validate(bytes.subarray(1)),
            error(() => WebAssembly.validate([0])), error(() => new Module(new Uint8Array(4))), error(() => new Module), error(() => Module(bytes))].join(' ')"#,
        r#"[{"module":"a","name":"b","kind":"function"},{"module":"a","name":"c","kind":"memory"}] [{"name":"g","kind":"global"},{"name":"t","kind":"table"}] hi,yo 0 TypeError TypeError true true false TypeError CompileError TypeError TypeError"#,
    );
}

#[test]
fn descriptors_are_checked() {
    check(
        r#"const {Memory, Table} = WebAssembly, m = d => error(() => new Memory(d)), t = d => error(() => new Table(d));
        return [m(), m({}), m({initial: -1}), m({initial: 2, maximum: 1}), m({initial: 65537}), m({initial: '1'}), m({minimum: 1}),
            m({minimum: 1, initial: 1}), m({initial: NaN}), m({initial: 1, maximum: 1, shared: true}), m({initial: 40000}),
            t({}), t({element: 'i32', initial: 1}), t({element: 'anyfunc', initial: 2, maximum: 1}), t({element: 'externref', initial: 1}),
            t({element: 'anyfunc', initial: 1e9})].join(' ')"#,
        "TypeError TypeError TypeError RangeError TypeError nothing nothing TypeError TypeError TypeError RangeError TypeError TypeError RangeError nothing RangeError",
    );
}

#[test]
fn the_interfaces_have_the_shape_of_web_idl() {
    check(
        r#"const W = WebAssembly, d = Object.getOwnPropertyDescriptor(globalThis, 'WebAssembly');
        const own = o => Reflect.ownKeys(o).filter(k => typeof k === 'string').join('+');
        return [String(W), d.enumerable, d.writable, own(W), own(W.Table.prototype), String(new W.Memory({initial: 0})),
            Object.getOwnPropertyDescriptor(W.Memory.prototype, 'grow').enumerable, Object.getOwnPropertyDescriptor(W.Module, 'exports').enumerable,
            [W.instantiate, W.Table.prototype.set, W.Table.prototype.grow, W.Memory, W.Table, W.Global, W.Instance].map(f => f.length), error(() => W.Memory.prototype.buffer)].join(' ')"#,
        "[object WebAssembly] false true validate+compile+instantiate+compileStreaming+instantiateStreaming+Module+Instance+Memory+Table+Global+CompileError+LinkError+RuntimeError constructor+length+get+set+grow [object WebAssembly.Memory] true true 1,1,1,1,1,1,1 TypeError",
    );
}

#[test]
fn compiling_and_instantiating_answer_later() {
    check_later(
        r#"const bytes = wat((func (export "f") (result i32) i32.const 8)), bad = new Uint8Array(8);
        const copy = bytes.slice();
        WebAssembly.compile(copy).then(m => { log.push(m instanceof WebAssembly.Module); return WebAssembly.instantiate(m) })
            .then(i => log.push(i instanceof WebAssembly.Instance, i.exports.f()));
        copy.fill(0);
        WebAssembly.instantiate(bytes).then(r => log.push(Object.keys(r).join('+'), r.instance.exports.f()));
        WebAssembly.compile(bad).catch(e => log.push(e.name));
        WebAssembly.compile(1).catch(e => log.push(e.name));
        WebAssembly.instantiate(bytes, 1).catch(e => log.push(e.name));
        WebAssembly.instantiateStreaming(1).catch(e => log.push(e.name));
        log.push('first');"#,
        "first,8,8,CompileError,TypeError,TypeError,TypeError,module+instance,true,true",
    );
}

#[test]
fn a_policy_may_forbid_compiling() {
    let mut js = context();
    js.set_wasm_allowed(false);
    let source = with_modules(
        "const b = wat((func)); [error(() => new WebAssembly.Module(b)), WebAssembly.validate(b)].join()",
    );
    assert_eq!(
        js.eval(&source),
        Ok(Value::String("CompileError,true".into()))
    );
}

#[test]
fn a_script_that_never_ends_in_webassembly_is_stopped() {
    let mut js = JsContext::new(Limits {
        deadline: Some(Duration::from_millis(300)),
        ..Limits::default()
    });
    js.eval(HELPERS).unwrap();
    let source = with_modules(
        r#"var e = run(wat((func (export "f") (loop (br 0)))));
        try { e.f() } catch { while (true); }"#,
    );
    assert_eq!(js.eval(&source), Err(JsError::DeadlineExceeded));
}

#[test]
fn script_and_webassembly_call_each_other_until_the_stack_ends() {
    check(
        r#"let depth = 0, e;
        e = run(wat((import "m" "f" (func $f)) (func (export "g") call $f)), {m: {f() { depth++; e.g() }}});
        const name = error(() => e.g());
        return [name, depth > 50, e.g.length].join(' ')"#,
        "RangeError true 0",
    );
}

#[test]
fn the_start_function_and_what_it_does_before_a_trap() {
    check(
        r#"const memory = new WebAssembly.Memory({initial: 1}), called = [];
        const bytes = new Uint8Array(memory.buffer);
        const failed = error(() => run(wat(
            (import "m" "mem" (memory 1)) (import "m" "f" (func $f (param i32)))
            (data (i32.const 1) "x") (func $s i32.const 4 call $f unreachable) (start $s)),
            {m: {mem: memory, f(v) { called.push(v, bytes[1]) }}}));
        const past = error(() => run(wat((import "m" "mem" (memory 1)) (data (i32.const 2) "y") (data (i32.const 65536) "z")), {m: {mem: memory}}));
        return [failed, past, called, bytes[1], bytes[2]].join(' ')"#,
        "RuntimeError RuntimeError 4,120 120 121",
    );
}
