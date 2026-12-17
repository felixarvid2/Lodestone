//! A JavaScript frame under every host entry into the engine.
//!
//! Boa 0.22 leaves values on its VM stack when an uncaught exception unwinds from a function
//! frame into the frame the host entered through (a script, a module or a function the host
//! called): `handle_throw` pops the callee frame, finds no handler in the entry frame (flagged
//! "exit early") and returns the error without truncating the stack. The callee's `this`,
//! function, arguments and registers stay on the stack, and every later frame starts above them,
//! so nothing truncates them again. Each such throw makes the stack grow for the life of the
//! context: a node wrapper passed as an argument stays pinned forever, and enough uncaught
//! errors exhaust [`crate::Limits::stack_size_limit`] for every later call.
//!
//! A function frame that **returns** truncates the stack to its own frame pointer, which drops
//! everything a nested evaluation left above it. So the host does not enter the engine
//! directly: it calls a private JS function whose body calls a native function, and that native
//! runs the real work (the script evaluation under its deadline, the promise jobs, a module).
//! The native always returns normally and hands the real result over on the Rust side, so the
//! base frame returns and the stack is restored, whatever the work threw. Global declarations
//! are unchanged because the script itself is still evaluated as a classic script.
//!
//! Two frames (the base function and the host call into it) count towards Boa's recursion
//! limit; [`DEPTH`] is added to the configured limit so scripts keep the depth they had.
//!
//! Boa describes an `Error` object by the position of the outermost frame on its call stack,
//! which is now the base frame. Its source has the path [`PATH`] and its native function that
//! name, and [`clean`] takes both out of error text again: the description gets the position of the outermost frame
//! that remains (the script, as before), and the backtrace loses the base frame's line.
//! Page script reads the same backtrace through `Error.prototype.stack`; [`filter_stack`] wraps
//! Boa's getter so that the base frame's two lines are not part of it either, and shows script
//! paths as [`crate::origin::clean`] does for the host (muted frames without their position).
//!
//! If the work abandoned frames (a deadline dropped the evaluation future), the native returns a
//! non-catchable error instead, so Boa unwinds straight to the host and never resumes the
//! abandoned bytecode. [`BaseFrame::run`] then sets the poison flag it is handed itself, so no
//! caller can leave a context with abandoned frames usable.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use boa_engine::error::RuntimeLimitError;
use boa_engine::object::{FunctionObjectBuilder, JsObject};
use boa_engine::property::PropertyDescriptor;
use boa_engine::{
    Context, JsNativeError, JsResult, JsString, JsValue, NativeFunction, Script, Source, js_string,
};
use boa_gc::{Finalize, Trace};

/// Frames the base frame adds to Boa's recursion count: the base function's frame and the
/// host call into it.
pub(crate) const DEPTH: usize = 2;

/// The source path of the base frame, as Boa prints it in positions (`(PATH:1:43)`), and the
/// name of the native function it calls.
pub(crate) const PATH: &str = "lodestone:base-frame";

/// Whether a frame's source path is the base frame's own source. Compared as a string: script
/// URLs are source paths too, and `Path` equality would take `lodestone:base-frame/` for it.
pub(crate) fn is_base(path: &boa_engine::vm::SourcePath) -> bool {
    matches!(path, boa_engine::vm::SourcePath::Path(p) if p.to_str() == Some(PATH))
}

type Job = Box<dyn FnOnce(&mut Context)>;

/// The pending job, shared by the host and the native function, and whether the last job left
/// abandoned frames above the base frame.
#[derive(Clone, Default, Trace, Finalize)]
struct Slot {
    #[unsafe_ignore_trace]
    job: Rc<RefCell<Option<Job>>>,
    #[unsafe_ignore_trace]
    abandoned: Rc<Cell<bool>>,
}

/// The private base function and its job slot. Nothing about it is reachable from page script.
pub(crate) struct BaseFrame {
    base: JsObject,
    slot: Slot,
}

