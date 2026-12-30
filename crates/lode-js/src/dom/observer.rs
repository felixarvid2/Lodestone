//! DOM §4.3. The host owns the registrations and their pinned targets.
//! Records are queued at mutation time, before the next Promise reaction
//! can be enqueued. No document or registration is borrowed across script.
use boa_engine::context::RealmHandle;
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsSymbol, JsValue, NativeFunction,
    job::{Job, PromiseJob},
    js_string,
    object::{ConstructorBuilder, builtins::JsArray},
    property::Attribute,
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Mutation, NodeId, Observation};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use super::{
    MAX_ATTR_NAME_BYTES, Native, Shared, collections, illegal, interfaces, string_or_null,
    this_wrapper, type_error, wrap, wrap_opt,
};

const MAX_TARGETS: usize = 4096;
/// An observer from the head of a page sees all of it being parsed.
const MAX_RECORDS: usize = 65_536;
const MAX_BYTES: usize = 64 << 20;
/// Deliveries of one checkpoint: observers that change what they observe go on for ever.
const MAX_ROUNDS: usize = 1024;
const MAX_FILTER: usize = 64;

#[derive(JsData, Trace, Finalize)]
struct Observer {
    callback: JsObject,
    creation_index: u64,
    /// The location in effect at construction: the callback's origin when its code has none
    /// (see `crate::origin`).
    #[unsafe_ignore_trace]
    registered: Option<crate::event_loop::ScriptLocation>,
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

mod targets;
use targets::Registration;
pub(super) use targets::adopted;

struct Active {
    object: JsObject,
    pending: bool,
    targets: Vec<Registration>,
    records: Vec<JsValue>,
    bytes: usize,
}

pub(super) struct State {
    realm: RealmHandle,
    proto: JsObject,
    active: RefCell<Vec<Active>>,
    documents: RefCell<Vec<Rc<Shared>>>,
    next_index: Cell<u64>,
    scheduled: Cell<bool>,
    remaining: Cell<usize>,
}

/// See [`Shared::observed`].
pub(super) type Watchers = RefCell<Vec<Weak<State>>>;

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
    let registered = crate::origin::registration(ctx);
    let state = state(ctx)?;
    let creation_index = state.next_index.get();
    state.next_index.set(creation_index + 1);
    Ok(JsObject::from_proto_and_data(
        proto,
        Observer {
            callback,
            creation_index,
            registered,
        },
    )
    .into())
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
    this_wrapper(target)?;
    let options = Options::parse(args.get(1).ok_or_else(illegal)?, ctx)?;
    // Options may have run arbitrary getters with the previous registrations.
    harvest(ctx)?;
    let state = state(ctx)?;
    let mut active = state.active.borrow_mut();
    let reg = Registration::new(target, options)?;
    if let Some(old) = active
        .iter_mut()
        .find(|a| a.object == object)
        .and_then(|a| a.targets.iter_mut().find(|t| t.matches(&reg)))
    {
        *old = reg;
    } else {
        if active.iter().map(|a| a.targets.len()).sum::<usize>() >= MAX_TARGETS {
            return Err(reg.quota_error());
        }
        if let Some(a) = active.iter_mut().find(|a| a.object == object) {
            a.targets.push(reg);
        } else {
            active.push(Active {
                object,
                pending: false,
                targets: vec![reg],
                records: Vec::new(),
                bytes: 0,
            });
        }
    }
    state.refresh(&active)?;
    Ok(JsValue::undefined())
}

fn disconnect(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = observer(this)?;
    harvest(ctx)?;
    let state = state(ctx)?;
    let mut active = state.active.borrow_mut();
    if let Some(i) = active.iter().position(|a| a.object == object) {
        active.remove(i);
        state.refresh(&active)?;
    }
    Ok(JsValue::undefined())
}

