//! Whatever a function does for long, the host is asked now and then whether it may go on.
use std::sync::Arc;

use lode_wasm::{Extern, Host, Module, Store, Trap};

struct Stop {
    calls: u64,
}

impl Host for Stop {
    fn call(&mut self, _: &mut Store, _: u32, _: &mut [u64]) -> Result<(), Trap> {
        self.calls += 1;
        Ok(())
    }

    fn poll(&mut self) -> bool {
        true
    }
}

/// Runs the start function, which would take hours.
fn stopped(text: &str) -> u64 {
    let text = format!("(module {text})");
    let buffer = wasm_testsuite::wast::parser::ParseBuffer::new(&text).unwrap();
    let mut wat: wasm_testsuite::wast::Wat = wasm_testsuite::wast::parser::parse(&buffer).unwrap();
    let module = Arc::new(Module::new(&wat.encode().unwrap()).unwrap());
    let mut store = Store::new(1 << 30);
    let types = store.types_of(&module);
    let imports: Vec<_> = module
        .imports()
        .iter()
        .map(|_| Extern::Func(store.host_func(types[0], 0)))
        .collect();
    let instance = store.instantiate(&module, &imports).unwrap();
    let start = store.start(instance).unwrap();
    let mut host = Stop { calls: 0 };
    assert_eq!(
        store.call(&mut host, start, &[]),
        Err(Trap::Interrupted),
        "{text}"
    );
    host.calls
}

#[test]
fn loops_recursion_bulk_work_and_calls_to_the_host_all_end() {
    stopped("(func $s (loop (br 0))) (start $s)");
    // A tree of calls 60 deep.
    stopped(
        "(func $f (param i32)
            (if (local.get 0) (then
                (call $f (i32.sub (local.get 0) (i32.const 1)))
                (call $f (i32.sub (local.get 0) (i32.const 1))))))
        (func $s i32.const 60 call $f) (start $s)",
    );
    stopped(
        "(memory 4096) (func $s (loop
            (memory.fill (i32.const 0) (i32.const 1) (i32.const 0x10000000)) (br 0))) (start $s)",
    );
    stopped(
        "(table 1000000 externref) (func $s (loop
            (table.fill (i32.const 0) (ref.null extern) (i32.const 1000000)) (br 0))) (start $s)",
    );
    // Objects that are garbage at once.
    stopped(
        "(type $a (array (mut i8))) (func $s (loop
            (drop (array.new_default $a (i32.const 0x100000))) (br 0))) (start $s)",
    );
    // An exception that is thrown and caught again.
    stopped("(tag $t) (func $s (loop $l (try_table (catch $t $l) (throw $t)))) (start $s)");
    let calls = stopped(
        r#"(type (func)) (import "m" "f" (func $f (type 0)))
        (func $s (loop (call $f) (br 0))) (start $s)"#,
    );
    assert!((1000..3000).contains(&calls), "{calls}");
}
