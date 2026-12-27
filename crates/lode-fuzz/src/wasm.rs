//! WebAssembly modules: hostile bytes, and valid modules that run.
use std::sync::Arc;

use lode_wasm::{Extern, Host, Module, Store, Trap};
use wasm_smith::Config;

/// Stops a run after a while.
struct Clock(u32);

impl Host for Clock {
    fn call(&mut self, _: &mut Store, _: u32, _: &mut [u64]) -> Result<(), Trap> {
        Ok(())
    }

    fn poll(&mut self) -> bool {
        self.0 += 1;
        self.0 > 4
    }
}

/// The first byte says what the others are: a module, or the choices of a generator of valid ones,
/// and then whether some bytes of its module are damaged.
pub fn fuzz_wasm(data: &[u8]) {
    let Some((&tag, data)) = data.split_first() else {
        return;
    };
    if tag & 3 == 0 {
        return run(data);
    }
    let config = Config {
        // What the engine has not is refused when a module is read.
        relaxed_simd_enabled: true,
        threads_enabled: false,
        tail_call_enabled: true,
        exceptions_enabled: true,
        gc_enabled: true,
        memory64_enabled: true,
        max_memories: 3,
        max_memory64_bytes: 1 << 22,
        custom_page_sizes_enabled: false,
        wide_arithmetic_enabled: false,
        shared_everything_threads_enabled: false,
        export_everything: true,
        max_imports: 0,
        max_memory32_bytes: 1 << 22,
        memory_max_size_required: true,
        max_table_elements: 1000,
        ..Config::default()
    };
    let mut choices = arbitrary::Unstructured::new(data);
    let Ok(module) = wasm_smith::Module::new(config, &mut choices) else {
        return;
    };
    let mut bytes = module.to_bytes();
    if tag & 3 == 1 {
        for damage in data.chunks_exact(5).take(usize::from(tag >> 4) + 1) {
            let at = u32::from_le_bytes([damage[0], damage[1], damage[2], damage[3]]) as usize;
            let len = bytes.len();
            bytes[at % len] = damage[4];
        }
    } else if let Err(error) = Module::new(&bytes) {
        panic!("a valid module is refused: {error}");
    }
    run(&bytes);
}

fn run(bytes: &[u8]) {
    let Ok(module) = Module::new(bytes).map(Arc::new) else {
        return;
    };
    let mut store = Store::new(64 << 20);
    let Ok(instance) = store.instantiate(&module, &[]) else {
        return;
    };
    if let Some(start) = store.start(instance) {
        let _ = store.call(&mut Clock(0), start, &[]);
    }
    for i in 0..module.exports().len().min(32) {
        let Extern::Func(func) = store.export(instance, i) else {
            continue;
        };
        let params = store.func_type(func).params.clone();
        if !params.iter().all(|ty| ty.has_default()) {
            continue;
        }
        for value in [0, 3, u64::MAX] {
            // A reference must be one that the store gave: null here.
            let args: Vec<u64> = params
                .iter()
                .flat_map(|ty| {
                    let value = match ty.name() {
                        "i64" | "f64" | "v128" => value,
                        "i32" | "f32" => value & u64::from(u32::MAX),
                        _ => 0,
                    };
                    vec![value; ty.slots()]
                })
                .collect();
            let _ = store.call(&mut Clock(0), func, &args);
        }
    }
}
