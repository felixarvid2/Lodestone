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
        "[object WebAssembly] false true validate+compile+instantiate+compileStreaming+instantiateStreaming+JSTag+Module+Instance+Memory+Table+Global+Tag+Exception+CompileError+LinkError+RuntimeError constructor+length+get+set+grow [object WebAssembly.Memory] true true 1,1,1,1,1,1,1 TypeError",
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

#[test]
fn memories_and_tables_with_64_bit_addresses_have_bigint_sizes() {
    check(
        "var m = new WebAssembly.Memory({initial: 1n, maximum: 3n, address: 'i64'});
         var t = new WebAssembly.Table({initial: 2n, element: 'externref', address: 'i64'}, 'x');
         return [m.grow(1n), m.buffer.byteLength, t.length, t.grow(1n, 'y'), t.get(2n), t.get(0n),
             error(() => m.grow(1)), error(() => t.get(0)), error(() => t.get(3n)),
             error(() => new WebAssembly.Memory({initial: 1, address: 'i64'})),
             error(() => new WebAssembly.Memory({initial: 1, address: 'i16'})),
             run(wat((import \"m\" \"m\" (memory i64 1)) (func (export \"f\") (result i64) memory.size)),
                 {m: {m}}).f()].join()",
        "1,131072,2,2,y,x,TypeError,TypeError,RangeError,TypeError,TypeError,2",
    );
}

#[test]
fn a_vector_stays_in_webassembly() {
    check(
        "var e = run(wat((global (export \"g\") v128 (v128.const i64x2 1 2))
             (func (export \"give\") (result v128) (global.get 0)) (func (export \"take\") (param v128))
             (func (export \"lane\") (result i64) (i64x2.extract_lane 1 (global.get 0)))));
         return [error(() => e.give()), error(() => e.take(1)), error(() => e.g.value), e.lane(),
             error(() => new WebAssembly.Global({value: 'v128'}))].join()",
        "TypeError,TypeError,TypeError,2,TypeError",
    );
}

#[test]
fn objects_of_webassembly_are_opaque_and_keep_their_identity() {
    check(
        "var e = run(wat((type $s (struct (field (mut i32)))) (type $f (func (result i32)))
             (global $g (mut (ref null $s)) (ref.null $s))
             (func (export \"make\") (param i32) (result (ref $s))
                 (global.set $g (struct.new $s (local.get 0))) (ref.as_non_null (global.get $g)))
             (func (export \"kept\") (result anyref) (global.get $g))
             (func (export \"read\") (param (ref $s)) (result i32) (struct.get $s 0 (local.get 0)))
             (func (export \"any\") (param anyref) (result i32) (ref.test (ref i31) (local.get 0)))
             (func (export \"same\") (param externref) (result externref)
                 (extern.convert_any (any.convert_extern (local.get 0))))
             (func $seven (type $f) (i32.const 7))
             (func (export \"seven\") (result (ref $f)) (ref.func $seven))
             (elem declare func $seven)
             (func (export \"call\") (param (ref null $f)) (result i32) (call_ref $f (local.get 0)))));
         var o = e.make(5), before = o;
         o.x = 1;
         var results = [typeof o, Object.getPrototypeOf(o), Object.isFrozen(o), o === e.kept(), e.read(o),
             e.make(6) === o, e.read(before), error(() => e.read({})), error(() => e.read(null)),
             e.any(3), e.any(0.5), e.any(2 ** 30), e.any(o), e.any('s'), e.same(-0) === 0 && 1 / e.same(-0),
             e.same(o) === o, e.same(e) === e, e.call(e.seven()), error(() => e.call(e.any)),
             error(() => e.call(null))];
         return results.join()",
        "object,,true,true,5,false,5,TypeError,TypeError,1,0,0,0,0,-Infinity,true,true,7,TypeError,RuntimeError",
    );
}

#[test]
fn an_object_that_script_lost_is_another_when_it_comes_back() {
    // More objects than are looked through before the first are freed.
    check(
        "var e = run(wat((type $s (struct (field i32)))
             (func (export \"make\") (param i32) (result anyref) (struct.new $s (local.get 0)))
             (func (export \"read\") (param anyref) (result i32)
                 (struct.get $s 0 (ref.cast (ref $s) (local.get 0))))));
         var some = [], wrong = 0;
         for (var i = 0; i < 6000; i++) { var o = e.make(i); if (i % 50 === 0) some.push(o); }
         for (var i = 0; i < some.length; i++) if (e.read(some[i]) !== i * 50) wrong++;
         return wrong",
        "0",
    );
}

#[test]
fn exceptions_go_both_ways() {
    check(
        "var tag = new WebAssembly.Tag({parameters: ['i32', 'externref']}), thrown;
         var e = run(wat((type $t (func (param i32 externref)))
             (import \"m\" \"tag\" (tag $t (type $t))) (import \"m\" \"js\" (tag $js (param externref)))
             (import \"m\" \"f\" (func $f)) (tag $own (export \"own\") (param i64))
             (func (export \"throw\") (throw $t (i32.const 4) (ref.null extern)))
             (func (export \"other\") (throw $own (i64.const 9)))
             (func (export \"catch\") (result i32 externref)
                 (block $h (result i32 externref)
                     (try_table (catch $t $h) (call $f)) (i32.const -1) (ref.null extern)))
             (func (export \"js\") (result externref)
                 (block $h (result externref) (try_table (catch $js $h) (call $f)) (ref.null extern)))
             (func (export \"again\")
                 (block $h (result exnref) (try_table (catch_all_ref $h) (call $f)) (return)) (throw_ref))),
             {m: {tag, js: WebAssembly.JSTag, f() { throw thrown }}});
         var caught = f => { try { f() } catch (e) { return e } };
         var x = caught(e.throw), o = caught(e.other), out = [];
         out.push(x instanceof WebAssembly.Exception, x instanceof Error, x.is(tag), x.getArg(tag, 0), x.getArg(tag, 1),
             x.is(e.own), o.is(e.own), o.getArg(e.own, 0), error(() => x.getArg(e.own, 0)),
             error(() => x.getArg(tag, 2)));
         thrown = new WebAssembly.Exception(tag, [8, 'v']);
         out.push(e.catch().join('|'), caught(e.again) === thrown);
         thrown = x;
         out.push(e.catch().join('|'), caught(e.again) === x);
         thrown = {};
         out.push(e.js() === thrown, caught(e.catch) === thrown, caught(e.again) === thrown);
         out.push(error(() => new WebAssembly.Exception(tag, [1])), error(() => new WebAssembly.Exception(WebAssembly.JSTag, [1])),
             error(() => new WebAssembly.Tag({parameters: ['x']})), error(() => new WebAssembly.Tag({})),
             WebAssembly.JSTag === WebAssembly.JSTag, new WebAssembly.Exception(new WebAssembly.Tag({parameters: []}), []).is(tag));
         return out.join()",
        "true,false,true,4,,false,true,9,TypeError,RangeError,8|v,true,4|,true,true,true,true,\
         TypeError,TypeError,TypeError,TypeError,true,false",
    );
}

#[test]
fn a_script_that_must_stop_is_not_caught() {
    let mut js = JsContext::new(Limits {
        loop_iteration_limit: 100_000,
        ..Limits::default()
    });
    js.eval(HELPERS).unwrap();
    let source = with_modules(
        "run(wat((import \"m\" \"f\" (func $f)) (func (export \"f\")
             (loop $l (try_table (catch_all $l) (call $f))))),
             {m: {f() { for (;;) {} }}}).f()",
    );
    assert!(matches!(js.eval(&source), Err(JsError::LimitExceeded(_))));
}

#[test]
fn a_module_may_have_strings_from_the_engine() {
    check(
        r#"var bytes = wat((type $a (array (mut i16)))
             (import "wasm:js-string" "concat" (func $concat (param externref externref) (result (ref extern))))
             (import "wasm:js-string" "length" (func $length (param externref) (result i32)))
             (import "wasm:js-string" "substring" (func $sub (param externref i32 i32) (result (ref extern))))
             (import "wasm:js-string" "codePointAt" (func $point (param externref i32) (result i32)))
             (import "wasm:js-string" "compare" (func $compare (param externref externref) (result i32)))
             (import "wasm:js-string" "equals" (func $equals (param externref externref) (result i32)))
             (import "wasm:js-string" "intoCharCodeArray" (func $into (param externref (ref null $a) i32) (result i32)))
             (import "wasm:js-string" "fromCharCodeArray" (func $from (param (ref null $a) i32 i32) (result (ref extern))))
             (import "s" "hello " (global $hello (ref extern))) (import "m" "x" (global $x i32))
             (func (export "greet") (param externref) (result externref)
                 (call $concat (global.get $hello) (local.get 0)))
             (func (export "length") (param externref) (result i32) (call $length (local.get 0)))
             (func (export "sub") (param externref i32 i32) (result externref)
                 (call $sub (local.get 0) (local.get 1) (local.get 2)))
             (func (export "point") (param externref i32) (result i32) (call $point (local.get 0) (local.get 1)))
             (func (export "compare") (param externref externref) (result i32) (call $compare (local.get 0) (local.get 1)))
             (func (export "equals") (param externref externref) (result i32) (call $equals (local.get 0) (local.get 1)))
             (func (export "around") (param externref i32) (result externref) (local $u (ref $a))
                 (local.set $u (array.new_default $a (i32.const 4)))
                 (drop (call $into (local.get 0) (local.get $u) (local.get 1)))
                 (call $from (local.get $u) (i32.const 0) (i32.const 4))));
         var options = {builtins: ['js-string', 'other'], importedStringConstants: 's'};
         var module = new WebAssembly.Module(bytes, options);
         var e = new WebAssembly.Instance(module, {m: {x: 1}}).exports;
         return [e.greet('you'), e.length('\u{1f600}'), error(() => e.length(null)), error(() => e.length(5)),
             e.sub('abcdef', 2, 9), e.sub('abc', 2, 1) === '', e.sub('abc', 7, 9) === '',
             e.point('\u{1f600}', 0) === 0x1f600, e.point('\u{1f600}', 1) === 0xde00, error(() => e.point('a', 1)),
             e.compare('a', 'b'), e.compare('b', 'a'), e.compare('a', 'a'), e.equals(null, null), e.equals(null, ''),
             e.equals('é', 'é'), e.around('ab', 1) === '\0ab\0', error(() => e.around('ab', 3)),
             WebAssembly.Module.imports(module).map(i => i.module).join('+'),
             error(() => new WebAssembly.Instance(new WebAssembly.Module(bytes), {m: {x: 1}})),
             error(() => new WebAssembly.Module(wat((import "wasm:js-string" "length" (func (param i32) (result i32)))), options)),
             WebAssembly.validate(wat((import "s" "x" (global i32))), options)].join()"#,
        "hello you,2,RuntimeError,RuntimeError,cdef,true,true,true,true,RuntimeError,-1,1,0,1,0,1,true,\
         RuntimeError,m,TypeError,CompileError,false",
    );
}
