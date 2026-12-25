//! `document.fragmentDirective`: the sign that links to text (`#:~:text=`) work. The engine
//! takes the directive off the URL before script sees it, see
//! [`super::navigation::take_fragment_directive`].

use super::lazy;
use boa_engine::{Context, JsResult};

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("text_directive.js"),
    hooks: &[],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &super::Protos) -> JsResult<()> {
    let g = ctx.global_object();
    lazy.defer(
        ctx,
        &BINDING,
        &[
            (
                &p.document,
                "fragmentDirective",
                lazy::READ_ONLY | lazy::ENUMERABLE,
            ),
            (&g, "FragmentDirective", lazy::HIDDEN),
        ],
    )?;
    Ok(())
}
