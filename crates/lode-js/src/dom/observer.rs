//! DOM §4.3. The host owns the registrations and their pinned targets.
//! Records are queued at mutation time, before the next Promise reaction
//! can be enqueued. No document or registration is borrowed across script.
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsSymbol, JsValue, NativeFunction,
    job::{Job, PromiseJob},
    js_string,
    object::{ConstructorBuilder, ObjectInitializer, builtins::JsArray},
    property::Attribute,
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Mutation, NodeId, Observation};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

use super::{
    MAX_ATTR_NAME_BYTES, Native, Shared, collections, illegal, interfaces, string_or_null,
    this_wrapper, type_error, wrap, wrap_opt,
};

const MAX_TARGETS: usize = 256;
const MAX_RECORDS: usize = 1024;
const MAX_BYTES: usize = 2 << 20;
const MAX_FILTER: usize = 64;

#[derive(JsData, Trace, Finalize)]
struct Observer {
    callback: JsObject,
}

struct Options {
    attributes: bool,
    character: bool,
    children: bool,
    subtree: bool,
    old_attribute: bool,
    old_character: bool,
    filter: Option<Vec<String>>,
}

struct Registration {
    shared: Rc<Shared>,
    node: NodeId,
    _pin: JsValue,
    options: Options,
    // Removed subtrees continue to be observed until the notification job.
    removed: HashSet<NodeId>,
}

struct Active {
    object: JsObject,
    targets: Vec<Registration>,
    records: Vec<JsValue>,
    bytes: usize,
}

struct State {
    proto: JsObject,
    active: RefCell<Vec<Active>>,
    // In order of the first matching change, which can differ from registration order.
    pending: RefCell<Vec<JsObject>>,
    scheduled: Cell<bool>,
    remaining: Cell<usize>,
}

fn state(ctx: &Context) -> JsResult<Rc<State>> {
    ctx.get_data::<Rc<State>>().cloned().ok_or_else(illegal)
}

fn observer(this: &JsValue) -> JsResult<JsObject> {
    this.as_object()
        .filter(|o| o.is::<Observer>())
        .ok_or_else(illegal)
}

fn construct(target: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let proto = target
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let callback = args
        .first()
        .and_then(JsValue::as_callable)
        .ok_or_else(|| type_error("Expected a MutationObserver callback"))?;
    Ok(JsObject::from_proto_and_data(proto, Observer { callback }).into())
}

fn attribute_filter(value: JsValue, ctx: &mut Context) -> JsResult<Option<Vec<String>>> {
    if value.is_undefined() {
        return Ok(None);
    }
    let invalid = || type_error("Expected an iterable attributeFilter");
    let iterable = value.as_object().ok_or_else(invalid)?;
    let iterator = iterable
        .get(JsSymbol::iterator(), ctx)?
        .as_callable()
        .ok_or_else(invalid)?
        .call(&value, &[], ctx)?;
    let next = iterator
        .as_object()
        .ok_or_else(invalid)?
        .get(js_string!("next"), ctx)?
        .as_callable()
        .ok_or_else(invalid)?;
    let mut names = Vec::new();
    loop {
        let step = next
            .call(&iterator, &[], ctx)?
            .as_object()
            .ok_or_else(invalid)?;
        if step.get(js_string!("done"), ctx)?.to_boolean() {
            break;
        }
        let name = step.get(js_string!("value"), ctx)?.to_string(ctx)?;
        if names.len() >= MAX_FILTER || name.len() > MAX_ATTR_NAME_BYTES {
            return Err(type_error("attributeFilter exceeds its limit"));
        }
        names.push(name.to_std_string_lossy());
    }
    Ok(Some(names))
}

impl Options {
    fn parse(value: &JsValue, ctx: &mut Context) -> JsResult<Self> {
        let opts = value
            .as_object()
            .ok_or_else(|| type_error("Expected observer options"))?;
        let filter = attribute_filter(opts.get(js_string!("attributeFilter"), ctx)?, ctx)?;
        let old_attr = opts.get(js_string!("attributeOldValue"), ctx)?;
        let attr = opts.get(js_string!("attributes"), ctx)?;
        let character = opts.get(js_string!("characterData"), ctx)?;
        let old_data = opts.get(js_string!("characterDataOldValue"), ctx)?;
        let children = opts.get(js_string!("childList"), ctx)?.to_boolean();
        let subtree = opts.get(js_string!("subtree"), ctx)?.to_boolean();
        let attributes = attr.to_boolean()
            || attr.is_undefined() && (!old_attr.is_undefined() || filter.is_some());
        let character =
            character.to_boolean() || character.is_undefined() && !old_data.is_undefined();
        let old_attribute = old_attr.to_boolean();
        let old_character = old_data.to_boolean();
        if !(attributes || children || character)
            || !attributes && (old_attribute || filter.is_some())
            || !character && old_character
        {
            return Err(type_error("Invalid MutationObserver options"));
        }
        Ok(Self {
            attributes,
            character,
            children,
            subtree,
            old_attribute,
            old_character,
            filter,
        })
    }
}

