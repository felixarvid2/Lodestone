//! The names of the windows for the documents of one [`Agent`](crate::Agent): HTML's
//! `WindowProxy`.
//!
//! What script holds of another window is a *name*. It is the same object for as long as the
//! window is there, and stands for what the window shows now:
//!
//! - the global object of the document, if that document is of this agent. Then everything of it
//!   can be used, as if it were the page's own;
//! - otherwise the stub of the script that asks (see the [parent module](super)), with the members
//!   that a cross-origin window has.
//!
//! Which of the two is looked up at each access. A script that keeps a frame's window while the
//! frame goes to another site has a cross-origin window from then on; the objects it took out
//! before still belong to the old document. Only a context of the agent can put its global object
//! behind a name ([`JsContext::join_windows`](crate::JsContext::join_windows)), and the host puts
//! only documents of one origin in an agent.
//!
//! The scripts of a frame have the name of their own window for `window`, `self` and `this`, so
//! that `iframe.contentWindow === event.source` and `parent.frames[0] === window` hold. The page
//! at the top has its global object itself: its window shows no other document while the agent
//! lives.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use boa_engine::context::RealmHandle;
use boa_engine::property::PropertyKey;
use boa_engine::traps::{Answer, HostTraps, Target};
use boa_engine::{Context, JsObject, JsResult, JsValue};

use super::{MAX_STUBS, WindowId, WindowsHost, events, host_of, stub_of};
use crate::dom::Shared;

/// The windows that the contexts of an agent have met.
#[derive(Default)]
pub(crate) struct WindowNames {
    /// The agent's first context, which lives as long as the engine. The names are made in it:
    /// what is made in another goes with that one's document.
    first: OnceCell<RealmHandle>,
    slots: RefCell<HashMap<WindowId, Rc<Slot>>>,
}

#[derive(Default)]
struct Slot {
    name: OnceCell<JsObject>,
    shown: RefCell<Option<Shown>>,
}

/// A document of the agent, as what a window shows.
#[derive(Clone)]
struct Shown {
    host: Rc<dyn WindowsHost>,
    global: JsObject,
    realm: RealmHandle,
    shared: Weak<Shared>,
    /// It is the page's: the global object itself is what script gets.
    top: bool,
}

/// The slot of a context's own window, in its data.
struct Own(Rc<Slot>);

impl Slot {
    /// The document of the agent that the window shows now.
    fn shown(&self) -> Option<Shown> {
        let shown = self.shown.borrow().clone()?;
        shown.host.is_current().then_some(shown)
    }
}

struct Name {
    id: WindowId,
    slot: Rc<Slot>,
}

impl HostTraps for Name {
    fn get(&self, _: &Target, _: &PropertyKey, _: &mut Context) -> JsResult<Answer> {
        Ok(Answer::Value(JsValue::undefined()))
    }

    fn is_name(&self) -> bool {
        true
    }

    fn stands_for(&self, ctx: &mut Context) -> JsResult<Option<JsObject>> {
        if let Some(shown) = self.slot.shown() {
            return Ok(Some(shown.global));
        }
        let s = events::shared_of(ctx)?;
        fill_window(&s, self.id, ctx)?;
        if let Some(shown) = self.slot.shown() {
            return Ok(Some(shown.global));
        }
        stub_of(&s, self.id, ctx).map(Some)
    }
}

pub(super) fn names(ctx: &Context) -> Option<Rc<WindowNames>> {
    ctx.get_data::<Rc<WindowNames>>().cloned()
}

impl WindowNames {
    /// Makes the names those of `ctx`'s agent. The first context has to be the first.
    pub(crate) fn enter(self: &Rc<Self>, ctx: &mut Context) {
        self.first.get_or_init(|| ctx.realm_handle());
        ctx.insert_data(self.clone());
    }