fn take(state: &State, object: &JsObject, on_turn: Option<&mut bool>) -> Vec<JsValue> {
    let mut active = state.active.borrow_mut();
    if let Some(a) = active.iter_mut().find(|a| &a.object == object) {
        // takeRecords() only drains records. Transient registrations last
        // until this observer's turn, even when its queue is empty.
        if let Some(refresh) = on_turn {
            for reg in &mut a.targets {
                *refresh |= reg.has_transients();
                reg.clear_transients();
            }
        }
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
    Ok(JsArray::from_iter(take(&state, &object, None), ctx).into())
}

/// The attributes of `MutationRecord`.
const MEMBERS: [&str; 9] = [
    "type",
    "target",
    "addedNodes",
    "removedNodes",
    "previousSibling",
    "nextSibling",
    "attributeName",
    "attributeNamespace",
    "oldValue",
];

/// What a `MutationRecord` keeps: the values of [`MEMBERS`].
#[derive(Trace, Finalize, JsData)]
struct Record([JsValue; MEMBERS.len()]);

fn record_members(b: &mut ConstructorBuilder<'_>) {
    for (i, name) in MEMBERS.into_iter().enumerate() {
        let get = NativeFunction::from_copy_closure(move |this, _, _| {
            let record = this.as_object().ok_or_else(illegal)?;
            let record = record.downcast_ref::<Record>().ok_or_else(illegal)?;
            Ok(record.0[i].clone())
        });
        let get = super::half(b.context(), get, "get", name);
        let flags = Attribute::CONFIGURABLE | Attribute::ENUMERABLE;
        b.accessor(JsString::from(name), Some(get), None, flags);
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
    let old = if old {
        match &r.old_utf16 {
            Some(units) => JsString::from(&units[..]).into(),
            None => string_or_null(r.old_value.clone()),
        }
    } else {
        JsValue::null()
    };
    // In the order of `MEMBERS`.
    let values = [
        JsString::from(kind).into(),
        wrap(doc, r.target())?,
        added,
        removed,
        wrap_opt(doc, r.previous_sibling)?,
        wrap_opt(doc, r.next_sibling)?,
        string_or_null(name),
        string_or_null(r.attribute_namespace.clone()),
        old,
    ];
    Ok(JsObject::from_proto_and_data(proto.clone(), Record(values)).into())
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
    super::shadow::signal(ctx)?;
    super::scripts::run_inserted(ctx)?;
    super::custom::flush(ctx)
}

pub(crate) fn harvest(ctx: &mut Context) -> JsResult<()> {
    let Some(state) = ctx.get_data::<Rc<State>>().cloned() else {
        return Ok(());
    };
    let mut docs = Vec::new();
    for doc in &*state.documents.borrow() {
        if doc.doc()?.has_observations() {
            docs.push(doc.clone());
        }
    }
    // The own document may have observers of other contexts only.
    if let Ok(own) = super::events::shared_of(ctx)
        && !own.observed.borrow().is_empty()
        && !docs.iter().any(|d| Rc::ptr_eq(d, &own))
        && own.doc()?.has_observations()
    {
        docs.push(own);
    }
    for doc in docs {
        let changes = doc.doc_mut()?.take_observations();
        let watchers = doc.observed.borrow().clone();
        for watcher in watchers.iter().filter_map(Weak::upgrade) {
            if ctx.is_realm(&watcher.realm) {
                watcher.record(&doc, &changes, ctx)?;
            } else {
                let realm = watcher.realm.clone();
                ctx.in_realm(&realm, |ctx| watcher.record(&doc, &changes, ctx))
                    .transpose()?;
            }
        }
    }
    Ok(())
}

impl State {
    /// Queues what the context's observers want of `changes`, in the context.
    fn record(&self, doc: &Rc<Shared>, changes: &[Observation], ctx: &mut Context) -> JsResult<()> {
        let state = self;
        let mut active = state.active.borrow_mut();
        let mut count = active.iter().map(|a| a.records.len()).sum::<usize>();
        let mut bytes = active.iter().map(|a| a.bytes).sum::<usize>();
        {
            for r in changes {
                for a in &mut *active {
                    // A subtree and its child may both be registered. Queue one
                    // record per observer, with oldValue if any match needs it.
                    let mut interested = false;
                    let mut old = false;
                    for reg in &mut a.targets {
                        if let Some(want) = reg.interested(doc, r, &mut a.pending) {
                            interested = true;
                            old |= want;
                        }
                    }
                    if !interested || count >= MAX_RECORDS {
                        continue;
                    }
                    let cost = match &r.mutation {
                        Mutation::Attribute { name, .. } => {
                            name.len() + r.attribute_namespace.as_ref().map_or(0, String::len)
                        }
                        Mutation::Children { added, removed, .. } => {
                            (added.len() + removed.len()) * size_of::<NodeId>()
                        }
                        _ => 0,
                    } + if old {
                        r.old_utf16.as_ref().map_or_else(
                            || r.old_value.as_ref().map_or(0, String::len),
                            |u| u.len() * 2,
                        )
                    } else {
                        0
                    };
                    if bytes + cost > MAX_BYTES {
                        continue;
                    }
                    let item = record(ctx, &state.proto, doc, r, old)?;
                    a.pending = true;
                    a.records.push(item);
                    a.bytes += cost;
                    bytes += cost;
                    count += 1;
                }
            }
        }
        if active.iter().any(|a| a.pending) && !state.scheduled.replace(true) {
            ctx.enqueue_job(Job::PromiseJob(PromiseJob::new(notify)));
        }
        Ok(())
    }
}

fn notify(ctx: &mut Context) -> JsResult<JsValue> {
    let state = state(ctx)?;
    state.scheduled.set(false);
    // DOM §4.3 snapshots the observer list in creation order, but takes
    // each observer's records only when that observer's turn arrives.
    let mut pending = Vec::new();
    for a in &mut *state.active.borrow_mut() {
        if std::mem::take(&mut a.pending) {
            let o = a.object.downcast_ref::<Observer>().ok_or_else(illegal)?;
            pending.push((o.creation_index, a.object.clone()));
        }
    }
    pending.sort_by_key(|(index, _)| *index);
    // Standalone realms have no EventLoop microtask budget.
    let Some(left) = state.remaining.get().checked_sub(1) else {
        for a in &mut *state.active.borrow_mut() {
            a.records.clear();
            a.bytes = 0;
            for reg in &mut a.targets {
                reg.clear_transients();
            }
        }
        state.refresh(&state.active.borrow())?;
        return Err(type_error("MutationObserver delivery limit exceeded"));
    };
    state.remaining.set(left);
    // Each callback runs under the origin of its code; the job ends under the location of the
    // first error, which the checkpoint reports it with.
    let base = crate::origin::current(ctx);
    let mut first_error = None;
    let mut refresh = false;
    for (_, object) in pending {
        let records = take(&state, &object, Some(&mut refresh));
        if records.is_empty() {
            continue;
        }
        let (callback, registered) = {
            let o = object.downcast_ref::<Observer>().ok_or_else(illegal)?;
            (o.callback.clone(), o.registered.clone())
        };
        let location = crate::origin::resolve(ctx, &callback, registered);
        crate::origin::set_current(ctx, location.clone());
        let receiver = JsValue::from(object);
        let args = [JsArray::from_iter(records, ctx).into(), receiver.clone()];
        if let Err(e) = callback.call(&receiver, &args, ctx) {
            first_error.get_or_insert((e, location));
        }
        crate::origin::set_current(ctx, base.clone());
    }
    if refresh {
        state.refresh(&state.active.borrow())?;
    }
    match first_error {
        Some((e, location)) => {
            crate::origin::set_current(ctx, location);
            Err(e)
        }
        None => Ok(JsValue::undefined()),
    }
}

pub(crate) fn checkpoint(ctx: &mut Context) -> JsResult<()> {
    if let Some(state) = ctx.get_data::<Rc<State>>() {
        state.remaining.set(MAX_ROUNDS);
    }
    super::shadow::signal(ctx)?;
    harvest(ctx)?;
    // What the script changed in other documents.
    super::windows::names::in_others(ctx, |ctx, _| {
        super::shadow::signal(ctx)?;
        harvest(ctx)
    })
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let proto = interfaces::define(ctx, "MutationRecord", None, record_members)?.proto;
    ctx.insert_data(Rc::new(State {
        realm: ctx.realm_handle(),
        proto,
        active: RefCell::default(),
        documents: RefCell::default(),
        next_index: Cell::new(0),
        scheduled: Cell::new(false),
        remaining: Cell::new(MAX_ROUNDS),
    }));
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    b.name("MutationObserver").length(1);
    for (name, len, f) in [
        ("observe", 2, observe as Native),
        ("disconnect", 0, disconnect),
        ("takeRecords", 0, take_records),
    ] {
        super::shown_method(&mut b, NativeFunction::from_fn_ptr(f), name, len);
    }
    let ctor = b.build().constructor();
    ctx.register_global_property(
        js_string!("MutationObserver"),
        ctor,
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )
}