fn observe(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = observer(this)?;
    let target = args.first().ok_or_else(illegal)?;
    let (node, shared) = this_wrapper(target)?;
    let options = Options::parse(args.get(1).ok_or_else(illegal)?, ctx)?;
    // Options may have run arbitrary getters with the previous registrations.
    harvest(ctx)?;
    let state = state(ctx)?;
    let mut active = state.active.borrow_mut();
    let reg = Registration {
        shared: shared.clone(),
        node,
        _pin: target.clone(),
        options,
        removed: HashSet::new(),
    };
    if let Some(old) = active
        .iter_mut()
        .find(|a| a.object == object)
        .and_then(|a| {
            a.targets
                .iter_mut()
                .find(|t| t.node == node && Rc::ptr_eq(&t.shared, &shared))
        })
    {
        *old = reg;
    } else {
        if active.iter().map(|a| a.targets.len()).sum::<usize>() >= MAX_TARGETS {
            return Err(shared.exc("QuotaExceededError", "Too many MutationObserver targets"));
        }
        shared.doc_mut()?.set_observing(true);
        if let Some(a) = active.iter_mut().find(|a| a.object == object) {
            a.targets.push(reg);
        } else {
            active.push(Active {
                object,
                targets: vec![reg],
                records: Vec::new(),
                bytes: 0,
            });
        }
    }
    Ok(JsValue::undefined())
}

fn disconnect(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = observer(this)?;
    harvest(ctx)?;
    let state = state(ctx)?;
    let mut active = state.active.borrow_mut();
    state.pending.borrow_mut().retain(|o| o != &object);
    if let Some(i) = active.iter().position(|a| a.object == object) {
        for target in active.remove(i).targets {
            if !active
                .iter()
                .flat_map(|a| &a.targets)
                .any(|t| Rc::ptr_eq(&t.shared, &target.shared))
            {
                target.shared.doc_mut()?.set_observing(false);
            }
        }
    }
    Ok(JsValue::undefined())
}

fn take(state: &State, object: &JsObject) -> Vec<JsValue> {
    let mut active = state.active.borrow_mut();
    if let Some(a) = active.iter_mut().find(|a| &a.object == object) {
        a.bytes = 0;
        std::mem::take(&mut a.records)
    } else {
        Vec::new()
    }
}

fn take_records(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = observer(this)?;
    harvest(ctx)?;
    let state = state(ctx)?;
    Ok(JsArray::from_iter(take(&state, &object), ctx).into())
}

impl Registration {
    /// Return whether this registration asks for the old value, or None
    /// if it does not observe this change.
    fn interested(&mut self, r: &Observation) -> Option<bool> {
        let opt = &self.options;
        let transient = || {
            !self.removed.is_empty()
                && (self.removed.contains(&r.target())
                    || r.ancestors.iter().any(|a| self.removed.contains(a)))
        };
        if self.node != r.target()
            && !(opt.subtree && (r.ancestors.contains(&self.node) || transient()))
        {
            return None;
        }
        match &r.mutation {
            Mutation::Attribute { name, .. }
                if opt.attributes && opt.filter.as_ref().is_none_or(|f| f.contains(name)) =>
            {
                Some(opt.old_attribute)
            }
            Mutation::Text { .. } if opt.character => Some(opt.old_character),
            Mutation::Children { removed, .. } => {
                if opt.subtree {
                    self.removed
                        .extend(removed.iter().take(MAX_RECORDS - self.removed.len()));
                }
                opt.children.then_some(false)
            }
            _ => None,
        }
    }
}

fn record(
    ctx: &mut Context,
    proto: &JsObject,
    doc: &Rc<Shared>,
    r: &Observation,
    old: bool,
) -> JsResult<JsValue> {
    let (kind, name, added, removed) = match &r.mutation {
        Mutation::Attribute { name, .. } => ("attributes", Some(name.clone()), vec![], vec![]),
        Mutation::Text { .. } => ("characterData", None, vec![], vec![]),
        Mutation::Children { added, removed, .. } => {
            ("childList", None, added.clone(), removed.clone())
        }
        _ => return Err(illegal()),
    };
    let added = collections::new_static_list(ctx, doc, added)?;
    let removed = collections::new_static_list(ctx, doc, removed)?;
    let attr = Attribute::ENUMERABLE;
    let item = ObjectInitializer::new(ctx)
        .property(js_string!("type"), JsString::from(kind), attr)
        .property(js_string!("target"), wrap(doc, r.target())?, attr)
        .property(js_string!("attributeName"), string_or_null(name), attr)
        .property(js_string!("attributeNamespace"), JsValue::null(), attr)
        .property(
            js_string!("oldValue"),
            if old {
                string_or_null(r.old_value.clone())
            } else {
                JsValue::null()
            },
            attr,
        )
        .property(
            js_string!("previousSibling"),
            wrap_opt(doc, r.previous_sibling)?,
            attr,
        )
        .property(
            js_string!("nextSibling"),
            wrap_opt(doc, r.next_sibling)?,
            attr,
        )
        .property(js_string!("addedNodes"), added, attr)
        .property(js_string!("removedNodes"), removed, attr)
        .build();
    item.set_prototype(Some(proto.clone()));
    Ok(item.into())
}

