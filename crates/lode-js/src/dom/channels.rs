//! A port is a capability. Only native object identity identifies an endpoint.
//! Transfer copies the graph before detaching anything from the sender.
use super::{
    Shared, events, illegal,
    navigation::state::HistoryState,
    windows::{Message, host_of},
};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
use std::{cell::RefCell, collections::HashMap};

struct Ports {
    proto: JsObject,
    active: RefCell<HashMap<u64, (JsObject, bool)>>,
}
fn store(ctx: &Context) -> JsResult<&Ports> {
    ctx.get_data::<Ports>().ok_or_else(illegal)
}
pub(super) fn target(ctx: &Context, id: u64) -> Option<JsObject> {
    Some(store(ctx).ok()?.active.borrow().get(&id)?.0.clone())
}
fn lookup(ctx: &Context, o: &JsObject) -> Option<(u64, bool)> {
    store(ctx)
        .ok()?
        .active
        .borrow()
        .iter()
        .find(|(_, p)| JsObject::equals(&p.0, o))
        .map(|(&id, p)| (id, p.1))
}
pub(super) fn copy(
    s: &Shared,
    v: &JsValue,
    list: &JsValue,
    source: Option<u64>,
    ctx: &mut Context,
) -> JsResult<Message> {
    let bad = || s.exc("DataCloneError", "Invalid or detached port");
    let mut objects = vec![];
    if !list.is_undefined() {
        let a = JsArray::from_object(list.as_object().ok_or_else(bad)?).map_err(|_| bad())?;
        let n = a.length(ctx)?;
        if n > 16 {
            return Err(s.exc("QuotaExceededError", "Too many ports"));
        }
        for i in 0..n {
            objects.push(a.get(i as u32, ctx)?.as_object().ok_or_else(bad)?)
        }
    }
    let mut ids = Vec::new();
    for o in &objects {
        let (id, bc) = lookup(ctx, o).ok_or_else(bad)?;
        if bc || Some(id) == source || ids.contains(&id) {
            return Err(bad());
        }
        ids.push(id);
    }
    let graph = HistoryState::copy_with_ports(v, &s.protos.dom_exception, ctx, &objects)?;
    let mut active = store(ctx)?.active.borrow_mut();
    if ids.iter().any(|id| !active.contains_key(id)) {
        return Err(bad());
    }
    for id in &ids {
        active.remove(id);
    }
    Ok(Message::with_ports(graph, ids))
}
pub(super) fn receive(s: &Shared, ids: &[u64], ctx: &mut Context) -> JsResult<Vec<JsObject>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    if !host_of(s).is_some_and(|h| h.receive_ports(ids)) {
        return Err(illegal());
    }
    let ports = store(ctx)?;
    let mut out = vec![];
    for id in ids {
        let o = events::standalone(s, ports.proto.clone());
        ports.active.borrow_mut().insert(*id, (o.clone(), false));
        out.push(o);
    }
    Ok(out)
}
fn op(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let Some(h) = host_of(&s) else {
        return Err(s.exc("InvalidStateError", "No window"));
    };
    let cmd = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let o = args
        .get(1)
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let value = args.get(2).cloned().unwrap_or_default();
    if cmd == "open" || cmd == "broadcast" {
        let name = value.as_string().map(|s| s.to_std_string_escaped());
        let Some((a, b)) = h.open_ports(name) else {
            return Err(s.exc("QuotaExceededError", "Channel limit"));
        };
        let mut active = store(ctx)?.active.borrow_mut();
        active.insert(a, (o, cmd == "broadcast"));
        if cmd == "open" {
            active.insert(b, (value.as_object().ok_or_else(illegal)?, false));
        }
    } else if let Some((id, bc)) = lookup(ctx, &o) {
        match cmd.as_str() {
            "close" => {
                store(ctx)?.active.borrow_mut().remove(&id);
                h.close_port(id)
            }
            "start" if !bc => h.start_port(id),
            "post" | "publish" if bc == (cmd == "publish") => {
                let list = args.get(3).cloned().unwrap_or_default();
                let message = copy(&s, &value, &list, Some(id), ctx)?;
                h.send_port(id, message);
            }
            _ => return Err(illegal()),
        }
    } else if cmd == "publish" {
        return Err(s.exc("InvalidStateError", "Channel closed"));
    }
    Ok(JsValue::undefined())
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let proto = super::platform::factory(ctx, include_str!("channels.js"), &[op])?
        .as_object()
        .ok_or_else(illegal)?;
    ctx.insert_data(Ports {
        proto,
        active: RefCell::default(),
    });
    Ok(())
}
