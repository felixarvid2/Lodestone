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
//!   replaced before the install keeps the page's choice. Saved getters and setters for actual
//!   accessors serve their original descriptor, including when a page changes only the other
//!   accessor before the install. A placeholder the page made non-configurable (by
//!   freezing or sealing the prototype) stays and serves the binding's definition. The surfaces
//!   are checked against an eager install by a test ([`set_eager_bindings`]). The differences
//!   that stay: before its first use a lazy property reads as an accessor in
//!   `Object.getOwnPropertyDescriptor`, and a page that redefines it with a partial descriptor
//!   (`{writable: false}`) turns it into a data property holding `undefined`; a method on a
//!   prototype (`METHOD`) holds a stand-in function until the first call; and the properties on
//!   the global object and on the object whose placeholder was used first stay accessors
//!   (serving the definitions) until the microtask checkpoint after that script.
//! - **Boa's inline caches stay valid.** Boa records, after a get, the shape the object then has
//!   together with the slot it found the property in before the get, and on a prototype it keys
//!   the entry on the receiver's shape. So an install never changes the layout of the object
//!   whose placeholder is being read or of the global object (those are redefined from a promise
//!   job), and a placeholder off the global object never changes from accessor to data property.
//!   Not covered: an object whose prototype is the global object (see `docs/design/JS_GATE.md`).
//! - **All or nothing.** Nothing shared changes until the binding has run to its end, so an install
//!   that throws (a recursion or stack limit hit in the page's deep call) leaves the placeholders
//!   and runs again on the next access.
//! - **Per context.** Each context parses its own copy; no `JsObject`, `JsValue` or `Gc` crosses
//!   contexts. The install runs as host code (a native that parses the trusted source), so the
//!   page's CSP for `eval` does not apply to it, as it does not to an eager install.
use std::cell::Cell;

use boa_engine::{
    Context, JsArgs, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source,
    job::{Job, PromiseJob},
    object::builtins::JsArray,
};

use super::{Native, illegal};

/// A binding that can be installed lazily: its source is a function expression taking the
/// primordials record, the `expose` callback, the value given to [`Lazy::defer_with`] (if any)
/// and then `hooks` (as native functions). What it returns is what the `ensure` function that
/// [`Lazy::defer`] returns gives to trusted code.
pub(super) struct Binding {
    pub source: &'static str,
    pub hooks: &'static [Native],
}

/// Every lazy binding, by id.
static BINDINGS: &[&Binding] = &[
    &super::matrix::BINDING,
    &super::canvas::BINDING,
    &super::sheets::BINDING,
    &super::motion::BINDING,
    &super::storage::indexed::BINDING,
    &super::web::SUBTLE,
    &super::web::STREAMS,
    &super::web::PATTERN,
    &super::web::intl::BINDING,
    &super::geometry::VIEW,
    &super::geometry::LAYOUT_OBSERVERS,
    &super::idle::BINDING,
    &super::fonts::BINDING,
    &super::traversal::ATTRIBUTES,
    &super::xpath::BINDING,
    &super::platform::ITERATORS,
    &super::platform::RANGES,
    &super::platform::READER,
    &super::permissions::BINDING,
    &super::timeline::BINDING,
    &super::reflection::BINDING,
    &super::forms::BINDING,
    &super::tables::BINDING,
    &super::elements::BINDING,
    &super::image::IMAGES,
    &super::image::PLAYBACK,
    &super::custom::VALIDATION,
    &super::custom::BINDING,
    &super::aria::BINDING,
    &super::markup::xml::BINDING,
    &super::layers::BINDING,
    &super::legacy::BINDING,
    &super::navigation::BINDING,
    &super::reporting::BINDING,
    &super::touch::BINDING,
    &super::capture::BINDING,
    &super::interaction::EDITOR,
    &super::interaction::TRANSFER,
    &super::devices::PICKER,
    &super::devices::SECURE,
    &super::fetch::TASKS,
    &super::fetch::API,
    &super::fetch::XHR,
    &super::fetch::EVENT_SOURCE,
    &super::fetch::WEB_SOCKET,
    &super::workers::BINDING,
    &super::media::MEDIA,
    &super::extras::TRACKS,
    &super::extras::PERIPHERALS,
    &super::inline_style::TYPED,
    &super::extras::TRUSTED,
    &super::extras::POLICY,
    &super::extras::SANITIZER,
];