impl BaseFrame {
    pub(crate) fn install(ctx: &mut Context) -> JsResult<Self> {
        let slot = Slot::default();
        let run = FunctionObjectBuilder::new(
            ctx.realm(),
            NativeFunction::from_copy_closure_with_captures(run_pending, slot.clone()),
        )
        .name(js_string!(PATH))
        .build();
        let maker = Script::parse(
            Source::from_bytes(b"(function (run) { return function () { run(); }; })")
                .with_path(Path::new(PATH)),
            None,
            ctx,
        )?
        .evaluate(ctx)?;
        let maker = maker
            .as_callable()
            .ok_or_else(|| JsNativeError::typ().with_message("base frame maker"))?;
        let base = maker
            .call(&JsValue::undefined(), &[run.into()], ctx)?
            .as_object()
            .ok_or_else(|| JsNativeError::typ().with_message("base frame"))?
            .clone();
        Ok(Self { base, slot })
    }

    /// Runs `job` on top of the base frame and returns its result. `Err` only when the job could
    /// not start (a limit tripped on the way in). When the job abandoned frames (a deadline
    /// dropped an evaluation), `poisoned` is set: those frames are stale, and the context must
    /// not run script again. The result is still the job's, which says why.
    pub(crate) fn run<R: 'static>(
        &self,
        ctx: &mut Context,
        poisoned: &mut bool,
        job: impl FnOnce(&mut Context) -> R + 'static,
    ) -> JsResult<R> {
        let out: Rc<RefCell<Option<R>>> = Rc::new(RefCell::new(None));
        let into = out.clone();
        let previous = self.slot.job.replace(Some(Box::new(move |ctx| {
            let r = job(ctx);
            *into.borrow_mut() = Some(r);
        })));
        let called = self.base.call(&JsValue::undefined(), &[], ctx);
        // Not run when a limit stopped the call before the native.
        self.slot.job.replace(previous);
        if self.slot.abandoned.replace(false) {
            debug_assert!(called.is_err(), "abandoned frames unwind with an error");
            *poisoned = true;
        }
        let result = out.borrow_mut().take();
        match (result, called) {
            (Some(r), _) => Ok(r),
            (None, Err(e)) => Err(e),
            // The body (`run()`) cannot return without running the job.
            (None, Ok(_)) => Err(JsNativeError::error()
                .with_message("the base frame did not run its job")
                .into()),
        }
    }
}

fn run_pending(_: &JsValue, _: &[JsValue], slot: &Slot, ctx: &mut Context) -> JsResult<JsValue> {
    let Some(job) = slot.job.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let depth = ctx.stack_trace().count();
    job(ctx);
    if ctx.stack_trace().count() != depth {
        // Abandoned frames sit above the base frame: returning normally would resume them on
        // Boa's synchronous path, without a deadline. A non-catchable error unwinds to the host,
        // and the host poisons the context.
        slot.abandoned.set(true);
        return Err(RuntimeLimitError::StackSize.into());
    }
    Ok(JsValue::undefined())
}