    fn slot(&self, id: WindowId) -> Rc<Slot> {
        let mut slots = self.slots.borrow_mut();
        if slots.len() >= MAX_STUBS && !slots.contains_key(&id) {
            // No id is used again, so nobody asks for a closed window.
            slots.retain(|&id, slot| {
                let shown = slot.shown.borrow();
                shown.as_ref().is_some_and(|s| !s.host.closed(id))
            });
        }
        slots.entry(id).or_default().clone()
    }

    /// What script gets for the window `id`.
    pub(super) fn window(&self, id: WindowId, ctx: &mut Context) -> JsResult<JsObject> {
        let slot = self.slot(id);
        if let Some(shown) = slot.shown()
            && shown.top
        {
            return Ok(shown.global);
        }
        if let Some(name) = slot.name.get() {
            return Ok(name.clone());
        }
        let first = self.first.get().cloned();
        let traps = Rc::new(Name {
            id,
            slot: slot.clone(),
        });
        let made = first.and_then(|first| {
            ctx.in_realm(&first, |ctx| {
                let handler = ctx.host_handler(traps)?;
                ctx.host_proxy(&JsObject::with_null_proto(), &handler)
            })
        });
        let name = made.unwrap_or_else(|| Err(crate::dom::illegal()))?;
        Ok(slot.name.get_or_init(|| name).clone())
    }

    /// The bindings of the document that the window `id` shows, if it is of the agent.
    pub(super) fn document(&self, id: WindowId) -> Option<Rc<Shared>> {
        let slot = self.slots.borrow().get(&id).cloned()?;
        slot.shown()?.shared.upgrade()
    }

    /// Those of the window that `object` is, or is the name of.
    fn of_object(&self, object: &JsObject) -> Option<Rc<Shared>> {
        let slots = self.slots.borrow();
        slots.values().find_map(|slot| {
            let shown = slot.shown()?;
            let named = slot.name.get().is_some_and(|name| name == object);
            (named || &shown.global == object)
                .then(|| shown.shared.upgrade())
                .flatten()
        })
    }

    /// The other contexts whose documents are shown.
    fn others(&self, ctx: &Context) -> Vec<(RealmHandle, Rc<Shared>)> {
        let slots = self.slots.borrow();
        let shown = slots.values().filter_map(|slot| slot.shown());
        shown
            .filter(|shown| !ctx.is_realm(&shown.realm))
            .filter_map(|shown| Some((shown.realm.clone(), shown.shared.upgrade()?)))
            .collect()
    }
}

/// The bindings of the other window that `object` is.
pub(in crate::dom) fn other_window(object: &JsObject, ctx: &Context) -> Option<Rc<Shared>> {
    names(ctx)?.of_object(object)
}

/// Runs `f` in each of the agent's other contexts that has a document.
pub(crate) fn in_others(
    ctx: &mut Context,
    mut f: impl FnMut(&mut Context, &Rc<Shared>) -> JsResult<()>,
) -> JsResult<()> {
    let Some(names) = names(ctx) else {
        return Ok(());
    };
    for (realm, shared) in names.others(ctx) {
        ctx.in_realm(&realm, |ctx| f(ctx, &shared)).transpose()?;
    }
    Ok(())
}

/// `window` in this context: the name of its window, or its global object.
pub(crate) fn window(ctx: &Context) -> JsObject {
    let own = ctx.get_data::<Own>();
    let name = own.and_then(|own| own.0.name.get().cloned());
    name.unwrap_or_else(|| ctx.global_object())
}

/// Scripts have the name for `this` and `globalThis` from now on. The bindings, which compare
/// objects with the global object, are installed before.
pub(super) fn installed(ctx: &mut Context) -> JsResult<()> {
    let window = window(ctx);
    if window != ctx.global_object() {
        ctx.set_global_this(&window)?;
    }
    Ok(())
}

/// The context has its document: from now on others reach that too.
pub(crate) fn attached(ctx: &Context, shared: &Rc<Shared>) {
    if let Some(own) = ctx.get_data::<Own>()
        && let Some(shown) = &mut *own.0.shown.borrow_mut()
    {
        shown.shared = Rc::downgrade(shared);
    }
}