thread_local! {
    static EAGER: Cell<bool> = const { Cell::new(false) };
}

/// Install lazy bindings of contexts created on this thread eagerly (`true`) or lazily (`false`,
/// the default). For the tests that compare the two.
#[doc(hidden)]
pub fn set_eager_bindings(eager: bool) {
    EAGER.with(|e| e.set(eager));
}

/// A property the binding defines non-enumerable (a class, a method, or an accessor or data
/// property it defines so).
pub(super) const HIDDEN: u8 = 0;
/// A property the binding defines enumerable.
pub(super) const ENUMERABLE: u8 = 1;
/// A non-writable, non-enumerable data property (`indexedDB`). Its placeholder has no setter, so
/// an assignment before the first use fails as it would on the eager property (a `TypeError` in
/// strict mode) and does not install the binding.
pub(super) const READ_ONLY: u8 = 2;
/// A non-enumerable method on an object other than the global (an interface prototype). Its
/// placeholder is a data property holding a stand-in function that installs the binding when
/// called and forwards the call; the install then puts the real function in its place. The
/// property never changes kind, which Boa's inline caches need on prototypes (see `lazy.js`).
pub(super) const METHOD: u8 = 4;
/// A permanent read-only accessor. Its placeholder keeps serving the
/// original descriptor after install, as for a frozen target.
pub(super) const PERMANENT: u8 = 8 | READ_ONLY;
/// With another: the object is one of the language's prototypes, whose members are not enumerable
/// as an interface's are.
pub(super) const LANGUAGE: u8 = 16;

/// The context's `defer` function (`lazy.js`) and primordials record, kept in the context's data
/// from [`Lazy::install`] on.
#[derive(Clone)]
pub(super) struct Lazy {
    defer: JsObject,
    record: JsObject,
}

impl Lazy {
    /// Captures the primordials of the language and of the Web globals made before it
    /// (`primordials.js`). Must run before any page script: it runs when the context is made.
    pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
        let record = super::platform::factory(
            ctx,
            include_str!("primordials.js"),
            &[Context::unrecorded_regexp_exec],
        )?;
        let maker =
            Script::parse(Source::from_bytes(include_str!("lazy.js")), None, ctx)?.evaluate(ctx)?;
        let run = NativeFunction::from_fn_ptr(run).to_js_function(ctx.realm());
        let later = NativeFunction::from_fn_ptr(later).to_js_function(ctx.realm());
        let defer = maker
            .as_callable()
            .ok_or_else(illegal)?
            .call(
                &JsValue::undefined(),
                &[record.clone(), run.into(), later.into()],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)?
            .clone();
        let record = record.as_object().ok_or_else(illegal)?.clone();
        ctx.insert_data(Self { defer, record });
        Ok(())
    }

    /// Extends the record with the DOM's prototypes and constructors (`primordials_dom.js`): a new
    /// frozen record holding the values of the first and the DOM's, for the bindings deferred
    /// from here on. Must run before any page script, once the DOM interfaces exist: it runs
    /// when the document is attached, as the eager installs do. The language built-ins are
    /// copied from the first record, not read again.
    pub(super) fn extend_with_dom(
        ctx: &mut Context,
        matrix: JsObject,
        rule_style: JsValue,
    ) -> JsResult<Self> {
        let lazy = Self::of(ctx)?;
        let extend = Script::parse(
            Source::from_bytes(include_str!("primordials_dom.js")),
            None,
            ctx,
        )?
        .evaluate(ctx)?;
        let record = extend
            .as_callable()
            .ok_or_else(illegal)?
            .call(
                &JsValue::undefined(),
                &[lazy.record.into(), matrix.into(), rule_style],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)?
            .clone();
        let lazy = Self {
            defer: lazy.defer,
            record,
        };
        ctx.insert_data(lazy.clone());
        Ok(lazy)
    }

    /// The context's installer.
    pub(super) fn of(ctx: &Context) -> JsResult<Self> {
        ctx.get_data::<Self>().cloned().ok_or_else(illegal)
    }

    /// Registers `binding` with the properties it defines on shared objects, in the order it
    /// defines them, each with how the binding defines it ([`HIDDEN`], [`ENUMERABLE`],
    /// [`READ_ONLY`]). Returns the binding's `ensure` function: trusted code calls it to install
    /// the binding (if it is not yet) and get what the binding returned, without reading the
    /// properties the page can change.
    pub(super) fn defer(
        &self,
        ctx: &mut Context,
        binding: &'static Binding,
        surface: &[(&JsObject, &str, u8)],
    ) -> JsResult<JsObject> {
        self.defer_with(ctx, binding, surface, None)
    }

    /// [`Self::defer`], handing `extra` to the binding when it installs: values that trusted code
    /// captured before any page script (see [`capture`]).
    pub(super) fn defer_with(
        &self,
        ctx: &mut Context,
        binding: &'static Binding,
        surface: &[(&JsObject, &str, u8)],
        extra: Option<JsValue>,
    ) -> JsResult<JsObject> {
        let id = BINDINGS
            .iter()
            .position(|b| std::ptr::eq(*b, binding))
            .ok_or_else(illegal)?;
        let targets = JsArray::from_iter(surface.iter().map(|(t, ..)| (*t).clone().into()), ctx);
        let keys = JsArray::from_iter(
            surface.iter().map(|(_, k, _)| JsString::from(*k).into()),
            ctx,
        );
        let flags = JsArray::from_iter(surface.iter().map(|(.., f)| u32::from(*f).into()), ctx);
        let eager = EAGER.with(Cell::get);
        let has_extra = extra.is_some();
        self.defer
            .call(
                &JsValue::undefined(),
                &[
                    (id as u32).into(),
                    targets.into(),
                    keys.into(),
                    flags.into(),
                    eager.into(),
                    self.record.clone().into(),
                    has_extra.into(),
                    extra.unwrap_or_default(),
                ],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)
    }
}

