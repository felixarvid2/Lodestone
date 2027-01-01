//! CSS Pseudo-Elements 4 §7.1–7.2: `CSSPseudoElement` and `Element.pseudo()`.
//!
//! `Element.pseudo(selector)` and `CSSPseudoElement.pseudo(selector)` parse a pseudo-element
//! selector. Supported here are the generated-content pseudo-elements `::before` and `::after`
//! (with the legacy single-colon form and ASCII case-insensitivity); any other name gives
//! `null`. Each `(element, type)` pair has one `CSSPseudoElement` object, as the spec asks:
//! the wrapper is cached weakly, and like a node wrapper it pins its originating element while
//! script can reach it.
//!
//! `type` and `selectorText` are the normalized selector (`::before` / `::after`); `element`
//! is the originating element and `parent` is that same element (sub-pseudo-elements are not
//! supported, so `pseudo()` on a `CSSPseudoElement` always returns `null`). The GeometryUtils
//! members are installed on the prototype by the geometry binding.

use std::rc::Rc;

use boa_engine::{Context, JsObject, JsResult, JsString, JsValue};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, Tracer, WeakGc};
use lode_dom::NodeId;

use super::cssom::PseudoKind;
use super::{
    Builder, Shared, WrapCell, arg_string_required, getter, illegal, method, this_element, wrap,
};

/// The native data of a `CSSPseudoElement` object.
#[derive(boa_engine::JsData)]
struct PseudoWrapper {
    element: NodeId,
    kind: PseudoKind,
    shared: Rc<Shared>,
    /// Keeps the weak map's target alive exactly as long as the wrapper.
    #[allow(dead_code)]
    cell: Gc<WrapCell>,
}

impl Trace for PseudoWrapper {
    fn trace(&self, tracer: &mut Tracer<'_, '_>) {
        self.cell.trace(tracer);
        self.shared.reach_changed(self.element, tracer);
    }

    fn run_finalizer(&self) {
        self.finalize();
        self.cell.run_finalizer();
    }
}

impl Finalize for PseudoWrapper {
    fn finalize(&self) {
        // The element was pinned for this wrapper; queue the unpin, as node wrappers do.
        self.shared.release_later(&[self.element]);
    }
}

/// The pseudo-element `this` stands for, or `Illegal invocation`.
fn this_pseudo(this: &JsValue) -> JsResult<(NodeId, PseudoKind, Rc<Shared>)> {
    let obj = this.object().ok_or_else(illegal)?;
    let w = obj.downcast_ref::<PseudoWrapper>().ok_or_else(illegal)?;
    Ok((w.element, w.kind, w.shared.clone()))
}

/// [`this_pseudo`] for anything: `None` when `v` is not a `CSSPseudoElement` object.
pub(super) fn pseudo_of(v: &JsValue) -> Option<(NodeId, PseudoKind, Rc<Shared>)> {
    let obj = v.object()?;
    let w = obj.downcast_ref::<PseudoWrapper>()?;
    Some((w.element, w.kind, w.shared.clone()))
}

/// The one `CSSPseudoElement` object for `(element, kind)`, created (and pinned) on first use.
fn wrap_pseudo(shared: &Rc<Shared>, element: NodeId, kind: PseudoKind) -> JsResult<JsValue> {
    let existing = shared
        .pseudo_map
        .borrow()
        .get(&(element, kind))
        .and_then(WeakGc::upgrade);
    if let Some(cell) = existing
        && let Some(obj) = cell.obj.borrow().clone()
    {
        return Ok(obj.into());
    }
    {
        let mut doc = shared.doc_mut()?;
        if doc.get(element).is_none() || doc.element(element).is_none() {
            return Err(shared.stale());
        }
        doc.pin(element);
    }
    let cell = Gc::new(WrapCell {
        obj: GcRefCell::new(None),
    });
    let obj = JsObject::from_proto_and_data(
        shared.protos.pseudo_element.clone(),
        PseudoWrapper {
            element,
            kind,
            shared: shared.clone(),
            cell: cell.clone(),
        },
    );
    *cell.obj.borrow_mut() = Some(obj.clone());
    shared
        .pseudo_map
        .borrow_mut()
        .insert((element, kind), WeakGc::new(&cell));
    Ok(obj.into())
}

/// `Element.pseudo(selectors)` (CSS Pseudo-Elements 4 §7.2).
fn element_pseudo(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let selectors = arg_string_required(args, 0, ctx, "pseudo")?;
    // String conversion runs page code: resolve the receiver again.
    let (id, shared) = this_element(this)?;
    let Some(kind) = PseudoKind::parse(&selectors) else {
        return Ok(JsValue::null());
    };
    wrap_pseudo(&shared, id, kind)
}

/// `CSSPseudoElement.pseudo(type)`: no sub-pseudo-elements are supported, so always `null`
/// after converting the required argument.
fn pseudo_of_pseudo(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_pseudo(this)?;
    arg_string_required(args, 0, ctx, "pseudo")?;
    Ok(JsValue::null())
}

fn get_type(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, kind, _) = this_pseudo(this)?;
    Ok(JsString::from(kind.selector()).into())
}

fn get_selector_text(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, kind, _) = this_pseudo(this)?;
    Ok(JsString::from(kind.selector()).into())
}

fn get_element(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (element, _, shared) = this_pseudo(this)?;
    wrap(&shared, element)
}

/// The members of `Element` this module adds.
pub(super) fn element_members(b: &mut Builder<'_>) {
    method(b, "pseudo", 1, element_pseudo);
}

/// The members of `CSSPseudoElement`.
pub(super) fn pseudo_members(b: &mut Builder<'_>) {
    getter(b, "type", get_type);
    getter(b, "element", get_element);
    getter(b, "parent", get_element);
    getter(b, "selectorText", get_selector_text);
    method(b, "pseudo", 1, pseudo_of_pseudo);
}
