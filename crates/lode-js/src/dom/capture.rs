//! Pointer identities come from host dispatch alone. Pending capture changes
//! are coalesced per pointer and delivered at the task checkpoint.
use super::{
    HostEvent, HostEventKind, HostTarget,
    events::shared_of,
    lazy,
    permissions::{Decision, Request, activate, request},
    this_element, wrap_opt,
};
use boa_engine::{Context, JsResult, JsValue};
use lode_dom::NodeId;
use std::cell::{Cell, RefCell};
#[derive(Default)]
struct Contact {
    id: i32,
    touch: Option<(i32, bool)>,
    pending: Option<NodeId>,
    current: Option<NodeId>,
}
#[derive(Default)]
struct Pointers {
    active: RefCell<Vec<Contact>>,
    lock: Cell<Option<NodeId>>,
    busy: Cell<bool>,
    point: Cell<Option<(f64, f64)>>,
}
fn capture(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let p = ctx.get_data::<Pointers>().ok_or_else(super::illegal)?;
    let op = args[0].as_number().unwrap_or_default() as i32;
    if op == 3 {
        return wrap_opt(&shared_of(ctx)?, p.lock.get());
    }
    if op == 4 {
        if p.lock.take().is_none() {
            return Ok(false.into());
        }
        request(ctx, Request::LeavePointerLock);
        return Ok(true.into());
    }
    let (n, s) = this_element(&args[1])?;
    let connected = {
        let d = s.doc()?;
        d.is_inclusive_ancestor(d.root(), n)
    };
    if op == 5 {
        let ok =
            connected && activate(ctx) && request(ctx, Request::PointerLock) == Decision::Grant;
        if ok {
            for c in p.active.borrow_mut().iter_mut() {
                c.pending = None
            }
            p.lock.set(Some(n));
        }
        return Ok(ok.into());
    }
    let id = args[2].as_number().unwrap_or_default() as i32;
    let mut list = p.active.borrow_mut();
    let Some(c) = list.iter_mut().find(|c| c.id == id) else {
        if op == 2 {
            return Ok(false.into());
        }
        return Err(s.exc("NotFoundError", "Unknown pointer"));
    };
    if op == 0 {
        if !connected || p.lock.get().is_some() {
            return Err(s.exc("InvalidStateError", "Cannot capture pointer"));
        }
        c.pending = Some(n)
    } else if op == 1 && c.pending == Some(n) {
        c.pending = None
    }
    Ok((c.pending == Some(n)).into())
}
impl crate::JsCtx<'_> {
    pub fn pointer_override(&self, id: i32) -> Option<NodeId> {
        let p = self.ctx.get_data::<Pointers>()?;
        p.lock.get().or_else(|| {
            p.active
                .borrow()
                .iter()
                .find(|c| c.id == id)
                .and_then(|c| c.pending)
        })
    }
    pub(crate) fn deliver_input(
        &mut self,
        mut target: HostTarget,
        event: &HostEvent,
    ) -> Result<bool, crate::JsError> {
        let Some(p) = self.ctx.get_data::<Pointers>() else {
            return self.dispatch_single(target, event);
        };
        let id = event.touch_pointer.map_or(1, |p| p.0);
        let mut moved;
        let mut retire = false;
        let mut event = event;
        if event.kind == HostEventKind::Pointer {
            if event.type_ == "pointerdown" {
                let mut list = p.active.borrow_mut();
                if list.len() < 32 && !list.iter().any(|c| c.id == id) {
                    list.push(Contact {
                        id,
                        touch: event.touch_pointer,
                        ..Default::default()
                    });
                }
            }
            retire = matches!(event.type_.as_str(), "pointerup" | "pointercancel");
            if matches!(
                event.type_.as_str(),
                "pointerdown" | "pointermove" | "pointerup" | "pointercancel"
            ) && let Some(n) = self.pointer_override(id)
            {
                target = HostTarget::Node(n)
            }
        }
        if event.touch_pointer.is_none()
            && matches!(
                event.type_.as_str(),
                "mousemove" | "pointermove" | "mousedown" | "pointerdown"
            )
        {
            let xy = (event.client_x, event.client_y);
            let last = p.point.get().unwrap_or(xy);
            if event.type_ != "pointermove" {
                p.point.set(Some(xy))
            }
            moved = event.clone();
            moved.movement = (xy.0 - last.0, xy.1 - last.1);
            event = &moved;
        }
        let r = self.dispatch_single(target, event);
        if retire && let Some(p) = self.ctx.get_data::<Pointers>() {
            let old = {
                let mut list = p.active.borrow_mut();
                list.iter()
                    .position(|c| c.id == id)
                    .map(|i| list.swap_remove(i))
            };
            if let Some(c) = old
                && let Some(node) = c.current
            {
                self.capture_signal(node, c.touch, "lostpointercapture")?;
            }
        }
        r
    }
    fn capture_signal(
        &mut self,
        node: NodeId,
        touch: Option<(i32, bool)>,
        ty: &str,
    ) -> Result<(), crate::JsError> {
        let e = HostEvent {
            kind: HostEventKind::Pointer,
            touch_pointer: touch,
            ..HostEvent::new(ty, true, false)
        };
        self.dispatch_single(HostTarget::Node(node), &e).map(|_| ())
    }
    pub(crate) fn flush_capture(&mut self) -> Result<(), crate::JsError> {
        let Some(p) = self.ctx.get_data::<Pointers>() else {
            return Ok(());
        };
        if p.busy.get() || (p.active.borrow().is_empty() && p.lock.get().is_none()) {
            return Ok(());
        }
        let Some(s) = self.dom.as_ref() else {
            return Ok(());
        };
        let (signals, unlocked, root) = {
            let d = s.doc().map_err(crate::convert_error)?;
            let connected = |n: &NodeId| d.is_inclusive_ancestor(d.root(), *n);
            let mut out = Vec::new();
            for c in p.active.borrow_mut().iter_mut() {
                c.pending = c.pending.filter(connected);
                if c.current != c.pending {
                    if let Some(n) = c.current {
                        out.push((
                            if connected(&n) { n } else { d.root() },
                            c.touch,
                            "lostpointercapture",
                        ))
                    }
                    if let Some(n) = c.pending {
                        out.push((n, c.touch, "gotpointercapture"))
                    }
                    c.current = c.pending;
                }
            }
            (out, p.lock.get().is_some_and(|n| !connected(&n)), d.root())
        };
        p.busy.set(true);
        if unlocked {
            p.lock.set(None);
            request(&self.ctx, Request::LeavePointerLock);
        }
        let result = (|| {
            for (n, t, name) in signals {
                self.capture_signal(n, t, name)?
            }
            if unlocked {
                self.dispatch_single(
                    HostTarget::Node(root),
                    &HostEvent::new("pointerlockchange", true, false),
                )?;
            }
            Ok(())
        })();
        if let Some(p) = self.ctx.get_data::<Pointers>() {
            p.busy.set(false)
        }
        result
    }
}
pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("capture.js"),
    hooks: &[capture],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &lazy::Lazy,
    element: &boa_engine::JsObject,
) -> JsResult<()> {
    ctx.insert_data(Pointers::default());
    let doc = ctx
        .global_object()
        .get(boa_engine::js_string!("document"), ctx)?
        .as_object()
        .ok_or_else(super::illegal)?;
    lazy.defer(
        ctx,
        &BINDING,
        &[
            (element, "setPointerCapture", lazy::METHOD),
            (element, "releasePointerCapture", lazy::METHOD),
            (element, "hasPointerCapture", lazy::METHOD),
            (&doc, "pointerLockElement", lazy::HIDDEN | lazy::READ_ONLY),
            (&doc, "exitPointerLock", lazy::METHOD),
            (element, "requestPointerLock", lazy::METHOD),
        ],
    )?;
    Ok(())
}
