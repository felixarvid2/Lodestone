//! Lazy installation of trusted bindings.
//!
//! Parsing and compiling the bindings' JavaScript is most of what a script context costs to start
//! (see "Context startup with the DOM bindings" in `docs/design/JS_GATE.md`), and every frame has
//! its own context. A binding registered here is not evaluated when the document is attached:
//! each property it would define on a shared object (a global, an interface prototype) gets a
//! placeholder accessor instead, at the same point of the install sequence, so the property
//! exists, has its final enumerability (given with each property) and keeps its place in the
//! property order. The first get
//! or set of any of them parses and evaluates the binding and defines all of its properties, then
//! forwards the access.
//!
//! Invariants:
//!
//! - **No page code runs during an install.** A lazy binding reads nothing page-mutable while it
//!   installs: every built-in it uses then comes from the primordials record (`primordials.js`),
//!   which is captured per context before any page script and is frozen, prototype-less and only
//!   ever passed as an argument. Descriptors are copied into prototype-less objects before they
//!   are defined, and loops at install time index own elements instead of iterating. The page may
//!   have replaced `Function.prototype.call`, `WeakMap.prototype.set`, `Symbol.iterator` or put
//!   accessors on `Object.prototype`; none of them is called (`tests/lazy_bindings.rs`).
//! - **Same result as an eager install.** The definitions are collected first and applied with
//!   complete descriptors, so the attributes are the eager ones. A placeholder the page deleted or
//!   replaced before the install keeps the page's choice; one it made non-configurable (by
//!   freezing or sealing the prototype) stays and serves the binding's definition. The surfaces
//!   are checked against an eager install by a test ([`set_eager_bindings`]). The differences
//!   that stay: before its first use a lazy property reads as an accessor in
//!   `Object.getOwnPropertyDescriptor`, and a page that redefines it with a partial descriptor
//!   (`{writable: false}`) turns it into a data property holding `undefined`.
//! - **All or nothing.** Nothing shared changes until the binding has run to its end, so an install
//!   that throws (a recursion or stack limit hit in the page's deep call) leaves the placeholders
//!   and runs again on the next access.
//! - **Per context.** Each context parses its own copy; no `JsObject`, `JsValue` or `Gc` crosses
//!   contexts. The install runs as host code (a native that parses the trusted source), so the
//!   page's CSP for `eval` does not apply to it, as it does not to an eager install.
use std::cell::Cell;

use boa_engine::{
    Context, JsArgs, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source,
    object::builtins::JsArray,
};

use super::{Native, illegal};

/// A binding that can be installed lazily: its source is a function expression taking the
/// primordials record, the `expose` callback and then `hooks` (as native functions).
pub(super) struct Binding {
    pub source: &'static str,
    pub hooks: &'static [Native],
}

/// Every lazy binding, by id.
static BINDINGS: &[&Binding] = &[&super::canvas::BINDING, &super::sheets::BINDING];

thread_local! {
    static EAGER: Cell<bool> = const { Cell::new(false) };
}

/// Install lazy bindings of contexts created on this thread eagerly (`true`) or lazily (`false`,
/// the default). For the tests that compare the two.
#[doc(hidden)]
pub fn set_eager_bindings(eager: bool) {
    EAGER.with(|e| e.set(eager));
}

/// The context's `defer` function (`lazy.js`) and primordials record.
pub(super) struct Lazy {
    defer: JsObject,
}

impl Lazy {
    /// Captures the primordials. Must run before any page script.
    pub(super) fn new(ctx: &mut Context) -> JsResult<Self> {
        let record = Script::parse(
            Source::from_bytes(include_str!("primordials.js")),
            None,
            ctx,
        )?
        .evaluate(ctx)?;
        let maker =
            Script::parse(Source::from_bytes(include_str!("lazy.js")), None, ctx)?.evaluate(ctx)?;
        let run = NativeFunction::from_fn_ptr(run).to_js_function(ctx.realm());
        let defer = maker
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &[record, run.into()], ctx)?
            .as_object()
            .ok_or_else(illegal)?
            .clone();
        Ok(Self { defer })
    }

    /// Registers `binding` with the properties it defines on shared objects, in the order it
    /// defines them, each with whether the binding makes it enumerable.
    pub(super) fn defer(
        &self,
        ctx: &mut Context,
        binding: &'static Binding,
        surface: &[(&JsObject, &str, bool)],
    ) -> JsResult<()> {
        let id = BINDINGS
            .iter()
            .position(|b| std::ptr::eq(*b, binding))
            .ok_or_else(illegal)?;
        let targets = JsArray::from_iter(surface.iter().map(|(t, ..)| (*t).clone().into()), ctx);
        let keys = JsArray::from_iter(
            surface.iter().map(|(_, k, _)| JsString::from(*k).into()),
            ctx,
        );
        let enumerable = JsArray::from_iter(surface.iter().map(|(.., e)| (*e).into()), ctx);
        let eager = EAGER.with(Cell::get);
        self.defer.call(
            &JsValue::undefined(),
            &[
                (id as u32).into(),
                targets.into(),
                keys.into(),
                enumerable.into(),
                eager.into(),
            ],
            ctx,
        )?;
        Ok(())
    }
}

/// `run(id, primordials, expose)`: evaluates binding `id` and calls it.
fn run(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = args.get_or_undefined(0).as_number().ok_or_else(illegal)?;
    let binding = BINDINGS.get(id as usize).ok_or_else(illegal)?;
    let factory = Script::parse(Source::from_bytes(binding.source), None, ctx)?.evaluate(ctx)?;
    let mut call = vec![
        args.get_or_undefined(1).clone(),
        args.get_or_undefined(2).clone(),
    ];
    for &hook in binding.hooks {
        call.push(
            NativeFunction::from_fn_ptr(hook)
                .to_js_function(ctx.realm())
                .into(),
        );
    }
    factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &call, ctx)
}
