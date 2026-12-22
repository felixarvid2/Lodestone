//! The lazy binding reads the public property order and its original DOM
//! operations once per realm. The document owns weak element references.
use super::{illegal, lazy, this_element, wrap};
use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
};
use std::rc::Rc;

const PROPERTIES: &[&str] = &[
    "role",
    "ariaAtomic",
    "ariaAutoComplete",
    "ariaBrailleLabel",
    "ariaBrailleRoleDescription",
    "ariaBusy",
    "ariaChecked",
    "ariaColCount",
    "ariaColIndex",
    "ariaColIndexText",
    "ariaColSpan",
    "ariaCurrent",
    "ariaDescription",
    "ariaDisabled",
    "ariaDropEffect",
    "ariaExpanded",
    "ariaGrabbed",
    "ariaHasPopup",
    "ariaHidden",
    "ariaInvalid",
    "ariaKeyShortcuts",
    "ariaLabel",
    "ariaLevel",
    "ariaLive",
    "ariaModal",
    "ariaMultiLine",
    "ariaMultiSelectable",
    "ariaOrientation",
    "ariaPlaceholder",
    "ariaPosInSet",
    "ariaPressed",
    "ariaReadOnly",
    "ariaRelevant",
    "ariaRequired",
    "ariaRoleDescription",
    "ariaRowCount",
    "ariaRowIndex",
    "ariaRowIndexText",
    "ariaRowSpan",
    "ariaSelected",
    "ariaSetSize",
    "ariaSort",
    "ariaValueMax",
    "ariaValueMin",
    "ariaValueNow",
    "ariaValueText",
    "ariaActiveDescendant",
    "ariaActiveDescendantElement",
    "ariaControls",
    "ariaControlsElements",
    "ariaDescribedBy",
    "ariaDescribedByElements",
    "ariaDetails",
    "ariaDetailsElements",
    "ariaErrorMessage",
    "ariaErrorMessageElements",
    "ariaFlowTo",
    "ariaFlowToElements",
    "ariaLabelledBy",
    "ariaLabelledByElements",
    "ariaOwns",
    "ariaOwnsElements",
];

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("aria.js"),
    hooks: &[references],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &lazy::Lazy,
    element: &JsObject,
    controls: &JsObject,
) -> JsResult<()> {
    let names = JsArray::from_iter(
        PROPERTIES.iter().map(|&name| JsString::from(name).into()),
        ctx,
    );
    names.set_prototype_of(None, ctx)?;
    let ops=lazy::capture(ctx, r#"(function(names,host){
        const bind=fn=>Function.call.bind(fn), N=Node.prototype;
        const field=key=>bind(Object.getOwnPropertyDescriptor(N,key).get);
        return Object.freeze({__proto__:null,names:Object.freeze(names),host,internals:ElementInternals.prototype,
            type:field("nodeType"),first:field("firstChild"),parent:field("parentNode"),next:field("nextSibling"),
            root:bind(N.getRootNode),remove:bind(Element.prototype.removeAttribute),ends:bind(String.prototype.endsWith),
            docId:bind(Document.prototype.getElementById),fragmentId:bind(DocumentFragment.prototype.getElementById)
        });
    })"#)?.as_callable().ok_or_else(illegal)?.call(&JsValue::undefined(),
        &[names.into(), controls.get(js_string!("host"),ctx)?],ctx)?;
    let internals = ops
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("internals"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let mut surface = Vec::with_capacity(PROPERTIES.len() * 2);
    for target in [element, &internals] {
        surface.extend(
            PROPERTIES
                .iter()
                .map(|&key| (target, key, lazy::ENUMERABLE)),
        );
    }
    lazy.defer_with(ctx, &BINDING, &surface, Some(ops))?;
    Ok(())
}

fn references(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (source, shared) = this_element(&args[0])?;
    let name = args[1]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let internal = args[2].to_boolean();
    if let Some(value) = args.get(3) {
        let mut targets = Vec::new();
        if !value.is_null() {
            // The installer passes a dense private array. Its iterable
            // conversion and all callbacks have already completed.
            let list = JsArray::from_object(value.as_object().ok_or_else(illegal)?)?;
            let n = list.length(ctx)?;
            if n > lode_dom::MAX_ARIA_REFERENCES as u64 {
                return Err(shared.exc("QuotaExceededError", "ARIA references"));
            }
            for i in 0..n {
                let (node, other) = this_element(&list.get(i as u32, ctx)?)?;
                if Rc::ptr_eq(&shared, &other) {
                    targets.push(node);
                }
            }
        }
        shared
            .doc_mut()?
            .set_aria_references(source, &name, internal, targets);
        return Ok(JsValue::undefined());
    }
    let ids = shared.doc()?.aria_references(source, &name, internal);
    // Wrapping a target may need a new document pin.
    let values = ids
        .into_iter()
        .map(|id| wrap(&shared, id))
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsArray::from_iter(values, ctx).into())
}
