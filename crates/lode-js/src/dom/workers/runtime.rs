//! One isolated executor for each admitted classic worker. Cancellation wakes
//! the waiter immediately. The owning thread drops Boa before returning its slot.
use super::*;
use crate::{EventLoop, Limits, LoopLimits};
use boa_engine::{NativeFunction, js_string};
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Worker {
    pipe: Arc<Pipe>,
    current: RefCell<Option<Packet>>,
}

fn post(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let pipe = ctx.get_data::<Worker>().ok_or_else(illegal)?.pipe.clone();
    let list = args.get(1).cloned().unwrap_or_default();
    pipe.post(true, args.first().ok_or_else(illegal)?, &list, ctx)?;
    Ok(JsValue::undefined())
}

fn close(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    ctx.get_data::<Worker>()
        .ok_or_else(illegal)?
        .pipe
        .stop(false);
    Ok(JsValue::undefined())
}

fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let packet = ctx
        .get_data::<Worker>()
        .ok_or_else(illegal)?
        .current
        .borrow_mut()
        .take();
    let Some(p) = packet else {
        return Ok(JsValue::undefined());
    };
    Ok(JsArray::from_iter([p.data.as_ref().ok_or_else(illegal)?.read(ctx)?], ctx).into())
}

pub(super) fn launch(pipe: Arc<Pipe>, slot: Slot, source: Source, parent: Limits) {
    let owner = pipe.clone();
    let spawned = std::thread::Builder::new()
        .name("lode-dedicated".into())
        .stack_size(64 << 20)
        .spawn(move || guarded(&pipe, slot, || run(&pipe, &source, parent)));
    if spawned.is_err() {
        owner.finish(true)
    }
}

fn guarded(pipe: &Pipe, slot: Slot, task: impl FnOnce() -> bool) {
    let ok = catch_unwind(AssertUnwindSafe(task)).unwrap_or(false);
    drop(slot);
    pipe.finish(!ok);
}

fn run(pipe: &Arc<Pipe>, source: &Source, parent: Limits) -> bool {
    let d = Limits::default();
    let second = Duration::from_secs(1);
    let limits = Limits {
        max_source_bytes: parent.max_source_bytes.min(d.max_source_bytes),
        max_nesting: parent.max_nesting.min(d.max_nesting),
        max_operator_run: parent.max_operator_run.min(d.max_operator_run),
        loop_iteration_limit: parent.loop_iteration_limit.min(d.loop_iteration_limit),
        recursion_limit: parent.recursion_limit.min(d.recursion_limit),
        native_recursion_limit: parent.native_recursion_limit.min(d.native_recursion_limit),
        stack_size_limit: parent.stack_size_limit.min(d.stack_size_limit),
        deadline: Some(parent.deadline.unwrap_or(second).min(second)),
        budget: parent.budget.min(d.budget),
    };
    if source.text.len() > limits.max_source_bytes || pipe.cancelled() {
        return false;
    }
    let mut el = EventLoop::new(limits, LoopLimits::default());
    let ctx = &mut el.js_mut().ctx;
    ctx.insert_data(Worker {
        pipe: pipe.clone(),
        current: RefCell::default(),
    });
    for (name, f) in [
        (js_string!("__post"), post as super::super::Native),
        (js_string!("__close"), close),
        (js_string!("__take"), take),
    ] {
        if ctx
            .register_global_builtin_callable(name, 1, NativeFunction::from_fn_ptr(f))
            .is_err()
        {
            return false;
        }
    }
    if ctx
        .register_global_property(
            js_string!("origin"),
            boa_engine::JsString::from(source.origin.as_str()),
            boa_engine::property::Attribute::ENUMERABLE,
        )
        .is_err()
    {
        return false;
    }
    if lazy::capture(ctx, include_str!("global.js")).is_err() {
        return false;
    }
    el.js_mut().set_eval_allowed(source.eval);
    let turn = |el: &mut EventLoop, script: &str| {
        !pipe.cancelled()
            && el.run_script_now(script).is_ok_and(|r| r.result.is_ok())
            && !el.is_poisoned()
    };
    if !turn(&mut el, &source.text) {
        return false;
    }
    while let Some(p) = pipe.receive() {
        let Some(worker) = el.js().ctx.get_data::<Worker>() else {
            return false;
        };
        worker.current.replace(Some(p));
        if !turn(&mut el, "__lodeWorkerTurn()") {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executor_panic_is_terminal_and_releases_capacity() {
        let budget = Budget::default();
        let pipe = Pipe::new(budget.clone(), Arc::new(|| {}));
        let _other: Vec<_> = (1..MAX_WORKERS)
            .map(|_| budget.reserve().unwrap())
            .collect();
        guarded(&pipe, budget.reserve().unwrap(), || panic!("worker fault"));
        assert!(matches!(pipe.take(1), Some(Delivery::End(1, true))));
        assert!(budget.reserve().is_some());
    }

    #[test]
    fn a_tighter_creator_deadline_ends_the_turn() {
        let limits = Limits {
            deadline: Some(Duration::ZERO),
            budget: 1,
            ..Default::default()
        };
        let program = Source {
            text: "for(let i=0;i<10000;i++); close()".into(),
            origin: "https://a.test".into(),
            eval: false,
        };
        let pipe = Arc::new(Pipe::new(Budget::default(), Arc::new(|| {})));
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                assert!(!run(&pipe, &program, limits));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
