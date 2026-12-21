//! `sort` and `toSorted` of arrays and typed arrays with a comparator, without a panic.
//!
//! Boa 0.22 sorts with Rust's slice sort, which panics when the comparator is no total order:
//! `a.sort(() => Math.random() - 0.5)` or a comparator that returns a boolean, both common on
//! the web. The host catches the panic, but scripting then ends for the page. `sort.js` sorts
//! with a stable merge sort whenever there is a comparator, and leaves the default order to the
//! built-in (a total order). The replacements are native functions that call it, so they keep
//! the built-ins' name, length and `toString`.

use std::path::Path;

use boa_engine::object::FunctionObjectBuilder;
use boa_engine::property::PropertyDescriptor;
use boa_engine::{
    Context, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source,
};

const PATH: &str = "lodestone:sort";

/// Replaces the four methods on a fresh context, before any page script runs.
pub(crate) fn install(ctx: &mut Context) -> JsResult<()> {
    let array = ctx.intrinsics().constructors().array().prototype();
    let typed = ctx.intrinsics().constructors().typed_array().prototype();
    let maker = Script::parse(
        Source::from_bytes(include_str!("sort.js")).with_path(Path::new(PATH)),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let maker = maker
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("sort maker"))?;
    let made = maker.call(&JsValue::undefined(), &[], ctx)?;
    let made = made
        .as_object()
        .ok_or_else(|| JsNativeError::typ().with_message("sort methods"))?;
    for (target, name, key) in [
        (&array, "sort", "sort"),
        (&array, "toSorted", "toSorted"),
        (&typed, "sort", "typedSort"),
        (&typed, "toSorted", "typedToSorted"),
    ] {
        let imp = made
            .get(JsString::from(key), ctx)?
            .as_object()
            .ok_or_else(|| JsNativeError::typ().with_message("sort method"))?
            .clone();
        let function = FunctionObjectBuilder::new(
            ctx.realm(),
            NativeFunction::from_copy_closure_with_captures(
                |this, args, imp: &JsObject, ctx| imp.call(this, args, ctx),
                imp,
            ),
        )
        .name(JsString::from(name))
        .length(1)
        .build();
        target.define_property_or_throw(
            JsString::from(name),
            PropertyDescriptor::builder()
                .value(function)
                .writable(true)
                .enumerable(false)
                .configurable(true),
            ctx,
        )?;
    }
    Ok(())
}