/// See [`JsContext::join_windows`](crate::JsContext::join_windows).
pub(crate) fn join(ctx: &mut Context, host: Rc<dyn WindowsHost>) -> JsResult<()> {
    let Some(names) = names(ctx) else {
        return Ok(());
    };
    let id = host.own();
    let top = host.parent_of(id).is_none();
    let slot = names.slot(id);
    *slot.shown.borrow_mut() = Some(Shown {
        host,
        global: ctx.global_object(),
        realm: ctx.realm_handle(),
        shared: Weak::new(),
        top,
    });
    ctx.insert_data(Own(slot));
    if !top {
        names.window(id, ctx)?;
    }
    Ok(())
}

/// Has the host make the document that the frame `iframe` of the document of `s` shows before
/// anything is loaded in it, if scripts are to reach that and it is not there: a script can use
/// it right after it inserted the frame.
pub(super) fn fill(s: &Shared, iframe: lode_dom::NodeId, ctx: &mut Context) -> JsResult<()> {
    let Some(host) = host_of(s).filter(|_| names(ctx).is_some()) else {
        return Ok(());
    };
    let make = host.blank_frame(iframe, &*s.doc()?);
    if let Some(make) = make {
        make(&mut crate::Entry(ctx.reborrow()));
    }
    Ok(())
}

/// [`fill`] for the frame whose window is `id`.
fn fill_window(s: &Shared, id: WindowId, ctx: &mut Context) -> JsResult<()> {
    let parent = host_of(s).and_then(|host| names(ctx)?.document(host.parent_of(id)?));
    let Some(parent) = parent else {
        return Ok(());
    };
    match host_of(&parent).and_then(|host| host.frame_of(id)) {
        Some(iframe) if super::connected(&parent, iframe)? => fill(&parent, iframe, ctx),
        _ => Ok(()),
    }
}

/// The document shown by the frame whose window is `window`, if it is of this agent and the
/// window still shows it.
pub(super) fn content_shared(
    s: &Shared,
    window: Option<WindowId>,
    ctx: &Context,
) -> Option<Rc<Shared>> {
    // A document that was moved out of the window is not its document.
    window
        .filter(|_| host_of(s).is_some_and(|host| host.is_current()))
        .and_then(|id| names(ctx)?.document(id))
}

/// `HTMLIFrameElement.contentDocument` of the frame whose window is `id`.
pub(super) fn content_document(
    s: &Shared,
    window: Option<WindowId>,
    ctx: &Context,
) -> JsResult<JsValue> {
    match content_shared(s, window, ctx) {
        Some(shared) => {
            let root = shared.doc()?.root();
            crate::dom::wrap(&shared, root)
        }
        None => Ok(JsValue::null()),
    }
}

/// `window.frameElement`.
pub(in crate::dom) fn frame_element(s: &Shared, ctx: &mut Context) -> JsResult<JsValue> {
    let element = host_of(s).and_then(|host| {
        let parent = host.parent_of(host.own())?;
        Some((names(ctx)?.document(parent)?, host.frame_element()?))
    });
    match element {
        Some((parent, element)) if parent.doc()?.get(element).is_some() => {
            crate::dom::wrap(&parent, element)
        }
        _ => Ok(JsValue::null()),
    }
}

/// `window.closed`: the frame is gone. The host hears of one that a script took out only after
/// that script.
pub(in crate::dom) fn closed(s: &Shared, ctx: &Context) -> bool {
    let Some(host) = host_of(s) else {
        return false;
    };
    let id = host.own();
    let taken_out = || {
        let parent = names(ctx)?.document(host.parent_of(id)?)?;
        super::connected(&parent, host.frame_element()?)
            .ok()
            .map(|connected| !connected)
    };
    host.closed(id) || taken_out().unwrap_or(false)
}
