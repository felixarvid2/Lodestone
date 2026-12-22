//! A panic that page script can ask for, for the tests of the host's panic containment
//! (`ScriptHost::guarded` in `lodestone`: a panic under a document's context ends scripting for
//! that document only).
//!
//! No web page can reach this in a shipped build, for two separate reasons:
//!
//! - it is compiled only with the `test-panic` feature, which is off by default and which only
//!   `lodestone`'s *dev*-dependencies turn on (so tests, never a normal build of the library or
//!   an application);
//! - even then the global exists only in contexts made on a thread that called [`arm`], which is
//!   a Rust call that script cannot make. Other tests of the same binary see no new global.

use std::cell::Cell;

use boa_engine::{Context, JsResult, JsValue, NativeFunction, js_string};

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

/// Contexts made on this thread from now on have the global `__lodePanic()`, which panics.
pub fn arm() {
    ARMED.with(|armed| armed.set(true));
}

pub(crate) fn install(ctx: &mut Context) -> JsResult<()> {
    if ARMED.with(Cell::get) {
        ctx.register_global_builtin_callable(
            js_string!("__lodePanic"),
            0,
            NativeFunction::from_fn_ptr(panic_now),
        )?;
    }
    Ok(())
}

fn panic_now(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    panic!("__lodePanic was called (a test's panic)")
}