/// Called after a native DOM operation has dropped its document borrow.
pub(super) fn native(f: Native) -> NativeFunction {
    NativeFunction::from_copy_closure(move |this, args, ctx| {
        let result = f(this, args, ctx);
        after_mutation(ctx)?;
        result
    })
}

/// Lazy native hooks that write the DOM must also finish the mutation
/// before returning to script, in the same order as `native`.
pub(super) fn after_mutation(ctx: &mut Context) -> JsResult<()> {
    harvest(ctx)?;
    super::custom::flush(ctx)
}

pub(crate) fn harvest(ctx: &mut Context) -> JsResult<()> {
    let Some(state) = ctx.get_data::<Rc<State>>().cloned() else {
        return Ok(());
    };
    let mut active = state.active.borrow_mut();
    let mut docs = Vec::new();
    for reg in active.iter().flat_map(|a| &a.targets) {
        if reg.shared.doc()?.has_observations() && !docs.iter().any(|d| Rc::ptr_eq(d, &reg.shared))
        {
            docs.push(reg.shared.clone());
        }
    }
    if docs.is_empty() {
        return Ok(());
    }
    let mut count = active.iter().map(|a| a.records.len()).sum::<usize>();
    let mut bytes = active.iter().map(|a| a.bytes).sum::<usize>();
    for doc in docs {
        let changes = doc.doc_mut()?.take_observations();
        for r in &changes {
            for a in &mut *active {
                // A subtree and its child may both be registered. Queue one
                // record per observer, with oldValue if any match needs it.
                let mut interested = false;
                let mut old = false;
                for reg in &mut a.targets {
                    if Rc::ptr_eq(&reg.shared, &doc)
                        && let Some(want) = reg.interested(r)
                    {
                        interested = true;
                        old |= want;
                    }
                }
                if !interested || count >= MAX_RECORDS {
                    continue;
                }
                let cost = match &r.mutation {
                    Mutation::Attribute { name, .. } => name.len(),
                    Mutation::Children { added, removed, .. } => {
                        (added.len() + removed.len()) * size_of::<NodeId>()
                    }
                    _ => 0,
                } + if old {
                    r.old_value.as_ref().map_or(0, String::len)
                } else {
                    0
                };
                if bytes + cost > MAX_BYTES {
                    continue;
                }
                let item = record(ctx, &state.proto, &doc, r, old)?;
                if a.records.is_empty() && !state.pending.borrow().contains(&a.object) {
                    state.pending.borrow_mut().push(a.object.clone());
                }
                a.records.push(item);
                a.bytes += cost;
                bytes += cost;
                count += 1;
            }
        }
    }
    let pending = count != 0
        || active
            .iter()
            .flat_map(|a| &a.targets)
            .any(|t| !t.removed.is_empty());
    if pending && !state.scheduled.replace(true) {
        ctx.enqueue_job(Job::PromiseJob(PromiseJob::new(notify)));
    }
    Ok(())
}

fn notify(ctx: &mut Context) -> JsResult<JsValue> {
    let state = state(ctx)?;
    state.scheduled.set(false);
    let pending = state.pending.take();
    // Standalone realms have no EventLoop microtask budget.
    let Some(left) = state.remaining.get().checked_sub(1) else {
        for a in &mut *state.active.borrow_mut() {
            a.records.clear();
            a.bytes = 0;
            for t in &mut a.targets {
                t.removed.clear()
            }
        }
        return Err(type_error("MutationObserver delivery limit exceeded"));
    };
    state.remaining.set(left);
    for a in &mut *state.active.borrow_mut() {
        for t in &mut a.targets {
            t.removed.clear();
        }
    }
    let mut first_error = None;
    for object in pending {
        let records = take(&state, &object);
        if records.is_empty() {
            continue;
        }
        let callback = object
            .downcast_ref::<Observer>()
            .ok_or_else(illegal)?
            .callback
            .clone();
        let receiver = JsValue::from(object);
        let args = [JsArray::from_iter(records, ctx).into(), receiver.clone()];
        if let Err(e) = callback.call(&receiver, &args, ctx) {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(JsValue::undefined()), Err)
}

pub(crate) fn checkpoint(ctx: &mut Context) -> JsResult<()> {
    if let Some(state) = ctx.get_data::<Rc<State>>() {
        state.remaining.set(MAX_RECORDS);
    }
    harvest(ctx)
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let proto = interfaces::define(ctx, "MutationRecord", None, |_| {})?.proto;
    ctx.insert_data(Rc::new(State {
        proto,
        active: RefCell::default(),
        pending: RefCell::default(),
        scheduled: Cell::new(false),
        remaining: Cell::new(MAX_RECORDS),
    }));
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    b.name("MutationObserver").length(1);
    for (name, len, f) in [
        ("observe", 2, observe as Native),
        ("disconnect", 0, disconnect),
        ("takeRecords", 0, take_records),
    ] {
        b.method(NativeFunction::from_fn_ptr(f), JsString::from(name), len);
    }
    let ctor = b.build().constructor();
    ctx.register_global_property(
        js_string!("MutationObserver"),
        ctor,
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )
}
