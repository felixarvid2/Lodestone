//! What the specification's tests do not have: the exceptions browsers had before version 3, and
//! that objects are freed when nothing refers to them, and not before.
use std::sync::Arc;

use lode_wasm::{Extern, Host, Module, Store, Trap, host_ref};

/// Function 0 of the host does nothing, function 1 throws an exception of the first tag.
struct Thrower;

impl Host for Thrower {
    fn call(&mut self, store: &mut Store, id: u32, values: &mut [u64]) -> Result<(), Trap> {
        if id == 0 {
            return Ok(());
        }
        Err(Trap::Exception(store.new_exception(0, &values[..1])?))
    }
}

struct Page {
    store: Store,
    module: Arc<Module>,
    instance: u32,
}

impl Page {
    fn new(text: &str) -> Self {
        let text = format!("(module {text})");
        let buffer = wasm_testsuite::wast::parser::ParseBuffer::new(&text).unwrap();
        let mut wat: wasm_testsuite::wast::Wat =
            wasm_testsuite::wast::parser::parse(&buffer).unwrap();
        let module = Arc::new(Module::new(&wat.encode().unwrap()).unwrap());
        let mut store = Store::new(1 << 24);
        let types = store.types_of(&module);
        let mut imports = Vec::new();
        for import in module.imports() {
            imports.push(match import.ty {
                lode_wasm::ExternType::Func(ty) => {
                    let id = u32::from(&*import.name == "throw");
                    Extern::Func(store.host_func(types[ty as usize], id))
                }
                lode_wasm::ExternType::Tag(ty) => Extern::Tag(store.new_tag(types[ty as usize])),
                _ => panic!("{import:?}"),
            });
        }
        let instance = store.instantiate(&module, &imports).unwrap();
        Self {
            store,
            module,
            instance,
        }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> Result<Vec<u64>, Trap> {
        let exports = self.module.exports();
        let at = exports.iter().position(|e| &*e.name == name).unwrap();
        let Extern::Func(func) = self.store.export(self.instance, at) else {
            panic!("{name}");
        };
        self.store.call(&mut Thrower, func, args)
    }
}

#[test]
fn legacy_exceptions_are_caught_rethrown_and_delegated() {
    let mut page = Page::new(
        r#"(type $v (func (param i32)))
        (import "m" "tag" (tag $a (type $v)))
        (import "m" "throw" (func $host (type $v)))
        (tag $b (param i64 i32))
        (func (export "catch") (param i32) (result i32)
            try (result i32)
                (if (i32.eqz (local.get 0)) (then (throw $a (i32.const 7))))
                (if (i32.eq (local.get 0) (i32.const 1))
                    (then (throw $b (i64.const 5) (i32.const 8))))
                (if (i32.eq (local.get 0) (i32.const 2)) (then (call $host (i32.const 9))))
                i32.const 1
            catch $a
                i32.const 10
                i32.add
            catch $b
                i32.const 20
                i32.add
                (if (i32.eqz (local.get 0)) (then unreachable))
                (local.set 0)
                drop
                local.get 0
                br 0
            catch_all
                i32.const 3
            end)
        (func (export "rethrow") (result i32)
            i32.const 100
            try (result i32)
                i32.const 1000
                try
                    (throw $a (i32.const 1))
                catch $a
                    drop
                    try
                        (throw $b (i64.const 0) (i32.const 0))
                    catch_all
                        rethrow 1
                    end
                end
            catch $a
            end
            i32.add)
        (func (export "delegate") (param i32) (result i32)
            try $outer (result i32)
                try (result i32)
                    try (result i32)
                        (call $host (i32.const 40))
                        i32.const 1
                    delegate $outer
                catch_all
                    i32.const 2
                end
            catch $a
                i32.const 2
                i32.add
            end)
        (func (export "out")
            try
                (call $host (i32.const 3))
            delegate 0)
        (func (export "trap")
            try
                unreachable
            catch_all
            end)"#,
    );
    let mut catch = |n| page.call("catch", &[n]).unwrap()[0];
    assert_eq!([catch(0), catch(1), catch(2), catch(3)], [17, 28, 19, 1]);
    assert_eq!(page.call("rethrow", &[]), Ok(vec![101]));
    assert_eq!(page.call("delegate", &[0]), Ok(vec![42]));
    let Err(Trap::Exception(thrown)) = page.call("out", &[]) else {
        panic!("not thrown");
    };
    assert_eq!(page.store.exception(thrown), Some((0, &[3][..])));
    assert_eq!(page.call("trap", &[]), Err(Trap::Unreachable));
}

#[test]
fn objects_live_as_long_as_something_refers_to_them() {
    let mut page = Page::new(
        r#"(type $node (struct (field $next (ref null $node)) (field $value i32)))
        (type $list (array (mut (ref null $node))))
        (type $bytes (array (mut i8)))
        (import "m" "f" (func $host))
        (global $kept (mut (ref null $node)) (ref.null $node))
        (table $table 4 (ref null $node))
        (func $build (param $n i32) (result (ref null $node)) (local $l (ref null $node))
            (loop $again
                (local.set $l (struct.new $node (local.get $l) (local.get $n)))
                (br_if $again (local.tee $n (i32.sub (local.get $n) (i32.const 1)))))
            (local.get $l))
        (func $sum (param $l (ref null $node)) (result i32) (local $s i32)
            (block $end (loop $again
                (br_if $end (ref.is_null (local.get $l)))
                (local.set $s (i32.add (local.get $s) (struct.get $node $value (local.get $l))))
                (local.set $l (struct.get $node $next (local.get $l)))
                (br $again)))
            (local.get $s))
        (func (export "run") (param $rounds i32) (result i32 i32 i32 i32)
            (local $here (ref null $node)) (local $array (ref null $list))
            (local.set $here (call $build (i32.const 100)))
            (global.set $kept (call $build (i32.const 200)))
            (table.set $table (i32.const 3) (call $build (i32.const 300)))
            (local.set $array (array.new $list (ref.null $node) (i32.const 5)))
            (array.set $list (local.get $array) (i32.const 4) (call $build (i32.const 400)))
            (loop $again
                (drop (array.new_default $bytes (i32.const 100000)))
                (drop (call $build (i32.const 50)))
                (call $host)
                (br_if $again
                    (local.tee $rounds (i32.sub (local.get $rounds) (i32.const 1)))))
            (call $sum (local.get $here))
            (call $sum (global.get $kept))
            (call $sum (table.get $table (i32.const 3)))
            (call $sum (array.get $list (local.get $array) (i32.const 4))))
        (func (export "hold") (param externref) (result (ref null struct))
            (struct.new $node (ref.null $node) (i32.const 77)))
        (func (export "value") (param (ref null struct)) (result i32)
            (struct.get $node $value (ref.cast (ref $node) (local.get 0))))
        (func (export "much") (result i32) (local $n i32)
            (local $all (ref null $big))
            (loop $again
                (local.set $all (array.new_fixed $big 2 (local.get $all)
                    (array.new_default $bytes (i32.const 0x4000000))))
                (local.set $n (i32.add (local.get $n) (i32.const 1)))
                (br $again))
            (local.get $n))
        (func (export "large") (param i32)
            (loop $again
                (drop (array.new_default $bytes (i32.const 0x7000000)))
                (br_if $again (local.tee 0 (i32.sub (local.get 0) (i32.const 1))))))
        (type $big (array (mut anyref)))"#,
    );
    // Together this is 2 GB, of which at most 512 MB can exist.
    let sums = [5050, 20100, 45150, 80200];
    assert_eq!(page.call("run", &[20_000]), Ok(sums.to_vec()));
    // One that only the host has.
    let object = page.call("hold", &[host_ref(5)]).unwrap()[0];
    let pin = page.store.pin(object);
    assert_eq!(page.call("run", &[2_000]), Ok(sums.to_vec()));
    assert_eq!(page.call("value", &[object]), Ok(vec![77]));
    drop(pin);
    // Four of these fit.
    assert_eq!(page.call("large", &[30]), Ok(vec![]));
    // What cannot be freed ends in a trap, after which there is room again.
    assert_eq!(page.call("much", &[]), Err(Trap::OutOfMemory));
    assert_eq!(page.call("run", &[2_000]), Ok(sums.to_vec()));
}