/// Route a zero-argument host notification to the binding's original driver.
/// The host checks for pending work before calling. The driver also checks its
/// native delivery gate: calling the permanent property from script grants nothing.
pub(super) fn delivery(ctx: &mut Context, name: &'static str, ensure: JsObject) -> JsResult<()> {
    let run = capture(
        ctx,
        "(function(ensure){return function(){return ensure()()}})",
    )?
    .as_callable()
    .ok_or_else(illegal)?
    .call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    ctx.register_global_property(
        JsString::from(name),
        run,
        boa_engine::property::Attribute::empty(),
    )
}

/// Evaluates `source`, a small trusted script, typically one whose value is a record of the values a
/// lazy binding needs at install beyond the primordials. Run it at the point of the install sequence where the
/// binding used to be evaluated (before any page script): the values are then the ones an eager
/// install would have read. The script should return a frozen object without prototype.
pub(super) fn capture(ctx: &mut Context, source: &'static str) -> JsResult<JsValue> {
    Script::parse(Source::from_bytes(source), None, ctx)?.evaluate(ctx)
}

/// `later(f)`: calls `f` from a promise job.
pub(super) fn later(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let f = args
        .get_or_undefined(0)
        .as_callable()
        .ok_or_else(illegal)?
        .clone();
    ctx.enqueue_job(Job::PromiseJob(PromiseJob::new(move |ctx| {
        f.call(&JsValue::undefined(), &[], ctx)
    })));
    Ok(JsValue::undefined())
}

/// `run(id, primordials, expose, hasExtra, extra)`: evaluates binding `id` and calls it.
fn run(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = args.get_or_undefined(0).as_number().ok_or_else(illegal)?;
    let binding = BINDINGS.get(id as usize).ok_or_else(illegal)?;
    let factory = Script::parse(Source::from_bytes(binding.source), None, ctx)?.evaluate(ctx)?;
    let mut call = vec![
        args.get_or_undefined(1).clone(),
        args.get_or_undefined(2).clone(),
    ];
    if args.get_or_undefined(3).to_boolean() {
        call.push(args.get_or_undefined(4).clone());
    }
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