/// Replaces the getter of `Error.prototype.stack` with one that calls Boa's own, drops the base
/// frame's lines from the end of its text and shows the script paths in it as
/// [`crate::origin::clean`] does. Install it on a fresh realm, before anything can capture the
/// original: Boa's getter is reachable only from this one. The property keeps its attributes
/// and setter, and the getter its name and length; nothing else about `stack` changes.
pub(crate) fn filter_stack(ctx: &mut Context) -> JsResult<()> {
    let proto = ctx.intrinsics().constructors().error().prototype();
    let descriptor = Script::parse(
        Source::from_bytes(b"Object.getOwnPropertyDescriptor(Error.prototype, 'stack')"),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let descriptor = descriptor
        .as_object()
        .ok_or_else(|| JsNativeError::typ().with_message("Error.prototype.stack"))?;
    let original = descriptor
        .get(js_string!("get"), ctx)?
        .as_object()
        .filter(JsObject::is_callable)
        .ok_or_else(|| JsNativeError::typ().with_message("Error.prototype.stack getter"))?;
    let setter = descriptor.get(js_string!("set"), ctx)?;
    let getter = FunctionObjectBuilder::new(
        ctx.realm(),
        NativeFunction::from_copy_closure_with_captures(
            |this, _, original: &JsObject, ctx| {
                let stack = original.call(this, &[], ctx)?;
                // Boa builds the text as a Rust string (names already escaped), so converting it
                // back loses nothing.
                let Some(text) = stack.as_string().map(|t| t.to_std_string_escaped()) else {
                    return Ok(stack);
                };
                let kept = text.len() - base_suffix(&text);
                let shown = crate::origin::clean(text[..kept].to_owned());
                Ok(JsValue::from(JsString::from(shown.as_str())))
            },
            original,
        ),
    )
    .name(js_string!("get stack"))
    .length(0)
    .build();
    proto.define_property_or_throw(
        js_string!("stack"),
        PropertyDescriptor::builder()
            .get(getter)
            .set(setter)
            .enumerable(false)
            .configurable(true),
        ctx,
    )?;
    Ok(())
}

/// The length of the base frame's lines at the end of `stack` text (0 when there are none). Boa
/// writes one `    at ...` line per frame, innermost first, each ending in a newline, so the
/// base frame (the outermost frame) is at the end: its native and then its function. Only lines
/// exactly as Boa writes them for the base frame count; a page function whose name contains the
/// path keeps its line.
fn base_suffix(text: &str) -> usize {
    let native = format!("    at {PATH} (native)");
    let body = format!("    at <main> ({PATH}:");
    let is_base = |line: &str| {
        line == native
            || line
                .strip_prefix(&body)
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|pos| pos.split_once(':'))
                .is_some_and(|(l, c)| {
                    !l.is_empty()
                        && !c.is_empty()
                        && l.bytes().chain(c.bytes()).all(|b| b.is_ascii_digit())
                })
    };
    text.split_inclusive('\n')
        .rev()
        .take_while(|line| is_base(line.strip_suffix('\n').unwrap_or(line)))
        .map(str::len)
        .sum()
}

/// Takes the base frame out of an error text as Boa writes it (a description, then one
/// `    at ...` line per frame, innermost first). The description's position, which Boa takes
/// from the outermost frame, becomes that of the outermost remaining frame, or goes when there
/// is none (a value described without its backtrace).
pub(crate) fn clean(text: String) -> String {
    let marker = format!(" ({PATH}:");
    if !text.contains(&marker) {
        return text;
    }
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default();
    let rest: Vec<&str> = lines
        .filter(|l| !(l.trim_start().starts_with("at ") && l.contains(PATH)))
        .collect();
    let mut out = match first.rfind(&marker) {
        Some(at) if first.ends_with(')') => {
            let mut head = first[..at].to_owned();
            // `    at <name> (<position>)`: the outermost remaining frame's position.
            if let Some(outer) = rest.last().and_then(|l| l.find(" (").map(|i| &l[i..])) {
                head.push_str(outer);
            }
            head
        }
        _ => first.to_owned(),
    };
    for l in rest {
        out.push('\n');
        out.push_str(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{base_suffix, clean};

    #[test]
    fn only_the_base_frame_lines_at_the_end_of_a_stack_are_cut() {
        let kept = "    at f (unknown at :1:20)\n    at <main> (unknown at :1:5)\n";
        let text = format!(
            "{kept}    at lodestone:base-frame (native)\n    \
             at <main> (lodestone:base-frame:1:43)\n"
        );
        assert_eq!(&text[..text.len() - base_suffix(&text)], kept);
        // Lines that only contain the path are a page's own.
        let named = "    at lodestone:base-frame (native) (unknown at :1:9)\n    \
                     at <main> (lodestone:base-frame:1:43) (unknown at :1:1)\n";
        assert_eq!(base_suffix(named), 0);
        assert_eq!(base_suffix(kept), 0);
        assert_eq!(base_suffix(""), 0);
    }

    #[test]
    fn clean_moves_the_description_position_to_the_outermost_remaining_frame() {
        let text = "Error: x (lodestone:base-frame:1:43)\n    at f (unknown at :1:20)\n    \
                    at <main> (unknown at :1:5)\n    at lodestone:base-frame (native)\n    \
                    at <main> (lodestone:base-frame:1:43)";
        assert_eq!(
            clean(text.into()),
            "Error: x (unknown at :1:5)\n    at f (unknown at :1:20)\n    at <main> (unknown at :1:5)"
        );
        assert_eq!(
            clean("Error: y (lodestone:base-frame:1:43)".into()),
            "Error: y"
        );
        assert_eq!(
            clean("Error: z (unknown at :1:2)".into()),
            "Error: z (unknown at :1:2)"
        );
    }
}
