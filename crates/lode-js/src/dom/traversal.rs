//! Same-object collection accessors and the read-only attribute map.
use boa_engine::{Context, JsResult, Script, Source};

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    Script::parse(Source::from_bytes(include_str!("traversal.js")), None, ctx)?.evaluate(ctx)?;
    Ok(())
}
